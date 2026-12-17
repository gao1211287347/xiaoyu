//! 技能换装面板 —— `UiCmd::ToggleSkills` / `UiCmd::EquipSkill(id)` /
//! `UiCmd::UnlockSkill(id)` 的落点。骨架照抄 `ui::levels_panel`（同一套纪律）。
//!
//! 纪律与背包/村庄/守村/关卡面板一致：**UI 不自己做判定**。
//! 面板只读 `&Game`（`g.skills` / `g.player.shards` / `g.player.level`）并发指令：
//!   · 「能不能解锁」只看 `game::skills::def(id).unlock`（条件与引擎同源，单测断言）
//!   · 「能不能装」只看 `game::skills::Skills::equip`（槽位/解锁校验都在数据层）
//! UI 只负责"把条件翻成一行字 + 把点击翻成一条 `UiCmd`"。
//!
//! 布局（手机竖屏 414×896 与桌面 896×414 都要能按）：
//!   · **4 槽 × 3 候选 = 12 行**，行顺序 = `skills::candidates(slot)` 的顺序，
//!     槽顺序固定 `起手/清场/爆发/生存`（`SkillSlot::label`）
//!   · 每行：`槽名 | 技能名 | 状态`；状态三种：`已装` / `可装` / `未解锁 · N星 M魂晶 L级`
//!   · 页脚：`魂晶 {shards} · 等级 {lv}`
//!
//! 几何全部由 [`layout`] 这个纯函数算（不碰 GPU/窗口），单测直接喂 (414,896,0.6) 验
//! "12 行不重叠、都在面板内、行距 ≥28ps、面板不压摇杆/技能栏"。

use macroquad::prelude::*;

use super::run::{click_point, ptext, pwid};
use super::theme;
use super::widgets;
use super::{Ui, UiCmd};
use crate::game::{skills, Game};

/// 每槽候选数（`skills::candidates` 恒定 3；数据层变了单测会红）
pub const PER_SLOT: usize = 3;
/// 槽数（= 按键 1..=4）
pub const SLOTS: usize = 4;
/// 行数 = 4 × 3 = 12（UI 侧常量；`skills::SKILLS.len()` 变了这里也要改，单测会红）
pub const ROWS: usize = SLOTS * PER_SLOT;

/// 底边永久留空（技能栏顶边在 sh-78s；面板底绝不越过 sh-47 —— 与关卡/村庄面板同一口径）
const BOTTOM_RESERVE: f32 = 47.0;
/// 顶边下限（不压角色面板/小地图那条带）
const TOP_MIN: f32 = 26.0;
/// 开面板后的点击穿透保护窗口（秒）。0.15 足够跨过"同一帧注入的按下+抬起"。
const CLICK_THROUGH_GUARD: f64 = 0.15;

/// 行 `i`（0..12）→ 技能定义：`i / 3` = 槽序，`i % 3` = 该槽第几个候选。
///
/// 顺序取自 `game::skills::candidates`（**不是**另抄一份 `SKILLS` 的顺序），
/// 所以数据层调整候选顺序时面板自动跟随。
pub fn row_def(i: usize) -> Option<&'static skills::SkillDef> {
    let slot = skills::SkillSlot::from_index(i / PER_SLOT)?;
    skills::candidates(slot).nth(i % PER_SLOT)
}

/// 技能 id → 行号（装/解锁后高亮定位、单测喂坐标都用它）。
pub fn row_of(id: u8) -> Option<usize> {
    (0..ROWS).find(|i| row_def(*i).map(|d| d.id) == Some(id))
}

/// 一行的状态（纯数据，可单测）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RowState {
    /// 已解锁，而且**就是这个槽当前装的那颗**
    Equipped,
    /// 已解锁，点了会装上去
    Ready,
    /// 未解锁，点了发 `UnlockSkill`（成不成由数据层回答）
    Locked,
}

/// 行状态判定：跟 `Skills::is_unlocked` / `equipped_id` 同源，UI 不自己算位。
pub fn row_state(sk: &skills::Skills, id: u8) -> RowState {
    let Some(d) = skills::def(id) else {
        return RowState::Locked;
    };
    if !sk.is_unlocked(id) {
        return RowState::Locked;
    }
    if sk.equipped_id(d.slot) == id {
        RowState::Equipped
    } else {
        RowState::Ready
    }
}

