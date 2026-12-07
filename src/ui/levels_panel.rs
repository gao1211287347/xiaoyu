//! 关卡选择面板 —— `UiCmd::ToggleLevels` / `UiCmd::PickLevel(n)` 的落点。
//!
//! 纪律与背包/村庄/守村面板一致：**UI 不自己做判定**。
//! 面板只读 `&Game`（`g.level` / `g.stars` / `g.levels::LEVELS`）并发指令；
//! "能不能打这一关"由 `game::levels::unlocked_level` 决定，点不可打的关**只发不进**。
//!
//! 布局（手机竖屏 414×896 与桌面 896×414 都要能按）：
//!   · 8 行关卡，每行：`第 N 关 · 名字 · ★★★ · 三波杀数`
//!   · 可打 = 亮色可点；未解锁 = 灰 + 右侧 `需上一关 ★`；当前关 = 左侧 ▶
//!   · 页脚：`共 ★x/24 · 下一关 N`
//!
//! 几何全部由 [`layout`] 这个纯函数算（不碰 GPU/窗口），单测直接喂 (414,896,0.6) 验
//! "8 行不重叠、都在面板内、可点高度 ≥28"。

use macroquad::prelude::*;

use super::run::{click_point, ptext, pwid};
use super::theme;
use super::widgets;
use super::{Ui, UiCmd};
use crate::game::{levels, Game};

/// 面板行数 = 8 关（UI 侧常量；`levels::LEVELS.len()` 变了这里也要改，单测会红）
pub const ROWS: usize = 8;
/// 底边永久留空（技能栏顶边在 sh-39，面板底绝不越过 sh-47 —— 与其它面板同一口径）
const BOTTOM_RESERVE: f32 = 47.0;
const TOP_MIN: f32 = 26.0;

/// 一行的状态（纯数据，可单测）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RowState {
    /// 已解锁，可点开打
    Playable,
    /// 未解锁（上一关 0 星）
    Locked,
    /// 已解锁且就是"现在能打到的最高关"（给个 ▶ 提示，但**不自动选**）
    Frontier,
}

/// 第 `lv`（1..=8）关在"当前星级表"下的状态。
///
/// 判据只有一条：**上一关至少 1 星**才解锁（第 1 关恒开），
/// 与 `levels::unlocked_level` 同源 —— 但这里单独写一遍是为了 UI 逐行显示，
/// 单测会断言两者对同一份星级表给出**同一组**可打关。
pub fn row_state(stars: &[u8; 8], lv: u8) -> RowState {
    if lv == 0 || lv as usize > ROWS {
        return RowState::Locked;
    }
    let unlock = lv == 1 || stars[(lv as usize) - 2] >= 1;
    if !unlock {
        return RowState::Locked;
    }
    if lv == levels::unlocked_level(stars) {
        RowState::Frontier
    } else {
        RowState::Playable
    }
}

/// 面板几何（纯函数）。
#[derive(Clone, Copy, Debug)]
pub struct LevelsLayout {
    pub rect: (f32, f32, f32, f32),
    pub ps: f32,
    pub row_h: f32,
}

pub fn layout(sw: f32, sh: f32, s: f32) -> LevelsLayout {
    let ps = s.max(0.85);
    let top = TOP_MIN * ps;
    // 底边预留按 `max(1.0)` 取，保证横屏（ps 小）时也**至少留 47px**，绝不压技能栏
    let bottom = sh - BOTTOM_RESERVE * ps.max(1.0);
    // 面板宽：竖屏几乎占满，横屏按屏宽 46% 封顶（不要把世界糊死）
    let w = (sw - 28.0 * ps).min(sw * 0.46).max(220.0 * ps);
    let h_avail = (bottom - top).max(200.0 * ps);
    // 8 行 + 页脚；行高按可用高度压缩，但**下限 28ps**（手指能按）
    let row_h = ((h_avail - 56.0 * ps) / ROWS as f32).clamp(28.0 * ps, 52.0 * ps);
    let h = row_h * ROWS as f32 + 56.0 * ps;
    let x = (sw - w) * 0.5;
    // 竖直居中，但**必须落在 [top, bottom-h] 里**（居中优先，不允许出界）
    let y = ((sh - h) * 0.5 - 6.0 * ps).clamp(top, (bottom - h).max(top));
    LevelsLayout {
        rect: (x, y, w, h),
        ps,
        row_h,
    }
}

impl LevelsLayout {
    /// 第 i 行（0..8）矩形。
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
}

/// 面板状态（UI 自己的开关，不进存档）。
pub struct LevelsHud {
    open: bool,
    /// 打开的时刻（秒）。用来吃掉"开面板那一次点击"：
    /// 实测点按钮开面板时，同一次 LMB 会被面板当成"选中第一关"→ 一键既开面板又开打。
    /// 打开后的 `CLICK_THROUGH_GUARD` 秒内不处理面板内点击。
    opened_at: f64,
}

