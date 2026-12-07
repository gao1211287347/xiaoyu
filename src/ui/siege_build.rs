//! 守村模式**建塔交互** —— 玩家唯一能"把塔立起来"的地方。
//!
//! 缺口背景：`src/game/siege.rs` 早就有 `siege_build` / `siege_upgrade` 与 4 个塔位，
//! 但 UI 侧一条入口都没有 → 玩家能进守村、能看到「塔 0/4」，却只能看怪冲进村口。
//!
//! 本文件补三样东西（**一个 `&mut Game` 都不碰**，副作用全在 `main::apply_cmd`）：
//!
//!   ① 入口：HUD 一排 4 个按钮（`①..④`，空/`Lv.N`），手机竖屏可点（≥28×28 逻辑像素）；
//!      键盘 `1/2/3/4` 同效；世界里每个塔位还有一个可点的方块标记。
//!   ② 反馈：塔位旁边一条短提示（`建塔 -300 金` / `升级 Lv.2` / `金币不足`）。
//!      **文案全部来自 `siege_build/siege_upgrade` 的 `Err(&'static str)` 错误码**，
//!      UI 不自己再判一遍能不能建 —— 判定只有 game 侧一份。
//!   ③ 视觉：空位 = 半透明虚点方块（纯 `draw_rectangle`，零新纹理）；
//!      已建位 = 实心方块 + 等级数字。
//!
//! 键盘冲突说明：`1/2/3/4` 在 `game/player.rs` 里已经是技能键。本文件只在
//! **守村模式 + `can_build()`（准备期 / 波间清空）** 时接管这四个键，其余时刻一律不碰，
//! 所以普通模式与开打期间的技能手感和以前完全一致。

use macroquad::prelude::*;

use super::run::{click_point, ptext, pwid};
use super::{theme, widgets, Ui, UiCmd};
use crate::art::TILE;
use crate::game::siege::{TOWER_COST, TOWER_MAX_LV, TOWER_SLOTS};
use crate::game::Game;

/// 提示存活秒数（比通用 toast 短：建塔是连点操作，前一条不该拖着不走）
const FLASH_LIFE: f32 = 1.6;

// ─────────────────────────── 动作（判定只有 game 侧一份） ───────────────────────────

/// 一次"建/升"的结果。**只有三种可能**：建成、升级成、被引擎拒。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    /// 空地建成，花了 `cost` 金，新等级 `level`
    Built { cost: u32, level: u8 },
    /// 已有塔升一级
    Upgraded { cost: u32, level: u8 },
    /// 引擎拒绝（错误码原样带出来，文案在 [`reason_text`]）
    Failed(&'static str),
}

/// 点/按第 `slot` 个塔位：空地 → `siege_build`，已有塔 → `siege_upgrade`。
///
/// 这是 UI 侧唯一调用这两个 API 的地方（`main::apply_cmd` 只转发）。
/// 所有"能不能建/够不够钱/是不是打起来了"的判定都在 `game/siege.rs` 里，
/// 这里**一个字都不重复判**：`Err(code)` 直接进 [`reason_text`]。
pub fn act(g: &mut Game, slot: usize) -> Act {
    let occupied = g
        .siege
        .tower_slots
        .get(slot)
        .map(|s| s.tower.is_some())
        .unwrap_or(false);
    if occupied {
        // 升级：先记下"这一级要多少钱"，成功后再读新等级（失败时不需要）
        let cost = g
            .siege
            .tower_slots
            .get(slot)
            .and_then(|s| s.tower)
            .and_then(|t| t.upgrade_cost())
            .unwrap_or(0);
        match g.siege_upgrade(slot) {
            Ok(()) => {
                let level = g.siege.tower_slots[slot].tower.map(|t| t.level).unwrap_or(0);
                Act::Upgraded { cost, level }
            }
            Err(code) => Act::Failed(code),
        }
    } else {
        match g.siege_build(slot) {
            Ok(()) => {
                let level = g.siege.tower_slots[slot].tower.map(|t| t.level).unwrap_or(0);
                Act::Built {
                    cost: TOWER_COST,
                    level,
                }
            }
            Err(code) => Act::Failed(code),
        }
    }
}