/// 点这一行发什么指令（纯函数；`None` = 明确不发，比如"已经装着的再点一次"）。
pub fn row_cmd(state: RowState, id: u8) -> Option<UiCmd> {
    match state {
        RowState::Equipped => None,
        RowState::Ready => Some(UiCmd::EquipSkill(id)),
        RowState::Locked => Some(UiCmd::UnlockSkill(id)),
    }
}

/// 一次面板内点击的判定结果（纯数据，可单测 —— 不依赖真实鼠标）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    /// 什么指令都不发（已装的行再点一次 / 行间缝隙）
    None,
    /// 点面板外：关面板（触屏上唯一的退出口）
    Close,
    /// 发给 `main::apply_cmd` 的指令
    Cmd(UiCmd),
}

/// 面板点击的**唯一判定**（纯函数）：`(面板几何, 技能状态, 点)` → 做什么。
///
/// `Hud::input` 只负责"读一次点击 + 按这个结果办"，所以整条
/// 「点哪个点 → 发哪条 `UiCmd`」都可以在单测里喂坐标验完。
pub fn point_action(lay: &SkillsLayout, sk: &skills::Skills, px: f32, py: f32) -> Outcome {
    if !lay.covers(px, py) {
        return Outcome::Close;
    }
    let Some(i) = lay.hit_row(px, py) else {
        return Outcome::None; // 行间缝隙 / 标题 / 页脚
    };
    let Some(def) = row_def(i) else {
        return Outcome::None;
    };
    match row_cmd(row_state(sk, def.id), def.id) {
        Some(c) => Outcome::Cmd(c),
        None => Outcome::None,
    }
}

/// 行右侧的状态文字（纯函数）。`compact` = 窄行时用的短格式。
pub fn state_text(state: RowState, def: &skills::SkillDef, compact: bool) -> String {
    match state {
        RowState::Equipped => "已装".to_string(),
        RowState::Ready => "可装".to_string(),
        RowState::Locked => {
            let r = def.unlock;
            if compact {
                format!("未解锁 *{}/{}晶/L{}", r.stars, r.shards, r.level)
            } else {
                format!("未解锁 {}星 {}魂晶 L{}", r.stars, r.shards, r.level)
            }
        }
    }
}

/// `game::skills::unlock_if` 的失败码 → 人话（**唯一一处翻译**，main 只调它）。
pub fn unlock_reason_text(code: &str) -> &'static str {
    match code {
        "BAD_ID" => "没有这个技能",
        "ALREADY" => "这个技能早就解锁了",
        "NO_STARS" => "星数不够：先把前面的关打出星",
        "NO_SHARDS" => "魂晶不够：再刷几关",
        "NO_LEVEL" => "等级不够：再练几级",
        _ => "解锁失败",
    }
}

/// 面板几何（纯函数）。
#[derive(Clone, Copy, Debug)]
pub struct SkillsLayout {
    pub rect: (f32, f32, f32, f32),
    pub ps: f32,
    pub row_h: f32,
}

pub fn layout(sw: f32, sh: f32, s: f32) -> SkillsLayout {
    let ps = s.max(0.85);
    let top = TOP_MIN * ps;
    // 底边预留按 `max(1.0)` 取，保证横屏（ps 小）时也**至少留 47px**，绝不压技能栏
    let bottom = sh - BOTTOM_RESERVE * ps.max(1.0);
    // 面板宽：竖屏几乎占满（一行要塞下"槽名 + 技能名 + 解锁条件"三段字），
    // 横屏按屏宽 62% 封顶（不要把世界糊死），再给个下限免得字挤成一团
    let w = if sw >= sh {
        (sw * 0.62).min(sw - 12.0 * ps)
    } else {
        sw - 12.0 * ps
    }
    .max(260.0 * ps);
    let h_avail = (bottom - top).max(180.0 * ps);
    // 12 行 + 标题 28ps + 页脚 28ps；行距按可用高度压缩，但**下限 28ps**（手指能按）
    let chrome = 56.0 * ps;
    let row_h = ((h_avail - chrome) / ROWS as f32).clamp(28.0 * ps, 40.0 * ps);
    let h = (row_h * ROWS as f32 + chrome).min(h_avail);
    let x = (sw - w) * 0.5;
    // 竖直居中，但**必须落在 [top, bottom-h] 里**（居中优先，不允许出界）
    let y = ((sh - h) * 0.5 - 6.0 * ps).clamp(top, (bottom - h).max(top));
    SkillsLayout {
        rect: (x, y, w, h),
        ps,
        row_h,
    }
}

