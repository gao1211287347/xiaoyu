//! 主页面（大厅）：**点"开始游戏"才进关**。
//!
//! 用户 2026-12-11：「设计个主页面，就是点击开始游戏才加载进地图开始关卡，
//! 完善主页面在外面可以装备东西，中间是人物，有什么角色栏背包什么的都加上，
//! 排行榜、武器强化这些也可以在外面做」。
//!
//! 这一版刻意做"薄"：
//! * 几何全是**纯函数**（`layout` / 各按钮矩形），单测能直接喂 `(414,896)` / `(896,414)`；
//! * 人物用**现有像素小人放大**（不引新素材、不引 3D）；
//! * 按钮只发**已有指令**（`UiCmd::StartRun` / `ToggleInventory` / `ToggleShop`），
//!   排行榜先占位（数据层在 `game/board.rs`，直连是下一批的事）。
//!
//! 纪律：大厅开着时世界必须时停 —— 由 `Ui::any_panel_open()` 把它算进去。

use macroquad::prelude::*;

use super::{theme, widgets, Ui};
use crate::game::Game;

/// 累计游玩时长的紧凑文案：`0:07` / `12:34` / `1:02:03`（纯函数，单测可喂）。
pub fn fmt_playtime(sec: f32) -> String {
    let t = if sec.is_finite() { sec.max(0.0) as u32 } else { 0 };
    if t >= 3600 {
        format!("{}:{:02}:{:02}", t / 3600, (t % 3600) / 60, t % 60)
    } else {
        format!("{}:{:02}", t / 60, t % 60)
    }
}

/// 大厅底部的操作提示（**纯函数**：随平台给不同按键说明）。
///
/// 用户 2026-12-11 的原话是"点了不知道能干嘛/看不明白"，所以在大厅底部常驻一行：
/// 手机没有 Esc，就只写"打完自动回大厅"。
fn hint_text(is_touch: bool) -> &'static str {
    if is_touch {
        "点「开始」进关 · 打完自动回大厅 · 打开面板时世界会暂停"
    } else {
        "点「开始」进关 · Esc 回大厅 · 打开面板时世界会暂停"
    }
}

/// 大厅的进度摘要（**纯函数**，单测可喂）：
/// `"已通 3/8 关 · 总星 7 · 下一关「黄沙荒径」"`；全通时给 `"8 关全通 · 总星 24"`。
fn progress_text(cleared: u8, total_stars: u8, next_id: u8, next_name: &'static str) -> String {
    let lc = crate::game::levels::LEVEL_COUNT;
    if cleared >= lc as u8 {
        format!("{cleared} 关全通 · 总星 {total_stars}")
    } else {
        format!("已通 {cleared}/{lc} 关 · 总星 {total_stars} · 下一关「{next_name}」(第 {next_id} 关)")
    }
}

/// 大厅里那个小人的**像素网格**（12 宽 × 16 高，字符含义见 `draw`）。
///
/// 纯静态数据：`H` 皮肤 / `C` 衣服 / `A` 强调色（职业色）/ `B` 靴与腰带 / `W` 武器 / `.` 空。
/// 单测钉死"每行等宽、只用合法字符、填充格数足够"——改图时不会画出残废小人。
const HERO_GRID: [&str; 16] = [
    "....HHHH....",
    "...HHHHHH...",
    "...HEHHEH...",
    "....HHHH....",
    "...CCCCCC...",
    "..ACCCCCCA..",
    "..ACCCCCCA..",
    "..ACCCCCCA..",
    "...CCCCCC...",
    "...BBBBBB...",
    "...CC..CC...",
    "...CC..CC...",
    "...CC..CC...",
    "...BB..BB...",
    "...BB..BB...",
    "..W.W..W.W..",
];

/// 小人网格（只读）
fn hero_grid() -> &'static [&'static str; 16] {
    &HERO_GRID
}

/// 职业 → (衣服色, 强调色)。**只用现有 `theme` 色**，不新造调色板。
fn class_colors(class_index: u32) -> (Color, Color) {
    match class_index {
        1 => (Color::new(0.24, 0.34, 0.62, 1.0), Color::new(0.55, 0.72, 1.0, 1.0)), // 法师：蓝袍
        2 => (Color::new(0.26, 0.42, 0.28, 1.0), Color::new(0.62, 0.80, 0.52, 1.0)), // 弓手：绿
        3 => (Color::new(0.22, 0.20, 0.26, 1.0), Color::new(0.72, 0.68, 0.86, 1.0)), // 刺客：灰紫
        4 => (Color::new(0.62, 0.60, 0.44, 1.0), Color::new(0.96, 0.92, 0.74, 1.0)), // 牧师：米白
        5 => (Color::new(0.46, 0.18, 0.16, 1.0), Color::new(1.0, 0.55, 0.40, 1.0)),   // 狂战：暗红
        _ => (Color::new(0.62, 0.56, 0.40, 1.0), Color::new(0.96, 0.86, 0.62, 1.0)),   // 战士：土黄
    }
}

/// 大厅几何（**纯函数**）：正中大板 + 六个按钮。
pub struct LobbyLayout {
    /// 整块面板 (x, y, w, h)
    pub panel: (f32, f32, f32, f32),
    /// 人物立绘框 (x, y, w, h)
    pub portrait: (f32, f32, f32, f32),
    /// 左侧角色栏
    pub stats: (f32, f32, f32, f32),
    /// 右侧装备/背包摘要
    pub gear: (f32, f32, f32, f32),
    /// 底部按钮：开始 / 背包 / 武器强化 / 排行榜 / 技能 / 在村里逛逛（6 个）
    pub buttons: [(f32, f32, f32, f32); 6],
}