/// 引擎错误码 → 玩家看得懂的一句话。
///
/// 码表来自 `Game::siege_build` / `Game::siege_upgrade` 的 `Err(...)` 字面量
/// （`src/game/siege.rs:328` / `:365`）。这里**只翻译，不新增判定**。
pub fn reason_text(code: &str) -> &'static str {
    match code {
        "金币不够" => "金币不足",
        "开打期间不能建塔" => "开打中 · 不能建塔",
        "开打期间不能升级" => "开打中 · 不能升级",
        "这个塔位已经有塔了" => "这里已经有塔了",
        "这个塔位还没有塔" => "这里还是空地",
        "已经是满级" => "塔已满级",
        "没有这个塔位" => "没有这个塔位",
        "现在不是守村模式" => "不在守村模式",
        _ => "建塔失败",
    }
}

/// 结果 → 塔位旁那条提示的文案
pub fn flash_text(a: &Act) -> String {
    match *a {
        Act::Built { cost, .. } => format!("建塔 -{} 金", cost),
        Act::Upgraded { level, .. } => format!("升级 Lv.{}", level),
        Act::Failed(code) => reason_text(code).to_string(),
    }
}

// ─────────────────────────── 几何（纯函数，单测直接算） ───────────────────────────

/// 4 个建塔按钮共用的一行：**贴着守村信息条下沿**，与信息条同 x 同宽。
///
/// 高 `34*ps`：414×896（s=0.5, ps=0.85）实算 ≈ 28.9px —— 正好压住"手指点得中"的
/// 28 逻辑像素下限，又不会往技能栏那边顶。
pub fn row_rect(s: f32) -> (f32, f32, f32, f32) {
    let ps = s.max(0.85);
    let (x, y, w, h) = super::siege_hud::bar_rect(s);
    (x, y + h + 6.0 * ps, w, 34.0 * ps)
}

/// 第 `i` 个按钮矩形（`i < TOWER_SLOTS`）
pub fn btn_rect(s: f32, i: usize) -> (f32, f32, f32, f32) {
    let ps = s.max(0.85);
    let (rx, ry, rw, rh) = row_rect(s);
    let n = TOWER_SLOTS.max(1) as f32;
    let gap = 5.0 * ps;
    let bw = (rw - gap * (n - 1.0)) / n;
    (rx + (bw + gap) * i as f32, ry, bw, rh)
}

/// 世界塔位标记的屏幕矩形：中心 = 塔位世界坐标（格 → 世界像素 → 屏幕），边长 `side`。
pub fn marker_rect(center: Vec2, side: f32) -> (f32, f32, f32, f32) {
    let h = side * 0.5;
    (center.x - h, center.y - h, side, side)
}

/// 世界坐标（格）→ 屏幕像素。没拿到相机（`set_world_cam` 之前）返回 `None`。
pub fn project(ui: &Ui, pos: Vec3) -> Option<Vec2> {
    let cam = ui.world_cam()?;
    Some(cam.w2s(vec2(pos.x, pos.z) * TILE as f32))
}

/// 点是否落在矩形里（半开区间，`w/h <= 0` 的"空矩形"永不含点）
#[inline]
pub fn in_rect(p: Vec2, r: (f32, f32, f32, f32)) -> bool {
    r.2 > 0.0 && r.3 > 0.0 && p.x >= r.0 && p.x < r.0 + r.2 && p.y >= r.1 && p.y < r.1 + r.3
}

/// 命中哪一格：`rects` 是按钮行或世界标记那一组矩形（`w/h <= 0` 的格永不命中）
pub fn hit_slot(p: Vec2, rects: &[(f32, f32, f32, f32); TOWER_SLOTS]) -> Option<usize> {
    (0..TOWER_SLOTS).find(|&i| in_rect(p, rects[i]))
}