impl SkillsLayout {
    /// 第 `i` 行（0..12）矩形。
    pub fn row_rect(&self, i: usize) -> (f32, f32, f32, f32) {
        let (x, y, w, _) = self.rect;
        let pad = 8.0 * self.ps;
        (
            x + pad,
            y + 28.0 * self.ps + i as f32 * self.row_h,
            w - pad * 2.0,
            self.row_h - 2.0 * self.ps,
        )
    }
    pub fn covers(&self, px: f32, py: f32) -> bool {
        let (x, y, w, h) = self.rect;
        px >= x && px <= x + w && py >= y && py <= y + h
    }
    /// 这个点落在第几行（纯函数，单测直接喂坐标 —— 不依赖真实鼠标）。
    pub fn hit_row(&self, px: f32, py: f32) -> Option<usize> {
        if !self.covers(px, py) {
            return None;
        }
        (0..ROWS).find(|i| {
            let (rx, ry, rw, rh) = self.row_rect(*i);
            px >= rx && px <= rx + rw && py >= ry && py <= ry + rh
        })
    }
    /// 行中心（截图/取证用）
    pub fn row_center(&self, i: usize) -> (f32, f32) {
        let (rx, ry, rw, rh) = self.row_rect(i);
        (rx + rw * 0.5, ry + rh * 0.5)
    }
}

/// 面板状态（UI 自己的开关，不进存档）。
pub struct SkillsHud {
    open: bool,
    /// 打开的时刻（秒）。用来吃掉"开面板那一次点击"（与关卡面板同一个实测 bug：
    /// 点按钮开面板时同一次 LMB 会被面板当成"点了第一行"→ 一键既开面板又装/解锁）。
    opened_at: f64,
    /// 刚点过的那一行（技能 id）：面板底部改显示它的说明（2026-12-17 文案补全）
    focus: Option<u8>,
}

impl Default for SkillsHud {
    fn default() -> Self {
        Self {
            open: false,
            opened_at: 0.0,
            focus: None,
        }
    }
}

impl SkillsHud {
    pub fn is_open(&self) -> bool {
        self.open
    }
    pub fn toggle(&mut self) {
        self.open = !self.open;
        if self.open {
            self.opened_at = get_time();
        }
    }
    pub fn close(&mut self) {
        self.open = false;
        self.focus = None;
    }
    /// 面板吃掉这个点吗？（模态：面板内点击不顺带走路/攻击）
    pub fn covers(&self, lay: &SkillsLayout, px: f32, py: f32) -> bool {
        self.open && lay.covers(px, py)
    }

    /// 处理点击：点已解锁技能 → `EquipSkill`；点未解锁技能 → `UnlockSkill`；
    /// 点已装的那颗 → **什么都不发**（`row_cmd` 给 `None`）。
    pub fn input(&mut self, lay: &SkillsLayout, sk: &skills::Skills, cmd: &mut UiCmd) {
        if !self.open {
            return;
        }
        // 吃掉"开面板那一次点击"（见 `CLICK_THROUGH_GUARD`）
        if get_time() - self.opened_at < CLICK_THROUGH_GUARD {
            return;
        }
        let Some(p) = click_point() else { return };
        // 点中某一行 → 记住它，面板底部显示这个技能的说明
        if let Some(row) = lay.hit_row(p.x, p.y) {
            if let Some(def) = row_def(row) {
                self.focus = Some(def.id);
            }
        }
        match point_action(lay, sk, p.x, p.y) {
            // 点面板外 = 关。**触屏上这是唯一的退出口**：面板比关卡面板高（12 行），
            // 竖屏时会盖住 HUD 那个「技能」按钮，只留 K 键等于手机没法关。
            Outcome::Close => self.close(),
            Outcome::Cmd(c) => *cmd = c,
            Outcome::None => {}
        }
    }
}