pub fn layout(sw: f32, sh: f32, s: f32) -> LobbyLayout {
    // 竖屏取宽度的 92%，横屏取高度的 92%（两边都不出界）
    let w = (sw.min(sh) * 0.94).min(720.0 * s).min(sw - 16.0);
    let h = (sh * 0.86).min(880.0 * s).min(sh - 16.0);
    let (x, y) = ((sw - w) * 0.5, (sh - h) * 0.5);
    // 顶部留出标题条，底部留出按钮条
    let pad = 14.0 * s;
    let btn_h = (38.0 * s).max(34.0);
    let btn_y = y + h - pad - btn_h;
    let top = y + 46.0 * s;
    let mid_h = (btn_y - pad - top).max(60.0);
    // 中间人物框：占中间 44% 宽
    let por_w = (w * 0.44).max(90.0);
    let por_h = (mid_h * 0.78).max(80.0);
    let portrait = (x + (w - por_w) * 0.5, top + (mid_h - por_h) * 0.5, por_w, por_h);
    // 左右两栏
    let side_w = ((w - por_w) * 0.5 - pad * 1.5).max(60.0);
    let stats = (x + pad, top, side_w, mid_h);
    let gear = (x + w - pad - side_w, top, side_w, mid_h);

    // 六个按钮等宽排一行（2026-12-17 加了「技能」—— 之前大厅开不了技能面板）
    let n = 6.0;
    let gap = 8.0 * s;
    let bw = ((w - pad * 2.0 - gap * (n - 1.0)) / n).max(40.0);
    let mut buttons = [(0.0f32, 0.0f32, 0.0f32, 0.0f32); 6];
    for (i, b) in buttons.iter_mut().enumerate() {
        *b = (x + pad + (bw + gap) * i as f32, btn_y, bw, btn_h);
    }
    LobbyLayout { panel: (x, y, w, h), portrait, stats, gear, buttons }
}

/// 大厅要发的指令（**纯数据**，`Ui` 侧照着翻译成 `UiCmd`）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LobbyHit {
    None,
    StartRun,
    Bag,
    Forge,
    Board,
    /// 打开技能换装面板（2026-12-17：大厅之前开不了技能）
    Skills,
    Roam,
}

/// 点击落在哪个按钮上（**纯函数**，单测可喂点）
pub fn hit(lay: &LobbyLayout, p: (f32, f32)) -> LobbyHit {
    let inside = |b: &(f32, f32, f32, f32)| p.0 >= b.0 && p.0 <= b.0 + b.2 && p.1 >= b.1 && p.1 <= b.1 + b.3;
    for (i, b) in lay.buttons.iter().enumerate() {
        if inside(b) {
            return match i {
                0 => LobbyHit::StartRun,
                1 => LobbyHit::Bag,
                2 => LobbyHit::Forge,
                3 => LobbyHit::Board,
                4 => LobbyHit::Skills,
                _ => LobbyHit::Roam,
            };
        }
    }
    LobbyHit::None
}

