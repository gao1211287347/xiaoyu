//! 魂晶商店面板 —— `UiCmd::ToggleShop` / `UiCmd::ShopBuy(id)` 的落点。
//!
//! 骨架**照抄 `ui::skill_panel`**（那里的四条纪律是踩过的 bug 换来的，逐条照搬）：
//!   1. 几何全是纯函数 [`layout`] / [`ShopLayout::row_rect`] / [`ShopLayout::buy_rect`]，
//!      单测直接喂 `(414,896,0.6)` 与 `(896,414,0.6)` 验"4 行不重叠、都在面板内、行高 ≥28ps"；
//!   2. 底边永久预留 `47.0 * ps.max(1.0)`（横屏也不压技能栏）；
//!   3. `opened_at` + [`CLICK_THROUGH_GUARD`] 吃掉"开面板那一次点击"，且**调用方要判 `was_open`**；
//!   4. 按钮列几何真源：`siege_hud::{bag_rect,village_rect,button_rect}` →
//!      `levels_panel::levels_button_rect` → `skill_panel::skills_button_rect` → 本模块的
//!      [`shop_button_rect`]（技能按钮下面再 +6ps）。
//!
//! 纪律（与背包/村庄/关卡/技能面板同款）：**UI 不做判定**。
//! 「能不能买」只看 `game::shop::row_state(shards, levels, id)`（与 `shop::buy` 同源），
//! 点击只发 `UiCmd::ShopBuy(id)`，成不成、扣多少、满级封顶全由 `Game::buy_shop` 回答。
//!
//! ⚠️ **绝不写 `g.shop`**：它是 `Player` 的只读镜像，绕过 `Game::sync_shop_bonus` 直接改
//! `Game.shop` 会让"面板显示 +30% 但 `atk_power()` 没变"（E2 批记档的两条风险之一）。
//! 本文件对 `g.shop` 只有**读**（画行状态 + 页脚）。

use macroquad::prelude::*;

use super::run::{click_point, ptext, pwid};
use super::theme;
use super::widgets;
use super::{Ui, UiCmd};
use crate::game::{shop, Game};

/// 行数 = 商店强化条数（`shop::SHOP_SLOTS`；数据层变了这里跟着变，单测会红）
pub const ROWS: usize = shop::SHOP_SLOTS;

/// 底边永久留空（技能栏顶边在 sh-78s；面板底绝不越过 sh-47 —— 与技能/关卡/村庄面板同一口径）
const BOTTOM_RESERVE: f32 = 47.0;
/// 顶边下限（不压角色面板/小地图那条带）
const TOP_MIN: f32 = 26.0;
/// 开面板后的点击穿透保护窗口（秒）。0.15 足够跨过"同一帧注入的按下+抬起"。
const CLICK_THROUGH_GUARD: f64 = 0.15;
/// 购买按钮宽度（ps 单位）：`差 40 晶` / `已满级` 这两条最长文案要放得下
pub const BUY_W: f32 = 64.0;

/// 行 `i`（0..4）→ 商店定义：**顺序 = `shop::SHOP` 顺序 = id 顺序**（不另抄一份名字表）。
pub fn row_def(i: usize) -> Option<&'static shop::ShopDef> {
    shop::def(i as u8)
}

/// 强化 id → 行号（高亮定位、单测喂坐标都用它）。
pub fn row_of(id: u8) -> Option<usize> {
    (0..ROWS).find(|i| row_def(*i).map(|d| d.id) == Some(id))
}

/// 一次面板内点击的判定结果（纯数据，可单测 —— 不依赖真实鼠标）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    /// 什么指令都不发（行内空白 / 钱不够 / 已满级的那颗按钮）
    None,
    /// 点面板外：关面板（触屏上唯一的退出口）
    Close,
    /// 发给 `main::apply_cmd` 的指令
    Cmd(UiCmd),
}