/// 「技能」按钮矩形（五颗按钮列的第五颗：背包 → 村庄 → 守村 → 关卡 → **技能**）。
///
/// 几何真源仍是 `ui::siege_hud::{bag_rect,village_rect,button_rect}`（关卡按钮的
/// `levels_button_rect` 已经是第四颗，这里只读它 + 一行间距，不改它）。
pub fn skills_button_rect(s: f32, sw: f32) -> (f32, f32, f32, f32) {
    let ps = s.max(0.95);
    let (bx, by, w, h) = crate::ui::levels_panel::levels_button_rect(s, sw);
    (bx, by + h + 6.0 * ps, w, h)
}

/// 画面板（只在打开时调用）。
pub fn draw(ui: &mut Ui, hud: &SkillsHud, g: &Game, lay: &SkillsLayout) {
    if !hud.is_open() {
        return;
    }
    let ps = lay.ps;
    let (x, y, w, h) = lay.rect;

    // 遮罩 + 底框（模态，与村庄/关卡面板同一套硬像素骨架）
    draw_rectangle(
        0.0,
        0.0,
        screen_width(),
        screen_height(),
        Color::new(0.03, 0.02, 0.05, 0.55),
    );
    widgets::pixel_frame(x, y, w, h, theme::night_solid(), theme::ink(), 2.0 * ui.s());
    widgets::corner_marks(x, y, w, h, theme::gold(), 12.0 * ps);

    let title = "技能换装 · SKILLS";
    ptext(ui, title, x + 10.0 * ps, y + 18.0 * ps, 11.0 * ps, theme::gold());
    let cnt = format!("已解锁 {}/{}", g.skills.unlocked_count(), skills::SKILLS.len());
    let cw = pwid(ui, &cnt, 9.0 * ps);
    ptext(ui, &cnt, x + w - cw - 10.0 * ps, y + 18.0 * ps, 9.0 * ps, theme::paper_dim());

    // 槽名固定列宽：三行同名列对齐，一眼能看出"这三行是同一个槽"
    let slot_w = 44.0 * ps;

    for i in 0..ROWS {
        let Some(def) = row_def(i) else { continue };
        let (rx, ry, rw, rh) = lay.row_rect(i);
        let st = row_state(&g.skills, def.id);
        let (bg, fg) = match st {
            RowState::Locked => (theme::night_soft(), theme::paper_dim()),
            RowState::Ready => (theme::night(), theme::paper()),
            RowState::Equipped => (theme::night(), theme::gold()),
        };
        draw_rectangle(rx, ry, rw, rh, bg);

        // 每槽第一行上方一条分隔线（4 组一眼能分）
        if i % PER_SLOT == 0 {
            let ly = ry - 1.0 * ps;
            draw_line(rx, ly, rx + rw, ly, 1.0 * ps, theme::gold_dark());
        }

        ptext(
            ui,
            def.slot.label(),
            rx + 6.0 * ps,
            ry + rh * 0.72,
            9.0 * ps,
            theme::gold_dark(),
        );
        ptext(ui, def.name, rx + slot_w, ry + rh * 0.72, 10.0 * ps, fg);

        // 右侧状态：先按长格式量，塞不下就换短格式（绝不与技能名叠字）
        let wide = rw - slot_w - 76.0 * ps;
        let mut tail = state_text(st, def, false);
        if pwid(ui, &tail, 9.0 * ps) > wide {
            tail = state_text(st, def, true);
        }
        let tw = pwid(ui, &tail, 9.0 * ps);
        ptext(
            ui,
            &tail,
            rx + rw - tw - 6.0 * ps,
            ry + rh * 0.72,
            9.0 * ps,
            match st {
                RowState::Equipped => theme::gold(),
                RowState::Ready => theme::paper(),
                RowState::Locked => theme::paper_dim(),
            },
        );
    }

    // 底部一行：刚点过的技能 → 显示它干什么；没点过 → 资源栏
    let foot = match hud.focus.and_then(skills::def) {
        Some(def) => format!("{}：{}", def.name, def.desc),
        None => format!("魂晶 {} · 等级 {}", g.player.shards, g.player.level),
    };
    ptext(ui, &foot, x + 10.0 * ps, y + h - 8.0 * ps, 9.0 * ps, theme::paper_dim());
}