/// 画大厅。返回本帧要执行的命中（由调用方翻成 `UiCmd`）。
pub(super) fn draw(ui: &mut Ui, g: &Game, lay: &LobbyLayout) -> LobbyHit {
    let s = ui.s();
    let (sw, sh) = (screen_width(), screen_height());
    let (x, y, w, h) = lay.panel;
    // 背景压暗（世界还在后面，但停住了）
    draw_rectangle(0.0, 0.0, sw, sh, Color::new(0.02, 0.02, 0.05, 0.88));
    widgets::pixel_frame(x, y, w, h, theme::night(), theme::gold_dark(), 2.0 * s);
    widgets::corner_marks(x, y, w, h, theme::gold(), 16.0 * s);

    // 标题
    let title = "小雨世界 · 村口";
    let tw = ui.text_w(title, 18.0 * s);
    ui.text(title, x + (w - tw) * 0.5, y + 30.0 * s, 18.0 * s, theme::gold());

    // 中央人物：**纯几何像素小人**（12×16 网格，按职业换主色）。
    // 不用贴图：`Art` 的玩家帧在 render2d 里是私有的，为了大厅把人家的可读性改开不值得；
    // 网格画法零素材依赖、可单测（见 `hero_grid_tests`）。
    let (px, py, pw, ph) = lay.portrait;
    draw_rectangle(px, py, pw, ph, Color::new(0.06, 0.06, 0.09, 0.9));
    draw_rectangle_lines(px, py, pw, ph, 2.0 * s, theme::ink());
    {
        let grid = hero_grid();
        let (gw, gh) = (grid[0].len() as f32, grid.len() as f32);
        // 保持像素方格：取放得下的最大整数倍
        let cell = (pw / (gw + 2.0)).min(ph / (gh + 3.0));
        let ox = px + (pw - gw * cell) * 0.5;
        let oy = py + (ph - gh * cell) * 0.5;
        let (cloth, accent) = class_colors(g.player.class.index());
        // **待机动画**（用户 2026-12-12 点名要）：呼吸 + 眨眼，纯几何、不动素材。
        // 呼吸按**整格**跳动（`round()`）保持像素感，不做亚像素缩放（那会糊）。
        let t = get_time() as f32;
        let bob = (t * 1.6).sin().round() * cell; // -1/0/+1 格
        let blinking = (t % 3.4) < 0.13;          // 每 3.4 秒眨一下、每次 0.13 秒
        for (j, row) in grid.iter().enumerate() {
            for (i, ch) in row.chars().enumerate() {
                let col = match ch {
                    'H' => Color::new(0.87, 0.74, 0.58, 1.0),   // 皮肤
                    'E' => {
                        if blinking {
                            Color::new(0.87, 0.74, 0.58, 1.0) // 闭眼 = 皮肤色盖掉
                        } else {
                            Color::new(0.18, 0.14, 0.12, 1.0) // 睁眼：深色瞳孔
                        }
                    }
                    'C' => cloth,
                    'A' => accent,
                    'B' => Color::new(0.24, 0.20, 0.17, 1.0), // 靴/腰带
                    'W' => Color::new(0.72, 0.74, 0.80, 1.0), // 武器
                    _ => continue,
                };
                draw_rectangle(ox + i as f32 * cell, oy + j as f32 * cell + bob, cell, cell, col);
            }
        }
    }
    let nm = format!("Lv.{} {}", g.player.level, g.player.class.name());
    let nfs = (11.0 * s).max(11.0);
    let nw = ui.text_w(&nm, nfs);
    ui.text(&nm, px + (pw - nw) * 0.5, py + ph - 10.0 * s, nfs, theme::paper());

    // 左：角色栏
    let (sx, sy, sw2, sh2) = lay.stats;
    widgets::pixel_frame(sx, sy, sw2, sh2, theme::night(), theme::ink(), 1.5 * s);
    let hfs = (10.0 * s).max(11.0);
    let bfs = (9.0 * s).max(10.0);
    ui.text("角色", sx + 8.0 * s, sy + 14.0 * s, hfs, theme::gold());
    let lines = [
        format!("攻击 {}", g.player.atk_power() as i32),
        format!("生命 {}/{}", g.player.hp as i32, g.player.hp_max_eff() as i32),
        format!("灵力 {}/{}", g.player.mp as i32, g.player.mp_max_eff() as i32),
        format!("暴击 {:.0}%", g.player.crit_chance(0.05) * 100.0),
        format!("金币 {}", g.player.gold),
        format!("魂晶 {}", g.player.shards),
        // 左下两行：成长的两个总进度（原来只有进角色面板/技能面板才看得到）
        format!(
            "成就 {}/{}",
            g.achievements.len(),
            crate::game::Achievement::all().len()
        ),
        format!(
            "技能 {}/{}",
            g.skills.unlocked_count(),
            crate::game::skills::SKILLS.len()
        ),
        // 累计游玩时长（`Game.playtime`，时停时不涨）—— 之前只存在存档里，从没显示过
        format!("游玩 {}", fmt_playtime(g.playtime)),
    ];
    for (i, l) in lines.iter().enumerate() {
        ui.text(l, sx + 8.0 * s, sy + 38.0 * s + (bfs + 4.0) * i as f32, bfs, theme::paper_dim());
    }

    // 右：装备 + 背包摘要
    let (gx, gy, gw, gh) = lay.gear;
    widgets::pixel_frame(gx, gy, gw, gh, theme::night(), theme::ink(), 1.5 * s);
    ui.text("装备 / 背包", gx + 8.0 * s, gy + 14.0 * s, hfs, theme::gold());
    let eq: [(&str, Option<String>); 3] = [
        ("武器", g.player.eq_weapon.as_ref().map(|i| i.name.clone())),
        ("护甲", g.player.eq_armor.as_ref().map(|i| i.name.clone())),
        ("饰品", g.player.eq_trinket.as_ref().map(|i| i.name.clone())),
    ];
    for (i, (slot, name)) in eq.iter().enumerate() {
        let txt = format!("{}：{}", slot, name.clone().unwrap_or_else(|| "—".into()));
        ui.text(&txt, gx + 8.0 * s, gy + 38.0 * s + (bfs + 4.0) * i as f32, bfs, theme::paper_dim());
    }
    let bag_line = format!("背包 {}/20 件", g.player.items.len());
    ui.text(&bag_line, gx + 8.0 * s, gy + 34.0 * s + (bfs + 4.0) * 3.0 + 6.0, bfs, theme::paper_dim());

    // 人物框下方：这一周目打到哪了（不然进了大厅不知道下一关是哪）
    let cur = g.current_level();
    let ptext = progress_text(g.cleared_levels(), g.total_stars(), cur.id, cur.name);
    {
        let (px2, py2, pw2, ph2) = lay.portrait;
        // 自适应：先按 10~12px，太宽就按比例缩到刚好放进人物框（否则会压到左右两栏）
        let mut fs = (10.0 * s).max(10.0);
        let mut tw_ = ui.text_w(&ptext, fs);
        if tw_ > pw2 && tw_ > 0.0 {
            fs = (fs * pw2 / tw_).max(8.0);
            tw_ = ui.text_w(&ptext, fs);
        }
        ui.text(&ptext, px2 + (pw2 - tw_).max(0.0) * 0.5, py2 + ph2 + fs + 4.0, fs, theme::paper_dim());
    }

    // 按钮条上方一行操作提示（手机/桌面文案不同：手机没有 Esc）
    {
        let hint = hint_text(crate::input::poll().is_touch);
        let mut fs = (9.0 * s).max(9.0);
        let mut hw_ = ui.text_w(hint, fs);
        if hw_ > w - 16.0 * s && hw_ > 0.0 {
            fs = (fs * (w - 16.0 * s) / hw_).max(8.0);
            hw_ = ui.text_w(hint, fs);
        }
        ui.text(hint, x + (w - hw_).max(0.0) * 0.5, lay.buttons[0].1 - 6.0 * s, fs, theme::paper_dim());
    }

    // 诊断（native only）：`XSJ_LOBBY_DBG=1` 打一次按钮矩形 —— 注入点击/核对布局都用它
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::sync::atomic::{AtomicBool, Ordering};
        static ONCE: AtomicBool = AtomicBool::new(false);
        if std::env::var("XSJ_LOBBY_DBG").is_ok() && !ONCE.swap(true, Ordering::Relaxed) {
            for (i, b) in lay.buttons.iter().enumerate() {
                println!(
                    "[lobby-btn] {i} center=({:.1},{:.1}) rect=({:.1},{:.1},{:.1},{:.1})",
                    b.0 + b.2 * 0.5,
                    b.1 + b.3 * 0.5,
                    b.0,
                    b.1,
                    b.2,
                    b.3
                );
            }
        }
    }

    // 底部按钮
    // 6 个按钮等宽后每格约 54px（414 宽），只能写短标签；关卡号在进度行里已经有了
    let labels = ["开始", "背包", "武器强化", "排行榜", "技能", "逛逛"];
    let mut hitv = LobbyHit::None;
    for (i, b) in lay.buttons.iter().enumerate() {
        let (bx, by, bw2, bh2) = *b;
        let hot = run_hot(bx, by, bw2, bh2);
        let (fill, edge) = if hot {
            (theme::gold_dark(), theme::gold())
        } else {
            (theme::night(), theme::ink())
        };
        widgets::pixel_frame(bx, by, bw2, bh2, fill, edge, 1.5 * s);
        let fs = (11.0 * s).max(11.0);
        // 兜底：万一将来又写长标签，用 fit_text 截断（"在村里逛逛" 就曾撑出按钮边框）
        let label = super::run::fit_text(ui, labels[i], fs, bw2 - 4.0);
        let lw = ui.text_w(&label, fs);
        ui.text(&label, bx + (bw2 - lw) * 0.5, by + bh2 * 0.62, fs, theme::paper());
    }
    // 命中：优先级 = 点到的第一个（未命中时返回 None）
    if let Some(p) = super::run::click_point() {
        // 命中：把结果**原样**交回调用方。
        // 这里曾经有一句占位：`if hitv == Board { ui.toast("数据层在建"); hitv = None }` ——
        // 排行榜面板接线时忘了删，于是"排行榜"按钮永远只弹一句话、面板永远不开
        // （2026-12-13 真机 + 注入双重确认）。**加功能时务必回头搜一遍旧占位。**
        hitv = hit(lay, (p.x, p.y));
    }
    hitv
}