/// 点这一行发什么指令（纯函数；`None` = 明确不发）。
///
/// **只信 `shop::row_state`**：`Ready` 才发 `ShopBuy(id)`，`Poor` / `Max` 一条都不发
/// （钱不够不是"点了会失败"，是"这个按钮现在就是灰的"）。
pub fn row_cmd(state: shop::RowState, id: u8) -> Option<UiCmd> {
    match state {
        shop::RowState::Ready => Some(UiCmd::ShopBuy(id)),
        shop::RowState::Poor | shop::RowState::Max => None,
    }
}

/// 面板点击的**唯一判定**（纯函数）：`(面板几何, 魂晶, 强化等级, 点)` → 做什么。
///
/// `Hud::input` 只负责"读一次点击 + 按这个结果办"，所以整条
/// 「点哪个点 → 发哪条 `UiCmd`」都能在单测里喂坐标验完。
pub fn point_action(
    lay: &ShopLayout,
    shards: u32,
    levels: &[u8; shop::SHOP_SLOTS],
    px: f32,
    py: f32,
) -> Outcome {
    if !lay.covers(px, py) {
        return Outcome::Close;
    }
    // 只有按在**购买按钮**上才算（魂晶是高价值资源，行内空白不触发购买）
    let Some(i) = lay.hit_buy(px, py) else {
        return Outcome::None;
    };
    let Some(def) = row_def(i) else {
        return Outcome::None;
    };
    match row_cmd(shop::row_state(shards, levels, def.id), def.id) {
        Some(c) => Outcome::Cmd(c),
        None => Outcome::None,
    }
}

/// 购买按钮上的文案（纯函数；状态真源仍是 `shop::row_state`）。
pub fn buy_text(state: shop::RowState) -> &'static str {
    match state {
        shop::RowState::Ready | shop::RowState::Poor => "购买",
        shop::RowState::Max => "已满级",
    }
}

/// 按钮左边那截"价格/状态"文字（纯函数）。
/// `Ready` → `60晶`；`Poor` → `差 40 晶`；`Max` → `已满级`（灰）。
pub fn price_text(state: shop::RowState, shards: u32, levels: &[u8; shop::SHOP_SLOTS], id: u8) -> String {
    let i = id as usize;
    let lv = levels.get(i).copied().unwrap_or(shop::SHOP_MAX_LV);
    match state {
        shop::RowState::Ready => format!("{}晶", shop::price_of(id, lv)),
        shop::RowState::Poor => format!("差 {} 晶", shop::price_of(id, lv).saturating_sub(shards)),
        shop::RowState::Max => "已满级".to_string(),
    }
}

/// 面板几何（纯函数；不碰 GPU/窗口）。
#[derive(Clone, Copy, Debug)]
pub struct ShopLayout {
    pub rect: (f32, f32, f32, f32),
    pub ps: f32,
    pub row_h: f32,
}

pub fn layout(sw: f32, sh: f32, s: f32) -> ShopLayout {
    // 字号下限按 `max(1.0)` 取（比技能面板的 0.85 更硬一档）：414×896 上 `s = 0.5`，
    // 按 0.85 算出来是 8px，zpix 的「晶」在 8px 会糊成一团小方块（实测截图看不见价格单位）。
    // 商店只有 4 行，多出来的竖向空间正好换成可读字号。
    let ps = s.max(1.0);
    let top = TOP_MIN * ps;
    // 底边预留按 `max(1.0)` 取，保证横屏（ps 小）时也**至少留 47px**，绝不压技能栏
    let bottom = sh - BOTTOM_RESERVE * ps.max(1.0);
    // 面板宽：竖屏几乎占满（一行要塞下"名字 + 等级 + 效果 + 当前加成 + 价格 + 按钮"），
    // 横屏按屏宽 62% 封顶（不要把世界糊死），再给个下限免得字挤成一团
    let w = if sw >= sh {
        (sw * 0.62).min(sw - 12.0 * ps)
    } else {
        sw - 12.0 * ps
    }
    .max(260.0 * ps);
    let h_avail = (bottom - top).max(160.0 * ps);
    // 4 行 + 标题 28ps + 页脚 28ps；行距按可用高度压缩，但**下限 28ps**（手指能按）
    let chrome = 56.0 * ps;
    let row_h = ((h_avail - chrome) / ROWS as f32).clamp(28.0 * ps, 40.0 * ps);
    let h = (row_h * ROWS as f32 + chrome).min(h_avail);
    let x = (sw - w) * 0.5;
    // 竖直居中，但**必须落在 [top, bottom-h] 里**（居中优先，不允许出界）
    let y = ((sh - h) * 0.5 - 6.0 * ps).clamp(top, (bottom - h).max(top));
    ShopLayout {
        rect: (x, y, w, h),
        ps,
        row_h,
    }
}