#[cfg(test)]
mod skill_panel_tests {
    use super::*;

    fn skills_with(extra: &[u8], equipped: [u8; 4]) -> skills::Skills {
        let mut s = skills::Skills::default();
        for id in extra {
            s.unlocked_mask |= 1u16 << (id - 1);
        }
        s.equipped = equipped;
        s
    }

    #[test]
    fn twelve_rows_are_four_slots_by_three_candidates() {
        assert_eq!(ROWS, skills::SKILLS.len(), "UI 行数必须等于数据层技能数");
        let mut seen: Vec<u8> = Vec::new();
        for i in 0..ROWS {
            let d = row_def(i).expect("12 行每行都要有技能");
            // 每 3 行同一槽，且槽序 = SkillSlot 顺序
            let slot = skills::SkillSlot::from_index(i / PER_SLOT).unwrap();
            assert_eq!(d.slot, slot, "行 {i} 的槽不对");
            assert_eq!(Some(i), row_of(d.id), "id {} 的行号反查失败", d.id);
            seen.push(d.id);
        }
        seen.sort_unstable();
        assert_eq!(seen, (1..=12).collect::<Vec<u8>>(), "12 行必须恰好覆盖 id 1..=12");
    }

    #[test]
    fn twelve_rows_fit_inside_panel() {
        for (sw, sh, s) in [
            (414.0, 896.0, 0.6),
            (896.0, 414.0, 0.6),
            (1280.0, 813.0, 0.8),
        ] {
            let lay = layout(sw, sh, s);
            let (px, py, pw, ph) = lay.rect;
            for i in 0..ROWS {
                let (rx, ry, rw, rh) = lay.row_rect(i);
                assert!(rx >= px && rx + rw <= px + pw + 0.5, "{sw}x{sh} 行 {i} 横向出界");
                assert!(ry >= py && ry + rh <= py + ph + 0.5, "{sw}x{sh} 行 {i} 纵向出界");
                assert!(
                    rh >= 28.0 * lay.ps - 2.0,
                    "{sw}x{sh} 行 {i} 太矮，手指按不到：{rh} < {}",
                    28.0 * lay.ps - 2.0
                );
                if i > 0 {
                    let prev = lay.row_rect(i - 1);
                    assert!(
                        ry >= prev.1 + prev.3 - 0.01,
                        "{sw}x{sh} 行 {i} 与上一行重叠（{} vs {}）",
                        ry,
                        prev.1 + prev.3
                    );
                }
            }
            // 每行中心点必须能被 `hit_row` 命中且命中自己（点击判定与绘制同一份几何）
            for i in 0..ROWS {
                let (cx, cy) = lay.row_center(i);
                assert_eq!(lay.hit_row(cx, cy), Some(i), "{sw}x{sh} 行 {i} 中心点没命中自己");
            }
        }
    }

    #[test]
    fn skills_button_below_levels_button() {
        for s in [0.6, 1.0, 1.5] {
            let sw = 414.0;
            let (lx, ly, lw, lh) = crate::ui::levels_panel::levels_button_rect(s, sw);
            let (kx, ky, kw, kh) = skills_button_rect(s, sw);
            assert_eq!(kx, lx, "五颗按钮同一列（s={s}）");
            assert_eq!(kw, lw, "同宽（s={s}）");
            assert_eq!(kh, lh, "同高（s={s}）");
            assert!(ky >= ly + lh, "技能按钮必须在关卡按钮下方（s={s}）");
            // 五颗按钮纵向互不重叠
            let (bgx, bgy, _, bgh) = crate::ui::siege_hud::bag_rect(s, sw);
            let (vgx, vgy, _, vgh) = crate::ui::siege_hud::village_rect(s, sw);
            let (sgx, sgy, _, sgh) = crate::ui::siege_hud::button_rect(s, sw);
            assert_eq!((bgx, vgx, sgx, lx, kx), (bgx, bgx, bgx, bgx, bgx), "同一列 x");
            assert!(vgy >= bgy + bgh, "村庄在背包下方");
            assert!(sgy >= vgy + vgh, "守村在村庄下方");
            assert!(ly >= sgy + sgh, "关卡在守村下方");
            assert!(ky >= ly + lh, "技能在关卡下方");
            // 五颗按钮在 414 宽/896 与 414 高两种屏上都不许出界
            if (s - 0.6).abs() < 1e-6 {
                assert!(ky + kh <= 414.0, "横屏 414 高时按钮列出界：{}", ky + kh);
                assert!(ky + kh <= 896.0, "竖屏放不下");
                assert!(kx + kw <= sw, "按钮列横向出界");
            }
        }
    }

