//! src/ui/quest.rs —— 主线任务的 **HUD 常驻小卡**（+ 可选展开面板）。
//!
//! 定位（用户原话）：「任务有个指导，和指引什么的……指引的东西做得太少了」。
//! 数据/判定全在 `crate::game::quest`（纯逻辑、只读 `&Game`、不进存档），
//! 这里只做两件事：**纯几何**（[`layout`]，可单测）+ **纯绘制**（[`draw`]）。
//!
//! 形状（右栏一列，从上到下都是既有 HUD，小卡必须排在这一列**下面**）：
//! ```text
//!   ┌ 小地图        16s .. 148s          （ui::mod::draw_minimap）
//!   ├ 老任务条      156s .. 206s         （ui::mod::draw_quest，未改）
//!   ├ 背包 / 村庄 / 守村 / 关卡 按钮列   206s .. ~320s（siege_hud::bag_rect 起 4 颗）
//!   └ ★ 本小卡      按钮列底 + 6ps       ← 这里
//! ```
//!
//! 所以 [`layout`] 的 `y` 是**由 `siege_hud::bag_rect` / `levels_panel::levels_button_rect`
//! 反推出来的**，不是拍脑袋的常数 —— 别人挪按钮，小卡自动跟着挪（单测钉住"不重叠"）。
//!
//! 展开面板是**可选**的：点小卡 → 列 8 步（完成打勾、未完成灰）。
//! 开合状态是本模块的 `thread_local`（**不写 `Game`、不写存档、不改 `ui/mod.rs`**），
//! 接线侧只要在点击落在 [`QuestLayout::card_hit`] 时调一次 [`toggle_expanded`]。

use macroquad::prelude::*;

use super::levels_panel;
use super::shop_panel;
use super::run::{ptext, pwid};
use super::siege_hud;
use super::theme;
use super::widgets;
use super::Ui;
use crate::game::quest::{self, QuestStep};
use crate::game::Game;

// ─────────────────────────── 尺寸口径 ───────────────────────────

/// 小卡宽（用户口径 ~150px；乘 `s`）
pub const CARD_W: f32 = 150.0;
/// 小卡高
pub const CARD_H: f32 = 46.0;
/// 右边缘留白（与小地图/按钮列同一份 18s）
pub const MARGIN: f32 = 18.0;
/// 展开面板宽（比小卡宽一点：一行要塞下「1. 唤灯 ✓」）
pub const PANEL_W: f32 = 210.0;
/// 展开面板行高
pub const ROW_H: f32 = 20.0;

// ─────────────────────────── 开合（线程内，不进存档）───────────────────────────

thread_local! {
    static EXPANDED: std::cell::Cell<bool> = std::cell::Cell::new(false);
}

/// 展开面板现在打开着吗
pub fn is_expanded() -> bool {
    EXPANDED.with(|c| c.get())
}

/// 设成打开/关闭
pub fn set_expanded(v: bool) {
    EXPANDED.with(|c| c.set(v));
}

/// 开↔关（接线：点 [`QuestLayout::card_hit`] 命中时调一次）
pub fn toggle_expanded() {
    EXPANDED.with(|c| c.set(!c.get()));
}

// ─────────────────────────── 纯几何 ───────────────────────────

/// 小卡 + 展开面板的矩形（都是 `(x, y, w, h)`，屏幕像素）。
#[derive(Clone, Copy, Debug)]
pub struct QuestLayout {
    /// 常驻小卡
    pub card: (f32, f32, f32, f32),
    /// 展开面板（只在 [`is_expanded`] 时画）
    pub panel: (f32, f32, f32, f32),
    /// 像素单位（= `s.max(0.85)`，与其它面板同一口径）
    pub ps: f32,
    /// 展开面板行高
    pub row_h: f32,
}

impl QuestLayout {
    /// 点在展开面板里吗
    pub fn in_panel(&self, px: f32, py: f32) -> bool {
        let (x, y, w, h) = self.panel;
        px >= x && px <= x + w && py >= y && py <= y + h
    }

    /// 点在小卡上吗（→ 接线侧调 [`toggle_expanded`]）
    pub fn card_hit(&self, px: f32, py: f32) -> bool {
        let (x, y, w, h) = self.card;
        px >= x && px <= x + w && py >= y && py <= y + h
    }

