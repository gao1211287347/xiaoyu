//! 背包面板 —— `UiCmd::ToggleInventory` 真正的落点。
//!
//! 只读 `&Game`：所有"改游戏状态"的动作照旧经 [`UiCmd`] 返回
//! （`EquipBag(idx)` = 穿上背包第 idx 件，`UnequipSlot(slot)` = 卸下某槽），
//! 由 `main::apply_cmd` 调到 `Game::equip_from_bag` / `Game::unequip`。
//! UI 自己一件装备都不搬 —— 这样"点一下到底改了没有"只有一条路径可查。
//!
//! 版面自上而下：
//!   · 三个已装备槽（点一下卸下回背包；行内带名字 + 品质色，空槽写 `-`）；
//!   · **格子网格** 5 列 × 3 行（一页 15 格）：品质色边框 + 几何图标 + 品质首字；
//!   · 细滚动条 + `‹ ›` 两枚箭头（一页装不下才有内容，点一下翻一屏 15 格）；
//!   · 选中格详情（固定 4 行：名字 / 品质·类型·强度 / 词条≤2 / 一句简介）；
//!   · 页脚提示。
//!
//! 交互：点格子 = **选中**（不发指令）；**再点同一格**才发 `UiCmd::EquipBag(idx)`。
//! "看"和"穿"分成两下：触屏上点不准，一碰就穿会把背包变成赌博。
//!
//! 几何全部由 [`layout`] 这个**纯函数**算出来，格子矩形由 [`cell_rects`]
//! 同样纯算 —— 所以单测能直接喂 `(414, 896, 0.5)` 验证
//! "15 格不重叠、都在面板里""详情区在网格下面""面板不压底部摇杆/技能键"，
//! 不需要窗口、不需要 GPU。

use macroquad::prelude::*;

use super::run::{click_point, fit_text, ptext, pwid};
use super::theme;
use super::widgets;
use super::{Ui, UiCmd};
use crate::game::{Game, Item, ItemKind};

/// 背包上限（第 20 件起不再入包；与 `Game::bag_cap` 同一口径）
pub const MAX_ROWS: usize = 20;

/// 格子列数
pub const COLS: usize = 5;
/// 格子行数（一页最多 3 行）
pub const GRID_ROWS: usize = 3;
/// 一页格数 = 翻页步长 = 15
pub const PAGE_CELLS: usize = COLS * GRID_ROWS;

/// 面板下方永久留空：技能栏顶边在 `sh - cell - 22s ≈ sh - 39`，
/// 再留 8px 余量 ⇒ 面板底边绝不越过 `sh - 47`。**这条是"不遮挡技能键"的硬约束。**
const BOTTOM_RESERVE: f32 = 47.0;
/// 面板顶边最小空隙（让暗角/状态栏露出来）
const TOP_MIN: f32 = 26.0;
/// 面板内左右留白（× ps）
const PAD: f32 = 10.0;
/// 格间距（× ps）
const GAP: f32 = 6.0;

/// 面板几何（ps 单位制，`ps = s.max(0.95)` 与属性面板/结算面板同一口径）
#[derive(Clone, Copy, Debug)]
pub struct BagLayout {
    /// 「整理」按钮矩形（fit 在标题行右端；几何唯一真源，绘制与命中都用它）
    pub sort_btn: (f32, f32, f32, f32),
    /// 面板矩形 (x, y, w, h)
    pub rect: (f32, f32, f32, f32),
    /// 面板内的尺寸/字号缩放（横屏放不下时会被 `layout` 等比压小）
    pub ps: f32,
    /// 三个装备槽：第一行顶（相对面板 y） / 行高
    pub slot_y: f32,
    pub slot_h: f32,
    /// 网格：第一行顶（相对面板 y） / 左右留白 / 格间距 / 边长 / 三行总高
    pub list_y: f32,
    pub pad: f32,
    pub gap: f32,
    pub cell: f32,
    pub grid_h: f32,
    /// 滚动条带（相对面板 y） + 带高（= 命中高度，视觉上的细条在带里居中）
    pub scroll_y: f32,
    pub scroll_h: f32,
    /// 详情区（相对面板 y） + 固定 4 行的高度
    pub detail_y: f32,
    pub detail_h: f32,
    /// 每页格数 / 总页数
    pub n_vis: usize,
    pub pages: usize,
}

impl BagLayout {
    /// 网格右边（相对面板 x）
    pub fn grid_right(&self) -> f32 {
        self.pad + self.cell * COLS as f32 + self.gap * (COLS - 1) as f32
    }
}

/// 某一页的 15 个格子矩形（**纯函数**，绝对坐标；`page` = `first` 下标）。
///
/// 第 k 格 = `page + k`（列 = k%5，行 = k/5），越界的格子照样返回矩形 ——
/// 空背包也要画格子，所以"有没有东西"由调用方 `Game::player.items.get()` 决定。
pub fn cell_rects(lay: &BagLayout, page: usize) -> [(f32, f32, f32, f32); PAGE_CELLS] {
    let _ = page; // 矩形与页码无关（同一屏都是这 15 格），参数只为读起来清楚
    let (x, y, _pw, _ph) = lay.rect;
    let mut out = [(0.0, 0.0, 0.0, 0.0); PAGE_CELLS];
    for (k, slot) in out.iter_mut().enumerate() {
        let col = (k % COLS) as f32;
        let row = (k / COLS) as f32;
        *slot = (
            x + lay.pad + col * (lay.cell + lay.gap),
            y + lay.list_y + row * (lay.cell + lay.gap),
            lay.cell,
            lay.cell,
        );
    }
    out
}