/// 鼠标/手指是否悬停在该按钮上（桌面给个高亮；触屏没有悬停就恒 false）
fn run_hot(x: f32, y: f32, w: f32, h: f32) -> bool {
    let (mx, my) = mouse_position();
    mx >= x && mx <= x + w && my >= y && my <= y + h && is_mouse_button_down(MouseButton::Left)
}

#[cfg(test)]
mod lobby_tests {
    use super::*;

    /// 面板与所有子块都在屏幕内、且互不重叠（竖屏/横屏/大屏都验）
    #[test]
    fn lobby_layout_stays_inside_and_does_not_overlap() {
        for (sw, sh, s) in [
            (414.0f32, 896.0f32, 0.6f32),
            (896.0, 414.0, 0.6),
            (1440.0, 3200.0, 2.0),
            (360.0, 640.0, 0.6),
        ] {
            let l = layout(sw, sh, s);
            let (x, y, w, h) = l.panel;
            assert!(x >= 0.0 && y >= 0.0, "面板出界（左下）");
            assert!(x + w <= sw + 1e-3 && y + h <= sh + 1e-3, "面板出界（右上）");
            for (nm, b) in [
                ("portrait", l.portrait),
                ("stats", l.stats),
                ("gear", l.gear),
            ] {
                assert!(b.0 >= x - 1e-3 && b.1 >= y - 1e-3, "{nm} 越出面板左上");
                assert!(b.0 + b.2 <= x + w + 1e-3 && b.1 + b.3 <= y + h + 1e-3, "{nm} 越出面板右下");
            }
            // 左栏 / 人物 / 右栏 横向不重叠
            assert!(l.stats.0 + l.stats.2 <= l.portrait.0 + 1e-3, "左栏压到人物");
            assert!(l.portrait.0 + l.portrait.2 <= l.gear.0 + 1e-3, "人物压到右栏");
            // 六个按钮互不重叠且都在面板内
            for i in 0..6 {
                let b = l.buttons[i];
                assert!(b.2 >= 40.0, "按钮太窄（{}）", b.2);
                assert!(b.0 >= x - 1e-3 && b.0 + b.2 <= x + w + 1e-3, "按钮 {i} 越界");
                for j in (i + 1)..6 {
                    let c = l.buttons[j];
                    assert!(b.0 + b.2 <= c.0 + 1e-3, "按钮 {i} 与 {j} 重叠");
                }
            }
            // 按钮不压人物框
            assert!(l.buttons[0].1 >= l.portrait.1 + l.portrait.3 - 1e-3, "按钮压到人物框");
        }
    }

