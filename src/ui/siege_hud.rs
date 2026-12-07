//! 守村模式（塔防）的**入口 + 常驻 HUD** —— `UiCmd::ToggleSiege` 在 UI 侧的唯一落点。
//!
//! 数据层在 `src/game/siege.rs`（已完成，本文件**不碰**）。这里只做三件事：
//!
//!   ① HUD 上「守村 / 收兵」按钮（`G` 同键），位置在「背包」「村庄」正下方；
//!   ② 守村进行中显示的一行信息：波次 / 村血 / 本波剩余怪数 / 已建塔数；普通模式整条不画；
//!   ③ 开合的副作用 [`toggle_siege`]：进守村先收掉跑着的一局（两边互斥），退出清塔/波次。
//!
//! **只读 `&Game`**：绘制路径一个 `&mut Game` 都没有（只有 [`toggle_siege`] 那个明确的
//! 副作用函数，由 `main::apply_cmd` 转发进来），所以画 HUD 不可能偷偷改状态。
//!
//! 只读投影 [`SiegeView`] 全部来自 `game/siege.rs` 的 **pub 字段 + pub 方法**：
//! `phase / wave / waves_total / village_hp / village_hp_max / tower_slots / next_wave_t`
//! 与 `tower_count()`，加上 `Game::monster_count()`。**不需要 game 侧再加只读器**。

use macroquad::prelude::*;

use super::run::{bar_geom, click_point, ptext, pwid};
use super::{theme, widgets, Ui, UiCmd};
use crate::game::{Game, GameMode, SiegePhase};

// ─────────────────────────── 只读投影 ───────────────────────────

/// 守村阶段（`SiegePhase` 的 UI 视图；`Off` 不单独建视图，归一成 `Prep`）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SiegeKind {
    /// 开打前的建塔窗口
    Prep,
    /// 第 n 波
    Wave,
    /// 撑过全部波次
    Won,
    /// 村被攻破
    Lost,
}

/// 一帧的守村快照（**全是 game 侧的 pub 字段/方法**，UI 不自己记账）
#[derive(Clone, Debug)]
pub struct SiegeView {
    /// 模式是否开着（= `GameMode::Siege`）
    pub on: bool,
    pub kind: SiegeKind,
    /// 当前波号（准备期是 1）
    pub wave: u32,
    pub waves_total: u32,
    pub hp: f32,
    pub hp_max: f32,
    /// 场上还活着的魔物数（守村期间生态刷怪是关的，所以这就是本波剩余的）
    pub mobs: usize,
    pub towers: usize,
    pub slots: usize,
    /// 准备期剩余秒（`next_wave_t`；非准备期 0）
    pub prep_left: f32,
}

impl SiegeView {
    /// 从 `&Game` 取一份快照。普通模式返回 `on: false`（HUD 据此整条不画）。
    pub fn of(g: &Game) -> Self {
        let s = &g.siege;
        let kind = match s.phase {
            SiegePhase::Prep => SiegeKind::Prep,
            SiegePhase::Wave(_) => SiegeKind::Wave,
            SiegePhase::Won => SiegeKind::Won,
            SiegePhase::Lost => SiegeKind::Lost,
            // `Off`：没进这个模式，字段全是 `Siege::default()` 的零值；
            // 归一成 Prep 只是为了不显示"第 0/0 波"，`on=false` 时这条根本不画。
            SiegePhase::Off => SiegeKind::Prep,
        };
        Self {
            on: g.mode == GameMode::Siege,
            kind,
            wave: s.wave.max(1),
            waves_total: s.waves_total.max(1),
            hp: s.village_hp,
            hp_max: s.village_hp_max.max(1.0),
            mobs: g.monster_count(),
            towers: s.tower_count(),
            slots: s.tower_slots.len(),
            prep_left: if s.phase == SiegePhase::Prep {
                s.next_wave_t.max(0.0)
            } else {
                0.0
            },
        }
    }

    /// HUD 是否显示：**只有守村进行中**（普通模式整条不画 —— 波/血/塔一个像素都不占）
    #[inline]
    pub fn visible(&self) -> bool {
        self.on
    }