impl ShopLayout {
    /// 第 `i` 行（0..4）矩形。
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
    /// 第 `i` 行右侧那颗购买按钮的矩形（命中与绘制同一份几何）。
    pub fn buy_rect(&self, i: usize) -> (f32, f32, f32, f32) {
        let (rx, ry, rw, rh) = self.row_rect(i);
        let bw = (BUY_W * self.ps).min(rw * 0.34);
        let inset = 3.0 * self.ps;
        (rx + rw - bw - inset, ry + inset, bw, rh - inset * 2.0)
    }
    pub fn covers(&self, px: f32, py: f32) -> bool {
        let (x, y, w, h) = self.rect;
        px >= x && px <= x + w && py >= y && py <= y + h
    }
    /// 这个点落在第几行（行内空白 / 按钮都算）
    pub fn hit_row(&self, px: f32, py: f32) -> Option<usize> {
        if !self.covers(px, py) {
            return None;
        }
        (0..ROWS).find(|i| {
            let (rx, ry, rw, rh) = self.row_rect(*i);
            px >= rx && px <= rx + rw && py >= ry && py <= ry + rh
        })
    }
    /// 这个点是否落在第 `i` 行的**购买按钮**上（购买的唯一命中区）
    pub fn hit_buy(&self, px: f32, py: f32) -> Option<usize> {
        (0..ROWS).find(|i| {
            let (bx, by, bw, bh) = self.buy_rect(*i);
            px >= bx && px <= bx + bw && py >= by && py <= by + bh
        })
    }
    pub fn row_center(&self, i: usize) -> (f32, f32) {
        let (rx, ry, rw, rh) = self.row_rect(i);
        (rx + rw * 0.5, ry + rh * 0.5)
    }
    pub fn buy_center(&self, i: usize) -> (f32, f32) {
        let (bx, by, bw, bh) = self.buy_rect(i);
        (bx + bw * 0.5, by + bh * 0.5)
    }
}

/// 面板状态（UI 自己的开关，不进存档）。
pub struct ShopHud {
    open: bool,
    /// 打开的时刻（秒）。用来吃掉"开面板那一次点击"（与技能/关卡面板同一个实测 bug：
    /// 点按钮开面板时同一次 LMB 会被面板当成"点了第一行"→ 一键既开面板又买东西）。
    opened_at: f64,
}

impl Default for ShopHud {
    fn default() -> Self {
        Self {
            open: false,
            opened_at: 0.0,
        }
    }
}

impl ShopHud {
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
    pub fn covers(&self, lay: &ShopLayout, px: f32, py: f32) -> bool {
        self.open && lay.covers(px, py)
    }

    /// 摇杆热区是否被本面板挡住（与背包/村庄面板同一判据：算分离轴有交）。
    ///
    /// 为什么商店必须有自己的这一条：414×896 上 4 行面板底边（≈550）**伸进**了
    /// DOM 触控层左下那块 `#stick-zone`（y ≥ sh*0.54 = 484）。不挡住的话，手机上点
    /// 最后两行的「购买」会被摇杆热区先吃掉（web 端 DOM 层先接 pointerdown）。
    pub fn zone_blocked(&self, sw: f32, sh: f32, s: f32, x: f32, y: f32, w: f32, h: f32) -> bool {
        if !self.open {
            return false;
        }
        let (rx, ry, rw, rh) = layout(sw, sh, s).rect;
        !(x + w <= rx || x >= rx + rw || y + h <= ry || y >= ry + rh)
    }