    /// 命中：五个按钮各自的中心点必须命中对应项；面板空白处 = None
    #[test]
    fn lobby_hit_maps_each_button_center() {
        let l = layout(414.0, 896.0, 0.6);
        let want = [
            LobbyHit::StartRun,
            LobbyHit::Bag,
            LobbyHit::Forge,
            LobbyHit::Board,
            LobbyHit::Skills,
            LobbyHit::Roam,
        ];
        for (i, b) in l.buttons.iter().enumerate() {
            let c = (b.0 + b.2 * 0.5, b.1 + b.3 * 0.5);
            assert_eq!(hit(&l, c), want[i], "第 {i} 个按钮中心应命中 {want:?}");
        }
        // 面板正中最上方（标题区）不该命中任何按钮
        let top_center = (l.panel.0 + l.panel.2 * 0.5, l.panel.1 + 20.0);
        assert_eq!(hit(&l, top_center), LobbyHit::None);
    }
}

// ---------------------------------------------------------------- 排行榜面板

/// 排行榜面板几何（**纯函数**）：居中板 + 顶部关闭按钮。
pub struct BoardLayout {
    pub panel: (f32, f32, f32, f32),
    pub close: (f32, f32, f32, f32),
    /// 两个页签按钮：(本机, 全区)
    pub tabs: [(f32, f32, f32, f32); 2],
    /// 全区页签里的 8 个关卡切换按钮（第 i 个 = 第 i+1 关）
    pub levels: [(f32, f32, f32, f32); crate::game::levels::LEVEL_COUNT],
    /// 表头（"第 N 关 · 全区 X 条"）的 y —— **单独一行**，不许与关卡按钮重叠
    pub header_top: f32,
    /// 列表起点（表头下面）
    pub list_top: f32,
    /// 行高（行数由数据决定）
    pub row_h: f32,
    /// 第一行的 y
    pub rows_top: f32,
}

pub fn board_layout(sw: f32, sh: f32, s: f32) -> BoardLayout {
    let w = (sw.min(sh) * 0.92).min(640.0 * s).min(sw - 16.0);
    let h = (sh * 0.72).min(700.0 * s).min(sh - 16.0);
    let (x, y) = ((sw - w) * 0.5, (sh - h) * 0.5);
    let b = (34.0 * s).max(30.0);
    let tw = (58.0 * s).max(52.0);
    let th = (22.0 * s).max(20.0);

    let close = (x + w - b - 6.0 * s.max(0.9), y + 6.0 * s.max(0.9), b, b);
    let tabs = [
        (x + 12.0 * s, y + 8.0 * s, tw, th),
        (x + 12.0 * s + tw + 6.0 * s, y + 8.0 * s, tw, th),
    ];

    // **一条纪律（今晚被咬两次）**：带 `max()` 下限的尺寸，位置必须从它的**真实底部/边缘**
    // 推，不能另写按比例估的常数。这里关卡按钮要同时躲开「页签下沿」和「关闭按钮下沿」，
    // 横向还要停在关闭按钮左边 —— 全部由尺寸算出来。
    let ly = (tabs[0].1 + tabs[0].3).max(close.1 + close.3) + 6.0 * s;
    let lh = (20.0 * s).max(18.0);
    let gap = 4.0 * s;
    let avail = (close.0 - 6.0 * s) - (x + 12.0 * s);   // 横向可用的宽度（到关闭按钮左侧）
    let n_lv = crate::game::levels::LEVEL_COUNT as f32;
    let lw = ((avail - gap * (n_lv - 1.0)) / n_lv).max(22.0);
    let mut levels = [(0.0f32, 0.0f32, 0.0f32, 0.0f32); crate::game::levels::LEVEL_COUNT];
    for (i, sl) in levels.iter_mut().enumerate() {
        *sl = (x + 12.0 * s + (lw + gap) * i as f32, ly, lw, lh);
    }
    // 表头单独一行（原先是 `rows_top - 6s`，被关卡按钮那一行盖住 —— 截图抓到的）
    let header_top = ly + lh + 6.0 * s;
    let list_top = header_top + (18.0 * s).max(16.0);

    BoardLayout {
        panel: (x, y, w, h),
        close,
        tabs,
        levels,
        row_h: (18.0 * s).max(16.0),
        rows_top: list_top,
        header_top,
        list_top,
    }
}

/// 画排行榜。返回值：`None` = 继续开着；`Some(())` = 请求关闭；
/// `Some(tab)` 用 `BoardHit` 表达（页签切换 vs 关闭）。
#[derive(Debug)]
pub(super) enum BoardHit {
    None,
    Close,
    Tab(u8),
    /// 全区页签里点了「第 N 关」
    Level(u8),
}

/// 点在哪：页签 or 关闭 or 面板内
pub(super) fn board_hit(lay: &BoardLayout, p: (f32, f32)) -> BoardHit {
    for (i, t) in lay.tabs.iter().enumerate() {
        if p.0 >= t.0 && p.0 <= t.0 + t.2 && p.1 >= t.1 && p.1 <= t.1 + t.3 {
            return BoardHit::Tab(i as u8);
        }
    }
    for (i, b) in lay.levels.iter().enumerate() {
        if p.0 >= b.0 && p.0 <= b.0 + b.2 && p.1 >= b.1 && p.1 <= b.1 + b.3 {
            return BoardHit::Level(i as u8 + 1);
        }
    }
    let (bx, by, bw, bh) = lay.close;
    let (x, y, w, h) = lay.panel;
    let in_close = p.0 >= bx && p.0 <= bx + bw && p.1 >= by && p.1 <= by + bh;
    let in_panel = p.0 >= x && p.0 <= x + w && p.1 >= y && p.1 <= y + h;
    if in_close || !in_panel {
        BoardHit::Close
    } else {
        BoardHit::None
    }
}