/// 一份 ps 下的整套几何（不含"放不下就缩"的循环，那是 [`layout`] 的事）
fn layout_at(sw: f32, sh: f32, ps: f32, n_items: usize) -> BagLayout {
    let pw = (340.0 * ps).min((sw - 24.0).max(160.0));
    let pad = PAD * ps;
    let gap = GAP * ps;
    let inner = (pw - pad * 2.0).max(48.0);
    // 格子边长由面板宽度定：`(rw - 4*gap) / 5`
    let cell = ((inner - gap * (COLS - 1) as f32) / COLS as f32).max(12.0);

    let slot_y = 40.0 * ps;
    let slot_h = 24.0 * ps;
    let list_y = slot_y + slot_h * 3.0 + 6.0 * ps;
    let grid_h = cell * GRID_ROWS as f32 + gap * (GRID_ROWS - 1) as f32;
    let scroll_y = list_y + grid_h + 6.0 * ps;
    let scroll_h = 18.0 * ps;
    let detail_y = scroll_y + scroll_h + 4.0 * ps;
    let detail_h = 13.0 * ps * 4.0 + 9.0 * ps;
    let foot_h = 22.0 * ps;

    let avail_h = (sh - TOP_MIN - BOTTOM_RESERVE).max(120.0);
    let ph = (detail_y + detail_h + foot_h).min(avail_h);
    let ymax = (sh - BOTTOM_RESERVE - ph).max(TOP_MIN);
    let y = ((sh - ph) * 0.5).clamp(TOP_MIN, ymax);
    let x = (sw - pw) * 0.5;

    let pages = if n_items == 0 {
        1
    } else {
        (n_items + PAGE_CELLS - 1) / PAGE_CELLS
    };
    // 「整理」按钮：标题行右端，尺寸由"文字宽 + 内边距"推出来（不写死常数）
    // 「整理」按钮放在**详情区右下角**：标题行右端太窄、又贴着面板边缘（试过，几乎看不见）。
    let sort_bw = (48.0 * ps).max(46.0);
    let sort_bh = (18.0 * ps).max(18.0);
    let sort_btn = (
        x + pw - sort_bw - pad,
        y + detail_y + detail_h - sort_bh - 4.0 * ps,
        sort_bw,
        sort_bh,
    );

    BagLayout {
        sort_btn,
        rect: (x, y, pw, ph),
        ps,
        slot_y,
        slot_h,
        list_y,
        pad,
        gap,
        cell,
        grid_h,
        scroll_y,
        scroll_h,
        detail_y,
        detail_h,
        n_vis: PAGE_CELLS,
        pages: pages.max(1),
    }
}

/// 背包面板几何（纯函数：只依赖屏幕尺寸、UI 缩放、条目数）。
///
/// 先按 `ps = s.max(0.95)` 排一遍；横屏 896×414 那种高度装不下一整页网格时，
/// **等比压小 ps**（最多压到 0.6 倍）而不是砍行数 —— 15 格一页的步长因此
/// 在任何屏幕上都一样，翻页逻辑只有一条。
pub fn layout(sw: f32, sh: f32, s: f32, n_items: usize) -> BagLayout {
    let base = s.max(0.95);
    let avail_h = (sh - TOP_MIN - BOTTOM_RESERVE).max(120.0);
    let mut ps = base;
    let mut lay = layout_at(sw, sh, ps, n_items);
    let mut guard = 0;
    while lay.rect.3 >= avail_h - 0.5 && ps > base * 0.6 && guard < 24 {
        ps = (ps * 0.94).max(base * 0.6);
        lay = layout_at(sw, sh, ps, n_items);
        guard += 1;
    }
    lay
}

// ─────────────────────── 文案（全部写在本文件里） ───────────────────────

/// 与**当前同部位装备**的强度对比（**纯函数**，单测可喂）。
///
/// 用户 2026-12-11：「装备穿戴什么的都设计上」—— 光看"强度 42"没法决定要不要换，
/// 得给"换了差多少"。三种结果：
/// * 身上没有同部位 → `"（当前空着）"`
/// * 差不多（|差| < 1，取整后看不出来）→ `"持平"`
/// * 更高/更低 → `"↑ +8"` / `"↓ -5"`
fn compare_text(cur: Option<&Item>, cand: &Item) -> String {
    match cur {
        None => "（这一格当前空着，换了直接提升）".to_string(),
        Some(c) => {
            let d = cand.power - c.power;
            if d.abs() < 1.0 {
                "持平".to_string()
            } else if d > 0.0 {
                format!("↑ +{d:.0}")
            } else {
                format!("↓ {d:.0}")
            }
        }
    }
}

/// 词条摘要，**最多两条**：`攻击 +12 · 暴击 +3%`
fn affix_pair(it: &Item) -> String {
    let mut out = String::new();
    for a in it.affixes.iter().flatten().take(2) {
        if !out.is_empty() {
            out.push_str(" · ");
        }
        out.push_str(&a.text());
    }
    if out.is_empty() {
        "— 无词条".to_string()
    } else {
        out
    }
}

/// 一句简介：`Item` 没有 intro 字段，按**品质**给一句固定文案（每个品质一条，
/// 文案表就放在这里 —— 美术不用给字，后端也不用加字段）
fn flavor(quality: u8) -> &'static str {
    match quality {
        3 => "残碑上刻过它的名字，其余的字都被磨平了。",
        2 => "铁匠说这样的火候，他一辈子只见过两回。",
        1 => "有人为它换过一次配重，握上去正好顺手。",
        _ => "粗制的旧物，边角磨得发亮，还能再用一阵。",
    }
}

/// 品质首字（格子右上角那一个，不占画幅）
fn quality_mark(quality: u8) -> &'static str {
    match quality {
        3 => "史",
        2 => "传",
        1 => "稀",
        _ => "普",
    }
}

/// 图标：`art::` 里没有物品贴图、`Item` 也没有 `icon()`，所以复用
/// `widgets::skill_glyph` 那套**现成几何字形**（0 剑 / 1 火 / 2 盾 / 3 药 / 4 风纹）：
/// 武器→剑、护甲→盾、饰品→风纹。颜色取品质色。
fn glyph_kind(kind: ItemKind) -> u8 {
    match kind {
        ItemKind::Weapon => 0,
        ItemKind::Armor => 2,
        ItemKind::Trinket => 4,
    }
}

/// 右下角数量徽标。`Item` 没有堆叠字段（一件一格），所以恒为 1 ⇒ 徽标不画；
/// 留这个函数是为了"以后加了 stack 只需改这一处"。
fn stack_badge(_it: &Item) -> u16 {
    1
}