    /// 村血比例（0..=1，负数/超量都夹住）
    #[inline]
    pub fn hp_frac(&self) -> f32 {
        (self.hp / self.hp_max).clamp(0.0, 1.0)
    }

    /// 左半句：波次（准备期显示倒计时 —— 玩家要知道"还能建塔几秒"）
    pub fn head_text(&self) -> String {
        match self.kind {
            SiegeKind::Prep => format!("准备 {:.0}s", self.prep_left.ceil()),
            SiegeKind::Wave => format!("第 {}/{} 波", self.wave, self.waves_total),
            SiegeKind::Won => "守住了".to_string(),
            SiegeKind::Lost => "村子被攻破".to_string(),
        }
    }

    /// 右半句：本波剩余怪数 + 已建塔数
    pub fn tail_text(&self) -> String {
        match self.kind {
            SiegeKind::Won | SiegeKind::Lost => format!("塔 {}/{}", self.towers, self.slots),
            _ => format!("剩余 {} 只 · 塔 {}/{}", self.mobs, self.towers, self.slots),
        }
    }

    /// 村血数字（血条右侧的读数）
    pub fn hp_text(&self) -> String {
        format!("{:.0}", self.hp.max(0.0))
    }

    /// 阶段主色：准备=金 / 打=血 / 胜=薄荷 / 败=暗血
    pub fn accent(&self) -> Color {
        match self.kind {
            SiegeKind::Prep => theme::gold(),
            SiegeKind::Wave => theme::blood(),
            SiegeKind::Won => theme::mint(),
            SiegeKind::Lost => theme::blood_dark(),
        }
    }
}

// ─────────────────────────── 开合（唯一副作用） ───────────────────────────

/// 开/关守村模式，返回操作之后**是否处于守村**。
///
/// 规则（全用 game 侧已有的公开方法，不改 `game/**`）：
///   · 进：若正跑着一局（`run_state().phase != 0`）先 `end_run()` 收掉 —— `run.phase`
///     必须是 `Idle`，这是 `Siege` 与「一局」的互斥契约；然后 `start_siege()`
///     （它自己会再置一次 `Idle`、清场、把玩家挪回村口）。
///   · 退：`end_siege()` 自己清塔/波次（回 `Siege::default()`），然后开一局新的普通模式，
///     否则退出后 `phase` 停在 `Idle`，屏幕上连进度条都没有（看着像卡死）。
///   · **不写存档**：`SaveData` 里没有 `Siege` 的任何字段（见 `game/siege.rs` 文档）。
pub fn toggle_siege(g: &mut Game) -> bool {
    if g.mode == GameMode::Siege {
        g.end_siege();
        if g.run_state().phase == 0 {
            g.start_run();
        }
        false
    } else {
        if g.run_state().phase != 0 {
            g.end_run();
            // `end_run` 会挂一条「本局结束」一次性事件（`last_run_end`）。那是给
            // 死亡/超时用的结算卡；这里是我们主动让位给守村，不是玩家的局打完了 ——
            // 不取走它，进守村的第一帧会弹一张盖住半个屏幕的结算面板。
            let _ = g.take_run_end();
        }
        g.start_siege();
        true
    }
}

// ─────────────────────────── 几何（纯函数，单测直接算） ───────────────────────────

/// 右侧信息栏按钮宽高（背包/村庄/守村三颗共用，别各写一套）
#[inline]
pub fn hud_btn_size(s: f32) -> (f32, f32) {
    let ps = s.max(0.95);
    (86.0 * ps, 24.0 * ps)
}

/// 「背包」按钮矩形（`Ui::bag_button_rect` 的**唯一几何真源**）
pub fn bag_rect(s: f32, sw: f32) -> (f32, f32, f32, f32) {
    let ps = s.max(0.95);
    let (w, h) = hud_btn_size(s);
    let x = sw - w - 18.0 * s;
    // 小地图 (16s+132s) + 任务面板 (8s+50s) 之下
    let y = 16.0 * s + 132.0 * s + 8.0 * s + 50.0 * s + 6.0 * ps;
    (x, y, w, h)
}