    #[test]
    fn locked_skill_row_sends_unlock() {
        let sk = skills::Skills::default(); // 默认只解锁 1..=4
        let id = 6u8; // 回旋影袭：需要 3 星 / 90 魂晶 / L4
        let i = row_of(id).expect("id 6 必须有行");
        assert_eq!(row_state(&sk, id), RowState::Locked);
        let lay = layout(414.0, 896.0, 0.6);
        let (cx, cy) = lay.row_center(i);
        // 点击判定（几何）→ 行号 → 状态 → 指令，整条链路都是真代码
        let hit = lay.hit_row(cx, cy).expect("行中心必须命中");
        assert_eq!(hit, i);
        assert_eq!(
            point_action(&lay, &sk, cx, cy),
            Outcome::Cmd(UiCmd::UnlockSkill(6)),
            "点未解锁的技能必须发 UnlockSkill(6)"
        );
        let def = row_def(hit).unwrap();
        // 锁着的时候绝不发 EquipSkill
        assert_ne!(row_cmd(RowState::Locked, 6), Some(UiCmd::EquipSkill(6)));
        assert!(state_text(RowState::Locked, def, false).contains("未解锁"));
        assert!(state_text(RowState::Locked, def, false).contains("星"));
    }

    #[test]
    fn unlocked_skill_row_sends_equip() {
        // id 5 已解锁但槽里装的还是 id 1 → 可装
        let sk = skills_with(&[5], [1, 2, 3, 4]);
        let i = row_of(5).expect("id 5 必须有行");
        assert_eq!(row_state(&sk, 5), RowState::Ready);
        let lay = layout(414.0, 896.0, 0.6);
        let (cx, cy) = lay.row_center(i);
        let hit = lay.hit_row(cx, cy).expect("行中心必须命中");
        let def = row_def(hit).unwrap();
        assert_eq!(def.id, 5);
        assert_eq!(
            point_action(&lay, &sk, cx, cy),
            Outcome::Cmd(UiCmd::EquipSkill(5)),
            "点已解锁技能必须发 EquipSkill(5)"
        );
        // 已经装着的那颗：再点不发指令（不是"点不动"，是"已经生效了"）
        assert_eq!(row_state(&sk, 1), RowState::Equipped);
        assert_eq!(row_cmd(RowState::Equipped, 1), None);
        // 装上之后再判：状态变成 Equipped
        let mut sk2 = sk;
        assert!(sk2.equip(skills::SkillSlot::One, 5));
        assert_eq!(row_state(&sk2, 5), RowState::Equipped);
        assert_eq!(row_cmd(RowState::Equipped, 5), None);
    }

    #[test]
    fn clicking_outside_closes_and_row_gaps_do_nothing() {
        let sk = skills::Skills::default();
        let lay = layout(414.0, 896.0, 0.6);
        let (px, py, pw, ph) = lay.rect;
        // 面板外四个方向都判 Close（触屏唯一的退出口）
        for (x, y) in [
            (px - 5.0, py + ph * 0.5),
            (px + pw + 5.0, py + ph * 0.5),
            (px + pw * 0.5, py - 5.0),
            (px + pw * 0.5, py + ph + 5.0),
            (2.0, 894.0), // 左下角摇杆那块
        ] {
            assert_eq!(point_action(&lay, &sk, x, y), Outcome::Close, "({x},{y}) 应判关面板");
        }
        // 行间缝隙（面板内）：不发指令、也不关
        let (rx, ry, _, rh) = lay.row_rect(0);
        let (_, ry2, _, _) = lay.row_rect(1);
        let gap_y = (ry + rh + ry2) * 0.5;
        assert_eq!(point_action(&lay, &sk, rx + 1.0, gap_y), Outcome::None);
        // 面板关着时 `Hud::input` 直接返回（不读点击），这里验它的开关标志
        assert!(!SkillsHud::default().is_open());
    }