/// 空背包/未选中时详情区第一行的提示（单测也读它，保证"空背包不是只有三行字"）
fn empty_hint(bag_empty: bool) -> &'static str {
    if bag_empty {
        "背包是空的 · 打怪/开箱会掉装备"
    } else {
        "点一下格子看详情，再点同一格穿上"
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Hit {
    None,
    Slot(u8),
    /// 「整理」按钮（按类型→品质→强度排序，纯体验功能）
    Sort,
    Cell(usize),
    NextPage,
    PrevPage,
}

pub struct BagHud {
    /// 这一帧点了「整理」（由 `Ui` 取走）
    pub sort_req: bool,
    /// 面板是否展开（`ToggleInventory` 的翻转对象）
    open: bool,
    /// 本帧几何（`covers` / `zone_blocked` / 绘制共用同一份）
    rect: Option<(f32, f32, f32, f32)>,
    /// 当前页第一格对应的背包下标（恒为 15 的整数倍）
    first: usize,
    /// 选中的背包下标（**绝对下标**，跟着物品走，不跟格子走）
    sel: Option<usize>,
    /// 命中矩形
    slot_rects: [(f32, f32, f32, f32); 3],
    cell_rects: [(f32, f32, f32, f32); PAGE_CELLS],
    /// 本页有东西的格数（空格照样画框，只是不参与命中）
    cell_n: usize,
    /// 滚动条：轨道 / 左箭头 / 右箭头
    scroll_rect: Option<(f32, f32, f32, f32)>,
    prev_rect: Option<(f32, f32, f32, f32)>,
    next_rect: Option<(f32, f32, f32, f32)>,
}

impl Default for BagHud {
    fn default() -> Self {
        Self {
            open: false,
            sort_req: false,
            rect: None,
            first: 0,
            sel: None,
            slot_rects: [(0.0, 0.0, 0.0, 0.0); 3],
            cell_rects: [(0.0, 0.0, 0.0, 0.0); PAGE_CELLS],
            cell_n: 0,
            scroll_rect: None,
            prev_rect: None,
            next_rect: None,
        }
    }
}

impl BagHud {
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// 开/关（`UiCmd::ToggleInventory` 的唯一效果）
    pub fn toggle(&mut self) {
        self.open = !self.open;
        if !self.open {
            self.first = 0;
            self.sel = None;
        }
    }

    pub fn close(&mut self) {
        self.open = false;
        self.first = 0;
        self.sel = None;
    }

    /// 面板是否吃掉这个屏幕点。
    ///
    /// 判据与 `RunHud::covers` 同源（同一个 `open` + 同一份面板矩形）：
    /// `Ui::update_stick` 用它把"面板内的按下"从摇杆起手里排除掉 ——
    /// 这就是"点面板不顺带走路"。
    pub fn covers(&self, x: f32, y: f32) -> bool {
        match self.rect {
            Some((rx, ry, rw, rh)) => {
                self.open && x >= rx && x <= rx + rw && y >= ry && y <= ry + rh
            }
            None => false,
        }
    }

    /// DOM 摇杆热区该不该注销：与 [`BagHud::covers`] 同一份 `open` + 矩形。
    /// 竖屏面板会压到左下 46%×46% 的 `#stick-zone`，
    /// 不注销就是"点背包格顺带拖摇杆"。
    pub fn zone_blocked(&self, x: f32, y: f32, w: f32, h: f32) -> bool {
        if !self.open {
            return false;
        }
        match self.rect {
            Some((rx, ry, rw2, rh2)) => {
                !(x + w <= rx || x >= rx + rw2 || y + h <= ry || y >= ry + rh2)
            }
            // open 刚生效、几何还没算出来：保守挡住
            None => true,
        }
    }

    /// 算出本帧几何 + 命中矩形（纯计算，不画；输入与绘制共用）
    fn frames(&mut self, lay: &BagLayout, n_items: usize) {
        self.rect = Some(lay.rect);
        let (x, y, pw, _ph) = lay.rect;
        // 页码一律对齐到 15 的整数倍，再夹到最后一页
        let max_first = if n_items > PAGE_CELLS {
            ((n_items - 1) / PAGE_CELLS) * PAGE_CELLS
        } else {
            0
        };
        self.first = ((self.first / PAGE_CELLS) * PAGE_CELLS).min(max_first);
        // 选中的那件没了（穿走 / 背包变短）→ 选中自然失效
        if let Some(s) = self.sel {
            if s >= n_items {
                self.sel = None;
            }
        }
        // 三槽
        for (i, slot) in self.slot_rects.iter_mut().enumerate() {
            let ry = y + lay.slot_y + lay.slot_h * i as f32;
            *slot = (x + lay.pad, ry, pw - lay.pad * 2.0, lay.slot_h - 1.0);
        }
        // 15 个格子（空格也占位：空背包照样画网格）
        self.cell_rects = cell_rects(lay, self.first);
        self.cell_n = if self.open {
            n_items.saturating_sub(self.first).min(PAGE_CELLS)
        } else {
            0
        };
        // 滚动条：带子高 = 命中高度（视觉细条画在带子中间）
        let band_y = y + lay.scroll_y;
        let arrow_w = 20.0 * lay.ps;
        self.prev_rect = Some((x + lay.pad, band_y, arrow_w, lay.scroll_h));
        self.next_rect = Some((
            x + pw - lay.pad - arrow_w,
            band_y,
            arrow_w,
            lay.scroll_h,
        ));
        let track_x = x + lay.pad + arrow_w + 2.0 * lay.ps;
        let track_w = (pw - lay.pad * 2.0 - arrow_w * 2.0 - 4.0 * lay.ps).max(8.0);
        self.scroll_rect = Some((track_x, band_y, track_w, lay.scroll_h));
    }

    /// 命中什么（纯判定，单测直接喂坐标）。
    /// 面板外 → `Hit::None`（调用方负责"点外面关，且不吞这一下"）。
    fn hit(&self, lay: &BagLayout, p: Vec2, n_items: usize) -> Hit {
        if inside(lay.sort_btn, p) {
            return Hit::Sort;
        }
        for (i, r) in self.slot_rects.iter().enumerate() {
            if inside(*r, p) {
                return Hit::Slot(i as u8);
            }
        }
        for k in 0..self.cell_n {
            if inside(self.cell_rects[k], p) {
                let idx = self.first + k;
                if idx < n_items {
                    return Hit::Cell(idx);
                }
            }
        }
        // 一页装不下才有翻页：一页装得下时点条子什么都不发生
        let pages = if n_items == 0 {
            1
        } else {
            (n_items + PAGE_CELLS - 1) / PAGE_CELLS
        };
        if pages > 1 {
            if let Some(r) = self.prev_rect {
                if inside(r, p) {
                    return Hit::PrevPage;
                }
            }
            if let Some(r) = self.next_rect {
                if inside(r, p) {
                    return Hit::NextPage;
                }
            }
            if let Some(r) = self.scroll_rect {
                if inside(r, p) {
                    return Hit::NextPage;
                }
            }
        }
        Hit::None
    }

    /// 点格子的两条分支：第一次只**选中**（不发指令），
    /// 第二次点同一格才发 `EquipBag`。抽出来是为了单测能不造 `Game` 就验这条。
    fn tap_cell(&mut self, idx: usize, cmd: &mut UiCmd) {
        if self.sel == Some(idx) {
            *cmd = UiCmd::EquipBag(idx.min(u8::MAX as usize) as u8);
            // 穿上后这件离开背包，下标会串：选中先放下
            self.sel = None;
        } else {
            self.sel = Some(idx);
        }
    }

    /// 翻页（`dir > 0` 下一页 / `< 0` 上一页），到头回卷；`pages == 1` 时不动
    fn page(&mut self, dir: i32, lay: &BagLayout, n_items: usize) {
        if lay.pages <= 1 {
            return;
        }
        let max_first = lay.pages.saturating_sub(1) * PAGE_CELLS;
        if dir > 0 {
            self.first = if self.first + PAGE_CELLS > max_first {
                0
            } else {
                self.first + PAGE_CELLS
            };
        } else {
            self.first = if self.first < PAGE_CELLS {
                max_first
            } else {
                self.first - PAGE_CELLS
            };
        }
        self.frames(lay, n_items);
    }

    /// 每帧输入（开合 / 选中 / 穿上 / 卸下 / 翻页 / 点外面关）
    pub(super) fn input(&mut self, g: &Game, lay: &BagLayout, cmd: &mut UiCmd) {
        let n_items = g.player.items.len();
        self.frames(lay, n_items);
        if !self.open {
            return;
        }
        // Esc 关（键盘党）
        if is_key_pressed(KeyCode::Escape) {
            self.close();
            return;
        }
        // 滚轮：滚的是**格子区**（一次一屏 15 格，与箭头同一步长）
        let wheel = mouse_wheel().1;
        if wheel != 0.0 && lay.pages > 1 {
            let dir = if wheel < 0.0 { 1 } else { -1 };
            self.page(dir, lay, n_items);
        }
        let Some(p) = click_point() else { return };
        match self.hit(lay, p, n_items) {
            Hit::Slot(s) => {
                // 空槽也发命令：`Game::unequip` 返回 false，什么都不改（UI 不做第二套判定）
                *cmd = UiCmd::UnequipSlot(s);
                self.sel = None;
            }
            Hit::Cell(idx) => self.tap_cell(idx, cmd),
            Hit::Sort => {
                // 交给 main 去调 `Game::sort_bag`（UI 只有 &Game）
                self.sort_req = true;
                self.sel = None;
            }
            Hit::NextPage => self.page(1, lay, n_items),
            Hit::PrevPage => self.page(-1, lay, n_items),
            Hit::None => {
                if !self.covers(p.x, p.y) {
                    // 点面板外 → 关
                    self.close();
                } else {
                    // 点面板里的空白/空格 → 取消选中
                    self.sel = None;
                }
            }
        }
    }
}

#[inline]
fn inside(r: (f32, f32, f32, f32), p: Vec2) -> bool {
    p.x >= r.0 && p.x <= r.0 + r.2 && p.y >= r.1 && p.y <= r.1 + r.3
}

/// 空心的像素边框（格子的品质色描边用；`widgets::pixel_frame` 是带填充的，这里只要边）
fn border(x: f32, y: f32, w: f32, h: f32, t: f32, c: Color) {
    let t = t.max(1.0);
    draw_rectangle(x, y, w, t, c);
    draw_rectangle(x, y + h - t, w, t, c);
    draw_rectangle(x, y, t, h, c);
    draw_rectangle(x + w - t, y, t, h, c);
}

/// 一枚像素三角箭头（‹ › 用；字体是 GB2312 子集，别指望有现成字形）
fn arrow(r: (f32, f32, f32, f32), left: bool, c: Color) {
    let (x, y, w, h) = r;
    let cy = (y + h * 0.5).round();
    let d = (h * 0.30).max(3.0);
    if left {
        let tip = (x + w * 0.34).round();
        let base = (x + w * 0.68).round();
        draw_triangle(vec2(tip, cy), vec2(base, cy - d), vec2(base, cy + d), c);
    } else {
        let tip = (x + w * 0.66).round();
        let base = (x + w * 0.32).round();
        draw_triangle(vec2(tip, cy), vec2(base, cy - d), vec2(base, cy + d), c);
    }
}

/// 摇杆起手判据（**纯函数**，`Ui::update_stick` 用的就是它）。
///
/// 原来这条判据内联在 `update_stick` 里：左下 45%×45% 热区内、且没被模态面板吃掉。
/// 抽成纯函数是为了让单测能在没有窗口的情况下验证
/// "面板打开 → 面板内的点不生成摇杆"（见 `bag_panel_blocks_walk_click`）。
pub fn stick_start_allowed(
    p: Vec2,
    sw: f32,
    sh: f32,
    run: &super::run::RunHud,
    bag: &BagHud,
) -> bool {
    p.x < sw * 0.45 && p.y > sh * 0.45 && !run.covers(p.x, p.y) && !bag.covers(p.x, p.y)
}

// ─────────────────────────── 绘制 ───────────────────────────

/// 画面板（`ui` 只用来出字/量字；状态全在 `hud` 里）
pub fn draw(ui: &mut Ui, hud: &BagHud, g: &Game, lay: &BagLayout) {
    if !hud.open {
        return;
    }
    let ps = lay.ps;
    let s = ui.s();
    let (sw, sh) = (screen_width(), screen_height());
    let (x, y, pw, _ph) = lay.rect;
    let n_items = g.player.items.len();

    // 诊断（native only）：`XSJ_BAG_DBG=1` 时打一次本帧几何 —— 我算注入点击坐标、
    // 以及核对"15 格到底落在哪"用的。只打印，不参与绘制。
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::sync::atomic::{AtomicI64, Ordering};
        // 首帧 + 每次"选中项变了"各打一行（`i64::MIN` = 还没打过）
        static LAST: AtomicI64 = AtomicI64::new(i64::MIN);
        if std::env::var("XSJ_BAG_DBG").is_ok() {
            let cur = hud.sel.map(|i| i as i64).unwrap_or(-1);
            let prev = LAST.swap(cur, Ordering::Relaxed);
            let changed = prev == i64::MIN || prev != cur;
            if changed {
            let c0 = hud.cell_rects[0];
            let cl = hud.cell_rects[PAGE_CELLS - 1];
            println!(
                "[bag-grid] open={} n={} ps={:.3} cell={:.1} gap={:.1} panel=({:.1},{:.1},{:.1},{:.1}) first_cell=({:.1},{:.1}) last_cell=({:.1},{:.1}) detail_y={:.1} band_y={:.1} pages={} first={} sel={:?}",
                hud.open,
                n_items,
                ps,
                lay.cell,
                lay.gap,
                x,
                y,
                pw,
                lay.rect.3,
                c0.0 + c0.2 * 0.5,
                c0.1 + c0.3 * 0.5,
                cl.0 + cl.2 * 0.5,
                cl.1 + cl.3 * 0.5,
                y + lay.detail_y,
                y + lay.scroll_y,
                lay.pages,
                hud.first,
                hud.sel
            );
            }
        }
    }

    // 半透明遮罩：面板是模态，底下的血量/日志不该抢注意力
    draw_rectangle(0.0, 0.0, sw, sh, Color::new(0.03, 0.02, 0.05, 0.62));
    widgets::pixel_frame(x, y, pw, lay.rect.3, theme::night_solid(), theme::ink(), 2.0 * s);
    widgets::corner_marks(x, y, pw, lay.rect.3, theme::gold(), 12.0 * ps);

    // 标题
    let title = format!("背包 · {}/{}", n_items, MAX_ROWS);
    let tw = pwid(ui, &title, 15.0 * ps);
    ptext(ui, &title, x + (pw - tw) * 0.5, y + 20.0 * ps, 15.0 * ps, theme::gold());
    draw_line(
        x + 12.0 * ps,
        y + 30.0 * ps,
        x + pw - 12.0 * ps,
        y + 30.0 * ps,
        1.5 * ps,
        theme::gold_dark(),
    );

    // 「整理」按钮：几何来自 `lay.sort_btn`（纯函数算出来的，绘制与命中同一份）
    {
        let (bx, by, bw, bh) = lay.sort_btn;
        widgets::pixel_frame(bx, by, bw, bh, theme::night(), theme::gold_dark(), 1.2 * ps);
        let fs = (10.0 * ps).max(10.0);
        let lw = pwid(ui, "整理", fs);
        ptext(ui, "整理", bx + (bw - lw) * 0.5, by + bh - 5.0 * ps, fs, theme::paper());
    }

    // ── 硬币的装备槽（点 → 卸下），行内带名字 + 品质色
    let slots: [(&str, Option<&Item>); 3] = [
        ("武器", g.player.eq_weapon.as_ref()),
        ("护甲", g.player.eq_armor.as_ref()),
        ("饰品", g.player.eq_trinket.as_ref()),
    ];
    for (i, (label, item)) in slots.iter().enumerate() {
        let (rx, ry, rw, rh) = hud.slot_rects[i];
        draw_rectangle(rx, ry, rw, rh, theme::night_soft());
        // 左竖条：有东西才点亮（空槽一眼看出来）
        draw_rectangle(
            rx,
            ry,
            2.0 * ps,
            rh,
            if item.is_some() { theme::gold() } else { theme::night_solid() },
        );
        let ty = ry + rh * 0.5 + 4.0 * ps;
        ptext(ui, label, rx + 8.0 * ps, ty, 10.0 * ps, theme::paper_dim());
        match item {
            Some(it) => {
                let tail = if it.power > 0.0 {
                    format!("强度{:.0}", it.power)
                } else {
                    String::new()
                };
                let tail_w = pwid(ui, &tail, 9.0 * ps);
                let name_w = rw - 48.0 * ps - tail_w;
                let nm = fit_text(ui, &it.name, 10.0 * ps, name_w.max(20.0));
                ptext(ui, &nm, rx + 42.0 * ps, ty, 10.0 * ps, it.color());
                let q = format!("{} {}", it.quality_name(), tail);
                let qw = pwid(ui, &q, 9.0 * ps);
                ptext(ui, &q, rx + rw - qw - 6.0 * ps, ty, 9.0 * ps, it.color());
            }
            None => {
                ptext(ui, "-", rx + 42.0 * ps, ty, 10.0 * ps, theme::paper_dim());
            }
        }
    }
    // 已装备区下方的分隔线
    let sep_y = y + lay.list_y - 4.0 * ps;
    draw_line(x + 12.0 * ps, sep_y, x + pw - 12.0 * ps, sep_y, 1.0 * ps, theme::night_soft());

    // ── 格子网格：15 格全画（空格也画淡框 —— 空背包不再只是一行字）
    for k in 0..PAGE_CELLS {
        let (rx, ry, cw, ch) = hud.cell_rects[k];
        match g.player.items.get(hud.first + k) {
            None => {
                draw_rectangle(rx, ry, cw, ch, theme::night());
                border(rx, ry, cw, ch, 1.0 * ps, Color::new(1.0, 1.0, 1.0, 0.10));
            }
            Some(it) => {
                let c = it.color();
                draw_rectangle(rx, ry, cw, ch, theme::night_soft());
                draw_rectangle(
                    rx + 1.5 * ps,
                    ry + 1.5 * ps,
                    cw - 3.0 * ps,
                    ch - 3.0 * ps,
                    Color::new(c.r, c.g, c.b, 0.10),
                );
                // 图标：现成的像素几何字形（剑 / 盾 / 风纹），品质色
                widgets::skill_glyph(
                    glyph_kind(it.kind),
                    rx + cw * 0.16,
                    ry + ch * 0.14,
                    cw * 0.68,
                    c,
                );
                // 品质首字（普/稀/传/史）
                let q = quality_mark(it.quality);
                let qw = pwid(ui, q, 8.0 * ps);
                ptext(ui, q, rx + cw - qw - 4.0 * ps, ry + 10.0 * ps, 8.0 * ps, c);
                // 数量徽标（`Item` 无堆叠字段 ⇒ 现在恒不画）
                let n = stack_badge(it);
                if n > 1 {
                    let t = format!("{}", n);
                    let tw = pwid(ui, &t, 8.0 * ps);
                    ptext(ui, &t, rx + cw - tw - 4.0 * ps, ry + ch - 4.0 * ps, 8.0 * ps, theme::paper());
                }
                border(rx, ry, cw, ch, 1.5 * ps, c);
            }
        }
        if hud.sel == Some(hud.first + k) {
            // 选中：金色描边 + 四角短刻（在品质色边框之上）
            border(rx, ry, cw, ch, 2.5 * ps, theme::gold());
            let l = 6.0 * ps;
            draw_rectangle(rx - 1.0, ry - 1.0, l, 2.0 * ps, theme::paper());
            draw_rectangle(rx - 1.0, ry - 1.0, 2.0 * ps, l, theme::paper());
        }
    }

    // ── 滚动条（一页装不下才有内容；带子常驻，几何不跳）
    if lay.pages > 1 {
        if let Some((sx, sy, sw2, sh2)) = hud.scroll_rect {
            let bar_h = (sh2 * 0.36).max(4.0);
            let by = sy + (sh2 - bar_h) * 0.5;
            draw_rectangle(sx, by, sw2, bar_h, theme::night());
            let thumb = (sw2 * PAGE_CELLS as f32 / n_items.max(1) as f32)
                .max(22.0 * ps)
                .min(sw2);
            let pages = lay.pages.max(1);
            let cur = (hud.first / PAGE_CELLS).min(pages.saturating_sub(1));
            let denom = pages.saturating_sub(1).max(1) as f32;
            let tx = sx + (sw2 - thumb) * (cur as f32 / denom);
            draw_rectangle(tx, by, thumb, bar_h, theme::gold_dark());
        }
        if let Some(r) = hud.prev_rect {
            arrow(r, true, theme::gold());
        }
        if let Some(r) = hud.next_rect {
            arrow(r, false, theme::gold());
        }
    }

    // ── 选中格详情（固定 4 行高）
    let dx = x + lay.pad + 3.0 * ps;
    let dw = (pw - lay.pad * 2.0 - 6.0 * ps).max(40.0);
    draw_rectangle(
        x + lay.pad,
        y + lay.detail_y,
        pw - lay.pad * 2.0,
        lay.detail_h,
        theme::night(),
    );
    draw_rectangle(x + lay.pad, y + lay.detail_y, 2.0 * ps, lay.detail_h, theme::gold_dark());
    let line = 13.0 * ps;
    let top = y + lay.detail_y + 5.0 * ps;
    match hud.sel.and_then(|i| g.player.items.get(i).map(|it| (i, it))) {
        Some((_, it)) => {
            let nm = fit_text(ui, &it.name, 11.0 * ps, dw);
            ptext(ui, &nm, dx, top + line, 11.0 * ps, it.color());
            let sub = format!("{} · {} · 强度{:.0}", it.quality_name(), it.kind.label(), it.power);
            ptext(ui, &fit_text(ui, &sub, 9.0 * ps, dw), dx, top + line * 2.0, 9.0 * ps, theme::paper_dim());
            ptext(ui, &fit_text(ui, &affix_pair(it), 9.0 * ps, dw), dx, top + line * 3.0, 9.0 * ps, theme::paper());
            ptext(ui, &fit_text(ui, flavor(it.quality), 9.0 * ps, dw), dx, top + line * 4.0, 9.0 * ps, theme::gold_dark());
            // 第 5 行：与身上同部位装备的对比（决定"要不要换"就靠这一行）
            let cur = match it.kind {
                crate::game::ItemKind::Weapon => g.player.eq_weapon.as_ref(),
                crate::game::ItemKind::Armor => g.player.eq_armor.as_ref(),
                crate::game::ItemKind::Trinket => g.player.eq_trinket.as_ref(),
            };
            let cmp = compare_text(cur, it);
            let cmp_col = if cmp.starts_with('↑') || cmp.starts_with('（') {
                theme::mint()
            } else if cmp.starts_with('↓') {
                theme::blood()
            } else {
                theme::paper_dim()
            };
            ptext(ui, &fit_text(ui, &cmp, 9.0 * ps, dw), dx, top + line * 5.0, 9.0 * ps, cmp_col);
        }
        None => {
            let msg = empty_hint(n_items == 0);
            ptext(ui, &fit_text(ui, msg, 10.0 * ps, dw), dx, top + line, 10.0 * ps, theme::paper_dim());
            // 第二行给"这包里有几件什么货"，空包时就是第二句提示（不重复上一行）
            let sub = if n_items == 0 {
                "打怪、开箱、铁匠铺都会出货".to_string()
            } else {
                let mut q = [0usize; 4];
                for it in g.player.items.iter() {
                    q[(it.quality as usize).min(3)] += 1;
                }
                format!("普 {} · 稀 {} · 传 {} · 史 {}", q[0], q[1], q[2], q[3])
            };
            ptext(ui, &fit_text(ui, &sub, 9.0 * ps, dw), dx, top + line * 2.0, 9.0 * ps, theme::gold_dark());
        }
    }

    // ── 页脚
    let fy = y + lay.detail_y + lay.detail_h + 14.0 * ps;
    let page = hud.first / PAGE_CELLS + 1;
    let tip = if lay.pages > 1 {
        format!("滚轮/‹ › 翻页 · 第 {page}/{} 页 · 共 {n_items} 件", lay.pages)
    } else {
        "点一下选中 · 再点穿上 · 点装备槽卸下 · Esc 关".to_string()
    };
    let tw2 = pwid(ui, &tip, 9.0 * ps);
    ptext(ui, &tip, x + (pw - tw2) * 0.5, fy, 9.0 * ps, theme::gold_dark());
}