/// 画排行榜（`tab`: 0=本机 1=全区；`remote`: 已取到的全区榜 TSV 文本）。
pub(super) fn draw_board(
    ui: &mut Ui,
    g: &Game,
    lay: &BoardLayout,
    tab: u8,
    level: u8,
    remote: &str,
) -> BoardHit {
    let s = ui.s();
    let (sw, sh) = (screen_width(), screen_height());
    let (x, y, w, h) = lay.panel;
    draw_rectangle(0.0, 0.0, sw, sh, Color::new(0.02, 0.02, 0.05, 0.88));
    widgets::pixel_frame(x, y, w, h, theme::night(), theme::gold_dark(), 2.0 * s);
    widgets::corner_marks(x, y, w, h, theme::gold(), 16.0 * s);

    // 标题居中在**页签右侧剩余空间**里（整面板居中会压到页签上 —— 截图抓到的）
    let title = if tab == 1 { "排行榜 · 全区" } else { "排行榜 · 本机" };
    let (t0x, t0y, _t0w, t0h) = lay.tabs[1];
    let span_l = t0x + _t0w + 8.0 * s;
    let span_r = lay.close.0 - 6.0 * s;
    let tfs = (14.0 * s).max(12.0);
    let mut tw = ui.text_w(title, tfs);
    if span_r - span_l < tw && tw > 0.0 {
        // 太窄就缩字，别压页签也别压关闭按钮
        let k = ((span_r - span_l) / tw).clamp(0.6, 1.0);
        let f2 = (tfs * k).max(9.0);
        let tw2 = ui.text_w(title, f2);
        ui.text(title, span_l + ((span_r - span_l) - tw2).max(0.0) * 0.5, t0y + t0h * 0.72, f2, theme::gold());
        tw = tw2;
        let _ = tw;
    } else {
        ui.text(title, span_l + ((span_r - span_l) - tw).max(0.0) * 0.5, t0y + t0h * 0.72, tfs, theme::gold());
    }

    // 两个页签（选中态金边）
    for (i, label) in ["本机", "全区"].iter().enumerate() {
        let (tx, ty, tw2, th2) = lay.tabs[i];
        let on = i as u8 == tab;
        widgets::pixel_frame(
            tx,
            ty,
            tw2,
            th2,
            if on { theme::gold_dark() } else { theme::night() },
            if on { theme::gold() } else { theme::ink() },
            1.2 * s,
        );
        let fs = (10.0 * s).max(10.0);
        let lw = ui.text_w(label, fs);
        ui.text(label, tx + (tw2 - lw) * 0.5, ty + th2 * 0.7, fs, theme::paper());
    }

    // 全区页签：8 个关卡切换按钮（高亮当前查看的那一关）
    if tab == 1 {
        for (i, b) in lay.levels.iter().enumerate() {
            let lv = i as u8 + 1;
            let on = lv == level;
            widgets::pixel_frame(
                b.0,
                b.1,
                b.2,
                b.3,
                if on { theme::gold_dark() } else { theme::night() },
                if on { theme::gold() } else { theme::ink() },
                1.0 * s,
            );
            let label = format!("{lv}");
            let fs = (10.0 * s).max(10.0);
            let lw2 = ui.text_w(&label, fs);
            ui.text(&label, b.0 + (b.2 - lw2) * 0.5, b.1 + b.3 * 0.72, fs, theme::paper());
        }
    }

    let max_rows = (((y + h - 18.0 * s) - lay.rows_top) / lay.row_h) as usize;
    if tab == 1 {
        // 全区：服务端 TSV → `board::parse_tsv`（纯函数，坏行自动跳过）
        let rows = crate::game::board::parse_tsv(remote);
        let head = if rows.is_empty() {
            "暂无全区数据（没人上榜或网络不通）".to_string()
        } else {
            format!("第 {level} 关 · 全区 {} 条", rows.len())
        };
        ui.text(&head, x + 12.0 * s, lay.header_top + 12.0 * s, 10.0 * s, theme::paper_dim());
        for (i, r) in rows.iter().take(max_rows).enumerate() {
            let ry = lay.rows_top + lay.row_h * (i as f32 + 1.0);
            let line = crate::game::board::format_line(
                i,
                &crate::game::board::BoardEntry::new(
                    level,
                    r.stars,
                    r.run_t,
                    r.kills,
                    r.combo,
                ),
            );
            // 名字放在最前面（服务端给的是角色名）
            let shown = format!("{}. {} {}", i + 1, r.name, &line[line.find(". ").map(|p| p + 2).unwrap_or(0)..]);
            let col = if i == 0 { theme::gold() } else { theme::paper_dim() };
            ui.text(&shown, x + 14.0 * s, ry, 10.0 * s, col);
            if i + 1 < max_rows {
                draw_rectangle(x + 12.0 * s, ry + 4.0 * s, w - 24.0 * s, 1.0, Color::new(0.3, 0.28, 0.24, 0.5));
            }
        }
    } else {
        let (tot, fastest, kills) = crate::game::board::summarize(&g.board);
        let head = if g.board.is_empty() {
            "还没有战绩 —— 去打一关".to_string()
        } else {
            format!("共 {} 条 · 总星 {tot} · 最快 {} · 总击杀 {kills}", g.board.len(), fmt_t(fastest))
        };
        ui.text(&head, x + 12.0 * s, lay.header_top + 12.0 * s, 10.0 * s, theme::paper_dim());

        let ranked = crate::game::board::rank(&g.board);
        for (i, e) in ranked.iter().take(max_rows).enumerate() {
            let ry = lay.rows_top + lay.row_h * (i as f32 + 1.0);
            let line = crate::game::board::format_line(i, e);
            let col = if i == 0 { theme::gold() } else { theme::paper_dim() };
            ui.text(&line, x + 14.0 * s, ry, 10.0 * s, col);
            if i + 1 < max_rows {
                draw_rectangle(x + 12.0 * s, ry + 4.0 * s, w - 24.0 * s, 1.0, Color::new(0.3, 0.28, 0.24, 0.5));
            }
        }
    }

    // 关闭按钮
    let (bx, by, bw, bh) = lay.close;
    widgets::pixel_frame(bx, by, bw, bh, theme::night(), theme::blood(), 1.5 * s);
    let xs = 14.0 * s;
    let (cx, cy) = (bx + bw * 0.5, by + bh * 0.5);
    draw_line(cx - xs * 0.5, cy - xs * 0.5, cx + xs * 0.5, cy + xs * 0.5, 2.0 * s, theme::paper());
    draw_line(cx - xs * 0.5, cy + xs * 0.5, cx + xs * 0.5, cy - xs * 0.5, 2.0 * s, theme::paper());

    if let Some(p) = super::run::click_point() {
        return board_hit(lay, (p.x, p.y));
    }
    BoardHit::None
}