    /// 展开面板第 `i` 行（0..8）的矩形
    pub fn row_rect(&self, i: usize) -> (f32, f32, f32, f32) {
        let (x, y, w, _) = self.panel;
        let pad = 8.0 * self.ps;
        (
            x + pad,
            y + 22.0 * self.ps + i as f32 * self.row_h,
            w - pad * 2.0,
            self.row_h - 2.0 * self.ps,
        )
    }
}

/// **唯一几何真源**：小卡贴右、落在按钮列下方；放不下就退到按钮列左边。
///
/// 纯函数（只吃 `sw/sh/s`，不碰 GPU）—— 单测直接喂 (800,480,0.75) 这类尺寸。
/// 泥坑提醒：`y` 里含 `ps`（0.85 地板），所以横屏小 `s` 时按钮列与卡之间的
/// 像素缝**不会塌成 0**，`card_hit` 才不会和「关卡」按钮抢点击。
pub fn layout(sw: f32, sh: f32, s: f32) -> QuestLayout {
    let ps = s.max(0.85);
    let w = CARD_W * s;
    let h = CARD_H * s;

    // 按钮列（背包 → 村庄 → 守村 → 关卡）的底边与左边
    let (col_x, _col_y, _bw, _bh) = siege_hud::bag_rect(s, sw);
    let (lx, ly, _lw, lh) = levels_panel::levels_button_rect(s, sw);
    // **必须用"整列最下面那颗"**（商店是第七颗）：只用关卡那颗会让卡片落在
    // 技能/商店按钮底下 —— 按钮后画就把它整个盖住（2026-12-09 我实测踩到：
    // 卡片明明画了、截图里一个像素都看不见）。
    let (sx2, sy2, _sw2, sh2) = shop_panel::shop_button_rect(s, sw);
    let col_left = col_x.min(lx).min(sx2);
    let col_bottom = (ly + lh).max(sy2 + sh2);

    let right_x = sw - w - MARGIN * s;
    let bottom_limit = sh - 8.0 * s;
    let y0 = col_bottom + 6.0 * ps;

    let card = if y0 + h <= bottom_limit {
        (right_x, y0, w, h)
    } else {
        // 矮屏（横屏 + 大缩放）：竖直放不下就**退到按钮列左边**，宁可窄也不压按钮
        let x2 = (col_left - w - 8.0 * ps).max(8.0 * s);
        let y2 = y0.min(bottom_limit - h).max(16.0 * s);
        (x2, y2, w, h)
    };

    // 展开面板：优先挂在卡下面，放不下改挂在卡上面（都贴右边缘）
    let pw = PANEL_W * s;
    let row_h = ROW_H * s;
    let ph = row_h * quest::CHAIN_LEN as f32 + 26.0 * ps;
    let px = sw - pw - MARGIN * s;
    let below = (card.1 + card.3) + 4.0 * ps;
    let py = if below + ph <= sh - 6.0 * s {
        below
    } else {
        (card.1 - ph - 4.0 * ps).max(6.0 * s)
    };

    QuestLayout {
        card,
        panel: (px, py, pw, ph),
        ps,
        row_h,
    }
}

// ─────────────────────────── 绘制 ───────────────────────────