/// 「村庄」按钮矩形（背包正下方）
pub fn village_rect(s: f32, sw: f32) -> (f32, f32, f32, f32) {
    let ps = s.max(0.95);
    let (bx, by, w, h) = bag_rect(s, sw);
    (bx, by + h + 6.0 * ps, w, h)
}

/// 「守村」按钮矩形（村庄正下方）
pub fn button_rect(s: f32, sw: f32) -> (f32, f32, f32, f32) {
    let ps = s.max(0.95);
    let (bx, by, w, h) = village_rect(s, sw);
    (bx, by + h + 6.0 * ps, w, h)
}

/// 守村信息条：**贴着角色面板下沿**，与一局的段进度条同一份 x/宽（`run::bar_geom`）。
/// 高度比段进度条高一点（多一行村血条）；一局进度条在守村期间是隐藏的
/// （`run.phase == 0` → `draw_bar` 直接返回），两者永不重叠。
pub fn bar_rect(s: f32) -> (f32, f32, f32, f32) {
    let ps = s.max(0.85);
    let (x, y, w, _) = bar_geom(s);
    (x, y, w, 30.0 * ps)
}

// ─────────────────────────── 输入口径 ───────────────────────────

/// 「守村」按钮/`G` 键本帧是否被按下。
///
/// native 验收探针：`XSJ_SIEGE_KEY=30` 或 `"30,240"`（帧号列表）在第 n 帧注入一次
/// 「G 按下」。注入点在**输入入口**（这里的 key 判定），之后的路径
/// （`*cmd = UiCmd::ToggleSiege` → `main::apply_cmd` → `Game::start_siege`）全是真实代码。
#[cfg(not(target_arch = "wasm32"))]
fn key_pressed() -> bool {
    if is_key_pressed(KeyCode::G) {
        return true;
    }
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::OnceLock;
    static FRAME: AtomicU32 = AtomicU32::new(0);
    static LIST: OnceLock<Option<Vec<u32>>> = OnceLock::new();
    // 本函数每帧只调一次（`siege_button` 里那一处），所以"帧号命中列表"就够了，
    // 不需要去重状态（早前用计数器比较，第二帧号永远命不中，返工过一次）。
    let n = FRAME.fetch_add(1, Ordering::Relaxed) + 1;
    let Some(list) = LIST.get_or_init(|| {
        std::env::var("XSJ_SIEGE_KEY").ok().map(|v| {
            v.split(',')
                .filter_map(|t| t.trim().parse::<u32>().ok())
                .collect::<Vec<u32>>()
        })
    }) else {
        return false;
    };
    if list.contains(&n) {
        println!("[siege-key] inject G frame={}", n);
        return true;
    }
    false
}

#[cfg(target_arch = "wasm32")]
fn key_pressed() -> bool {
    is_key_pressed(KeyCode::G)
}

// ─────────────────────────── 绘制 ───────────────────────────

impl Ui {
    /// 一帧：按钮（画 + 命中）→ 信息条 → 建塔入口（4 个按钮 + 世界塔位标记 + 提示）。
    /// 放在 `village_update_and_draw` 之后调用。
    pub(crate) fn siege_update_and_draw(&mut self, g: &Game, cmd: &mut UiCmd) {
        let v = SiegeView::of(g);
        self.siege_button(&v, cmd);
        draw_siege_bar(self, &v);
        // 建塔：位置紧贴信息条下沿（同一 x/宽），不跟摇杆/技能栏/右侧信息栏抢地方
        self.siege_build_update_and_draw(g, cmd);
    }