/// `mm:ss`（0 或非有限 → `--:--`）
fn fmt_t(t: f32) -> String {
    if !(t > 0.0) || !t.is_finite() {
        return "--:--".to_string();
    }
    let sec = t.round() as u32;
    format!("{:02}:{:02}", sec / 60, sec % 60)
}

#[cfg(test)]
mod board_panel_tests {
    use super::*;

    /// 面板/关闭按钮都在屏内，按钮 ≥30px，行区在面板内
    #[test]
    fn board_layout_inside_and_clickable() {
        for (sw, sh, s) in [(414.0f32, 896.0f32, 0.6f32), (896.0, 414.0, 0.6), (1440.0, 3200.0, 2.0)] {
            let l = board_layout(sw, sh, s);
            let (x, y, w, h) = l.panel;
            assert!(x >= 0.0 && y >= 0.0 && x + w <= sw + 1e-3 && y + h <= sh + 1e-3, "面板出界");
            let (bx, by, bw, bh) = l.close;
            assert!(bw >= 30.0 && bh >= 30.0, "关闭按钮太小");
            assert!(bx >= x && by >= y && bx + bw <= x + w && by + bh <= y + h, "关闭按钮越出面板");
            assert!(l.rows_top > y && l.rows_top < y + h, "行区起点必须在面板内");
            assert!(l.row_h >= 16.0, "行高太小，手机读不了");
        }
    }

    /// 时间格式：0 / 负数 / NaN 一律 `--:--`，正常值 `mm:ss`
    #[test]
    fn fmt_time_is_readable() {
        assert_eq!(fmt_t(0.0), "--:--");
        assert_eq!(fmt_t(-3.0), "--:--");
        assert_eq!(fmt_t(f32::NAN), "--:--");
        assert_eq!(fmt_t(72.4), "01:12");
        assert_eq!(fmt_t(9.0), "00:09");
    }
}

#[cfg(test)]
mod hero_grid_tests {
    use super::*;

    /// 网格必须是"能画出来的小人"：每行等宽、只用合法字符、填充格足够多、且不越出边框
    #[test]
    fn hero_grid_is_well_formed() {
        let grid = hero_grid();
        let w = grid[0].len();
        assert!(w >= 8, "12 格宽是下限，实际 {w}");
        let allowed = ['H', 'C', 'A', 'B', 'W', 'E', '.'];
        let mut filled = 0;
        for (j, row) in grid.iter().enumerate() {
            assert_eq!(row.len(), w, "第 {j} 行宽度 {} ≠ {w}", row.len());
            for ch in row.chars() {
                assert!(allowed.contains(&ch), "第 {j} 行出现非法字符 {ch:?}");
                if ch != '.' {
                    filled += 1;
                }
            }
        }
        assert!(filled >= 60, "填充格只有 {filled}，画出来会是残废小人");
        // 必须有**两只眼睛**（眨眼动画靠它；少一只/三只都不对）
        let eyes: usize = grid.iter().map(|r| r.chars().filter(|c| *c == 'E').count()).sum();
        assert_eq!(eyes, 2, "眼睛数应为 2，实际 {eyes}");
        // 头在最上面、脚在最下面（别把小人画倒）
        assert!(grid[0].contains('H'), "第一行应是头");
        assert!(grid[grid.len() - 1].contains('B') || grid[grid.len() - 1].contains('W'), "最后一行应是脚/武器");
    }

