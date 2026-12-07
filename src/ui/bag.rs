//! 背包面板 —— `UiCmd::ToggleInventory` 真正的落点。
//!
//! 只读 `&Game`：所有"改游戏状态"的动作照旧经 [`UiCmd`] 返回
//! （`EquipBag(idx)` = 穿上背包第 idx 件，`UnequipSlot(slot)` = 卸下某槽），
//! 由 `main::apply_cmd` 调到 `Game::equip_from_bag` / `Game::unequip`。
//! UI 自己一件装备都不搬 —— 这样"点一下到底改了没有"只有一条路径可查。
//!
//! 内容三层：
//!   · 顶部三个已装备槽（点一下卸下回背包）；
//!   · 中间背包列表，一件一行两行字（名字/品质/强度 + 词条摘要），点一下穿上；
//!   · 页脚 "第 x/y 页｜点这里翻页"（横屏行数不够时才有意义）。
//!
//! 几何全部由 [`layout`] 这个**纯函数**算出来，所以单测可以直接喂
//! `(414, 896, 0.5)` 验证"面板不压底部摇杆/技能键""面板内点击被吃掉"，
//! 不需要窗口、不需要 GPU。

use macroquad::prelude::*;

use super::run::{click_point, fit_text, ptext, pwid};
use super::theme;
use super::widgets;
use super::{Ui, UiCmd};
use crate::game::{Game, Item};

/// 一页最多多少行（= 背包上限，竖屏正好放得下全部）
pub const MAX_ROWS: usize = 20;

/// 面板下方永久留空：技能栏顶边在 `sh - cell - 22s ≈ sh - 39`，
/// 再留 8px 余量 ⇒ 面板底边绝不越过 `sh - 47`。**这条是"不遮挡技能键"的硬约束。**
const BOTTOM_RESERVE: f32 = 47.0;
/// 面板顶边最小空隙（让暗角/状态栏露出来）
const TOP_MIN: f32 = 26.0;

/// 面板几何（ps 单位制，`ps = s.max(0.95)` 与属性面板/结算面板同一口径）
#[derive(Clone, Copy, Debug)]
pub struct BagLayout {
    /// 面板矩形 (x, y, w, h)
    pub rect: (f32, f32, f32, f32),
    /// 面板内的尺寸/字号缩放
    pub ps: f32,
    /// 三个装备槽：第一行顶 / 行高
    pub slot_y: f32,
    pub slot_h: f32,
    /// 背包列表：第一行顶 / 行高
    pub list_y: f32,
    pub row_h: f32,
    /// 本页能放几行 / 总页数
    pub n_vis: usize,
    pub pages: usize,
}

/// 背包面板几何（纯函数：只依赖屏幕尺寸、UI 缩放、条目数）。
///
/// 高度不够就自动减行数（横屏 896×414 ⇒ 8 行 + 翻页），
/// 竖屏 414×896 则 20 行全放下 —— 两种屏幕都**不越 `sh - BOTTOM_RESERVE`**。
pub fn layout(sw: f32, sh: f32, s: f32, n_items: usize) -> BagLayout {
    let ps = s.max(0.95);
    let pw = (340.0 * ps).min((sw - 24.0).max(160.0));
    let avail_h = (sh - TOP_MIN - BOTTOM_RESERVE).max(120.0);

    let slot_y = 42.0 * ps;
    let slot_h = 20.0 * ps;
    let list_y = 122.0 * ps;
    let row_h = 24.0 * ps;
    let foot = 26.0 * ps;

    let fit = ((avail_h - list_y - foot) / row_h).floor();
    let max_rows = fit.clamp(1.0, MAX_ROWS as f32) as usize;
    let n_vis = max_rows.min(n_items.max(1));
    let ph = (list_y + row_h * n_vis as f32 + foot).min(avail_h);

    let ymax = (sh - BOTTOM_RESERVE - ph).max(TOP_MIN);
    let y = ((sh - ph) * 0.5).clamp(TOP_MIN, ymax);
    let x = (sw - pw) * 0.5;

    let pages = if n_vis == 0 { 1 } else { (n_items.max(1) + n_vis - 1) / n_vis };
    BagLayout {
        rect: (x, y, pw, ph),
        ps,
        slot_y,
        slot_h,
        list_y,
        row_h,
        n_vis,
        pages: pages.max(1),
    }
}