    #[test]
    fn panel_does_not_cover_stick_or_skillbar() {
        for (sw, sh, s) in [(414.0, 896.0, 0.6), (896.0, 414.0, 0.6)] {
            let lay = layout(sw, sh, s);
            let (px, py, pw, ph) = lay.rect;
            // ① 技能栏：与 `Ui::skillbar_geom` 同一份算式（5 格 56s + 间隔 8s，底部 22s）
            let cell = 56.0 * s;
            let gap = 8.0 * s;
            let total = cell * 5.0 + gap * 4.0;
            let sb = ((sw - total) * 0.5, sh - cell - 22.0 * s, total, cell);
            let far = |a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)| {
                a.0 + a.2 <= b.0 + 0.01 || b.0 + b.2 <= a.0 + 0.01 || a.1 + a.3 <= b.1 + 0.01 || b.1 + b.3 <= a.1 + 0.01
            };
            assert!(
                far((px, py, pw, ph), sb),
                "{sw}x{sh} 面板压到技能栏：面板底 {} vs 技能栏顶 {}",
                py + ph,
                sb.1
            );
            // ② 摇杆：常驻底座圆心 (112s, sh-112s)，半径 58s → 用外接方框做不重叠判定
            let stk = (
                112.0 * s - 58.0 * s,
                sh - 112.0 * s - 58.0 * s,
                116.0 * s,
                116.0 * s,
            );
            assert!(
                far((px, py, pw, ph), stk),
                "{sw}x{sh} 面板压到摇杆底座：面板 ({px},{py},{pw},{ph}) vs 摇杆 {stk:?}"
            );
            // ③ 底边预留必须真生效（横屏也不许越过 sh-47）
            assert!(
                py + ph <= sh - BOTTOM_RESERVE + 0.01,
                "{sw}x{sh} 面板底越底线：{} > {}",
                py + ph,
                sh - BOTTOM_RESERVE
            );
        }
    }

    #[test]
    fn row_state_matches_data_layer_and_hud_is_modal() {
        // UI 的"能不能装"与数据层 `equip` 必须同源
        for id in 1..=12u8 {
            let mut sk = skills::Skills::default();
            let locked_ui = row_state(&sk, id) == RowState::Locked;
            let slot = skills::def(id).map(|d| d.slot);
            let equip_ok = slot.map(|sl| sk.equip(sl, id)).unwrap_or(false);
            assert_eq!(locked_ui, !equip_ok, "id {id}：UI 说锁着但数据层能装（或反之）");
        }
        // 面板关着时不吞点击；开着才吞
        // （`toggle()` 里读 `get_time()`，那是 macroquad 上下文专属，单测里不调它 ——
        //  这里直接构造开着的状态，测的是 `covers` 这条判据本身）
        let lay = layout(414.0, 896.0, 0.6);
        let (inx, iny) = lay.row_center(0); // 面板内（第一行中心）
        let closed = SkillsHud::default();
        assert!(!closed.covers(&lay, inx, iny), "关着不许吞点击");
        let open = SkillsHud {
            open: true,
            opened_at: 0.0,
            focus: None,
        };
        assert!(open.covers(&lay, inx, iny), "开着要吞面板内点击");
        assert!(!open.covers(&lay, 0.0, 0.0), "面板外不归它管（左上角）");
        assert!(!open.covers(&lay, 0.0, 896.0), "面板外不归它管（左下角摇杆）");
        // 行之间的缝隙（面板内）不发指令、也不关面板
        let (rx, ry, _, rh) = lay.row_rect(0);
        let (rx2, ry2, _, _) = lay.row_rect(1);
        let gap_y = (ry + rh + ry2) * 0.5;
        assert!(lay.covers(rx + 1.0, gap_y), "行间缝隙仍在面板内");
        assert_eq!(lay.hit_row(rx + 1.0, gap_y), None, "行间缝隙不该命中任何行");
        // 关回去之后立刻又不吞了
        let mut back = SkillsHud {
            open: true,
            opened_at: 0.0,
            focus: None,
        };
        back.close();
        assert!(!back.is_open());
        assert!(!back.covers(&lay, inx, iny));
    }
}