    /// 处理点击：点「购买」且买得起 → `ShopBuy(id)`；钱不够/已满级 → **什么都不发**；
    /// 点面板外 → 关（触屏上唯一的退出口）。
    pub fn input(
        &mut self,
        lay: &ShopLayout,
        shards: u32,
        levels: &[u8; shop::SHOP_SLOTS],
        cmd: &mut UiCmd,
    ) {
        if !self.open {
            return;
        }
        // 吃掉"开面板那一次点击"（见 `CLICK_THROUGH_GUARD`）
        if get_time() - self.opened_at < CLICK_THROUGH_GUARD {
            #[cfg(not(target_arch = "wasm32"))]
            if std::env::var("XSJ_SHOP_UI_DBG").is_ok() {
                println!("[shop-ui] guard t={:.3}", get_time() - self.opened_at);
            }
            return;
        }
        let Some(p) = click_point() else { return };
        let act = point_action(lay, shards, levels, p.x, p.y);
        // 验收探针（native only）：`XSJ_SHOP_UI_DBG=1` 时每次拿到点击都打一行，
        // 用来证明"面板内点击 → 判定 → UiCmd"这条链路真的被走到（而不是只有单测绿）。
        #[cfg(not(target_arch = "wasm32"))]
        if std::env::var("XSJ_SHOP_UI_DBG").is_ok() {
            println!("[shop-ui] click ({:.1},{:.1}) -> {:?}", p.x, p.y, act);
        }
        match act {
            Outcome::Close => self.close(),
            Outcome::Cmd(c) => *cmd = c,
            Outcome::None => {}
        }
    }
}

/// 页脚"下一级共需"：所有**没满级**的强化各买一级的总价（纯函数，单测可算）。
pub fn next_total_cost(levels: &[u8; shop::SHOP_SLOTS]) -> u32 {
    (0..ROWS)
        .filter_map(|i| {
            let lv = levels.get(i).copied().unwrap_or(shop::SHOP_MAX_LV);
            (lv < shop::SHOP_MAX_LV).then(|| shop::price_of(i as u8, lv))
        })
        .sum()
}

/// 「商店」按钮矩形（第七颗按钮：背包 → 村庄 → 守村 → 关卡 → 技能 → **商店**）。
///
/// 几何真源仍是 `ui::siege_hud::{bag_rect,village_rect,button_rect}`（技能按钮的
/// `skills_button_rect` 已经是第六颗，这里只读它 + 一行间距，不改它）。
pub fn shop_button_rect(s: f32, sw: f32) -> (f32, f32, f32, f32) {
    let ps = s.max(0.95);
    let (bx, by, w, h) = super::skill_panel::skills_button_rect(s, sw);
    (bx, by + h + 6.0 * ps, w, h)
}

/// 量字与画字**同一口径**的字号：`ptext` 内部是 `size.round().max(8.0)`，
/// 而 `ui.text_w` 把 size 当 `u16` **截断**（9.0*0.85=7.65 → 7）。两边不一致就会出现
/// "量出来 20px、画出来 24px"→ 右边那个字被购买按钮吃掉半个（414×896 实测）。
fn fsz(size: f32) -> f32 {
    size.round().max(8.0)
}