/// 一行两行字里第二行：词条摘要（`暴击 +6% 攻击 +5`），没有词条显示 `—`
fn affix_line(it: &Item) -> String {
    let mut out = String::new();
    for a in it.affixes.iter().flatten() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&a.text());
    }
    if out.is_empty() {
        "—".to_string()
    } else {
        out
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Hit {
    None,
    Slot(u8),
    Row(usize),
    NextPage,
}

pub struct BagHud {
    /// 面板是否展开（`ToggleInventory` 的翻转对象）
    open: bool,
    /// 本帧几何（`covers` / `zone_blocked` / 绘制共用同一份）
    rect: Option<(f32, f32, f32, f32)>,
    /// 列表第一行对应的背包下标（翻页）
    first: usize,
    /// 命中矩形
    slot_rects: [(f32, f32, f32, f32); 3],
    row_rects: [(f32, f32, f32, f32); MAX_ROWS],
    row_n: usize,
    page_rect: Option<(f32, f32, f32, f32)>,
}

impl Default for BagHud {
    fn default() -> Self {
        Self {
            open: false,
            rect: None,
            first: 0,
            slot_rects: [(0.0, 0.0, 0.0, 0.0); 3],
            row_rects: [(0.0, 0.0, 0.0, 0.0); MAX_ROWS],
            row_n: 0,
            page_rect: None,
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
        }
    }

    pub fn close(&mut self) {
        self.open = false;
        self.first = 0;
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
    /// 竖屏面板（20 行时高约 595px）会压到左下 46%×46% 的 `#stick-zone`，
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
        let (x, y, _pw, _ph) = lay.rect;
        self.first = self
            .first
            .min(n_items.saturating_sub(lay.n_vis).max(0));
        // 三槽
        for i in 0..3 {
            let ry = y + lay.slot_y + lay.slot_h * i as f32;
            self.slot_rects[i] = (x + 10.0 * lay.ps, ry, lay.rect.2 - 20.0 * lay.ps, lay.slot_h);
        }
        // 背包行
        self.row_n = 0;
        if self.open {
            let rows = (n_items - self.first).min(lay.n_vis);
            for k in 0..rows.min(MAX_ROWS) {
                let ry = y + lay.list_y + lay.row_h * k as f32;
                self.row_rects[k] = (
                    x + 10.0 * lay.ps,
                    ry,
                    lay.rect.2 - 20.0 * lay.ps,
                    lay.row_h - 1.0,
                );
                self.row_n = k + 1;
            }
        }
        // 页脚翻页
        self.page_rect = if self.open {
            Some((
                x + 10.0 * lay.ps,
                y + lay.list_y + lay.row_h * lay.n_vis as f32,
                lay.rect.2 - 20.0 * lay.ps,
                18.0 * lay.ps,
            ))
        } else {
            None
        };
    }

    /// 命中什么（纯函数式判定，单测直接喂坐标）
    /// 采用 `outside` 先判：点面板外面 → 关面板，且**不吞**这一下给别处。
    fn hit(&self, p: Vec2, n_items: usize) -> Hit {
        for (i, r) in self.slot_rects.iter().enumerate() {
            if inside(*r, p) {
                return Hit::Slot(i as u8);
            }
        }
        for k in 0..self.row_n {
            if inside(self.row_rects[k], p) {
                let idx = self.first + k;
                if idx < n_items {
                    return Hit::Row(idx);
                }
            }
        }
        if let Some(r) = self.page_rect {
            if inside(r, p) {
                return Hit::NextPage;
            }
        }
        Hit::None
    }

    /// 每帧输入（开合 / 穿上 / 卸下 / 翻页 / 点外面关）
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
        // 滚轮翻页（桌面端顺手的那个）
        let wheel = mouse_wheel().1;
        if wheel != 0.0 && lay.pages > 1 {
            let step = lay.n_vis.max(1);
            if wheel < 0.0 {
                let maxf = n_items.saturating_sub(lay.n_vis);
                self.first = (self.first + step).min(maxf);
            } else {
                self.first = self.first.saturating_sub(step);
            }
            self.frames(lay, n_items);
        }

        let Some(p) = click_point() else { return };
        match self.hit(p, n_items) {
            Hit::Slot(s) => {
                // 空槽也发命令：`Game::unequip` 返回 false，什么都不改（UI 不做第二套判定）
                *cmd = UiCmd::UnequipSlot(s);
            }
            Hit::Row(idx) => {
                *cmd = UiCmd::EquipBag(idx as u8);
            }
            Hit::NextPage => {
                let step = lay.n_vis.max(1);
                let maxf = n_items.saturating_sub(lay.n_vis);
                self.first = if self.first + step > maxf { 0 } else { self.first + step };
                self.frames(lay, n_items);
            }
            Hit::None => {
                // 点面板外 → 关（这是"点面板外关"的判据；不开面板时不会有这条路径）
                if !self.covers(p.x, p.y) {
                    self.close();
                }
            }
        }
    }
}