// ─────────────────────────── 单测 ───────────────────────────

#[cfg(test)]
mod tests {
    use super::super::run::RunHud;
    use super::*;

    /// 竖屏 414×896（s = 0.5，与 `theme::ui_scale` 实算一致）
    const SW: f32 = 414.0;
    const SH: f32 = 896.0;
    const S: f32 = 0.5;

    /// 面板几何不许压到摇杆底座 / 技能栏 / 攻击键（坐标口径与 `draw_stick`、
    /// `skillbar_geom`、`atk_geom` 一致：都是 `s` 缩放 + 屏幕边缘）
    fn assert_clear_of_bottom_ui(rect: (f32, f32, f32, f32), sw: f32, sh: f32, s: f32) {
        let (x, y, w, h) = rect;
        // 摇杆底座：圆心 (112s, sh-112s)，半径 58s
        let (ccx, ccy, cr) = (112.0 * s, sh - 112.0 * s, 58.0 * s);
        let near_x = ccx.clamp(x, x + w);
        let near_y = ccy.clamp(y, y + h);
        let d = ((near_x - ccx).powi(2) + (near_y - ccy).powi(2)).sqrt();
        assert!(
            d > cr + 2.0,
            "面板压到摇杆底座：最近点 {:.1}px < 半径 {:.1}px（rect={:?}）",
            d,
            cr,
            rect
        );
        // 技能栏：cell 56s / gap 8s，5 格居中，y0 = sh - cell - 22s
        let cell = 56.0 * s;
        let gap = 8.0 * s;
        let total = cell * 5.0 + gap * 4.0;
        let (bx, by) = ((sw - total) * 0.5, sh - cell - 22.0 * s);
        assert!(
            y + h <= by || y >= by + cell || x + w <= bx || x >= bx + total,
            "面板压到技能栏（panel bottom {:.1} vs 技能栏 top {:.1}）",
            y + h,
            by
        );
        // 攻击键圆心 (sw - 46s - 26s, sh - 46s - 34s)，半径 46s
        let (ar, acx, acy) = (46.0 * s, sw - 46.0 * s - 26.0 * s, sh - 46.0 * s - 34.0 * s);
        let nx = acx.clamp(x, x + w);
        let ny = acy.clamp(y, y + h);
        let ad = ((nx - acx).powi(2) + (ny - acy).powi(2)).sqrt();
        assert!(ad > ar + 2.0, "面板压到攻击键（最近点 {:.1}px）", ad);
    }