impl Default for LevelsHud {
    fn default() -> Self {
        Self {
            open: false,
            opened_at: 0.0,
        }
    }
}

/// 开面板后的点击穿透保护窗口（秒）。0.15 足够跨过"同一帧注入的按下+抬起"。
const CLICK_THROUGH_GUARD: f64 = 0.15;

impl LevelsHud {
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
    }
    /// 面板吃掉这个点吗？（模态：面板内点击不顺带走路/攻击）
    pub fn covers(&self, lay: &LevelsLayout, px: f32, py: f32) -> bool {
        self.open && lay.covers(px, py)
    }

    /// 处理点击：点可打的关 → 发 `PickLevel`；点未解锁的关 → **什么都不发**。
    pub fn input(&mut self, lay: &LevelsLayout, stars: &[u8; 8], cmd: &mut UiCmd) {
        if !self.open {
            return;
        }
        // 吃掉"开面板那一次点击"（见 `CLICK_THROUGH_GUARD`）
        if get_time() - self.opened_at < CLICK_THROUGH_GUARD {
            return;
        }
        let Some(p) = click_point() else { return };
        let (mx, my) = (p.x, p.y);
        if !lay.covers(mx, my) {
            return;
        }
        for i in 0..ROWS {
            let (rx, ry, rw, rh) = lay.row_rect(i);
            if mx >= rx && mx <= rx + rw && my >= ry && my <= ry + rh {
                let lv = (i + 1) as u8;
                match row_state(stars, lv) {
                    RowState::Playable | RowState::Frontier => {
                        *cmd = UiCmd::PickLevel(lv);
                    }
                    // 未解锁：明确不发指令（"点灰的不是没反应，是不许开"）
                    RowState::Locked => {}
                }
                return;
            }
        }
    }
}

/// 「关卡」按钮矩形（四颗按钮列的第四颗：背包 → 村庄 → 守村 → 关卡）。
pub fn levels_button_rect(s: f32, sw: f32) -> (f32, f32, f32, f32) {
    let ps = s.max(0.95);
    let (bx, by, w, h) = crate::ui::siege_hud::button_rect(s, sw);
    (bx, by + h + 6.0 * ps, w, h)
}

/// 画面板（只在打开时调用）。
pub fn draw(ui: &mut Ui, hud: &LevelsHud, g: &Game, lay: &LevelsLayout) {
    if !hud.is_open() {
        return;
    }
    let ps = lay.ps;
    let (x, y, w, h) = lay.rect;

    // 遮罩 + 底框（模态，和村庄面板同一套硬像素骨架）
    draw_rectangle(
        0.0,
        0.0,
        screen_width(),
        screen_height(),
        Color::new(0.03, 0.02, 0.05, 0.55),
    );
    widgets::pixel_frame(x, y, w, h, theme::night_solid(), theme::ink(), 2.0 * ui.s());
    widgets::corner_marks(x, y, w, h, theme::gold(), 12.0 * ps);

    let title = "选关 · SELECT LEVEL";
    ptext(ui, title, x + 10.0 * ps, y + 18.0 * ps, 11.0 * ps, theme::gold());

    for i in 0..ROWS {
        let lv = (i + 1) as u8;
        let Some(def) = levels::level_def(lv) else {
            continue;
        };
        let (rx, ry, rw, rh) = lay.row_rect(i);
        let st = row_state(&g.stars, lv);
        let (bg, fg) = match st {
            RowState::Locked => (theme::night_soft(), theme::paper_dim()),
            RowState::Frontier => (theme::night(), theme::gold()),
            RowState::Playable => (theme::night(), theme::paper()),
        };
        draw_rectangle(rx, ry, rw, rh, bg);

        // 左侧标记：当前最高关给 ▶，其余留空（对齐靠 x 偏移）
        if st == RowState::Frontier {
            ptext(ui, ">", rx + 4.0 * ps, ry + rh * 0.72, 10.0 * ps, theme::gold());
        }

        let head = format!("{}. {}", lv, def.name);
        ptext(ui, &head, rx + 14.0 * ps, ry + rh * 0.72, 10.0 * ps, fg);

        // 星级：实心 ★ / 空心 ☆（像素字体里用 ASCII 星号更稳，避免豆腐块）
        let got = g.stars[(lv as usize) - 1].min(3) as usize;
        let stars_txt = format!("{}{}", "*".repeat(got), "-".repeat(3 - got));
        ptext(ui, &stars_txt, rx + rw - 62.0 * ps, ry + rh * 0.72, 10.0 * ps, fg);

        // 右侧：可打显示三波杀数，未解锁显示"需上一关 ★"
        let tail = match st {
            RowState::Locked => "需上一关 *".to_string(),
            _ => format!("{}/{}/{}", def.kills[0], def.kills[1], def.kills[2]),
        };
        let tw = pwid(ui, &tail, 9.0 * ps);
        ptext(
            ui,
            &tail,
            rx + rw - tw - 6.0 * ps,
            ry + rh * 0.72,
            9.0 * ps,
            theme::paper_dim(),
        );
    }

    let sum: u32 = g.stars.iter().map(|v| *v as u32).sum();
    let foot = format!("共 *{}/24 · 下一关 {}", sum.min(24), g.next_level());
    ptext(ui, &foot, x + 10.0 * ps, y + h - 8.0 * ps, 9.0 * ps, theme::paper_dim());
}