#[inline]
fn inside(r: (f32, f32, f32, f32), p: Vec2) -> bool {
    p.x >= r.0 && p.x <= r.0 + r.2 && p.y >= r.1 && p.y <= r.1 + r.3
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
    let (x, y, pw, ph) = lay.rect;

    // 半透明遮罩：面板是模态，底下的血量/日志不该抢注意力
    draw_rectangle(0.0, 0.0, sw, sh, Color::new(0.03, 0.02, 0.05, 0.62));
    widgets::pixel_frame(x, y, pw, ph, theme::night_solid(), theme::ink(), 2.0 * s);
    widgets::corner_marks(x, y, pw, ph, theme::gold(), 12.0 * ps);

    // 标题
    let title = format!("背包 · {}/20", g.player.items.len());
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

    // 三个装备槽（点 → 卸下）
    let slots: [(&str, Option<&Item>); 3] = [
        ("武器", g.player.eq_weapon.as_ref()),
        ("护甲", g.player.eq_armor.as_ref()),
        ("饰品", g.player.eq_trinket.as_ref()),
    ];
    for (i, (label, item)) in slots.iter().enumerate() {
        let ry = y + lay.slot_y + lay.slot_h * i as f32;
        let (rx, _, rw, rh) = hud.slot_rects[i];
        draw_rectangle(rx, ry, rw, rh - 1.0, theme::night_soft());
        // 左竖条：有东西才点亮（空槽一眼看出来）
        draw_rectangle(
            rx,
            ry,
            2.0 * ps,
            rh - 1.0,
            if item.is_some() { theme::gold() } else { theme::night_solid() },
        );
        ptext(ui, label, rx + 8.0 * ps, ry + 14.0 * ps, 10.0 * ps, theme::paper_dim());
        match item {
            Some(it) => {
                let tail = if it.power > 0.0 {
                    format!("强度{:.0}", it.power)
                } else {
                    String::new()
                };
                let name_w = rw - 60.0 * ps - pwid(ui, &tail, 9.0 * ps);
                let nm = fit_text(ui, &it.name, 10.0 * ps, name_w.max(20.0));
                ptext(ui, &nm, rx + 44.0 * ps, ry + 14.0 * ps, 10.0 * ps, it.color());
                let q = format!("{} {}", it.quality_name(), tail);
                let qw = pwid(ui, &q, 9.0 * ps);
                ptext(ui, &q, rx + rw - qw - 6.0 * ps, ry + 14.0 * ps, 9.0 * ps, it.color());
                let al = fit_text(ui, &affix_line(it), 9.0 * ps, rw - 50.0 * ps);
                // 槽位里第二行只给词条（容易被"卸下"提示挤掉时省掉）
                if rh >= 20.0 * ps {
                    ptext(ui, &al, rx + 44.0 * ps, ry + rh + 1.0 * ps, 9.0 * ps, theme::paper_dim());
                }
            }
            None => {
                ptext(ui, "—", rx + 44.0 * ps, ry + 14.0 * ps, 10.0 * ps, theme::paper_dim());
            }
        }
    }
    // 已装备区下方的分隔线（槽位第二行词条在 slot 底边外一格，线要再往下）
    let sep_y = y + lay.list_y - 8.0 * ps;
    draw_line(x + 12.0 * ps, sep_y, x + pw - 12.0 * ps, sep_y, 1.0 * ps, theme::night_soft());

    // 背包列表
    if g.player.items.is_empty() {
        ptext(
            ui,
            "背包是空的 · 打怪/开箱会掉装备",
            x + 14.0 * ps,
            y + lay.list_y + 14.0 * ps,
            9.0 * ps,
            theme::paper_dim(),
        );
    }
    for k in 0..hud.row_n {
        let (rx, ry, rw, rh) = hud.row_rects[k];
        let Some(it) = g.player.items.get(hud.first + k) else { continue };
        // 行底（隔行深浅，读起来不串行）
        draw_rectangle(rx, ry, rw, rh, if k % 2 == 0 { theme::night_soft() } else { theme::night() });
        draw_rectangle(rx, ry, 2.0 * ps, rh, it.color());
        // 第一行：名字（品质色，插槽位同款）｜右对齐 品质 + 强度
        let right = format!("{} · 强度{:.0}", it.quality_name(), it.power);
        let rw_txt = pwid(ui, &right, 9.0 * ps);
        let nm = fit_text(ui, &it.name, 10.0 * ps, rw - rw_txt - 18.0 * ps);
        ptext(ui, &nm, rx + 8.0 * ps, ry + 12.0 * ps, 10.0 * ps, it.color());
        ptext(ui, &right, rx + rw - rw_txt - 4.0 * ps, ry + 12.0 * ps, 9.0 * ps, theme::paper_dim());
        // 第二行：词条摘要（"能看清每件的词条"就是这一行）
        let al = fit_text(ui, &affix_line(it), 9.0 * ps, rw - 16.0 * ps);
        ptext(ui, &al, rx + 8.0 * ps, ry + 22.0 * ps, 9.0 * ps, theme::paper());
    }

    // 页脚：提示 + 翻页
    let fy = y + lay.list_y + lay.row_h * lay.n_vis as f32 + 13.0 * ps;
    let page = hud.first / lay.n_vis.max(1) + 1;
    let tip = if lay.pages > 1 {
        format!("点一件穿上 · 第 {}/{} 页｜点此翻页", page, lay.pages)
    } else {
        "点一件穿上 · 点装备槽卸下 · Esc 关闭".to_string()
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

    /// 横屏 896×414 一页装不下 20 行时：必须减行 + 有页数，且面板仍在 `sh-47` 以上
    #[test]
    fn layout_shrinks_rows_in_landscape() {
        let wide = layout(896.0, 414.0, S, 20);
        assert!(wide.n_vis < 20, "横屏 414 高放不下 20 行（实得 {}）", wide.n_vis);
        assert!(wide.n_vis >= 4, "至少也得放 4 行（实得 {}）", wide.n_vis);
        assert!(wide.pages >= 2, "放不下就要翻页（实得 {}）", wide.pages);
        let (_, y, _, h) = wide.rect;
        assert!(y + h <= 414.0 - BOTTOM_RESERVE + 0.01, "面板越过了底部保留区");
        assert!(y >= TOP_MIN - 0.01);
        // 竖屏：20 行一次放下
        let tall = layout(SW, SH, S, 20);
        assert_eq!(tall.n_vis, 20, "竖屏必须一次放完 20 件");
        assert_eq!(tall.pages, 1);
        let (_, ty, _, th) = tall.rect;
        assert!(ty + th <= SH - BOTTOM_RESERVE + 0.01);
    }
}