/// 画面板（只在打开时调用）。
pub fn draw(ui: &mut Ui, hud: &ShopHud, g: &Game, lay: &ShopLayout) {
    if !hud.is_open() {
        return;
    }
    let ps = lay.ps;
    let (x, y, w, h) = lay.rect;
    let f11 = fsz(11.0 * ps);
    let f10 = fsz(10.0 * ps);
    let f9 = fsz(9.0 * ps);

    // 遮罩 + 底框（模态，与技能/村庄/关卡面板同一套硬像素骨架）
    draw_rectangle(
        0.0,
        0.0,
        screen_width(),
        screen_height(),
        Color::new(0.03, 0.02, 0.05, 0.55),
    );
    widgets::pixel_frame(x, y, w, h, theme::night_solid(), theme::ink(), 2.0 * ui.s());
    widgets::corner_marks(x, y, w, h, theme::gold(), 12.0 * ps);

    let title = "魂晶商店 · SHOP";
    ptext(ui, title, x + 10.0 * ps, y + 18.0 * ps, f11, theme::gold());
    let cnt = format!("魂晶 {}", g.player.shards);
    let cw = pwid(ui, &cnt, f9);
    ptext(ui, &cnt, x + w - cw - 10.0 * ps, y + 18.0 * ps, f9, theme::paper());

    for i in 0..ROWS {
        let Some(def) = row_def(i) else { continue };
        let lv = g.shop.get(i).copied().unwrap_or(0);
        let st = shop::row_state(g.player.shards, &g.shop, def.id);
        let (rx, ry, rw, rh) = lay.row_rect(i);
        let (bg, fg) = match st {
            shop::RowState::Poor => (theme::night_soft(), theme::paper_dim()),
            shop::RowState::Ready => (theme::night(), theme::paper()),
            shop::RowState::Max => (theme::night_soft(), theme::gold()),
        };
        draw_rectangle(rx, ry, rw, rh, bg);

        let base = ry + rh * 0.72;
        let (bx, by, bw, bh) = lay.buy_rect(i);
        // 右侧预留：价格/状态那一截 + 与按钮的间距（两处都按量出来的宽算，绝不叠字）
        let ptxt = price_text(st, g.player.shards, &g.shop, def.id);
        let chip_w = pwid(ui, &ptxt, f9);
        let right_edge = bx - chip_w - 8.0 * ps;

        // ① 名字 + 等级（固定列宽：四行名字对齐）
        let head = format!("{} Lv.{}/{}", def.name, lv, shop::SHOP_MAX_LV);
        ptext(ui, &head, rx + 6.0 * ps, base, f10, fg);
        let head_w = pwid(ui, &head, f10);
        // ② 效果 → ③ 当前加成（塞不下就整段省掉，绝不与右边的价格叠字）
        let mut tx = rx + 6.0 * ps + head_w + 8.0 * ps;
        let effect = def.effect;
        let ew = pwid(ui, effect, f9);
        if tx + ew < right_edge - 4.0 * ps {
            ptext(ui, effect, tx, base, f9, theme::paper_dim());
            tx += ew + 8.0 * ps;
        }
        let cur = format!("当前 {}", shop::bonus_text(&g.shop, def.id));
        let cw2 = pwid(ui, &cur, f9);
        if tx + cw2 < right_edge {
            ptext(ui, &cur, tx, base, f9, theme::gold_dark());
        }

        // ④ 右侧：价格/缺口 + 购买按钮（灰/亮由 `shop::row_state` 决定，UI 不自己再判一套）
        ptext(
            ui,
            &ptxt,
            right_edge,
            base,
            f9,
            match st {
                shop::RowState::Ready => theme::gold(),
                _ => theme::paper_dim(),
            },
        );
        let (fill, edge, bfg) = match st {
            shop::RowState::Ready => (theme::gold_dark(), theme::gold(), theme::paper()),
            _ => (theme::night_soft(), theme::gold_dark(), theme::paper_dim()),
        };
        widgets::pixel_frame(bx, by, bw, bh, fill, edge, 1.0 * ps);
        let label = buy_text(st);
        let lw = pwid(ui, label, f9);
        ptext(ui, label, bx + (bw - lw) * 0.5, by + bh * 0.72, f9, bfg);
    }

    let foot = format!(
        "魂晶 {} · 下一级共需 {} 晶",
        g.player.shards,
        next_total_cost(&g.shop)
    );
    ptext(ui, &foot, x + 10.0 * ps, y + h - 8.0 * ps, f9, theme::paper_dim());
}

#[cfg(test)]
mod shop_panel_tests {
    use super::*;

    #[test]
    fn four_rows_are_the_four_shop_slots() {
        assert_eq!(ROWS, shop::SHOP.len(), "UI 行数必须等于数据层强化条数");
        let mut seen: Vec<u8> = Vec::new();
        for i in 0..ROWS {
            let d = row_def(i).expect("4 行每行都要有强化定义");
            assert_eq!(d.id, i as u8, "第 {i} 行必须对应 id {i}（顺序 = 存档字段顺序）");
            assert_eq!(Some(i), row_of(d.id), "id {} 的行号反查失败", d.id);
            seen.push(d.id);
        }
        assert_eq!(seen, vec![0, 1, 2, 3], "4 行必须恰好覆盖 id 0..=3");
    }