    /// 提示文案：手机版不能提 Esc（手机没有那个键），桌面版要有
    #[test]
    fn hint_text_matches_platform() {
        assert!(!hint_text(true).contains("Esc"), "手机版不该提 Esc：{}", hint_text(true));
        assert!(hint_text(true).contains("自动回大厅"), "手机版要告诉玩家怎么回大厅");
        assert!(hint_text(false).contains("Esc"), "桌面版该提 Esc");
        // 都别为空、都提到"暂停"（这是这次改动的核心承诺）
        for t in [hint_text(true), hint_text(false)] {
            assert!(!t.is_empty());
            assert!(t.contains("暂停"), "提示里该说明面板会暂停世界：{t}");
        }
    }

    /// 进度文案：没全通给"下一关"，全通给"全通"；数字必须来自入参（不写死）
    #[test]
    fn progress_text_has_two_shapes() {
        let t = progress_text(3, 7, 4, "风蚀沙原");
        assert!(t.contains("已通 3/9"), "实际：{t}");
        assert!(t.contains("总星 7"), "实际：{t}");
        assert!(t.contains("风蚀沙原"), "实际：{t}");
        let all = progress_text(9, 27, 9, "灯下深渊");
        assert!(all.contains("全通"), "实际：{all}");
        assert!(all.contains("总星 27"), "实际：{all}");
        assert!(!all.contains("下一关"), "全通后不该再说下一关：{all}");
    }

    /// 六个职业的颜色两两不同（同一个颜色就分不出职业）
    #[test]
    fn class_colors_are_distinct() {
        let mut seen: Vec<[f32; 4]> = Vec::new();
        for i in 0..6u32 {
            let (c, _a) = class_colors(i);
            let arr = [c.r, c.g, c.b, c.a];
            assert!(!seen.contains(&arr), "第 {i} 个职业的衣服色与前几个重复");
            seen.push(arr);
        }
    }
}

#[cfg(test)]
mod board_level_chips_tests {
    use super::*;

    /// 装饰性/功能性控件之间不许压：关闭按钮 vs 页签 vs 关卡按钮 vs 列表
    #[test]
    fn board_widgets_do_not_overlap_each_other() {
        for (sw, sh, s) in [(414.0f32, 896.0f32, 0.6f32), (896.0, 414.0, 0.6), (360.0, 640.0, 0.6)] {
            let l = board_layout(sw, sh, s);
            let close = l.close;
            let hit = |a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)| {
                a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3
            };
            for (i, t) in l.tabs.iter().enumerate() {
                assert!(!hit(*t, close), "{sw}x{sh} 页签 {i} 压住了关闭按钮");
            }
            for (i, b) in l.levels.iter().enumerate() {
                assert!(!hit(*b, close), "{sw}x{sh} 关卡按钮 {i} 压住了关闭按钮");
                for (j, t) in l.tabs.iter().enumerate() {
                    assert!(!hit(*b, *t), "{sw}x{sh} 关卡按钮 {i} 压住了页签 {j}");
                }
            }
            // 列表第一行不能压关卡按钮（这条是之前抓到的真 bug 的回归防线）
            let first_row = (l.panel.0 + 12.0 * s, l.rows_top, l.panel.2 - 24.0 * s, l.row_h);
            for (i, b) in l.levels.iter().enumerate() {
                assert!(!hit(first_row, *b), "{sw}x{sh} 列表第一行压住了关卡按钮 {i}");
            }
        }
    }

    /// 8 个关卡按钮：都在面板内、互不重叠、够大好点，且命中返回正确关卡号
    #[test]
    fn board_level_chips_are_usable() {
        for (sw, sh, s) in [(414.0f32, 896.0f32, 0.6f32), (896.0, 414.0, 0.6), (1280.0, 813.0, 1.0)] {
            let l = board_layout(sw, sh, s);
            let (x, y, w, h) = l.panel;
            for (i, b) in l.levels.iter().enumerate() {
                assert!(b.2 >= 22.0 && b.3 >= 18.0, "{sw}x{sh} 关卡按钮 {i} 太小（{}×{}）", b.2, b.3);
                assert!(b.0 >= x - 1e-3 && b.0 + b.2 <= x + w + 1e-3, "关卡按钮 {i} 横向越界");
                assert!(b.1 >= y && b.1 + b.3 <= y + h, "关卡按钮 {i} 纵向越界");
                for j in (i + 1)..8 {
                    let c = l.levels[j];
                    assert!(b.0 + b.2 <= c.0 + 1e-3, "关卡按钮 {i} 与 {j} 重叠");
                }
                // 中心命中 → 第 i+1 关
                let mid = (b.0 + b.2 * 0.5, b.1 + b.3 * 0.5);
                match board_hit(&l, mid) {
                    BoardHit::Level(lv) => assert_eq!(lv, i as u8 + 1, "第 {i} 个按钮应命中第 {} 关", i + 1),
                    other => panic!("关卡按钮 {i} 命中了别的：{other:?}"),
                }
            }
            // 列表起点必须在关卡按钮下面（别压住）
            assert!(l.list_top > l.levels[0].1 + l.levels[0].3, "列表起点压到关卡按钮");
        }
    }
}

#[cfg(test)]
mod playtime_fmt_tests {
    use super::fmt_playtime;

    #[test]
    fn playtime_formats_under_and_over_an_hour() {
        assert_eq!(fmt_playtime(0.0), "0:00");
        assert_eq!(fmt_playtime(7.9), "0:07");
        assert_eq!(fmt_playtime(754.0), "12:34");
        assert_eq!(fmt_playtime(3723.0), "1:02:03");
        assert_eq!(fmt_playtime(-5.0), "0:00", "负数/脏值不 panic");
        assert_eq!(fmt_playtime(f32::NAN), "0:00");
    }
}