/// 数字键 `1..=4` → 塔位下标 `0..=3`（`0`/`5` 及以上返回 `None`）
#[inline]
pub fn slot_of_digit(d: u8) -> Option<usize> {
    let i = d.checked_sub(1)? as usize;
    if i < TOWER_SLOTS {
        Some(i)
    } else {
        None
    }
}

// ─────────────────────────── 输入 ───────────────────────────

/// 本帧按下的数字键 1-4 → 塔位下标。**只在守村且 `can_build()` 时被调用**，
/// 所以普通模式的技能键（`player.rs` 的 `Key1..Key4`）不受影响。
fn digit_pressed() -> Option<usize> {
    let keys = [
        KeyCode::Key1,
        KeyCode::Key2,
        KeyCode::Key3,
        KeyCode::Key4,
    ];
    for (i, k) in keys.iter().enumerate() {
        if is_key_pressed(*k) {
            return Some(i);
        }
    }
    None
}

/// native 验收探针：`XSJ_SIEGE_BUILD="1@60,2@90"`（`塔位号@帧号`，可用逗号串联多次）
/// 在指定帧注入一次"按了第 n 个塔位"，走的是和真人按键完全相同的后续路径
/// （`UiCmd::SiegeBuild` → `main::apply_cmd` → `Game::siege_build`）。
#[cfg(not(target_arch = "wasm32"))]
fn probe_slot() -> Option<usize> {
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::OnceLock;
    static FRAME: AtomicU32 = AtomicU32::new(0);
    static LIST: OnceLock<Option<Vec<(usize, u32)>>> = OnceLock::new();
    // 本函数每帧只调一次（`siege_build_update_and_draw` 里那一处），帧号即计数。
    let n = FRAME.fetch_add(1, Ordering::Relaxed) + 1;
    let Some(list) = LIST.get_or_init(|| {
        std::env::var("XSJ_SIEGE_BUILD").ok().map(|v| {
            v.split(',')
                .filter_map(|t| {
                    let mut it = t.trim().split('@');
                    let slot = it.next()?.trim().parse::<usize>().ok()?;
                    let fr = it.next()?.trim().parse::<u32>().ok()?;
                    Some((slot, fr))
                })
                .collect::<Vec<(usize, u32)>>()
        })
    }) else {
        return None;
    };
    let hit = list.iter().find(|(_, fr)| *fr == n).map(|(s, _)| *s)?;
    println!("[siege-build] inject key slot={} frame={}", hit, n);
    Some(hit)
}

#[cfg(target_arch = "wasm32")]
fn probe_slot() -> Option<usize> {
    None
}

// ─────────────────────────── 反馈状态（塔位旁那条短提示） ───────────────────────────

/// 建塔反馈：每个塔位一条 `(文案, 剩余秒)` + 最近一帧的按钮/标记命中矩形（单测读）。
pub struct BuildHud {
    flash: [Option<(String, f32)>; TOWER_SLOTS],
    /// 最近一次挂提示的塔位（提示只显示这一条：连点时不至于一直显示最早那条）
    last: Option<usize>,
    /// 4 个按钮矩形（最近一帧，单测 `build_buttons_hit_rects` 读它）
    pub btn_rects: [(f32, f32, f32, f32); TOWER_SLOTS],
    /// 4 个世界标记矩形（最近一帧；没投影到就是 0 尺寸）
    pub mark_rects: [(f32, f32, f32, f32); TOWER_SLOTS],
}

impl Default for BuildHud {
    fn default() -> Self {
        Self {
            flash: [None, None, None, None],
            last: None,
            btn_rects: [(0.0, 0.0, 0.0, 0.0); TOWER_SLOTS],
            mark_rects: [(0.0, 0.0, 0.0, 0.0); TOWER_SLOTS],
        }
    }
}

impl BuildHud {
    /// 挂一条塔位提示（同塔位后来的覆盖前面的 —— 连点时只留最后一句）
    pub fn set(&mut self, slot: usize, msg: impl Into<String>) {
        if let Some(f) = self.flash.get_mut(slot) {
            *f = Some((msg.into(), FLASH_LIFE));
            self.last = Some(slot);
        }
    }

