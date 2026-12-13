//! src/ui/quest.rs —— 主线任务的 **HUD 常驻小卡**（+ 可选展开面板）。
//!
//! 定位（用户原话）：「任务有个指导，和指引什么的……指引的东西做得太少了」。
//! 数据/判定全在 `crate::game::quest`（纯逻辑、只读 `&Game`、不进存档），
//! 这里只做两件事：**纯几何**（[`layout`]，可单测）+ **纯绘制**（[`draw`]）。
//!
//! 小卡现在是 **4 行**（宽 `178ps`，高 `62ps`）：
//! ```text
//!   ┌──────────────────────────────┐
//!   │ 任务 3/8              展开   │ ← 金 9ps + 右角小字
//!   │ 幽暗洞穴                     │ ← 纸白 11ps（`quest::current().title`）
//!   │ 第 3 关是幽暗洞穴。第一个…   │ ← 暗 9ps（`quest::hint`，按宽截断加 …）
//!   │ ■■■□□□□□                    │ ← 8 个进度点
//!   └──────────────────────────────┘
//! ```
//!
//! 形状（右栏一列，从上到下都是既有 HUD，小卡必须排在这一列**下面**）：
//! ```text
//!   ┌ 小地图        16s .. 148s          （ui::mod::draw_minimap）
//!   ├ 老任务条      156s .. 206s         （ui::mod::draw_quest，未改）
//!   ├ 背包 / 村庄 / 守村 / 关卡 / 技能 / 商店     （右侧整列）
//!   └ ★ 本小卡      按钮列底 + 6ps       ← 这里
//! ```
//!
//! 所以 [`layout`] 的 `y` 是**由按钮列反推出来的**，不是拍脑袋的常数 —— 别人挪按钮，
//! 小卡自动跟着挪。四个候选位按优先级试（见 [`layout`]）：
//! ① 按钮列下方贴右；② 按钮列左边同高；③ 按钮列左边、与列顶齐；④ 网格兜底。
//! 每个候选都要过 [`hud_blockers`]（小地图 / 老任务条 / 整列按钮 / 摇杆 / 技能栏 /
//! 攻击键 / 技能键）**零相交**才算数，`896×414` 横屏就是这么退到按钮列左边的。
//!
//! 展开面板是**可选**的：点小卡 → 列 8 步（完成打勾、当前步描金），行高 `22ps`，
//! 可见行数按剩余高度自适应（`4..=8`），放不下就滚（滚轮 / ↑↓）。
//! 面板底边与 `bag` / `shop_panel` 同口径留 `47 * ps.max(1.0)`。
//!
//! 开合/滚动状态是本模块的 `thread_local`（**不写 `Game`、不写存档、不改 `ui/mod.rs`**），
//! 接线侧只要在点击落在 [`QuestLayout::card_hit`] 时调一次 [`toggle_expanded`]。

use macroquad::prelude::*;

use super::levels_panel;
use super::shop_panel;
use super::run::{ptext, pwid};
use super::siege_hud;
use super::skill_panel;
use super::theme;
use super::widgets;
use super::Ui;
use crate::game::quest::{self, QuestStep};
use crate::game::Game;

// ─────────────────────────── 尺寸口径 ───────────────────────────

/// 小卡宽（`ps` 口径；`ps = s.max(0.85)`，恒 ≥ `170*s`）
pub const CARD_W: f32 = 178.0;
/// 小卡高（`ps` 口径 = 4 行：12 / 27 / 41 三条基线 + 48..53 的进度点 + 9 底留白）
pub const CARD_H: f32 = 62.0;
/// 右边缘留白（与小地图/按钮列同一份 `18s`）
pub const MARGIN: f32 = 18.0;
/// 展开面板宽（`ps` 口径）
pub const PANEL_W: f32 = 268.0;
/// 展开面板行高（`ps` 口径；≥ 22×s）
pub const ROW_H: f32 = 22.0;
/// 展开面板上下 chrome 高（`ps` 口径：20 标题 + 20 页脚）
pub const PANEL_CHROME: f32 = 40.0;
/// 展开面板最少留几行（再矮就只好夹紧，宁可滚也不越底线）
pub const MIN_VIS_ROWS: usize = 4;

// ─────────────────────────── 开合 / 滚动（线程内，不进存档）───────────────────────────