    #[test]
    fn shop_button_below_skills_button() {
        for s in [0.6, 1.0, 1.5] {
            let sw = 414.0;
            let bag = crate::ui::siege_hud::bag_rect(s, sw);
            let vil = crate::ui::siege_hud::village_rect(s, sw);
            let sie = crate::ui::siege_hud::button_rect(s, sw);
            let lvl = crate::ui::levels_panel::levels_button_rect(s, sw);
            let skl = crate::ui::skill_panel::skills_button_rect(s, sw);
            let shp = shop_button_rect(s, sw);
            // 七颗按钮同一列、同宽同高
            for (name, r) in [
                ("村庄", vil),
                ("守村", sie),
                ("关卡", lvl),
                ("技能", skl),
                ("商店", shp),
            ] {
                assert_eq!(r.0, bag.0, "{name} 按钮与背包不同列（s={s}）");
                assert_eq!(r.2, bag.2, "{name} 按钮与背包不同宽（s={s}）");
                assert_eq!(r.3, bag.3, "{name} 按钮与背包不同高（s={s}）");
            }
            // 纵向堆叠、互不重叠
            assert!(vil.1 >= bag.1 + bag.3, "村庄在背包下方（s={s}）");
            assert!(sie.1 >= vil.1 + vil.3, "守村在村庄下方（s={s}）");
            assert!(lvl.1 >= sie.1 + sie.3, "关卡在守村下方（s={s}）");
            assert!(skl.1 >= lvl.1 + lvl.3, "技能在关卡下方（s={s}）");
            assert!(
                shp.1 >= skl.1 + skl.3,
                "商店按钮必须在技能按钮下方（s={s}）：{} vs {}",
                shp.1,
                skl.1 + skl.3
            );
            // 四行面板的按钮绝不压在面板矩形里已有的那些按钮上：出界检查
            if (s - 0.6).abs() < 1e-6 {
                assert!(shp.1 + shp.3 <= 414.0, "横屏 414 高时按钮列出界：{}", shp.1 + shp.3);
                assert!(shp.1 + shp.3 <= 896.0, "竖屏放不下");
                assert!(shp.0 + shp.2 <= sw, "按钮列横向出界");
            }
        }
    }