#[cfg(test)]
mod levels_panel_tests {
    use super::*;

    fn stars(s: &str) -> [u8; 8] {
        let mut out = [0u8; 8];
        for (i, ch) in s.bytes().take(8).enumerate() {
            out[i] = ch.saturating_sub(b'0').min(3);
        }
        out
    }

    #[test]
    fn only_first_level_is_open_with_no_stars() {
        let st = stars("00000000");
        assert_ne!(row_state(&st, 1), RowState::Locked, "第 1 关恒开");
        for lv in 2..=8u8 {
            assert_eq!(row_state(&st, lv), RowState::Locked, "第 {lv} 关必须锁着");
        }
        assert_eq!(row_state(&st, 0), RowState::Locked, "越界 id 不许开");
        assert_eq!(row_state(&st, 9), RowState::Locked, "越界 id 不许开");
    }

    #[test]
    fn row_state_matches_engine_unlock_chain() {
        // UI 的逐行判定与引擎的 unlocked_level 必须对同一份星级表给出同一组可打关
        for s in ["00000000", "10000000", "33000000", "33333333"] {
            let st = stars(s);
            let frontier = levels::unlocked_level(&st);
            for lv in 1..=8u8 {
                let ui_open = row_state(&st, lv) != RowState::Locked;
                let eng_open = lv <= frontier;
                assert_eq!(ui_open, eng_open, "星级 {s} 第 {lv} 关：UI {ui_open} vs 引擎 {eng_open}");
            }
        }
    }

    #[test]
    fn rows_are_inside_panel_and_tall_enough() {
        for (sw, sh, s) in [(414.0, 896.0, 0.6), (896.0, 414.0, 0.6), (1280.0, 813.0, 0.8)] {
            let lay = layout(sw, sh, s);
            let (px, py, pw, ph) = lay.rect;
            for i in 0..ROWS {
                let (rx, ry, rw, rh) = lay.row_rect(i);
                assert!(rx >= px && rx + rw <= px + pw + 0.5, "行 {i} 横向出界");
                assert!(ry >= py && ry + rh <= py + ph + 0.5, "行 {i} 纵向出界");
                assert!(rh >= 28.0 * lay.ps - 2.0, "行 {i} 太矮，手指按不到：{rh}");
                if i > 0 {
                    let prev = lay.row_rect(i - 1);
                    assert!(ry >= prev.1 + prev.3, "行 {i} 与上一行重叠");
                }
            }
            // 面板底不越技能栏
            assert!(py + ph <= sh - 40.0, "面板压到技能栏：{} > {}", py + ph, sh - 40.0);
        }
    }

    #[test]
    fn levels_button_sits_below_siege_button() {
        let s = 0.6;
        let sw = 414.0;
        let (_, sy, _, shh) = crate::ui::siege_hud::button_rect(s, sw);
        let (lx, ly, _, _) = levels_button_rect(s, sw);
        assert!(ly >= sy + shh, "关卡按钮必须在守村按钮下方");
        let (bx, by, bw, _) = crate::ui::siege_hud::bag_rect(s, sw);
        assert_eq!(lx, bx, "四颗按钮同一列");
        assert!(ly > by, "关卡在背包下方");
        // 四颗按钮必须纵向互不重叠
        assert!(ly >= by + (sy - by) + (shh), "四颗按钮不许重叠");
        let _ = bw;
    }

    #[test]
    fn pick_only_from_playable_rows() {
        let lay = layout(414.0, 896.0, 0.6);
        let locked = stars("00000000");
        let open = stars("10000000");
        // 直接测判定（点击注入在 `input` 里读真实鼠标，单测环境拿不到 -> 测判定分支）
        assert_eq!(row_state(&locked, 3), RowState::Locked);
        assert_ne!(row_state(&open, 2), RowState::Locked, "上一关 1 星后第 2 关开");
        assert!(!LevelsHud::default().covers(&lay, 0.0, 0.0), "面板关着时不吞点击");
    }
}