    /// 面板打开时：面板矩形内的点被判为"吃掉"，不生成摇杆/移动；
    /// 面板外（左下摇杆位）照常能走。
    #[test]
    fn inventory_panel_blocks_walk_click() {
        let mut bag = BagHud::default();
        let run = RunHud::default();
        let lay = layout(SW, SH, S, 6);
        bag.frames(&lay, 6);

        // 关着：什么都不吃
        assert!(!bag.covers(200.0, 400.0), "面板没开不该吃点击");
        assert!(stick_start_allowed(vec2(120.0, 800.0), SW, SH, &run, &bag));

        bag.toggle();
        assert!(bag.is_open());
        bag.frames(&lay, 6);

        // 面板中心：被吃掉 → 不生成摇杆
        let (x, y, w, h) = lay.rect;
        let center = vec2(x + w * 0.5, y + h * 0.5);
        assert!(bag.covers(center.x, center.y), "面板内的点必须被吃掉");
        assert!(
            !stick_start_allowed(center, SW, SH, &run, &bag),
            "面板内的点不许生成摇杆（否则点面板顺带走路）"
        );
        // 面板外的左下摇杆位：仍然可以走路
        let stick = vec2(112.0 * S, SH - 112.0 * S);
        assert!(!bag.covers(stick.x, stick.y), "面板不许盖住摇杆底座");
        assert!(
            stick_start_allowed(stick, SW, SH, &run, &bag),
            "面板外照常走路"
        );
        // 面板右下角的外侧边界（+2px）也该放行
        assert!(!bag.covers(x + w + 2.0, y + h + 2.0));

        // 竖屏小面板与横屏大面板都不许压底部 UI
        assert_clear_of_bottom_ui(lay.rect, SW, SH, S);
        let wide = layout(896.0, 414.0, S, 20);
        assert_clear_of_bottom_ui(wide.rect, 896.0, 414.0, S);
        let portrait_full = layout(SW, SH, S, 20);
        assert_clear_of_bottom_ui(portrait_full.rect, SW, SH, S);

        // 关掉后立刻恢复
        bag.close();
        assert!(!bag.covers(center.x, center.y));
        assert!(stick_start_allowed(vec2(120.0, 800.0), SW, SH, &run, &bag));
    }