    /// 计时（每帧一次；守着不动也会自己消失）
    pub fn tick(&mut self, dt: f32) {
        for f in self.flash.iter_mut() {
            if let Some((_, life)) = f {
                *life -= dt;
                if *life <= 0.0 {
                    *f = None;
                }
            }
        }
        if self.last.map(|i| self.flash(i).is_none()).unwrap_or(false) {
            self.last = None;
        }
    }

    /// 这一帧该显示的提示：最近那条；它过期了就退到随便一条还活着的
    pub fn newest(&self) -> Option<(usize, &str)> {
        if let Some(i) = self.last {
            if let Some(t) = self.flash(i) {
                return Some((i, t));
            }
        }
        (0..TOWER_SLOTS).find_map(|i| self.flash(i).map(|t| (i, t)))
    }

    /// 第 `slot` 个塔位当前该显示的提示（空 = 没有）
    pub fn flash(&self, slot: usize) -> Option<&str> {
        self.flash.get(slot).and_then(|f| f.as_ref()).map(|(t, _)| t.as_str())
    }

    /// 全部在显示的提示（单测读）
    #[cfg(test)]
    pub fn texts(&self) -> Vec<String> {
        self.flash
            .iter()
            .filter_map(|f| f.as_ref().map(|(t, _)| t.clone()))
            .collect()
    }
}

// ─────────────────────────── 绘制 ───────────────────────────

impl Ui {
    /// 一帧：世界塔位标记 → 4 个按钮 → 数字键/点击命中 → 塔位旁提示。
    /// 由 `siege_hud::siege_update_and_draw` 在信息条之后调用（位置固定，不会跟别人抢）。
    pub(crate) fn siege_build_update_and_draw(&mut self, g: &Game, cmd: &mut UiCmd) {
        // ⚠ 帧号探针必须在**每帧必进的这一行**上取，不能挪到 `if can` 里面：
        // 一挪它就从"进守村那一帧"开始数，`XSJ_SIEGE_KEY` 的帧号对不上，截图就会差一帧。
        let injected = probe_slot();
        let active = g.mode == crate::game::GameMode::Siege && g.siege.active();
        // 提示计时：不进守村也走，免得残留一条僵尸文案
        self.build.tick(get_frame_time());
        if !active {
            self.build.btn_rects = [(0.0, 0.0, 0.0, 0.0); TOWER_SLOTS];
            self.build.mark_rects = [(0.0, 0.0, 0.0, 0.0); TOWER_SLOTS];
            return;
        }

        let can = g.siege.can_build();
        // ① 世界塔位标记（先画，让按钮压在上面）
        self.draw_tower_marks(g, can);
        // ② 按钮
        self.draw_build_buttons(g, can);
        // ③ 命中：先是世界标记，再是按钮（按钮在上层，优先）
        let mut hit: Option<usize> = None;
        if let Some(p) = click_point() {
            hit = hit_slot(p, &self.build.btn_rects);
            // 世界标记的点选**只在能建的窗口里认**：站着点地板不会悄悄花掉 300 金；
            // 开打期间想建塔就去点按钮（按钮永远可点，引擎会给"开打中不能建塔"的反馈）。
            if hit.is_none() && can {
                hit = hit_slot(p, &self.build.mark_rects);
            }
        }
        // 键盘：只在能建/能升的窗口里接管 1-4（其余时刻留给技能）
        if hit.is_none() && can {
            hit = digit_pressed().or(injected);
        }
        if let Some(i) = hit {
            if *cmd == UiCmd::None {
                *cmd = UiCmd::SiegeBuild(i as u8);
            }
        }
        // ④ 塔位旁提示
        self.draw_build_flash();
    }