    #[test]
    fn four_rows_inside_panel() {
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
                // 购买按钮必须整个落在自己这一行里，且四行按钮互不重叠
                let (bx, by, bw, bh) = lay.buy_rect(i);
                assert!(bx >= rx && bx + bw <= rx + rw + 0.5, "{sw}x{sh} 行 {i} 按钮横向出界");
                assert!(by >= ry && by + bh <= ry + rh + 0.5, "{sw}x{sh} 行 {i} 按钮纵向出界");
                assert!(bw > 24.0 * lay.ps && bh > 16.0 * lay.ps, "{sw}x{sh} 行 {i} 按钮太小");
            }
            // 行中心 / 按钮中心必须命中自己（绘制与点击判定同一份几何）
            for i in 0..ROWS {
                let (cx, cy) = lay.row_center(i);
                assert_eq!(lay.hit_row(cx, cy), Some(i), "{sw}x{sh} 行 {i} 中心点没命中自己");
                let (bx, by) = lay.buy_center(i);
                assert_eq!(lay.hit_buy(bx, by), Some(i), "{sw}x{sh} 行 {i} 按钮中心没命中");
            }
            // 面板不压技能栏 / 摇杆底座 / 底边线（与技能面板同一口径）
            let cell = 56.0 * s;
            let gap = 8.0 * s;
            let total = cell * 5.0 + gap * 4.0;
            let sb = ((sw - total) * 0.5, sh - cell - 22.0 * s, total, cell);
            let far = |a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)| {
                a.0 + a.2 <= b.0 + 0.01
                    || b.0 + b.2 <= a.0 + 0.01
                    || a.1 + a.3 <= b.1 + 0.01
                    || b.1 + b.3 <= a.1 + 0.01
            };
            assert!(
                far((px, py, pw, ph), sb),
                "{sw}x{sh} 面板压到技能栏：面板底 {} vs 技能栏顶 {}",
                py + ph,
                sb.1
            );
            let stk = (
                112.0 * s - 58.0 * s,
                sh - 112.0 * s - 58.0 * s,
                116.0 * s,
                116.0 * s,
            );
            assert!(far((px, py, pw, ph), stk), "{sw}x{sh} 面板压到摇杆底座");
            assert!(
                py + ph <= sh - BOTTOM_RESERVE + 0.01,
                "{sw}x{sh} 面板底越底线：{} > {}",
                py + ph,
                sh - BOTTOM_RESERVE
            );
        }
    }

    #[test]
    fn panel_covers_clicks() {
        let lay = layout(414.0, 896.0, 0.6);
        let lv = [2u8, 0, 5, 0];
        // 钱管够：状态全是 Ready/Poor 混合，点在哪都只由"面板吞不吞"决定
        let shards = 1000u32;
        let (rx, ry, rw, rh) = lay.row_rect(0);
        let in_row_text = (rx + 10.0, ry + rh * 0.5); // 行内文字区（不是按钮）
        // 关着：`covers` 为假，`input` 直接返回（不读点击）
        let closed = ShopHud::default();
        assert!(!closed.covers(&lay, in_row_text.0, in_row_text.1), "关着不许吞点击");
        assert!(!closed.is_open());
        // 开着：面板内任何一点都被吞（模态），且点到非按钮区不发指令
        let open = ShopHud {
            open: true,
            opened_at: 0.0,
        };
        assert!(open.covers(&lay, in_row_text.0, in_row_text.1), "开着要吞面板内点击");
        assert_eq!(
            point_action(&lay, shards, &lv, in_row_text.0, in_row_text.1),
            Outcome::None,
            "行内文字区不该触发购买"
        );
        // 面板内四角也算面板内（吞）
        let (px, py, pw, ph) = lay.rect;
        for (x, y) in [
            (px + 1.0, py + 1.0),
            (px + pw - 1.0, py + 1.0),
            (px + 1.0, py + ph - 1.0),
            (px + pw - 1.0, py + ph - 1.0),
        ] {
            assert!(open.covers(&lay, x, y), "({x},{y}) 在面板内却没被吞");
            assert_ne!(point_action(&lay, shards, &lv, x, y), Outcome::Close);
        }
        // 面板外：不吞 + 判 Close（触屏唯一退出口）
        for (x, y) in [
            (px - 6.0, py + ph * 0.5),
            (px + pw + 6.0, py + ph * 0.5),
            (px + pw * 0.5, py - 6.0),
            (px + pw * 0.5, py + ph + 6.0),
            (2.0, 894.0), // 左下角摇杆那块
        ] {
            assert!(!open.covers(&lay, x, y), "({x},{y}) 在面板外不该被吞");
            assert_eq!(point_action(&lay, shards, &lv, x, y), Outcome::Close, "({x},{y}) 应判关面板");
        }
    }

    #[test]
    fn poor_row_sends_nothing() {
        // 力量第 1 级 60 晶；59 晶 → Poor（判定在 `shop::row_state`，UI 不自己算）
        let lv = [0u8; shop::SHOP_SLOTS];
        let shards = 59u32;
        let id = 0u8;
        let i = row_of(id).expect("id 0 必须有行");
        assert_eq!(shop::row_state(shards, &lv, id), shop::RowState::Poor);
        let lay = layout(414.0, 896.0, 0.6);
        let (bx, by) = lay.buy_center(i);
        assert_eq!(
            point_action(&lay, shards, &lv, bx, by),
            Outcome::None,
            "钱不够时点购买按钮**什么都不许发**（不是发一条注定失败的指令）"
        );
        assert_eq!(row_cmd(shop::RowState::Poor, id), None);
        assert!(price_text(shop::RowState::Poor, shards, &lv, id).contains("差"), "钱不够要写差多少");
        // 已满级的行同样一条都不发
        let full = [shop::SHOP_MAX_LV; shop::SHOP_SLOTS];
        assert_eq!(shop::row_state(shards, &full, id), shop::RowState::Max);
        assert_eq!(point_action(&lay, shards, &full, bx, by), Outcome::None, "满级行不许发 ShopBuy");
        assert_eq!(row_cmd(shop::RowState::Max, id), None);
        assert!(price_text(shop::RowState::Max, shards, &full, id).contains("已满级"));
    }

    #[test]
    fn ready_row_sends_buy() {
        let lv = [0u8; shop::SHOP_SLOTS];
        let shards = 60u32; // 恰好够力量第 1 级
        let lay = layout(414.0, 896.0, 0.6);
        for id in 0..shop::SHOP_SLOTS as u8 {
            // 每条都按自己单价判：给足钱 → Ready
            let rich = 9999u32;
            let i = row_of(id).expect("每条强化都要有行");
            assert_eq!(shop::row_state(rich, &lv, id), shop::RowState::Ready);
            let (bx, by) = lay.buy_center(i);
            assert_eq!(
                point_action(&lay, rich, &lv, bx, by),
                Outcome::Cmd(UiCmd::ShopBuy(id)),
                "点买得起的「购买」必须发 ShopBuy({id})"
            );
        }
        // 边界：60 晶刚好买得起力量（60），买不起锐目（80）
        let i0 = row_of(0).unwrap();
        let (bx, by) = lay.buy_center(i0);
        assert_eq!(
            point_action(&lay, shards, &lv, bx, by),
            Outcome::Cmd(UiCmd::ShopBuy(0)),
            "60 晶必须买得起力量"
        );
        let i2 = row_of(2).unwrap();
        let (bx2, by2) = lay.buy_center(i2);
        assert_eq!(point_action(&lay, shards, &lv, bx2, by2), Outcome::None, "60 晶买不起锐目（80）");
    }

    #[test]
    fn open_panel_blocks_stick_zone() {
        // DOM 触控层左下热区：x ∈ [0, sw*0.46]，y ∈ [sh*0.54, sh]（与 `sync_touch_rects` 同一份算式）
        let (sw, sh, s) = (414.0, 896.0, 0.5);
        let zone = (0.0, sh * 0.54, sw * 0.46, sh * 0.46);
        let closed = ShopHud::default();
        assert!(!closed.zone_blocked(sw, sh, s, zone.0, zone.1, zone.2, zone.3), "关着不许挡摇杆热区");
        let open = ShopHud {
            open: true,
            opened_at: 0.0,
        };
        // 面板底边走进热区 → 必须挡住（否则手机上点最后两行会被摇杆热区吃掉）
        assert!(
            open.zone_blocked(sw, sh, s, zone.0, zone.1, zone.2, zone.3),
            "414×896 上面板与摇杆热区有交，必须挡"
        );
        // 完全不重叠的一块（右上角）不该被误伤
        assert!(!open.zone_blocked(sw, sh, s, sw - 60.0, 0.0, 60.0, 40.0), "右上角不该被挡");
    }

    #[test]
    fn layout_is_finite_and_footer_cost_adds_up() {
        // 退化输入不许出 NaN（窗口最小化时 sw/sh 可能是 0）
        for (sw, sh, s) in [(0.0, 0.0, 0.6), (414.0, 896.0, 0.6), (2000.0, 1200.0, 2.2)] {
            let lay = layout(sw, sh, s);
            let (x, y, w, h) = lay.rect;
            for v in [x, y, w, h, lay.row_h, lay.ps] {
                assert!(v.is_finite(), "{sw}x{sh} 几何出现 NaN/inf");
            }
            assert!(w > 0.0 && h > 0.0, "{sw}x{sh} 面板尺寸必须为正");
        }
        // 页脚"下一级共需" = 四条各买一级的价（60+60+80+70 = 270）
        assert_eq!(next_total_cost(&[0u8; shop::SHOP_SLOTS]), 270);
        // 满级的不算进去
        assert_eq!(next_total_cost(&[shop::SHOP_MAX_LV, 0, 0, 0]), 210);
        assert_eq!(next_total_cost(&[shop::SHOP_MAX_LV; shop::SHOP_SLOTS]), 0);
    }
}