    /// 横屏 896×414 高度装不下一整页网格时：等比压小 + 有页数，面板仍在 `sh-47` 以上
    #[test]
    fn layout_shrinks_rows_in_landscape() {
        let wide = layout(896.0, 414.0, S, 20);
        assert_eq!(wide.n_vis, PAGE_CELLS, "步长恒为 15 格/页");
        assert!(wide.pages >= 2, "20 件放一页放不下就要翻页（实得 {}）", wide.pages);
        assert!(wide.ps < S.max(0.95), "横屏必须压小一点才装得下（ps={:.3}）", wide.ps);
        assert!(wide.cell >= 24.0, "压小后格子仍要 ≥24px（实得 {:.1}）", wide.cell);
        let (_, y, _, h) = wide.rect;
        assert!(y + h <= 414.0 - BOTTOM_RESERVE + 0.01, "面板越过了底部保留区");
        assert!(y >= TOP_MIN - 0.01);
        // 竖屏：一页 15 格，20 件 = 2 页
        let tall = layout(SW, SH, S, 20);
        assert_eq!(tall.n_vis, PAGE_CELLS);
        assert_eq!(tall.pages, 2);
        let (_, ty, _, th) = tall.rect;
        assert!(ty + th <= SH - BOTTOM_RESERVE + 0.01);
    }