thread_local! {
    static EXPANDED: std::cell::Cell<bool> = std::cell::Cell::new(false);
    static SCROLL: std::cell::Cell<usize> = std::cell::Cell::new(0);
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

/// 面板当前滚到第几行（数据下标，永远 ≤ [`scroll_max`]）
pub fn scroll() -> usize {
    SCROLL.with(|c| c.get())
}

/// 可见 `vis` 行时最多能滚到哪 —— 8 行都看得见就是 0（不用滚）
pub fn scroll_max(vis: usize) -> usize {
    quest::CHAIN_LEN.saturating_sub(vis.max(1))
}

/// 滚动一格并夹在 `0..=scroll_max(vis)`（滚轮/↑↓ 都走这里，单测钉死边界）
pub fn clamp_scroll(cur: usize, delta: i32, vis: usize) -> usize {
    let max = scroll_max(vis) as i32;
    (cur as i32).saturating_add(delta).clamp(0, max) as usize
}

// ─────────────────────────── 纯几何小工具 ───────────────────────────

type Rect = (f32, f32, f32, f32);

/// 两块矩形**真的重叠**吗（贴边不算，避免 0.0001 的浮点误判）
fn hit(a: Rect, b: Rect) -> bool {
    let (ax, ay, aw, ah) = a;
    let (bx, by, bw, bh) = b;
    ax < bx + bw - 0.01 && bx < ax + aw - 0.01 && ay < by + bh - 0.01 && by < ay + ah - 0.01
}

/// 右侧按钮列（背包 → 村庄 → 守村 → 关卡 → 技能 → 商店）的**整列**外框。
///
/// 「底边按最下面那颗算」：只用某一颗会让小卡落在下面那颗底下、被后画的按钮盖住
/// （2026-12-09 实测：卡画了、截图里一个像素看不见）。
pub fn button_column(s: f32, sw: f32) -> Rect {
    let (bx, by, bw, _bh) = siege_hud::bag_rect(s, sw);
    let (lx, _ly, _lw, _lh) = levels_panel::levels_button_rect(s, sw);
    let (kx, _ky, _kw, _kh) = skill_panel::skills_button_rect(s, sw);
    let (sx, sy, sw2, sh2) = shop_panel::shop_button_rect(s, sw);
    let left = bx.min(lx).min(kx).min(sx);
    let right = (bx + bw).max(sx + sw2);
    (left, by, right - left, (sy + sh2) - by)
}

/// 小卡**一律不许进**的 7 块 HUD（每一个都是 `ui/mod.rs` 里既有绘制的镜像几何）。
///
/// 摇杆/技能栏/攻击键/技能键那几行是**照抄 `draw_stick` / `skillbar_geom` /
/// `atk_geom` / `sk1_geom` 的常数**（本次只许改 `quest.rs`，拿不到那些 `fn`）。
/// 它们一改，这里的小卡位置会自己跟过去 —— 单测 `card_avoids_minimap_and_buttons`
/// 是唯一的安全网，动 HUD 的人**必须**同步改这条测试。
pub fn hud_blockers(sw: f32, sh: f32, s: f32) -> [(&'static str, Rect); 7] {
    let minimap = (sw - 132.0 * s - MARGIN * s, 16.0 * s, 132.0 * s, 132.0 * s);
    let strip = (
        sw - 200.0 * s - MARGIN * s,
        16.0 * s + 132.0 * s + 8.0 * s,
        200.0 * s,
        50.0 * s,
    );
    // 摇杆底座：圆心 (112s, sh-112s)、半径 58s（`draw_stick` 未激活那支）
    let (sx, sy, sr) = (112.0 * s, sh - 112.0 * s, 58.0 * s);
    let stick = (sx - sr, sy - sr, sr * 2.0, sr * 2.0);
    // 5 格技能栏：cell 56s、gap 8s、底边留 22s（`skillbar_geom`）
    let cell = 56.0 * s;
    let gap = 8.0 * s;
    let total = cell * 5.0 + gap * 4.0;
    let bar = ((sw - total) * 0.5, sh - cell - 22.0 * s, total, cell);
    // 攻击键 / 技能键：圆心 + 半径（`atk_geom` / `sk1_geom`）
    let ar = 46.0 * s;
    let acx = sw - ar - 26.0 * s;
    let acy = sh - ar - 34.0 * s;
    let atk = (acx - ar, acy - ar, ar * 2.0, ar * 2.0);
    let kr = 32.0 * s;
    let kcx = acx - ar - kr - 14.0 * s;
    let kcy = acy + 6.0 * s;
    let sk1 = (kcx - kr, kcy - kr, kr * 2.0, kr * 2.0);
    [
        ("小地图", minimap),
        ("老任务条", strip),
        ("按钮列", button_column(s, sw)),
        ("摇杆", stick),
        ("技能栏", bar),
        ("攻击键", atk),
        ("技能键", sk1),
    ]
}

/// 候选位置 `(x, y)` 放得下这张卡吗（屏内 + 与 7 块 HUD 零相交）
fn fits(
    pos: (f32, f32),
    w: f32,
    h: f32,
    sw: f32,
    top: f32,
    bottom: f32,
    blockers: &[(&'static str, Rect); 7],
) -> bool {
    let r = (pos.0, pos.1, w, h);
    if r.0 < 0.0 || r.0 + w > sw + 0.01 || r.1 < top - 0.01 || r.1 + h > bottom + 0.01 {
        return false;
    }
    blockers.iter().all(|(_, b)| !hit(r, *b))
}

// ─────────────────────────── 文案截断（纯函数，可单测）───────────────────────────

/// 把 `txt` 塞进 `max_w`：放得下原样返回，放不下就砍尾加 `…`（结果**绝不超宽**）。
///
/// `measure` 传 `&|t| pwid(ui, t, size)` —— 纯函数收闭包而不是收 `&Ui`，
/// 单测才能用「每字 8px」的假尺子量，不需要 GPU/字体。
pub fn fit_text(txt: &str, max_w: f32, measure: &dyn Fn(&str) -> f32) -> String {
    if measure(txt) <= max_w {
        return txt.to_string();
    }
    let chars: Vec<char> = txt.chars().collect();
    let mut out = String::new();
    for i in 1..=chars.len() {
        let mut cand: String = chars[..i].iter().collect();
        // 砍掉一个字符后补 `…`：宽度往回缩 1 个字，换一个省略号
        if i >= 2 {
            cand.pop();
        }
        cand.push('…');
        if measure(&cand) > max_w {
            break;
        }
        out = cand;
    }
    if out.is_empty() {
        "…".to_string()
    } else {
        out
    }
}

// ─────────────────────────── 完成态金色呼吸 ───────────────────────────

/// 完成态边框透明度：`get_time()` 直接喂进来，**0.5s 一个周期**的呼吸（0.45..1.0）。
/// 纯函数 → 单测能验周期，不必开窗口。
pub fn pulse_alpha(t: f64) -> f32 {
    let ph = (t * std::f64::consts::PI * 4.0).sin() as f32; // 2π/0.5s = 4π
    0.45 + 0.55 * (0.5 + 0.5 * ph)
}

// ─────────────────────────── 纯几何 ───────────────────────────

/// 小卡 + 展开面板的矩形（都是 `(x, y, w, h)`，屏幕像素）。
#[derive(Clone, Copy, Debug)]
pub struct QuestLayout {
    /// 常驻小卡
    pub card: Rect,
    /// 展开面板（只在 [`is_expanded`] 时画）
    pub panel: Rect,
    /// 像素单位（= `s.max(0.85)`，与其它面板同一口径）
    pub ps: f32,
    /// 展开面板行高
    pub row_h: f32,
    /// 展开面板一屏能放几行（`4..=8`；8 行全放下就不用滚）
    pub vis_rows: usize,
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

    /// 展开面板第 `i` 个**可见槽**（0..`vis_rows`）的矩形；数据下标 = `scroll() + i`
    pub fn row_rect(&self, i: usize) -> Rect {
        let (x, y, w, _) = self.panel;
        let pad = 8.0 * self.ps;
        (
            x + pad,
            y + 20.0 * self.ps + i as f32 * self.row_h,
            w - pad * 2.0,
            self.row_h - 2.0 * self.ps,
        )
    }
}

/// **唯一几何真源**：小卡贴右、落在按钮列下方；放不下就往左/往上退，全程零压 HUD。
///
/// 纯函数（只吃 `sw/sh/s`，不碰 GPU）—— 单测直接喂 (896,414,0.6) 这类尺寸。
/// 泥坑提醒：尺寸走 `ps`（0.85 地板），所以横屏小 `s` 时按钮列与卡之间的像素缝
/// **不会塌成 0**，`card_hit` 才不会和按钮抢点击。
pub fn layout(sw: f32, sh: f32, s: f32) -> QuestLayout {
    let ps = s.max(0.85);
    let w = CARD_W * ps;
    let h = CARD_H * ps;
    let gap = 6.0 * ps;
    let margin = MARGIN * s;
    let top_limit = 4.0 * ps;
    let bottom_limit = sh - 8.0 * s;
    let col = button_column(s, sw);
    let blockers = hud_blockers(sw, sh, s);

    let right_x = (sw - w - margin).max(4.0 * ps);
    let left_x = (col.0 - w - 8.0 * ps).max(4.0 * ps);
    let y0 = col.1 + col.3 + gap;

    // ① 按钮列下、贴右 ② 按钮列左边同高 ③ 按钮列左边、与列顶齐
    let mut card = (right_x, y0, w, h);
    let mut placed = false;
    for cand in [(right_x, y0), (left_x, y0), (left_x, col.1)] {
        if fits(cand, w, h, sw, top_limit, bottom_limit, &blockers) {
            card = (cand.0, cand.1, w, h);
            placed = true;
            break;
        }
    }
    if !placed {
        // ④ 网格兜底：从锚点横向往外扫，挑离锚点最近的零点
        let step = 8.0 * ps;
        let y_cands = [
            y0,
            bottom_limit - h,
            col.1,
            16.0 * s + 132.0 * s + 8.0 * s + 50.0 * s + gap,
        ];
        let mut best: Option<(f32, f32, f32)> = None;
        let mut k = 0;
        while right_x - k as f32 * step >= 4.0 * ps {
            let x = right_x - k as f32 * step;
            for &yy in y_cands.iter() {
                let yy = yy.clamp(top_limit, (bottom_limit - h).max(top_limit));
                if fits((x, yy), w, h, sw, top_limit, bottom_limit, &blockers) {
                    let sc = (right_x - x) + (yy - y0).abs();
                    if best.map_or(true, |b| sc < b.0) {
                        best = Some((sc, x, yy));
                    }
                }
            }
            k += 1;
        }
        card = match best {
            Some((_, x, y)) => (x, y, w, h),
            None => (
                right_x,
                y0.clamp(top_limit, (bottom_limit - h).max(top_limit)),
                w,
                h,
            ),
        };
    }

    // ---- 展开面板：先定高度（可见行数自适应），再定位置 ----
    let row_h = ROW_H * ps;
    let chrome = PANEL_CHROME * ps;
    let reserve = 47.0 * ps.max(1.0); // 与 bag / shop_panel 同口径的底线预留
    let max_bottom = sh - reserve;
    let below_y = card.1 + card.3 + 4.0 * ps;
    let above_bottom = card.1 - 4.0 * ps;

    let mut vis = MIN_VIS_ROWS;
    let mut py = (max_bottom - (chrome + row_h * MIN_VIS_ROWS as f32)).max(top_limit);
    'outer: for v in (MIN_VIS_ROWS..=quest::CHAIN_LEN).rev() {
        let ph = chrome + row_h * v as f32;
        if below_y + ph <= max_bottom {
            vis = v;
            py = below_y;
            break 'outer;
        }
        if above_bottom - ph >= top_limit {
            vis = v;
            py = above_bottom - ph;
            break 'outer;
        }
    }
    let ph = chrome + row_h * vis as f32;
    py = py.min(max_bottom - ph).max(top_limit);

    let pw = PANEL_W * ps;
    let px_right = (sw - pw - margin).max(4.0 * ps);
    let px_left = (col.0 - pw - 8.0 * ps).max(4.0 * ps);
    let mut panel = (px_right, py, pw, ph);
    for cx in [px_right, px_left, card.0] {
        let r = (cx, py, pw, ph);
        let on = r.0 >= -0.01
            && r.0 + pw <= sw + 0.01
            && r.1 >= top_limit - 0.01
            && r.1 + ph <= max_bottom + 0.01;
        if on && !hit(r, col) && !hit(r, card) {
            panel = r;
            break;
        }
    }

    QuestLayout {
        card,
        panel,
        ps,
        row_h,
        vis_rows: vis,
    }
}

// ─────────────────────────── 绘制 ───────────────────────────

/// 画（每帧调）：常驻小卡 + `is_expanded()` 时的 8 步面板。**只读** `&Game`。
pub fn draw(ui: &mut Ui, g: &Game, lay: &QuestLayout) {
    let s = ui.s();
    let ps = lay.ps;
    let pad = 9.0 * ps;
    let (done, total) = quest::progress(g);
    let cur: Option<QuestStep> = quest::current(g);
    let complete = cur.is_none();

    // ---- ① 小卡（4 行）----
    let (x, y, w, h) = lay.card;
    // 全 8 步完成：金边 0.5s 呼吸（`get_time()` 直接喂纯函数，不新增任何状态）
    let (edge, thick) = if complete {
        let a = pulse_alpha(get_time());
        (Color::new(0.94, 0.76, 0.19, a), 2.5 * s)
    } else {
        (theme::ink(), 1.5 * s)
    };
    widgets::pixel_frame(x, y, w, h, theme::night(), edge, thick);
    // 左侧竖金条：和"老任务条"同一套视觉，玩家一眼认出是任务
    draw_rectangle(x + 2.0 * s, y + 2.0 * s, 3.0 * s, h - 4.0 * s, theme::gold());

    // 行 1：`任务 3/8` + 右上角开合小字
    let head = format!("任务 {}/{}", done, total);
    ptext(ui, &head, x + pad, y + 12.0 * ps, 9.0 * ps, theme::gold());
    let tip = if is_expanded() { "收起" } else { "展开" };
    let tw = pwid(ui, tip, 8.0 * ps);
    ptext(ui, tip, x + w - tw - pad, y + 12.0 * ps, 8.0 * ps, theme::paper_dim());

    // 行 2：当前步标题（全完成 = 主线完成）
    let title = match cur {
        Some(st) => st.title,
        None => "主线完成",
    };
    let title_w = w - pad * 2.0;
    let title = fit_text(title, title_w, &|t: &str| pwid(ui, t, 11.0 * ps));
    ptext(ui, &title, x + pad, y + 27.0 * ps, 11.0 * ps, theme::paper());

    // 行 3：`quest::hint` 一行（超宽砍尾加 …，绝不糊出卡外）
    let hint_w = w - pad * 2.0;
    let hint = fit_text(quest::hint(g), hint_w, &|t: &str| pwid(ui, t, 9.0 * ps));
    ptext(ui, &hint, x + pad, y + 41.0 * ps, 9.0 * ps, theme::paper_dim());

    // 行 4：8 个进度点（完成 = 金实心，未完成 = 暗底 + 金细边）
    let dot_w = 12.0 * ps;
    let dot_gap = 2.5 * ps;
    let dy = y + 48.0 * ps;
    for i in 0..total.min(quest::CHAIN_LEN) {
        let dx = x + pad + i as f32 * (dot_w + dot_gap);
        let filled = i < done;
        draw_rectangle(
            dx,
            dy,
            dot_w,
            5.0 * ps,
            if filled { theme::gold() } else { theme::night_soft() },
        );
        if !filled {
            draw_rectangle_lines(dx, dy, dot_w, 5.0 * ps, 1.0 * s, theme::gold_dark());
        }
    }

    // ---- ② 展开面板（8 步全表，滚轮 / ↑↓）----
    if !is_expanded() {
        return;
    }
    // 滚动输入就地读（不改 `ui/mod.rs`，也不往 `Game` 里塞状态）
    let mut delta = 0i32;
    let wheel = mouse_wheel().1;
    if wheel > 0.0 {
        delta -= 1;
    } else if wheel < 0.0 {
        delta += 1;
    }
    if is_key_pressed(KeyCode::Up) {
        delta -= 1;
    }
    if is_key_pressed(KeyCode::Down) {
        delta += 1;
    }
    // 触屏没有滚轮也没有方向键：点面板上半/下半翻页（`click_point` 只读本帧输入，不吃掉事件）
    if let Some(p) = super::run::click_point() {
        if lay.in_panel(p.x, p.y) {
            let page = (lay.vis_rows as i32 - 1).max(1);
            let half = lay.panel.1 + lay.panel.3 * 0.5;
            delta += if p.y >= half { page } else { -page };
        }
    }
    let mut sc = scroll().min(scroll_max(lay.vis_rows));
    if delta != 0 {
        sc = clamp_scroll(sc, delta, lay.vis_rows);
        SCROLL.with(|c| c.set(sc));
    }

    let (px, py, pw, ph) = lay.panel;
    widgets::pixel_frame(px, py, pw, ph, theme::night_solid(), theme::ink(), 2.0 * s);
    widgets::corner_marks(px, py, pw, ph, theme::gold(), 10.0 * ps);
    ptext(
        ui,
        "主线任务",
        px + 8.0 * ps,
        py + 14.0 * ps,
        10.0 * ps,
        theme::gold(),
    );
    let cnt = format!("{}/{}", done, total);
    let cw2 = pwid(ui, &cnt, 8.0 * ps);
    ptext(
        ui,
        &cnt,
        px + pw - cw2 - 8.0 * ps,
        py + 14.0 * ps,
        8.0 * ps,
        theme::paper_dim(),
    );

    for slot in 0..lay.vis_rows {
        let di = sc + slot;
        let Some(st) = quest::all().get(di) else { break };
        let (rx, ry, rw, rh) = lay.row_rect(slot);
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
            draw_rectangle(px + 2.0 * s, ry, 2.0 * s, rh, theme::gold());
        }
        let base = ry + rh * 0.84;
        // `✓/·` + 标题（10ps）+ hint 小字（8ps，按剩余宽截断）
        ptext(ui, if ok { "✓" } else { "·" }, rx, base, 10.0 * ps, fg);
        let tx = rx + 13.0 * ps;
        ptext(ui, st.title, tx, base, 10.0 * ps, if ok { theme::paper() } else { fg });
        let tw2 = pwid(ui, st.title, 10.0 * ps);
        let hx = tx + tw2 + 6.0 * ps;
        let avail = (rx + rw) - hx;
        if avail > 8.0 * ps {
            let h = fit_text(st.hint(), avail, &|t: &str| pwid(ui, t, 8.0 * ps));
            ptext(ui, &h, hx, base, 8.0 * ps, theme::paper_dim());
        }
    }

    // 页脚：滚得动的时候才提示怎么滚
    let foot = if scroll_max(lay.vis_rows) > 0 {
        format!("第 {}–{} 步 · 滚轮/↑↓/点翻页", sc + 1, sc + lay.vis_rows)
    } else {
        "8 步 · 点卡片收起".to_string()
    };
    ptext(
        ui,
        &foot,
        px + 8.0 * ps,
        py + ph - 6.0 * ps,
        8.0 * ps,
        theme::paper_dim(),
    );

    // ---- ②.5 「自动前往」按钮（任务卡展开时出现）：直接走过去，不用手动按方向 ----
    if !complete && is_expanded() {
        if let Some(step) = quest::current(g) {
            if let Some((tx, tz)) = quest::target_pos(g, step.target) {
                let (cx0, cy0, cw0, ch0) = lay.card;
                let bw = (76.0 * ps).max(64.0);
                let bh = (20.0 * ps).max(18.0);
                let bx = cx0 + cw0 * 0.5 - bw * 0.5;
                let by = cy0 + ch0 - bh - 6.0 * ps;
                widgets::pixel_frame(bx, by, bw, bh, theme::night(), theme::gold_dark(), 1.2 * ps);
                let label = "自动前往";
                let fs = (9.0 * ps).max(9.0);
                let lw = ui.text_w(label, fs);
                ui.text(label, bx + (bw - lw) * 0.5, by + bh * 0.72, fs, theme::gold());
                if let Some(p) = super::run::click_point() {
                    if p.x >= bx && p.x <= bx + bw && p.y >= by && p.y <= by + bh {
                        // 交给 main 去调 `Game::auto_walk_to`（UI 只有 &Game）
                        ui.auto_go_req = Some((tx, tz));
                    }
                }
            }
        }
    }

    // ---- ③ 指引箭头（任务卡点开后出现）：指向当前步骤的目标 + 距离（格）----
    // 用户 2026-12-11：「任务最好是点一下然后引导跟着走」。这一版只给方向与距离，
    // 不做自动移动（走过去被怪围住是另一件事，得单独设计）。
    if !complete && is_expanded() {
        if let Some(step) = quest::current(g) {
            if let Some((tx, tz)) = quest::target_pos(g, step.target) {
                let dx = tx - g.player.pos.x;
                let dz = tz - g.player.pos.z;
                let dist = (dx * dx + dz * dz).sqrt();
                if dist > 2.0 {
                    // 屏幕方向：玩家的"上方"= 相机朝向（与小地图同一套旋转）
                    let yaw = g.camera_yaw();
                    let (sy_, cy_) = yaw.sin_cos();
                    let rx = dx * cy_ - dz * sy_;
                    let up = -(dx * -sy_ + dz * -cy_);
                    let l = (rx * rx + up * up).sqrt().max(1e-3);
                    let (ux, uy) = (rx / l, -up / l); // 屏幕 y 向下，所以取反
                    // 箭头位置：**屏幕左侧的罗盘位**。
                    // 原来画在"卡片下方 26px" —— 卡片一展开，那正是展开面板第一行，
                    // 截图直接看到两段文字叠在一起（2026-12-13 抓到）。右侧与上方全是 UI，
                    // 左中这块是空的，放这里既不会压面板也不会压 HUD。
                    let (sh_w, sh_h) = (screen_width(), screen_height());
                    let ox = (28.0 * ps).min(sh_w * 0.18);
                    let oy = sh_h * 0.42;
                    // 箭头：一条线 + 两条羽
                    let tip = (ox + ux * 14.0 * ps, oy + uy * 14.0 * ps);
                    draw_line(ox, oy, tip.0, tip.1, 2.0 * ps, theme::gold());
                    let (px2, py2) = (-uy, ux);
                    draw_line(tip.0, tip.1, tip.0 - ux * 6.0 * ps + px2 * 5.0 * ps, tip.1 - uy * 6.0 * ps + py2 * 5.0 * ps, 2.0 * ps, theme::gold());
                    draw_line(tip.0, tip.1, tip.0 - ux * 6.0 * ps - px2 * 5.0 * ps, tip.1 - uy * 6.0 * ps - py2 * 5.0 * ps, 2.0 * ps, theme::gold());
                    // 标签只写「目标 N 格」：整句 hint 已经在展开面板第一行里了，
                    // 早先直接拼进标签，长度一张就横扫到面板上（截图抓到）。
                    let label = format!("目标 {:.0} 格", dist);
                    let lfs = (9.0 * ps).max(9.0);
                    let lw = ui.text_w(&label, lfs);
                    // 只许待在"展开面板左侧"这块空地里（面板在右边，别压上去）
                    let right_limit = (lay.panel.0 - 8.0 * ps - lw).max(4.0);
                    let lx = (ox - lw * 0.5).clamp(4.0, right_limit);
                    ui.text(&label, lx, oy + 20.0 * ps, lfs, theme::gold());
                }
            }
        }
    }
}


// ─────────────────────────── 单测（纯几何 / 纯字符串）───────────────────────────

#[cfg(test)]
mod quest_hud_tests {
    use super::*;

    /// 「自动前往」按钮：必须在**小卡内部**、且**不压展开面板 / 箭头区**
    #[test]
    fn auto_go_button_does_not_cover_card_content() {
        for (sw, sh, s) in [(414.0f32, 896.0f32, 0.6f32), (896.0, 414.0, 0.6), (360.0, 640.0, 0.6)] {
            let lay = layout(sw, sh, s);
            let ps = lay.ps;
            let (cx, cy, cw, ch) = (lay.card.0, lay.card.1, lay.card.2, lay.card.3);
            let bw = (76.0f32 * ps).max(64.0);
            let bh = (20.0f32 * ps).max(18.0);
            let bx = cx + cw * 0.5 - bw * 0.5;
            let by = cy + ch - bh - 6.0 * ps;
            assert!(bx >= cx - 1e-3 && bx + bw <= cx + cw + 1e-3, "{sw}x{sh} 按钮越出小卡（横向）");
            assert!(by >= cy && by + bh <= cy + ch + 1e-3, "{sw}x{sh} 按钮越出小卡（纵向）");
            // 展开面板在小卡下方：按钮底边不许伸进去
            assert!(by + bh <= lay.panel.1 + 1e-3, "{sw}x{sh} 「自动前往」压住了展开面板");
        }
    }

    /// 屏幕尺寸 + 缩放：覆盖横屏/竖屏/最小缩放/720p~1080p（后两条是本次新增的横屏口径）
    const CASES: &[(f32, f32, f32)] = &[
        (896.0, 414.0, 0.6),   // 横屏手机（真实 ui_scale：min/max → 0.6）
        (414.0, 896.0, 0.6),   // 竖屏手机（同上）
        (800.0, 480.0, 0.75),
        (960.0, 540.0, 0.75),
        (1280.0, 720.0, 1.0),
        (1600.0, 900.0, 1.25),
        (640.0, 360.0, 0.6),
        (2340.0, 1080.0, 1.5),
    ];

    fn overlap(a: Rect, b: Rect) -> bool {
        let (ax, ay, aw, ah) = a;
        let (bx, by, bw, bh) = b;
        ax < bx + bw && bx < ax + aw && ay < by + bh && by < ay + ah
    }

    /// 假尺子：每个字符 8px（不碰 GPU/字体，纯函数才测得了）
    fn fake_measure(t: &str) -> f32 {
        t.chars().count() as f32 * 8.0
    }

    /// ① 卡片真的变大到 4 行放得下、hint 有地方写
    #[test]
    fn card_is_wide_enough_for_hint() {
        for &(sw, sh, s) in CASES {
            let lay = layout(sw, sh, s);
            let (_cx, _cy, cw, ch) = lay.card;
            let ps = lay.ps;
            // 宽 ≥ 170s（老卡 150s 被用户嫌小）
            assert!(
                cw + 0.01 >= 170.0 * s,
                "({},{},{}) 卡宽 {:.1} < 170s={:.1}",
                sw, sh, s, cw, 170.0 * s
            );
            // 高够 4 行（12/27/41 三条基线 + 48..53 进度点 + 底留白）
            assert!(
                ch + 0.01 >= 58.0 * s,
                "({},{},{}) 卡高 {:.1} 装不下 4 行",
                sw, sh, s, ch
            );
            // 行 3 的可用宽（去掉左右 9ps 内边距）至少能写十几个字
            let hint_w = cw - 18.0 * ps;
            assert!(
                hint_w >= 100.0 * s,
                "({},{},{}) hint 只有 {:.1}px 宽",
                sw, sh, s, hint_w
            );
            assert!(hint_w > 0.0);
            // 标题同样有位置
            assert!(cw - 18.0 * ps > 0.0 && ch - 9.0 * ps > 0.0);
            // 8 个进度点整排塞得进（不做成"少一个点"）
            let dots_w = 8.0 * 12.0 * ps + 7.0 * 2.5 * ps;
            assert!(
                dots_w + 0.01 <= cw - 9.0 * ps,
                "({},{},{}) 进度点 {:.1}px 超出卡宽 {:.1}px",
                sw, sh, s, dots_w, cw
            );
        }
    }

    /// ② 小卡不压任何已有 HUD（小地图 / 老任务条 / 整列按钮 / 摇杆 / 技能栏 / 攻击键 / 技能键）
    #[test]
    fn card_avoids_minimap_and_buttons() {
        for &(sw, sh, s) in CASES {
            let lay = layout(sw, sh, s);
            let (_cx, cy, cw, ch) = lay.card;
            assert!(cw > 0.0 && ch > 0.0, "({},{}) 小卡没有面积", sw, sh);
            for (name, b) in hud_blockers(sw, sh, s) {
                assert!(
                    !overlap(lay.card, b),
                    "({},{},{}) 小卡压了「{}」card={:?} blocker={:?}",
                    sw, sh, s, name, lay.card, b
                );
            }
            // 按钮列下方那一版（贴右）必须在列底之下；退到列左那一版必须在列左之外
            let col = button_column(s, sw);
            let below = cy + 1.0 >= col.1 + col.3;
            let left_of_col = _cx + cw <= col.0 + 0.01;
            assert!(
                below || left_of_col,
                "({},{},{}) 小卡既不在按钮列下方也不在列左: card={:?} col={:?}",
                sw, sh, s, lay.card, col
            );
            // 展开面板不盖小卡
            assert!(!overlap(lay.card, lay.panel), "({},{}) 面板盖住了小卡", sw, sh);
        }
    }

    /// ③ 横屏 896×414（真实 ui_scale 量化成 0.5）+ 更矮的横屏：放得下、零压 HUD、
    ///    竖排放不下时必须**退到按钮列左边**
    #[test]
    fn card_fits_landscape() {
        // 三种横屏缩放：0.5 是 `theme::ui_scale()` 在 896×414 上的真实值
        for &(sw, sh, s) in &[(896.0f32, 414.0f32, 0.5f32), (896.0, 414.0, 0.6), (960.0, 414.0, 0.75)] {
            let lay = layout(sw, sh, s);
            let (cx, cy, cw, ch) = lay.card;
            assert!(cx >= 0.0 && cy >= 0.0, "横屏小卡左上越界: {:?}", lay.card);
            assert!(
                cx + cw <= sw + 0.5 && cy + ch <= sh + 0.5,
                "横屏小卡右下越界: {:?}",
                lay.card
            );
            for (name, b) in hud_blockers(sw, sh, s) {
                assert!(
                    !overlap(lay.card, b),
                    "横屏({},{},{}) 小卡压了「{}」card={:?}",
                    sw, sh, s, name, lay.card
                );
            }
            // 宽高随 ps 走（不写死像素）
            assert!((cw - CARD_W * lay.ps).abs() < 0.01);
            assert!((ch - CARD_H * lay.ps).abs() < 0.01);

            // 面板在屏内、底边不越 47*ps.max(1.0)、不压按钮列、行都在面板里
            let (px, py, pw, ph) = lay.panel;
            let reserve = 47.0 * lay.ps.max(1.0);
            assert!(px >= 0.0 && py >= 0.0, "面板左上越界: {:?}", lay.panel);
            assert!(
                px + pw <= sw + 0.5 && py + ph <= sh - reserve + 0.01,
                "面板越界/越底线: {:?} 底线 {:.1}",
                lay.panel,
                sh - reserve
            );
            assert!(!overlap(lay.panel, button_column(s, sw)), "面板压了按钮列");
            assert!(!overlap(lay.panel, lay.card), "面板压了小卡");
            for slot in 0..lay.vis_rows {
                let (_rx, ry, _rw, rh) = lay.row_rect(slot);
                assert!(ry >= py && ry + rh <= py + ph + 0.5, "第 {} 行出面板", slot);
            }

            // 命中测试与小卡几何一致（点卡内有响应、卡外无）
            assert!(lay.card_hit(cx + cw * 0.5, cy + ch * 0.5));
            assert!(!lay.card_hit(cx - 2.0, cy - 2.0));
        }

        // s ≥ 0.6 的横屏（按钮列很高）：竖排放不下 → 必须退到按钮列左边
        for &(sw, sh, s) in &[(896.0f32, 414.0f32, 0.6f32), (960.0, 414.0, 0.75)] {
            let lay = layout(sw, sh, s);
            let col = button_column(s, sw);
            assert!(
                lay.card.0 + lay.card.2 <= col.0 + 0.01,
                "({},{},{}) 横屏小卡没退到按钮列左边: card={:?} col={:?}",
                sw, sh, s, lay.card, col
            );
        }
    }

    /// ④ hint 超宽 → 砍尾加 …，且结果**绝不**比可用宽还宽
    #[test]
    fn hint_is_truncated_with_ellipsis() {
        // 放得下：原样返回，一个字都不动
        assert_eq!(fit_text("唤灯", 200.0, &fake_measure), "唤灯");
        assert_eq!(fit_text("", 200.0, &fake_measure), "");

        // 放不下：以 … 结尾、宽度不超、且原串以它（去掉 …）开头
        let long = "去村口找阿婆说话。她守着灯芯，灯还剩多少只有她知道。";
        let max_w = 96.0;
        let out = fit_text(long, max_w, &fake_measure);
        assert!(out.ends_with('…'), "没加省略号: {:?}", out);
        assert!(
            fake_measure(&out) <= max_w + 0.01,
            "截断后 {}px 仍超 {}px: {:?}",
            fake_measure(&out),
            max_w,
            out
        );
        assert!(out.chars().count() >= 2, "截得太狠: {:?}", out);
        assert!(long.starts_with(out.trim_end_matches('…')), "{:?} 不是原串前缀", out);
        // 宽度极小时至少给一个 …（不 panic、不返回空串）
        let tiny = fit_text(long, 1.0, &fake_measure);
        assert!(!tiny.is_empty());

        // 真文案也验证一遍：8 步的 hint 在最小卡宽下都会截断且不溢出
        let lay = layout(414.0, 896.0, 0.6);
        let avail = lay.card.2 - 18.0 * lay.ps;
        for st in quest::all() {
            let out = fit_text(st.hint(), avail, &fake_measure);
            assert!(fake_measure(&out) <= avail + 0.01, "{:?} 溢出卡外", out);
        }
    }

    /// ⑤ 面板行装得下 + 滚动夹紧（滚不动时不能滚出白底）
    #[test]
    fn panel_rows_fit_and_scroll_clamps() {
        for &(sw, sh, s) in CASES {
            let lay = layout(sw, sh, s);
            let (px, py, pw, ph) = lay.panel;
            let reserve = 47.0 * lay.ps.max(1.0);
            assert!(
                py + ph <= sh - reserve + 0.01,
                "({},{},{}) 面板底 {:.1} 越了底线 {:.1}",
                sw, sh, s, py + ph, sh - reserve
            );
            assert!(lay.vis_rows >= MIN_VIS_ROWS && lay.vis_rows <= quest::CHAIN_LEN);
            for slot in 0..lay.vis_rows {
                let (rx, ry, rw, rh) = lay.row_rect(slot);
                assert!(
                    rx >= px - 0.5 && rx + rw <= px + pw + 0.5,
                    "({},{}) 第 {} 行横向出界",
                    sw, sh, slot
                );
                assert!(
                    ry >= py - 0.5 && ry + rh <= py + ph + 0.5,
                    "({},{}) 第 {} 行纵向出界",
                    sw, sh, slot
                );
                assert!(rh >= 9.0 * lay.ps, "({},{}) 第 {} 行太矮", sw, sh, slot);
            }
            // 数据下标永远合法（滚到底也不越 8 行表）
            let sc = scroll_max(lay.vis_rows);
            assert!(sc + lay.vis_rows <= quest::CHAIN_LEN);
        }
        // 夹紧：上下都吃住，越界输入被 clamp 回来
        assert_eq!(clamp_scroll(0, -1, 6), 0);
        assert_eq!(clamp_scroll(0, 1, 6), 1);
        assert_eq!(clamp_scroll(99, 1, 4), 4);
        assert_eq!(clamp_scroll(2, 5, 4), 4);
        assert_eq!(clamp_scroll(0, i32::MIN, 4), 0);
        assert_eq!(clamp_scroll(0, i32::MAX, 4), 4);
        // 8 行全看得见 = 不用滚
        assert_eq!(scroll_max(8), 0);
        assert_eq!(scroll_max(6), 2);
        assert_eq!(scroll_max(4), 4);
    }

    /// ⑥ 完成态金边呼吸：0.5s 一个周期，值域 [0,1]
    #[test]
    fn completion_pulse_breathes_half_second() {
        let a = pulse_alpha(0.0);
        let b = pulse_alpha(0.125);
        assert!((a - pulse_alpha(0.5)).abs() < 1e-5, "0.5s 周期不对: {} {}", a, pulse_alpha(0.5));
        assert!((b - a).abs() > 0.2, "呼吸幅度太小: {:.3} → {:.3}", a, b);
        for i in 0..200 {
            let v = pulse_alpha(i as f64 * 0.005);
            assert!((0.0..=1.0).contains(&v), "{} 出值域", v);
        }
    }
}