/// 画（每帧调）：常驻小卡 + `is_expanded()` 时的 8 步面板。**只读** `&Game`。
pub fn draw(ui: &mut Ui, g: &Game, lay: &QuestLayout) {
    let s = ui.s();
    let ps = lay.ps;
    let (done, total) = quest::progress(g);
    let cur: Option<QuestStep> = quest::current(g);

    // ---- 小卡 ----
    let (x, y, w, h) = lay.card;
    widgets::pixel_frame(x, y, w, h, theme::night(), theme::ink(), 1.5 * s);
    // 左侧竖金条：和"老任务条"同一套视觉，玩家一眼认出是任务
    draw_rectangle(x + 2.0 * s, y + 2.0 * s, 3.0 * s, h - 4.0 * s, theme::gold());

    let head = format!("任务 {}/{}", done, total);
    ptext(ui, &head, x + 9.0 * ps, y + 13.0 * ps, 9.0 * ps, theme::gold());

    // 标题：当前步；全完成给"主线完成"（不做"已完成"以外的判定）
    let title = match cur {
        Some(st) => st.title,
        None => "主线完成",
    };
    ptext(ui, title, x + 9.0 * ps, y + 28.0 * ps, 11.0 * ps, theme::paper());

    // 进度点：8 个小方块，完成 = 金色实心，未完成 = 暗色空心
    let dot_w = 7.0 * ps;
    let dot_gap = 1.5 * ps;
    let dy = y + 34.0 * ps;
    for i in 0..total.min(quest::CHAIN_LEN) {
        let dx = x + 9.0 * ps + i as f32 * (dot_w + dot_gap);
        let filled = i < done;
        draw_rectangle(
            dx,
            dy,
            dot_w,
            4.0 * ps,
            if filled { theme::gold() } else { theme::night_soft() },
        );
        if !filled {
            draw_rectangle_lines(dx, dy, dot_w, 4.0 * ps, 1.0 * s, theme::gold_dark());
        }
    }

    // 右下角"看一眼提示"的指示（展开时换成"收起"）
    let tip = if is_expanded() { "收起" } else { "展开" };
    let tw = pwid(ui, tip, 8.0 * ps);
    ptext(
        ui,
        tip,
        x + w - tw - 8.0 * ps,
        y + 28.0 * ps,
        8.0 * ps,
        theme::paper_dim(),
    );

    // ---- 展开面板（8 步全表）----
    if !is_expanded() {
        return;
    }
    let (px, py, pw, ph) = lay.panel;
    widgets::pixel_frame(px, py, pw, ph, theme::night_solid(), theme::ink(), 2.0 * s);
    widgets::corner_marks(px, py, pw, ph, theme::gold(), 10.0 * ps);
    ptext(
        ui,
        "主线 · 8 步",
        px + 8.0 * ps,
        py + 15.0 * ps,
        10.0 * ps,
        theme::gold(),
    );

    for (i, st) in quest::all().iter().enumerate() {
        let (rx, ry, _rw, rh) = lay.row_rect(i);
        let ok = st.done(g);
        let cur_here = !ok && Some(st.id) == cur.map(|c| c.id);
        let fg = if ok {
            theme::mint()
        } else if cur_here {
            theme::gold()
        } else {
            theme::paper_dim()
        };
        if cur_here {
            draw_rectangle(rx - 2.0 * ps, ry, 2.0 * ps, rh, theme::gold());
        }
        let mark = if ok { "✓" } else { "·" };
        let line = format!("{} {} {}", mark, st.id, st.title);
        ptext(ui, &line, rx, ry + rh * 0.86, 9.0 * ps, fg);
    }

    // 面板底部：当前步的一句话提示（"该做什么"，来自 dialogue::quest_hint）
    let hint = quest::hint(g);
    ptext(
        ui,
        hint,
        px + 8.0 * ps,
        py + ph - 7.0 * ps,
        8.0 * ps,
        theme::paper_dim(),
    );
}

// ─────────────────────────── 单测（纯几何）───────────────────────────

#[cfg(test)]
mod quest_hud_tests {
    use super::*;

    /// 屏幕尺寸 + 缩放：覆盖横屏/竖屏/最小缩放/720p~1080p
    const CASES: &[(f32, f32, f32)] = &[
        (800.0, 480.0, 0.75),
        (960.0, 540.0, 0.75),
        (1280.0, 720.0, 1.0),
        (1600.0, 900.0, 1.25),
        (414.0, 896.0, 0.5),
        (640.0, 360.0, 0.5),
        (2340.0, 1080.0, 1.5),
    ];