    /// 世界塔位：空位 = 半透明虚点方框；已建 = 实心方块 + 等级数字。命中矩形顺手写进 `build`。
    fn draw_tower_marks(&mut self, g: &Game, can: bool) {
        let ps = self.s().max(0.85);
        let side = (26.0 * ps).round().max(16.0);
        for i in 0..TOWER_SLOTS.min(g.siege.tower_slots.len()) {
            let slot = g.siege.tower_slots[i];
            let screen = project(self, slot.pos);
            self.build.mark_rects[i] = match screen {
                Some(c) => marker_rect(c, side * 1.9), // 命中盒比方块大一圈（手指）
                None => (0.0, 0.0, 0.0, 0.0),
            };
            let Some(c) = screen else { continue };
            // 屏幕外不画（投影是中心点，留半个方块余量就够）
            if c.x < -side || c.y < -side || c.x > screen_width() + side || c.y > screen_height() + side
            {
                continue;
            }
            let (x, y, w, h) = marker_rect(c, side);
            match slot.tower {
                None => {
                    // 空地：虚点方框（金色半透明；`can_build` 为假时更暗，暗示"现在点也没用"）
                    let a = if can { 0.55 } else { 0.22 };
                    let gc = theme::gold();
                    let col = Color::new(gc.r, gc.g, gc.b, a);
                    dashed_rect(x, y, w, h, 2.0, 5.0, col);
                }
                Some(t) => {
                    // 已建：实心方块（薄荷）+ 黑描边 + 等级数字浮在上方
                    draw_rectangle(x - 2.0, y - 2.0, w + 4.0, h + 4.0, theme::ink());
                    draw_rectangle(x, y, w, h, theme::mint());
                    draw_rectangle(x, y, w, 2.0, Color::new(1.0, 1.0, 0.75, 0.35));
                    // 等级数字画在方块**里面**、用墨黑：薄荷底 + 墨黑是这套调色板里对比最高的组合，
                    // 浮在草地上（羊皮纸色）几乎看不见。
                    let lv = format!("{}", t.level.min(TOWER_MAX_LV));
                    let lsz = (12.0 * ps).round().max(9.0);
                    let lw = self.text_w(&lv, lsz);
                    self.text(
                        &lv,
                        (c.x - lw * 0.5).round(),
                        (c.y + lsz * 0.36).round(),
                        lsz,
                        theme::ink(),
                    );
                }
            }
        }
    }

    /// 4 个建塔按钮：`①..④` + 状态（空 / `Lv.N`）+ 第二行价格
    fn draw_build_buttons(&mut self, g: &Game, can: bool) {
        let s = self.s();
        let ps = s.max(0.85);
        for i in 0..TOWER_SLOTS {
            let r = btn_rect(s, i);
            self.build.btn_rects[i] = r;
            let (x, y, w, h) = r;
            let tower = g
                .siege
                .tower_slots
                .get(i)
                .and_then(|sl| sl.tower);
            // 底一律 `night()`（不透明深靛），字色用亮羊皮纸：8px 汉字只有"深底亮字"读得清。
            // 金色只用来做**边框**（= 这一格现在能升/能建），不铺满，避免金字压金底糊成一片。
            let edge = match (&tower, can) {
                (Some(_), true) => theme::gold(),      // 有塔、能升
                (None, true) => theme::paper_dim(),    // 空地、能建
                (Some(_), false) => theme::gold_dark(),// 开打中（还能点，点完给"开打中不能建塔"）
                (None, false) => theme::night_soft(),
            };
            let fill = theme::night();
            widgets::pixel_frame(x, y, w, h, fill, edge, 1.5 * s);

            // 序号用 ASCII 数字：项目像素字体**没有 ①..④ 这几个码位**（会渲染成豆腐块），
            // 这是 414×896 截图上目视确认过的，别再换回圈码。
            let num = ["1", "2", "3", "4"][i.min(3)];
            let state = match &tower {
                Some(t) => format!("{num} Lv.{}", t.level),
                None => format!("{num} 空"),
            };
            let c = if can { theme::paper() } else { theme::paper_dim() };
            let tsz = (9.0 * ps).round().max(8.0);
            let tw = pwid(self, &state, tsz);
            ptext(self, &state, x + (w - tw) * 0.5, y + 13.0 * ps, tsz, c);
            // 第二行：要花多少钱（空地 = 建塔价；已建 = 升级价；满级 = 满级）
            let cost = match &tower {
                None => format!("-{}", TOWER_COST),
                Some(t) => match t.upgrade_cost() {
                    Some(c) => format!("+{}", c),
                    None => "MAX".to_string(),
                },
            };
            let csz = (8.0 * ps).round().max(8.0);
            let cw = pwid(self, &cost, csz);
            let cc = if can { theme::gold() } else { theme::paper_dim() };
            ptext(self, &cost, x + (w - cw) * 0.5, y + 25.0 * ps, csz, cc);
        }
    }