    /// 「守村 / 收兵」按钮：文案随状态切换（开着的反色，与背包/村庄同款）
    fn siege_button(&mut self, v: &SiegeView, cmd: &mut UiCmd) {
        let s = self.s();
        let (bx, by, bw, bh) = button_rect(s, screen_width());
        let ps = s.max(0.95);
        let (fill, edge, fg) = if v.on {
            (theme::blood_dark(), theme::blood(), theme::paper())
        } else {
            (theme::night(), theme::gold_dark(), theme::paper_dim())
        };
        widgets::pixel_frame(bx, by, bw, bh, fill, edge, 1.5 * s);
        // 开着的时候顺手把波次写进按钮：不点面板也知道"现在第几波"
        let label = if v.on {
            match v.kind {
                SiegeKind::Wave => format!("收兵 G · {}/{}", v.wave, v.waves_total),
                _ => "收兵 G".to_string(),
            }
        } else {
            "守村 G".to_string()
        };
        let size = 9.0 * ps;
        let lw = self.text_w(&label, size);
        self.text(&label, bx + (bw - lw) * 0.5, by + bh - 7.0 * ps, size, fg);

        // 键盘 G / 点按钮。按钮不是模态（没有"点外面关"），点中即翻。
        let btn_hit = click_point()
            .map(|p| p.x >= bx && p.x <= bx + bw && p.y >= by && p.y <= by + bh)
            .unwrap_or(false);
        if key_pressed() || btn_hit {
            *cmd = UiCmd::ToggleSiege;
        }
    }
}

/// 守村信息条：一行文字 + 底边一根村血条。普通模式（`!visible()`）整条不画。
fn draw_siege_bar(ui: &mut Ui, v: &SiegeView) {
    if !v.visible() {
        return;
    }
    let s = ui.s();
    let ps = s.max(0.85);
    let (x, y, w, h) = bar_rect(s);
    let accent = v.accent();

    // 框：底 + 左侧阶段色条（与一局进度条同一套硬像素骨架）
    widgets::pixel_frame(x, y, w, h, theme::night(), accent, 1.5 * s);
    draw_rectangle(
        x + 2.0 * ps,
        y + 2.0 * ps,
        3.0 * ps,
        h - 4.0 * ps,
        accent,
    );

    let size = 10.0 * ps;
    let ty = y + 13.0 * ps; // 文本基线
    ptext(ui, &v.head_text(), x + 10.0 * ps, ty, size, theme::paper());

    // 右侧：剩余怪数 + 已建塔数（右对齐）
    let tail = v.tail_text();
    let tsz = size * 0.92;
    let tw = pwid(ui, &tail, tsz);
    ptext(ui, &tail, x + w - tw - 10.0 * ps, ty, tsz, theme::paper_dim());

    // 底边村血条：左「村血」小字 + 条 + 数字
    let label = "村血";
    let lsz = 8.0 * ps;
    let lw = pwid(ui, label, lsz);
    let bar_x = x + 10.0 * ps + lw + 5.0 * ps;
    let hp_txt = v.hp_text();
    let hw = pwid(ui, &hp_txt, lsz);
    let bar_w = (x + w - hw - 14.0 * ps - bar_x).max(12.0);
    let bar_y = y + h - 10.0 * ps;
    let bar_h = 5.0 * ps;
    ptext(
        ui,
        label,
        x + 10.0 * ps,
        bar_y + bar_h + 1.0 * ps,
        lsz,
        theme::paper_dim(),
    );
    // 轨道
    draw_rectangle(bar_x, bar_y, bar_w, bar_h, Color::new(0.0, 0.0, 0.0, 0.72));
    // 填充：血量越低越红（>60% 薄荷 / >30% 金 / 其余血红）
    let frac = v.hp_frac();
    let fill = if frac > 0.6 {
        theme::mint()
    } else if frac > 0.3 {
        theme::gold()
    } else {
        theme::blood()
    };
    draw_rectangle(
        bar_x + 0.5 * ps,
        bar_y + 0.5 * ps,
        (bar_w - 1.0 * ps) * frac,
        bar_h - 1.0 * ps,
        fill,
    );
    // 10 格刻度：手机上看比例比读数字快
    for k in 1..10 {
        let gx = bar_x + bar_w * (k as f32 / 10.0);
        draw_line(gx, bar_y, gx, bar_y + bar_h, 1.0, Color::new(0.0, 0.0, 0.0, 0.35));
    }
    ptext(
        ui,
        &hp_txt,
        x + w - hw - 10.0 * ps,
        bar_y + bar_h + 1.0 * ps,
        lsz,
        theme::paper(),
    );
}