    /// 15 个格子：都在面板里、互不重叠、边长 ≥24px、3 行排布
    #[test]
    fn cell_rects_fit_and_do_not_overlap() {
        let mut hud = BagHud::default();
        hud.toggle();
        let lay = layout(SW, SH, S, 20);
        hud.frames(&lay, 20);
        let (px, py, pw, ph) = lay.rect;

        assert_eq!(hud.cell_n, PAGE_CELLS, "一页 15 格都要有东西");
        assert!(lay.cell >= 24.0, "格子边长 {:.1}px < 24px", lay.cell);
        assert!(lay.gap >= 3.0, "格间距 {:.1}px 太小", lay.gap);

        for k in 0..PAGE_CELLS {
            let (x, y, w, h) = hud.cell_rects[k];
            assert!((w - lay.cell).abs() < 0.01 && (h - lay.cell).abs() < 0.01, "第 {k} 格边长不一致");
            assert!(x >= px && x + w <= px + pw + 0.01, "第 {k} 格横向出界（{:.1}..{:.1} vs {:.1}..{:.1}）", x, x + w, px, px + pw);
            assert!(y >= py && y + h <= py + ph + 0.01, "第 {k} 格纵向出界");
            for j in 0..k {
                let r = hud.cell_rects[j];
                let overlap = x < r.0 + r.2 - 0.01
                    && r.0 < x + w - 0.01
                    && y < r.1 + r.3 - 0.01
                    && r.1 < y + h - 0.01;
                assert!(!overlap, "第 {k} 格与第 {j} 格重叠");
            }
        }
        // 3 行 × 5 列：第 5 格换行，第 10 格再换行
        assert!(hud.cell_rects[5].1 > hud.cell_rects[0].1, "第 5 格没换行");
        assert!(hud.cell_rects[10].1 > hud.cell_rects[5].1, "第 10 格没换行");
        assert!((hud.cell_rects[1].0 - hud.cell_rects[0].0 - (lay.cell + lay.gap)).abs() < 0.01);
        assert!(hud.cell_rects[4].0 + lay.cell <= px + pw + 0.01, "第 5 列出界");
    }

    /// 详情区必须在网格下面，且留够 4 行高度、仍在面板里
    #[test]
    fn detail_area_is_below_grid() {
        let lay = layout(SW, SH, S, 20);
        let grid_bottom = lay.list_y + lay.grid_h;
        assert!(
            lay.detail_y > grid_bottom,
            "详情区顶 {:.1} 必须低于网格底 {:.1}",
            lay.detail_y,
            grid_bottom
        );
        // 中间还夹着滚动条带
        assert!(lay.scroll_y >= grid_bottom - 0.01);
        assert!(lay.scroll_y + lay.scroll_h <= lay.detail_y + 0.01);
        // 4 行 ≠ 摆设：13ps × 4 行 + 内边距
        assert!(
            lay.detail_h >= 13.0 * lay.ps * 4.0,
            "详情区高 {:.1} < 4 行",
            lay.detail_h
        );
        assert!(
            lay.detail_y + lay.detail_h <= lay.rect.3 + 0.01,
            "详情区溢出面板底"
        );
        // 网格最后一格的底边也不能压到详情区
        let mut hud = BagHud::default();
        hud.toggle();
        let portrait = layout(SW, SH, S, 20);
        hud.frames(&portrait, 20);
        let last = hud.cell_rects[PAGE_CELLS - 1];
        assert!(last.1 + last.3 <= portrait.rect.1 + portrait.detail_y + 0.01);
    }