    /// 塔位旁那条短提示：画在按钮行正下方（同一列宽，居中不挤）
    fn draw_build_flash(&mut self) {
        let s = self.s();
        let ps = s.max(0.85);
        let Some(msg) = self.build.newest().map(|(_, t)| t.to_string()) else {
            return;
        };
        let (rx, ry, rw, rh) = row_rect(s);
        let sz = (10.0 * ps).round().max(8.0);
        let tw = pwid(self, &msg, sz);
        let bx = (rx + (rw - tw) * 0.5).round();
        // 基线压在按钮行**下沿之外**（以前差 7px，提示框会咬掉按钮第二行）
        let by = (ry + rh + sz + 5.0 * ps).round();
        // 底片：黑底 + 一条金边，压在世界之上也读得清
        widgets::pixel_frame(
            bx - 5.0 * ps,
            by - sz - 3.0 * ps,
            tw + 10.0 * ps,
            sz + 7.0 * ps,
            theme::night_solid(),
            theme::gold(),
            1.0 * s,
        );
        ptext(self, &msg, bx, by, sz, theme::paper());
    }
}

/// 虚线矩形（四条边按 `dash` 断成小段；零新纹理，全 `draw_rectangle`）
fn dashed_rect(x: f32, y: f32, w: f32, h: f32, t: f32, dash: f32, c: Color) {
    let mut ox = 0.0;
    while ox < w {
        let seg = dash.min(w - ox);
        draw_rectangle(x + ox, y, seg, t, c);
        draw_rectangle(x + ox, y + h - t, seg, t, c);
        ox += dash * 2.0;
    }
    let mut oy = 0.0;
    while oy < h {
        let seg = dash.min(h - oy);
        draw_rectangle(x, y + oy, t, seg, c);
        draw_rectangle(x + w - t, y + oy, t, seg, c);
        oy += dash * 2.0;
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// 单测（no GPU：`Game::new(seed)` 可用；几何/文案/动作全是纯函数）
// ═══════════════════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::siege::TOWER_UP_GOLD;

    const SW: f32 = 414.0;
    const SH: f32 = 896.0;
    const S: f32 = 0.5;

    fn game() -> Game {
        let mut g = Game::new(0x5EED_2077);
        g.start_siege();
        g
    }

    /// ① 数字键 1 → 塔位 0：建塔成功 → 塔数 +1、金币 -300
    ///
    /// macroquad 的按键状态在单测线程里造不出来（`is_key_pressed` 需要窗口上下文），
    /// 所以这里验的是**按键之后那一整条**：`slot_of_digit(1)` → `act(&mut g, 0)`。
    /// 中间的 `UiCmd::SiegeBuild` → `main::apply_cmd` 由编译期穷尽 match 保证不断链。
    #[test]
    fn build_key_builds_tower() {
        let mut g = game();
        assert_eq!(g.siege.tower_count(), 0, "前置：开局没塔");
        // 新手开局金币是 0（守村前靠打怪攒），这里直接给钱：本条验的是"按键→建塔→扣钱"
        g.player.gold = 1000;
        let gold0 = g.player.gold;

        let slot = slot_of_digit(1).expect("数字键 1 必须映射到塔位 0");
        assert_eq!(slot, 0);
        let a = act(&mut g, slot);
        assert_eq!(a, Act::Built { cost: TOWER_COST, level: 1 });
        assert_eq!(g.siege.tower_count(), 1, "建完塔数必须 +1");
        assert_eq!(g.player.gold, gold0 - TOWER_COST, "金币必须正好 -TOWER_COST");
        assert_eq!(g.siege.gold_spent, TOWER_COST);
        // 断言对着常量比，不写死数字（塔价 300→450 时这里曾经红过：
        // 写死 "-300 金" 会在调数值时制造假红，改成用 TOWER_COST 拼）
        assert_eq!(flash_text(&a), format!("建塔 -{} 金", TOWER_COST));

        // 再按同一个键 = 升级（不是报错）
        let gold1 = g.player.gold;
        let a2 = act(&mut g, slot);
        assert_eq!(a2, Act::Upgraded { cost: TOWER_UP_GOLD, level: 2 });
        assert_eq!(g.siege.tower_count(), 1, "升级不该多出塔");
        assert_eq!(g.player.gold, gold1 - TOWER_UP_GOLD, "升级价 = 200×1");
        assert_eq!(flash_text(&a2), "升级 Lv.2");

        // 2/3/4 也各自对上塔位 1/2/3，且 0/5 不映射
        assert_eq!(slot_of_digit(2), Some(1));
        assert_eq!(slot_of_digit(3), Some(2));
        assert_eq!(slot_of_digit(4), Some(3));
        assert_eq!(slot_of_digit(0), None);
        assert_eq!(slot_of_digit(5), None);
    }

    /// ② 金币不足：引擎的错误码 → 中文文案，且塔数/金币都不动
    #[test]
    fn build_rejects_when_poor() {
        let mut g = game();
        g.player.gold = TOWER_COST - 1;
        let a = act(&mut g, 1);
        assert_eq!(a, Act::Failed("金币不够"), "引擎错误码必须原样带出来");
        assert_eq!(flash_text(&a), "金币不足", "错误码要翻成人话");
        assert_eq!(g.siege.tower_count(), 0, "失败不能建出塔");
        assert_eq!(g.player.gold, TOWER_COST - 1, "失败不能扣钱");

        // 错误码表覆盖 game 侧全部 8 个字面量（改一种说法就会在这条红）
        for (code, want) in [
            ("金币不够", "金币不足"),
            ("开打期间不能建塔", "开打中 · 不能建塔"),
            ("开打期间不能升级", "开打中 · 不能升级"),
            ("这个塔位已经有塔了", "这里已经有塔了"),
            ("这个塔位还没有塔", "这里还是空地"),
            ("已经是满级", "塔已满级"),
            ("没有这个塔位", "没有这个塔位"),
            ("现在不是守村模式", "不在守村模式"),
        ] {
            assert_eq!(reason_text(code), want, "错误码 {code} 的文案不对");
        }
        // 没登记的码也有兜底（不是 panic，也不是空串）
        assert_eq!(reason_text("WAT"), "建塔失败");
    }

    /// ③ 4 个按钮矩形：互不重叠、在屏内、手机竖屏上够手指点（≥28×28 逻辑像素）
    #[test]
    fn build_buttons_hit_rects() {
        // 414×896 竖屏（s=0.5）/ 1024×600 桌面（s=0.75）/ 896×414 横屏
        for (sw, sh, s) in [(SW, SH, S), (1024.0, 600.0, 0.75), (896.0, 414.0, 0.5)] {
            let mut prev: Option<(f32, f32, f32, f32)> = None;
            for i in 0..TOWER_SLOTS {
                let r = btn_rect(s, i);
                // 屏内
                assert!(r.0 >= 0.0 && r.0 + r.2 <= sw, "{sw}x{sh}: 按钮 {i} 出右边 {:?}", r);
                assert!(r.1 >= 0.0 && r.1 + r.3 <= sh, "{sw}x{sh}: 按钮 {i} 出下边 {:?}", r);
                // 手指点得中
                assert!(r.2 >= 28.0, "{sw}x{sh}: 按钮 {i} 宽 {:.1} < 28", r.2);
                assert!(r.3 >= 28.0, "{sw}x{sh}: 按钮 {i} 高 {:.1} < 28", r.3);
                // 互不重叠（上一块的右边 ≤ 这一块的左边）
                if let Some(p) = prev {
                    assert!(
                        p.0 + p.2 <= r.0 + 0.01,
                        "{sw}x{sh}: 按钮 {} 与 {} 重叠（{:.1} > {:.1}）",
                        i - 1,
                        i,
                        p.0 + p.2,
                        r.0
                    );
                }
                // 不压摇杆 / 技能栏 / 攻击键（与 siege_hud 单测同一口径）
                let (ccx, ccy, cr) = (112.0 * s, sh - 112.0 * s, 58.0 * s);
                let d = ((ccx.clamp(r.0, r.0 + r.2) - ccx).powi(2)
                    + (ccy.clamp(r.1, r.1 + r.3) - ccy).powi(2))
                .sqrt();
                assert!(d > cr + 2.0, "{sw}x{sh}: 按钮 {i} 压到摇杆");
                let (cell, gap) = (56.0 * s, 8.0 * s);
                let total = cell * 5.0 + gap * 4.0;
                let (sx0, sy0) = ((sw - total) * 0.5, sh - cell - 22.0 * s);
                assert!(
                    !(r.0 < sx0 + total && r.0 + r.2 > sx0 && r.1 < sy0 + cell && r.1 + r.3 > sy0),
                    "{sw}x{sh}: 按钮 {i} 压到技能栏"
                );
                let rr = 46.0 * s;
                let (acx, acy) = (sw - rr - 26.0 * s, sh - rr - 34.0 * s);
                let da = ((acx.clamp(r.0, r.0 + r.2) - acx).powi(2)
                    + (acy.clamp(r.1, r.1 + r.3) - acy).powi(2))
                .sqrt();
                assert!(da > rr + 2.0, "{sw}x{sh}: 按钮 {i} 压到攻击键");
                prev = Some(r);
            }
        }
    }

    /// ③b 点中按钮/标记的中心 → 就是那一位（运行期和单测走同一个 `hit_slot`）
    #[test]
    fn build_button_hit_maps_to_slot() {
        let mut rects = [(0.0, 0.0, 0.0, 0.0); TOWER_SLOTS];
        for (i, r) in rects.iter_mut().enumerate() {
            *r = btn_rect(S, i);
        }
        for i in 0..TOWER_SLOTS {
            let (x, y, w, h) = rects[i];
            let c = vec2(x + w * 0.5, y + h * 0.5);
            assert_eq!(hit_slot(c, &rects), Some(i), "点第 {i} 格中心却命中别处");
        }
        // 行外（按钮上方的信息条、右边的村庄按钮）一格都不认
        assert_eq!(hit_slot(vec2(SW * 0.5, 8.0), &rects), None);
        assert_eq!(hit_slot(vec2(SW - 8.0, rects[0].1 + 5.0), &rects), None);
        // 空矩形（没投影到的世界标记）永不命中
        assert_eq!(hit_slot(vec2(0.0, 0.0), &[(0.0, 0.0, 0.0, 0.0); TOWER_SLOTS]), None);
    }

    /// ④ 提示：`set` 只在对应塔位出现，超时自动清掉（不会残留一条僵尸文案）
    #[test]
    fn build_flash_expires() {
        let mut h = BuildHud::default();
        h.set(2, "建塔 -300 金");
        assert_eq!(h.flash(2), Some("建塔 -300 金"));
        assert_eq!(h.flash(0), None, "别的塔位不该有提示");
        assert_eq!(h.texts().len(), 1);
        h.tick(FLASH_LIFE - 0.01);
        assert_eq!(h.flash(2), Some("建塔 -300 金"), "还差 0.01 秒不该消失");
        h.tick(0.02);
        assert_eq!(h.flash(2), None, "超时必须清空");
        assert!(h.texts().is_empty());
    }
}