// ═══════════════════════════════════════════════════════════════════════════
// 单测（no GPU：`Game::new(seed)` 在测试里可用，`SiegeView` 全是纯读）
// ═══════════════════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;

    /// 竖屏 414×896（s = 0.5，与 `theme::ui_scale` 实算一致）
    const SW: f32 = 414.0;
    const SH: f32 = 896.0;
    const S: f32 = 0.5;

    fn game() -> Game {
        Game::new(0x5EED_2026)
    }

    /// ① 开 → 退 → 开：模式、`run.phase`、塔/波次清空全都对
    #[test]
    fn siege_toggle_switches_mode() {
        let mut g = game();
        assert_eq!(g.mode, GameMode::Normal);
        // 一局是开着的（`Game::new` 末尾会 `start_run`）
        assert_ne!(g.run_state().phase, 0, "前置：普通模式该有一局在跑");

        // 开：进守村，且一局让位（phase == Idle，互斥契约）
        assert!(toggle_siege(&mut g), "第一次开合应进入守村");
        assert_eq!(g.mode, GameMode::Siege);
        assert_eq!(g.run_state().phase, 0, "守村期间 run.phase 必须是 Idle");
        assert_eq!(g.siege.phase, SiegePhase::Prep);
        assert_eq!(g.siege.waves_total, 5);
        assert!(g.siege.village_hp > 0.0);
        // 村外没刷怪（场上旧怪已清）
        assert_eq!(g.monster_count(), 0, "开局应清空场上旧怪");

        // 退：回普通模式，塔/波次清干净
        assert!(!toggle_siege(&mut g), "第二次开合应退出守村");
        assert_eq!(g.mode, GameMode::Normal);
        assert_eq!(g.siege.phase, SiegePhase::Off, "退出后波次状态必须清掉");
        assert_eq!(g.siege.tower_count(), 0, "退出后不能留下塔");
        assert_ne!(g.run_state().phase, 0, "退出守村要回到一局（不能停在 Idle）");

        // 再开：还能进（开关是双向的，不是一次性）
        assert!(toggle_siege(&mut g));
        assert_eq!(g.mode, GameMode::Siege);
        assert_eq!(g.siege.phase, SiegePhase::Prep);
    }

    /// ② 普通模式 HUD 整条隐藏；进守村才显示，且读数来自 game 侧真实字段
    #[test]
    fn siege_hud_hidden_in_normal_mode() {
        let mut g = game();
        let v = SiegeView::of(&g);
        assert!(!v.on, "普通模式 `on` 必须是 false");
        assert!(!v.visible(), "普通模式 HUD 必须整条不画");

        toggle_siege(&mut g);
        let v = SiegeView::of(&g);
        assert!(v.on && v.visible(), "守村期间 HUD 必须显示");
        // 波次 / 村血 / 塔数都直接来自 `g.siege` 的 pub 字段
        assert_eq!(v.wave, g.siege.wave.max(1));
        assert_eq!(v.waves_total, 5);
        assert_eq!(v.hp, g.siege.village_hp);
        assert_eq!(v.slots, 4, "塔位 4 个（`TOWER_SLOTS`）");
        assert_eq!(v.towers, g.siege.tower_count());
        assert_eq!(v.hp_text(), format!("{:.0}", g.siege.village_hp));
        assert!(v.head_text().starts_with("准备"), "开局是准备期：{}", v.head_text());
        assert!(v.tail_text().contains("塔 0/4"), "{}", v.tail_text());

        // 打起来之后：波内文案带"第 n/5 波"，且 `on` 仍是 true
        g.siege.phase = SiegePhase::Wave(2);
        g.siege.wave = 2;
        let v = SiegeView::of(&g);
        assert_eq!(v.head_text(), "第 2/5 波");
        assert!(v.tail_text().contains("剩余"), "{}", v.tail_text());

        // 退出立刻隐藏（同帧生效，没有一帧残留）
        toggle_siege(&mut g);
        assert!(!SiegeView::of(&g).visible());
    }

    /// ③ 守村按钮的几何：在右侧信息栏，**不压摇杆 / 技能栏 / 攻击键**，且三颗按钮不重叠
    #[test]
    fn siege_button_blocks_walk_click() {
        // 两套屏都要过：414×896 竖屏 + 896×414 桌面
        for (sw, sh, s) in [(SW, SH, S), (896.0, 414.0, 0.75_f32.max(0.5))] {
            let s = if sw > sh { 0.5 } else { s };
            let (bx, by, bw, bh) = button_rect(s, sw);
            let ps = s.max(0.95);

            // 屏幕内
            assert!(bx >= 0.0 && bx + bw <= sw, "{sw}×{sh}: 按钮出右边 {}..{}", bx, bx + bw);
            assert!(by + bh <= sh, "{sw}×{sh}: 按钮出下边 {}", by + bh);
            // 宽度/高度是正数（点得中）
            assert!(bw > 20.0 && bh > 10.0);

            // 三颗按钮不重叠：背包 / 村庄 / 守村 竖直堆叠
            let bag = bag_rect(s, sw);
            let vil = village_rect(s, sw);
            assert!(bag.1 + bag.3 <= vil.1 + 0.01, "背包与村庄重叠");
            assert!(vil.1 + vil.3 <= by + 0.01, "村庄与守村重叠");

            // 摇杆底座：圆心 (112s, sh-112s)，半径 58s（与 bag.rs 单测同一口径）
            let (ccx, ccy, cr) = (112.0 * s, sh - 112.0 * s, 58.0 * s);
            let near_x = ccx.clamp(bx, bx + bw);
            let near_y = ccy.clamp(by, by + bh);
            let d = ((near_x - ccx).powi(2) + (near_y - ccy).powi(2)).sqrt();
            assert!(d > cr + 2.0, "{sw}×{sh}: 守村按钮压到摇杆 {:.1}px", d);

            // 技能栏：cell 56s / gap 8s，5 格居中，y0 = sh - cell - 22s
            let (cell, gap) = (56.0 * s, 8.0 * s);
            let total = cell * 5.0 + gap * 4.0;
            let sy0 = sh - cell - 22.0 * s;
            let sx0 = (sw - total) * 0.5;
            assert!(
                !(bx < sx0 + total && bx + bw > sx0 && by < sy0 + cell && by + bh > sy0),
                "{sw}×{sh}: 守村按钮压到技能栏"
            );

            // 攻击键：圆心 (sw - 46s - 26s, sh - 46s - 34s)，半径 46s
            let r = 46.0 * s;
            let (acx, acy) = (sw - r - 26.0 * s, sh - r - 34.0 * s);
            let nx = acx.clamp(bx, bx + bw);
            let ny = acy.clamp(by, by + bh);
            let da = ((nx - acx).powi(2) + (ny - acy).powi(2)).sqrt();
            assert!(da > r + 2.0, "{sw}×{sh}: 守村按钮压到攻击键 {:.1}px", da);

            // 信息条：在角色面板下方、且不跟段进度条抢位置（守村期间进度条 phase==0 不画）
            let (x, y, w, h) = bar_rect(s);
            let (bx0, _by0, bw0, _bh0) = bar_geom(s);
            assert!(
                (x - bx0).abs() < 0.01 && (w - bw0).abs() < 0.01,
                "信息条应与段进度条同列同宽（{x},{w} vs {bx0},{bw0}）"
            );
            assert!(y >= 112.0 * s, "信息条不能压住角色面板（面板底 = 112s）");
            assert!(h >= 20.0 * ps, "信息条高度 {} 太矮", h);
        }
    }

    /// ④ 门禁：`toggle_siege` 的进入分支真的把 `run.phase` 收到 Idle（中途按 G 的安全网）
    #[test]
    fn siege_enter_mid_run_ends_run_first() {
        let mut g = game();
        g.start_run();
        assert_ne!(g.run_state().phase, 0);
        // `start_run` 之后 phase 已经是 `Seg(1)`：这就是"在一局中途"的状态
        assert!(toggle_siege(&mut g));
        assert_eq!(g.mode, GameMode::Siege);
        assert_eq!(g.run_state().phase, 0, "中途进守村：一局必须先收成 Idle");
    }
}