    /// 翻页步长 == 15（15 一页 / 16 两页 / 0 一页），箭头命中真能翻
    #[test]
    fn page_step_is_15() {
        assert_eq!(COLS, 5);
        assert_eq!(GRID_ROWS, 3);
        assert_eq!(PAGE_CELLS, 15);

        assert_eq!(layout(SW, SH, S, 0).pages, 1);
        assert_eq!(layout(SW, SH, S, 15).pages, 1);
        assert_eq!(layout(SW, SH, S, 16).pages, 2);
        assert_eq!(layout(SW, SH, S, 20).pages, 2);
        assert_eq!(layout(SW, SH, S, 20).n_vis, 15);

        let lay = layout(SW, SH, S, 20);
        let mut hud = BagHud::default();
        hud.toggle();
        hud.frames(&lay, 20);
        let next = hud.next_rect.expect("翻页箭头要在");
        assert_eq!(
            hud.hit(&lay, vec2(next.0 + next.2 * 0.5, next.1 + next.3 * 0.5), 20),
            Hit::NextPage
        );
        hud.page(1, &lay, 20);
        assert_eq!(hud.first, 15, "下一页 = 前进 15 格");
        assert_eq!(hud.cell_n, 5, "第二页只有 5 件");
        hud.page(1, &lay, 20);
        assert_eq!(hud.first, 0, "到头回卷");

        let prev = hud.prev_rect.expect("上一页箭头要在");
        assert_eq!(
            hud.hit(&lay, vec2(prev.0 + prev.2 * 0.5, prev.1 + prev.3 * 0.5), 20),
            Hit::PrevPage
        );
        hud.page(-1, &lay, 20);
        assert_eq!(hud.first, 15, "上一页从头回卷到最后一页");
        // 一页装得下时点条子不翻页
        let one = layout(SW, SH, S, 6);
        hud.first = 0;
        hud.frames(&one, 6);
        let nr = hud.next_rect.expect("几何常驻");
        assert_eq!(
            hud.hit(&lay, vec2(nr.0 + nr.2 * 0.5, nr.1 + nr.3 * 0.5), 6),
            Hit::None,
            "一页装得下时条子不该吃点击"
        );
    }

    /// 选中记的是**物品下标**，换布局/换屏/翻页都还在同一件上
    #[test]
    fn selected_index_survives_layout_change() {
        let mut hud = BagHud::default();
        hud.toggle();
        let portrait = layout(SW, SH, S, 20);
        hud.first = 15;
        hud.frames(&portrait, 20);
        hud.sel = Some(17);
        hud.frames(&portrait, 20);
        assert_eq!(hud.sel, Some(17), "竖屏里选中项要留着");

        let wide = layout(896.0, 414.0, S, 20);
        hud.frames(&wide, 20);
        assert_eq!(hud.sel, Some(17), "横屏换布局后仍是同一件（绝对下标）");
        assert_eq!(hud.first, 15, "页码对齐不被布局打乱");

        // 物品被穿走/变少 → 选中自动失效，页码夹回第一页
        hud.frames(&portrait, 3);
        assert_eq!(hud.sel, None, "下标越界的选中必须自动清掉");
        assert_eq!(hud.first, 0, "只剩 3 件时页码夹回 15 的整数倍内");
    }

    /// 空背包也要画 15 个格子（不是像老版那样只剩三行字）
    #[test]
    fn empty_bag_still_draws_grid() {
        let lay = layout(SW, SH, S, 0);
        let mut hud = BagHud::default();
        hud.toggle();
        hud.frames(&lay, 0);
        assert_eq!(hud.cell_n, 0, "空背包没有可点的格");
        assert_eq!(lay.pages, 1);
        // 15 个矩形全部有效（边长 ≥24px，且第三行在第一行下面）
        for k in 0..PAGE_CELLS {
            let (_, _, w, h) = hud.cell_rects[k];
            assert!(w >= 24.0 && h >= 24.0, "第 {k} 格没有画出来（{w}×{h}）");
        }
        assert!(hud.cell_rects[10].1 > hud.cell_rects[0].1, "空背包也要三行");
        // 详情区给的是"背包是空的"那句提示（与有货时的提示不同）
        assert!(!empty_hint(true).is_empty());
        assert_ne!(empty_hint(true), empty_hint(false));
        // 空背包点格子什么都不发（命中不到任何格）
        let r = hud.cell_rects[0];
        assert_eq!(
            hud.hit(&lay, vec2(r.0 + r.2 * 0.5, r.1 + r.3 * 0.5), 0),
            Hit::None
        );
    }

    /// 点一次 = 选中（不发指令）；再点同一格 = `EquipBag`；换一格又只是选中
    #[test]
    fn tap_twice_equips_only_on_second_tap() {
        let mut hud = BagHud::default();
        let mut cmd = UiCmd::None;
        hud.tap_cell(3, &mut cmd);
        assert_eq!(hud.sel, Some(3), "第一次点只选中");
        assert!(matches!(cmd, UiCmd::None), "第一次点不许发装备指令");

        hud.tap_cell(3, &mut cmd);
        assert!(matches!(cmd, UiCmd::EquipBag(3)), "第二次点同一格才穿上");
        assert_eq!(hud.sel, None, "穿上后选中放下（下标会串）");

        let mut cmd2 = UiCmd::None;
        hud.tap_cell(8, &mut cmd2);
        assert_eq!(hud.sel, Some(8));
        assert!(matches!(cmd2, UiCmd::None), "换一格又只是选中");
    }
}

#[cfg(test)]
mod bag_compare_tests {
    use super::*;
    use crate::game::ItemKind;

    fn item(power: f32) -> Item {
        Item {
            kind: ItemKind::Weapon,
            quality: 1,
            power,
            name: "测试件".to_string(),
            affixes: [None; crate::game::MAX_AFFIX],
        }
    }

    /// 对比文案的三条分支（空部位 / 更高 / 更低 / 持平）
    #[test]
    fn compare_text_covers_all_branches() {
        let cand = item(50.0);
        assert!(compare_text(None, &cand).contains("空着"), "没有同部位装备时要说明白");
        assert_eq!(compare_text(Some(&item(42.0)), &cand), "↑ +8");
        assert_eq!(compare_text(Some(&item(57.0)), &cand), "↓ -7");
        assert_eq!(compare_text(Some(&item(50.4)), &cand), "持平", "差不到 1 就不该报涨跌");
    }
}

#[cfg(test)]
mod sort_btn_tests {
    use super::*;

    /// 「整理」按钮：必须在面板内、够大、且**不与格子/翻页箭头重叠**
    #[test]
    fn sort_button_geometry_is_usable() {
        for (sw, sh, n) in [(414.0f32, 896.0f32, 0usize), (414.0, 896.0, 20), (896.0, 414.0, 5)] {
            let lay = layout(sw, sh, 0.6, n);
            let (bx, by, bw, bh) = lay.sort_btn;
            let (x, y, pw, ph) = lay.rect;
            assert!(bw >= 44.0 && bh >= 18.0, "{sw}x{sh} 按钮太小：{bw}x{bh}");
            assert!(bx >= x && by >= y && bx + bw <= x + pw + 0.5 && by + bh <= y + ph + 0.5,
                "{sw}x{sh} 按钮越出面板");
            // 不许压住 15 个格子
            let mut hud = BagHud::default();
            hud.toggle();
            hud.frames(&lay, n.max(1));
            for (i, c) in hud.cell_rects.iter().enumerate() {
                let overlap = bx < c.0 + c.2 && c.0 < bx + bw && by < c.1 + c.3 && c.1 < by + bh;
                assert!(!overlap, "{sw}x{sh} 按钮压住了第 {i} 格");
            }
        }
    }
}