    fn overlap(a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)) -> bool {
        let (ax, ay, aw, ah) = a;
        let (bx, by, bw, bh) = b;
        ax < bx + bw && bx < ax + aw && ay < by + bh && by < ay + ah
    }

    #[test]
    fn quest_card_geometry_avoids_button_column() {
        for &(sw, sh, s) in CASES {
            let lay = layout(sw, sh, s);
            let (_cx, cy, cw, ch) = lay.card;
            let ps = lay.ps;

            // 必须有面积
            assert!(cw > 0.0 && ch > 0.0, "({},{}) 小卡没有面积", sw, sh);

            // 1) 不压小地图（`draw_minimap`：右上 132s 方块）
            let minimap = (sw - 132.0 * s - 18.0 * s, 16.0 * s, 132.0 * s, 132.0 * s);
            assert!(!overlap(lay.card, minimap), "({},{}) 小卡压了小地图", sw, sh);

            // 2) 不压老任务条（`ui/mod.rs::draw_quest`：200s 宽、50s 高，未改）
            let old_quest = (
                sw - 200.0 * s - 18.0 * s,
                16.0 * s + 132.0 * s + 8.0 * s,
                200.0 * s,
                50.0 * s,
            );
            assert!(!overlap(lay.card, old_quest), "({},{}) 小卡压了老任务条", sw, sh);

            // 3) 不压按钮列（背包 → 村庄 → 守村 → 关卡，y 从 bag_rect 到关卡按钮底）
            let (bx, by, bw, _bh) = siege_hud::bag_rect(s, sw);
            let (lx, ly, lw, lh) = levels_panel::levels_button_rect(s, sw);
            let col = (
                bx.min(lx),
                by,
                bw.max(lw),
                (ly + lh) - by,
            );
            assert!(
                !overlap(lay.card, col),
                "({},{},{}) 小卡压了右侧按钮列（card={:?} col={:?}）",
                sw,
                sh,
                s,
                lay.card,
                col
            );
            // 按钮列下沿之上不许出现小卡（= 顺序真的排对了）
            assert!(
                cy + 1.0 >= col.1 + col.3,
                "({},{}) 小卡顶边 {} 应在按钮列底 {} 之下",
                sw,
                sh,
                cy,
                col.1 + col.3
            );

            // 4) 展开面板在小卡旁边（不盖住小卡本身）
            assert!(!overlap(lay.card, lay.panel), "({},{}) 面板盖住了小卡", sw, sh);

            // 5) 进度点整排（8 个 7ps + 7 个 1.5ps 缝）塞得进卡内
            let dots_w = 8.0 * 7.0 * ps + 7.0 * 1.5 * ps;
            assert!(
                dots_w <= cw - 9.0 * ps,
                "({},{}) 进度点 {:.1}px 超出卡宽 {:.1}px",
                sw,
                sh,
                dots_w,
                cw
            );
        }
    }

    #[test]
    fn quest_card_fits_landscape() {
        for &(sw, sh, s) in CASES {
            let lay = layout(sw, sh, s);
            let (cx, cy, cw, ch) = lay.card;
            // 完全在屏内（不裁掉任何一条边）
            assert!(cx >= 0.0 && cy >= 0.0, "({},{}) 小卡左上越界: {:?}", sw, sh, lay.card);
            assert!(
                cx + cw <= sw + 0.5 && cy + ch <= sh + 0.5,
                "({},{}) 小卡右下越界: {:?}",
                sw,
                sh,
                lay.card
            );
            // 贴右：右边缘与小地图/按钮列同一份 18s 留白
            assert!(
                (sw - (cx + cw) - MARGIN * s).abs() <= 0.5,
                "({},{}) 小卡没贴右边缘: {:?}",
                sw,
                sh,
                lay.card
            );
            // 宽高都随 s 走（不是写死的像素），保证 4K 上不会缩成一条
            assert!((cw - CARD_W * s).abs() < 0.01);
            assert!((ch - CARD_H * s).abs() < 0.01);

            // 展开面板也在屏内（必要时向上翻，不能翻出屏幕）
            let (px, py, pw, ph) = lay.panel;
            assert!(px >= 0.0 && py >= 0.0, "({},{}) 面板左上越界: {:?}", sw, sh, lay.panel);
            assert!(
                px + pw <= sw + 0.5 && py + ph <= sh + 0.5,
                "({},{}) 面板右下越界: {:?}",
                sw,
                sh,
                lay.panel
            );
            // 8 行都在面板内、行高够看（≥ 9ps 的字高）
            for i in 0..quest::CHAIN_LEN {
                let (rx, ry, rw, rh) = lay.row_rect(i);
                assert!(
                    rx >= px - 0.5 && rx + rw <= px + pw + 0.5,
                    "({},{}) 第 {} 行横向出界",
                    sw,
                    sh,
                    i
                );
                assert!(
                    ry >= py && ry + rh <= py + ph + 0.5,
                    "({},{}) 第 {} 行纵向出界",
                    sw,
                    sh,
                    i
                );
                assert!(rh >= 9.0 * lay.ps, "({},{}) 第 {} 行太矮", sw, sh, i);
            }

            // 命中测试与小卡几何一致（点卡内有响应、卡外无）
            assert!(lay.card_hit(cx + cw * 0.5, cy + ch * 0.5));
            assert!(!lay.card_hit(cx - 2.0, cy - 2.0));
        }
    }
}
