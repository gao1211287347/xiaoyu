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

/// 装备铺行数 = 三个装备位（`shop::GEAR_SLOTS`）
pub const GEAR_ROWS: usize = shop::GEAR_SLOTS;

/// 面板顶部三个页签（**顺序 = `UiCmd::ShopTab` 的取值**：0 强化 / 1 装备铺 / 2 补给）
pub const TABS: [&str; 3] = ["强化", "装备铺", "补给"];

/// 页签 0 是魂晶强化（默认页），1 是装备铺，2 是**局内补给**（本关金币，一局清空）
pub const TAB_ENHANCE: u8 = 0;
pub const TAB_GEAR: u8 = 1;
pub const TAB_BUFF: u8 = 2;

/// 补给行数 = 数据层补给槽数（`shop::BUFF_SLOTS`；数据层变了这里跟着变，单测会红）
pub const BUFF_ROWS: usize = shop::BUFF_SLOTS;

/// 补给第 `i` 行 → 定义（**顺序 = `shop::BUFFS` 顺序 = id 顺序**，不另抄名字表）
pub fn buff_row_def(i: usize) -> Option<&'static shop::BuffDef> {
    shop::buff_def(i as u8)
}

/// `Tab` 键的循环目标：0 → 1 → 2 → 0（三个页签都要能到，`% TABS.len()` 永不出界）
pub fn next_tab(cur: u8) -> u8 {
    (cur % TABS.len() as u8 + 1) % TABS.len() as u8
}

/// 底边永久留空（技能栏顶边在 sh-78s；面板底绝不越过 sh-47 —— 与技能/关卡/村庄面板同一口径）
const BOTTOM_RESERVE: f32 = 47.0;
/// 顶边下限（不压角色面板/小地图那条带）
const TOP_MIN: f32 = 26.0;
/// 开面板后的点击穿透保护窗口（秒）。0.15 足够跨过"同一帧注入的按下+抬起"。
const CLICK_THROUGH_GUARD: f64 = 0.15;
/// 购买按钮宽度（ps 单位）：`差 40 晶` / `已满级` 这两条最长文案要放得下
pub const BUY_W: f32 = 64.0;
/// 标题带高度（ps）：标题 + 右上角魂晶余额那一行
pub const HEAD_H: f32 = 28.0;
/// 页签条高度（ps）。行区从 `HEAD_H + TAB_H` 开始 —— 两页共用同一份行区几何，
/// 切页签时行高/行位置**一个像素都不跳**（否则玩家会有"面板在抖"的错觉）。
pub const TAB_H: f32 = 30.0;
/// 页签之间的横向间距（ps）
const TAB_GAP: f32 = 6.0;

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

/// 面板点击的**唯一判定**（纯函数）：`(面板几何, 页签, 魂晶, 强化等级, 玩家等级, 点)` → 做什么。
///
/// `Hud::input` 只负责"读一次点击 + 按这个结果办"，所以整条
/// 「点哪个点 → 发哪条 `UiCmd`」都能在单测里喂坐标验完。
///
/// 判定顺序：面板外 → 页签 → 当前页的行（强化页只认 `shop::row_state`，
/// 装备铺只认 `shop::gear_row_state`，两页的"能不能买"都不在 UI 里算）。
#[allow(clippy::too_many_arguments)]
pub fn point_action(
    lay: &ShopLayout,
    tab: u8,
    shards: u32,
    levels: &[u8; shop::SHOP_SLOTS],
    player_level: u8,
    px: f32,
    py: f32,
) -> Outcome {
    if !lay.covers(px, py) {
        return Outcome::Close;
    }
    // ① 页签永远可点（不管当前哪一页、钱够不够）
    if let Some(t) = lay.hit_tab(px, py) {
        return Outcome::Cmd(UiCmd::ShopTab(t as u8));
    }
    // ② 只有按在**购买按钮**上才算（魂晶是高价值资源，行内空白不触发购买）
    let Some(i) = lay.hit_buy(px, py) else {
        return Outcome::None;
    };
    if tab == TAB_GEAR {
        // 装备铺：第 i 行 = 第 i 个装备位；第 4 行几何存在但那页只有 3 行（点它什么都不发）
        if i >= GEAR_ROWS {
            return Outcome::None;
        }
        let slot = i as u8;
        return match shop::gear_row_state(shards, slot, player_level) {
            shop::RowState::Ready => Outcome::Cmd(UiCmd::ShopBuyGear(slot)),
            shop::RowState::Poor | shop::RowState::Max => Outcome::None,
        };
    }
    // 补给页走 [`buff_point_action`]（它要金币 + 局内位图，参数集不同）。
    // 这里必须**显式早退**：否则补给页第 i 行的购买按钮会误发 `ShopBuy(id)`
    // 去买强化（花的是魂晶）—— 页签隔离的单测钉这一条。
    if tab == TAB_BUFF {
        return Outcome::None;
    }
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

/// 装备铺一行能不能买（**只信 `shop::gear_row_state`**，UI 不自己算价）
pub fn gear_row_cmd(state: shop::RowState, slot: u8) -> Option<UiCmd> {
    match state {
        shop::RowState::Ready => Some(UiCmd::ShopBuyGear(slot)),
        shop::RowState::Poor | shop::RowState::Max => None,
    }
}

/// 装备铺的价格/缺口文字（纯函数；价格来自 `shop::gear_offers`，这里只排版）
pub fn gear_price_text(state: shop::RowState, price: u32, shards: u32) -> String {
    match state {
        shop::RowState::Ready => format!("{price}晶"),
        shop::RowState::Poor => format!("差 {} 晶", price.saturating_sub(shards)),
        shop::RowState::Max => "不可买".to_string(),
    }
}

/// 装备铺购买按钮上的文案
pub fn gear_buy_text(state: shop::RowState) -> &'static str {
    match state {
        shop::RowState::Ready => "购买",
        shop::RowState::Poor => "缺晶",
        shop::RowState::Max => "不可买",
    }
}

/// **补给页**点击的判定（纯函数）：面板外 → 关；点页签 → `ShopTab`；
/// 点「购买」且金币够且没买过 → `ShopBuyBuff(id)`；其余（钱不够 / 本局已购 / 第 4 行空几何）
/// **什么都不发**（与强化页同一条纪律：灰着的按钮不是"点了会失败"，而是"发都不发"）。
///
/// 判定顺序与 `point_action` 逐字一致，只是数据源换成 `(金币, 局内位图)`。
pub fn buff_point_action(
    lay: &ShopLayout,
    gold: u32,
    owned: &[bool; shop::BUFF_SLOTS],
    px: f32,
    py: f32,
) -> Outcome {
    if !lay.covers(px, py) {
        return Outcome::Close;
    }
    if let Some(t) = lay.hit_tab(px, py) {
        return Outcome::Cmd(UiCmd::ShopTab(t as u8));
    }
    let Some(i) = lay.hit_buy(px, py) else {
        return Outcome::None;
    };
    if i >= BUFF_ROWS {
        return Outcome::None;
    }
    let Some(def) = buff_row_def(i) else {
        return Outcome::None;
    };
    match shop::buff_row_state(gold, owned, def.id) {
        shop::RowState::Ready => Outcome::Cmd(UiCmd::ShopBuyBuff(def.id)),
        shop::RowState::Poor | shop::RowState::Max => Outcome::None,
    }
}

/// 补给行的价格/缺口文字（纯函数；价格来自 `shop::BUFFS`，这里只排版）
pub fn buff_price_text(state: shop::RowState, price: u32, gold: u32) -> String {
    match state {
        shop::RowState::Ready => format!("{price}金"),
        shop::RowState::Poor => format!("差 {} 金", price.saturating_sub(gold)),
        shop::RowState::Max => "本局已购".to_string(),
    }
}

/// 补给行购买按钮上的文案（`Max` 在补给页 = 本局已购）
pub fn buff_buy_text(state: shop::RowState) -> &'static str {
    match state {
        shop::RowState::Ready | shop::RowState::Poor => "购买",
        shop::RowState::Max => "已购",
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
    // 4 行 + 标题带 28ps + 页签条 30ps + 页脚 28ps；行距按可用高度压缩，但**下限 28ps**（手指能按）
    let chrome = (HEAD_H + TAB_H + 28.0) * ps;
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
    /// 行区顶边（标题带 + 页签条之下）。两页共用，切页签行位置不跳。
    pub fn rows_top(&self) -> f32 {
        self.rect.1 + (HEAD_H + TAB_H) * self.ps
    }
    /// 第 `i` 行（0..4）矩形。**两页共用同一份几何**（装备铺只有前 3 行）。
    pub fn row_rect(&self, i: usize) -> (f32, f32, f32, f32) {
        let (x, _, w, _) = self.rect;
        let pad = 8.0 * self.ps;
        (
            x + pad,
            self.rows_top() + i as f32 * self.row_h,
            w - pad * 2.0,
            self.row_h - 2.0 * self.ps,
        )
    }
    /// 第 `i` 个页签（0 强化 / 1 装备铺）的矩形（命中与绘制同一份几何）。
    pub fn tab_rect(&self, i: usize) -> (f32, f32, f32, f32) {
        let (x, y, w, _) = self.rect;
        let pad = 8.0 * self.ps;
        let gap = TAB_GAP * self.ps;
        // 页签等分：`n` 个页签 + `n-1` 道间距（2 页签时与旧几何等价，3 页签自动变窄）
        let n = TABS.len() as f32;
        let tw = ((w - pad * 2.0 - gap * (n - 1.0)) / n).min(120.0 * self.ps);
        (
            x + pad + i as f32 * (tw + gap),
            y + HEAD_H * self.ps + 3.0 * self.ps,
            tw,
            TAB_H * self.ps - 6.0 * self.ps,
        )
    }
    /// 这个点落在第几个页签上
    pub fn hit_tab(&self, px: f32, py: f32) -> Option<usize> {
        (0..TABS.len()).find(|i| {
            let (tx, ty, tw, th) = self.tab_rect(*i);
            px >= tx && px <= tx + tw && py >= ty && py <= ty + th
        })
    }
    pub fn tab_center(&self, i: usize) -> (f32, f32) {
        let (tx, ty, tw, th) = self.tab_rect(i);
        (tx + tw * 0.5, ty + th * 0.5)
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

/// 面板状态（UI 自己的开关 + 页签，**都不进存档**）。
pub struct ShopHud {
    open: bool,
    /// 打开的时刻（秒）。用来吃掉"开面板那一次点击"（与技能/关卡面板同一个实测 bug：
    /// 点按钮开面板时同一次 LMB 会被面板当成"点了第一行"→ 一键既开面板又买东西）。
    opened_at: f64,
    /// 当前页签：0 强化 / 1 装备铺（`TABS` 下标）。**纯会话内状态**，不写存档。
    tab: u8,
}

impl Default for ShopHud {
    fn default() -> Self {
        Self {
            open: false,
            opened_at: 0.0,
            tab: TAB_ENHANCE,
        }
    }
}

impl ShopHud {
    pub fn is_open(&self) -> bool {
        self.open
    }
    /// 当前页签（0 强化 / 1 装备铺）
    pub fn tab(&self) -> u8 {
        self.tab
    }
    /// 切页签（**只翻页签，不动 `open`/`opened_at`**）：越界值夹到 0..=1，绝不 panic。
    ///
    /// 「切页签不重置面板开合」是单测 `tab_switch_keeps_state` 钉的硬约束：
    /// 以前有人把 `set_tab` 写成顺手 `opened_at = get_time()`，结果每切一次页签
    /// 就白送一次 0.15s 的点击穿透保护（手感像"点了没反应"）。
    pub fn set_tab(&mut self, tab: u8) {
        self.tab = tab.min(TABS.len() as u8 - 1);
    }
    /// `Tab` 键：三个页签循环切（强化 → 装备铺 → 补给 → 强化）
    pub fn toggle_tab(&mut self) {
        self.set_tab(next_tab(self.tab));
    }
    pub fn toggle(&mut self) {
        self.open = !self.open;
        if self.open {
            self.opened_at = get_time();
            // 每次开面板都从"强化"页开始（页签是会话内小状态，不该跨开关记忆）
            self.tab = TAB_ENHANCE;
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

    /// 处理点击：点页签 → `ShopTab`；点「购买」且买得起 → `ShopBuy(id)` / `ShopBuyGear(slot)`；
    /// 钱不够/已满级/坏货位 → **什么都不发**；点面板外 → 关（触屏上唯一的退出口）。
    ///
    /// `player_level` 只给装备铺的报价用（`shop::gear_row_state`），**不改任何状态**。
    #[allow(clippy::too_many_arguments)] // 四份只读数据（魂晶/强化/等级/金币+补给）+ 出参，各有出处
    pub fn input(
        &mut self,
        lay: &ShopLayout,
        shards: u32,
        levels: &[u8; shop::SHOP_SLOTS],
        player_level: u8,
        gold: u32,
        buffs: &[bool; shop::BUFF_SLOTS],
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
        // 补给页取的是另一个参数集（金币 + 局内位图），几何/页签/关闭的判定共用
        let act = if self.tab == TAB_BUFF {
            buff_point_action(lay, gold, buffs, p.x, p.y)
        } else {
            point_action(lay, self.tab, shards, levels, player_level, p.x, p.y)
        };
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

/// 页签上的两个按钮（纯绘制；点击判定在 [`ShopLayout::hit_tab`]）。
fn draw_tabs(ui: &mut Ui, lay: &ShopLayout, cur: u8, f10: f32) {
    let ps = lay.ps;
    for i in 0..TABS.len() {
        let (tx, ty, tw, th) = lay.tab_rect(i);
        let on = i as u8 == cur;
        let (fill, edge, fg) = if on {
            (theme::gold_dark(), theme::gold(), theme::paper())
        } else {
            (theme::night_soft(), theme::ink(), theme::paper_dim())
        };
        widgets::pixel_frame(tx, ty, tw, th, fill, edge, 1.0 * ps);
        let lw = pwid(ui, TABS[i], f10);
        ptext(ui, TABS[i], tx + (tw - lw) * 0.5, ty + th * 0.74, f10, fg);
    }
}

/// 画「强化」页（4 行：名字/等级 · 效果 · 当前加成 · 价格 + 购买）。
fn draw_enhance_rows(ui: &mut Ui, g: &Game, lay: &ShopLayout, f10: f32, f9: f32) {
    let ps = lay.ps;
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
}

/// 画「装备铺」页（3 行：货位 · 品质 · 说明 · 价格 + 购买）。
///
/// 品质色走 `Item::quality_color`（与背包/掉落的装备颜色**同一处**配色），
/// 这样"商店里紫色 = 史诗 = 背包里紫色"不会跑偏。
fn draw_gear_rows(ui: &mut Ui, g: &Game, lay: &ShopLayout, f10: f32, f9: f32) {
    let ps = lay.ps;
    let lv8 = g.player.level.min(u8::MAX as u32) as u8;
    let offers = shop::gear_offers(lv8);
    for i in 0..GEAR_ROWS {
        let o = offers[i];
        let st = shop::gear_row_state(g.player.shards, o.slot, lv8);
        let (rx, ry, rw, rh) = lay.row_rect(i);
        let bg = match st {
            shop::RowState::Ready => theme::night(),
            _ => theme::night_soft(),
        };
        draw_rectangle(rx, ry, rw, rh, bg);

        let base = ry + rh * 0.72;
        let (bx, by, bw, bh) = lay.buy_rect(i);
        let ptxt = gear_price_text(st, o.price, g.player.shards);
        let chip_w = pwid(ui, &ptxt, f9);
        let right_edge = bx - chip_w - 8.0 * ps;

        // ① 货位 · 品质（品质色）
        let head = format!("{} · {}", o.label, crate::game::Item::quality_name_of(o.quality));
        ptext(
            ui,
            &head,
            rx + 6.0 * ps,
            base,
            f10,
            crate::game::Item::quality_color(o.quality),
        );
        let head_w = pwid(ui, &head, f10);
        // ② 一句话说明（塞不下就整段省掉，绝不与价格叠字）
        let hint = "随机词条";
        let hw = pwid(ui, hint, f9);
        let tx = rx + 6.0 * ps + head_w + 8.0 * ps;
        if tx + hw < right_edge - 4.0 * ps {
            ptext(ui, hint, tx, base, f9, theme::paper_dim());
        }

        // ③ 价格/缺口 + 购买按钮（灰/亮由 `shop::gear_row_state` 决定）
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
        let label = gear_buy_text(st);
        let lw = pwid(ui, label, f9);
        ptext(ui, label, bx + (bw - lw) * 0.5, by + bh * 0.72, f9, bfg);
    }
}

/// 画「补给」页（3 行：名字 · 效果 · 价格/缺口 + 购买/已购）。
///
/// 与前两页的两点不同：价格单位是**金**（本关金币），`已购` 是**局内**状态
/// （一局结束就清，所以这里读的是 `g.run_buffs`，不是任何存档字段）。
fn draw_buff_rows(ui: &mut Ui, g: &Game, lay: &ShopLayout, f10: f32, f9: f32) {
    let ps = lay.ps;
    let gold = g.player.gold;
    for i in 0..BUFF_ROWS {
        let Some(def) = buff_row_def(i) else { continue };
        let st = shop::buff_row_state(gold, &g.run_buffs, def.id);
        let (rx, ry, rw, rh) = lay.row_rect(i);
        // 灰（钱不够 / 本局已购）与亮（现在能买）两档。**已购也要灰** ——
        // 不然"已经花过钱了"比"现在能买"更显眼，玩家会以为还能再点一次。
        let (bg, fg) = match st {
            shop::RowState::Poor | shop::RowState::Max => (theme::night_soft(), theme::paper_dim()),
            shop::RowState::Ready => (theme::night(), theme::paper()),
        };
        draw_rectangle(rx, ry, rw, rh, bg);

        let base = ry + rh * 0.72;
        let (bx, by, bw, bh) = lay.buy_rect(i);
        let ptxt = buff_price_text(st, def.price, gold);
        let chip_w = pwid(ui, &ptxt, f9);
        let right_edge = bx - chip_w - 8.0 * ps;

        // ① 名字
        ptext(ui, def.name, rx + 6.0 * ps, base, f10, fg);
        let head_w = pwid(ui, def.name, f10);
        // ② 效果（塞不下就整段省掉，绝不与右边的价格叠字）
        let tx = rx + 6.0 * ps + head_w + 8.0 * ps;
        let ew = pwid(ui, def.effect, f9);
        if tx + ew < right_edge - 4.0 * ps {
            ptext(ui, def.effect, tx, base, f9, theme::paper_dim());
        }
        // ③ 价格/缺口（灰）+ ④ 购买/已购按钮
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
        let label = buff_buy_text(st);
        let lw = pwid(ui, label, f9);
        ptext(ui, label, bx + (bw - lw) * 0.5, by + bh * 0.72, f9, bfg);
    }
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

    // 标题跟着页签换：补给页卖的是"一局"，别让玩家以为花的是魂晶
    let title = if hud.tab() == TAB_BUFF {
        "局内补给 · SUPPLY"
    } else {
        "魂晶商店 · SHOP"
    };
    ptext(ui, title, x + 10.0 * ps, y + 18.0 * ps, f11, theme::gold());
    // 标题右上角余额：补给页花的是**本关金币**，别把两种货币混着显示
    let cnt = if hud.tab() == TAB_BUFF {
        format!("金币 {}", g.player.gold)
    } else {
        format!("魂晶 {}", g.player.shards)
    };
    let cw = pwid(ui, &cnt, f9);
    ptext(ui, &cnt, x + w - cw - 10.0 * ps, y + 18.0 * ps, f9, theme::paper());

    // 页签条：两页**共用同一份行区几何**，切页签只换内容不换位置
    let cur = hud.tab();
    draw_tabs(ui, lay, cur, f10);

    if cur == TAB_BUFF {
        draw_buff_rows(ui, g, lay, f10, f9);
        let foot = format!("本局金币 {} · 补给一局有效，收尾即清空（不存档）", g.player.gold);
        ptext(ui, &foot, x + 10.0 * ps, y + h - 8.0 * ps, f9, theme::paper_dim());
        return;
    }

    if cur == TAB_GEAR {
        draw_gear_rows(ui, g, lay, f10, f9);
        let foot = format!("魂晶 {} · 买到即入包（更强的自动换上）", g.player.shards);
        ptext(ui, &foot, x + 10.0 * ps, y + h - 8.0 * ps, f9, theme::paper_dim());
        return;
    }

    draw_enhance_rows(ui, g, lay, f10, f9);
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
            opened_at: f64::NEG_INFINITY,
            tab: TAB_ENHANCE,
        };
        assert!(open.covers(&lay, in_row_text.0, in_row_text.1), "开着要吞面板内点击");
        assert_eq!(
            point_action(&lay, TAB_ENHANCE, shards, &lv, 1, in_row_text.0, in_row_text.1),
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
            assert_ne!(point_action(&lay, TAB_ENHANCE, shards, &lv, 1, x, y), Outcome::Close);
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
            assert_eq!(point_action(&lay, TAB_ENHANCE, shards, &lv, 1, x, y), Outcome::Close, "({x},{y}) 应判关面板");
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
            point_action(&lay, TAB_ENHANCE, shards, &lv, 1, bx, by),
            Outcome::None,
            "钱不够时点购买按钮**什么都不许发**（不是发一条注定失败的指令）"
        );
        assert_eq!(row_cmd(shop::RowState::Poor, id), None);
        assert!(price_text(shop::RowState::Poor, shards, &lv, id).contains("差"), "钱不够要写差多少");
        // 已满级的行同样一条都不发
        let full = [shop::SHOP_MAX_LV; shop::SHOP_SLOTS];
        assert_eq!(shop::row_state(shards, &full, id), shop::RowState::Max);
        assert_eq!(point_action(&lay, TAB_ENHANCE, shards, &full, 1, bx, by), Outcome::None, "满级行不许发 ShopBuy");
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
                point_action(&lay, TAB_ENHANCE, rich, &lv, 1, bx, by),
                Outcome::Cmd(UiCmd::ShopBuy(id)),
                "点买得起的「购买」必须发 ShopBuy({id})"
            );
        }
        // 边界：60 晶刚好买得起力量（60），买不起锐目（80）
        let i0 = row_of(0).unwrap();
        let (bx, by) = lay.buy_center(i0);
        assert_eq!(
            point_action(&lay, TAB_ENHANCE, shards, &lv, 1, bx, by),
            Outcome::Cmd(UiCmd::ShopBuy(0)),
            "60 晶必须买得起力量"
        );
        let i2 = row_of(2).unwrap();
        let (bx2, by2) = lay.buy_center(i2);
        assert_eq!(point_action(&lay, TAB_ENHANCE, shards, &lv, 1, bx2, by2), Outcome::None, "60 晶买不起锐目（80）");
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
            opened_at: f64::NEG_INFINITY,
            tab: TAB_ENHANCE,
        };
        // 面板底边走进热区 → 必须挡住（否则手机上点最后两行会被摇杆热区吃掉）
        assert!(
            open.zone_blocked(sw, sh, s, zone.0, zone.1, zone.2, zone.3),
            "414×896 上面板与摇杆热区有交，必须挡"
        );
        // 完全不重叠的一块（右上角）不该被误伤
        assert!(!open.zone_blocked(sw, sh, s, sw - 60.0, 0.0, 60.0, 40.0), "右上角不该被挡");
    }

    /// 页签名与数据层口径一致，且**切页签不动面板开合/开合时刻**。
    #[test]
    fn tab_switch_keeps_state() {
        assert_eq!(TABS.len(), 3, "三个页签：强化 / 装备铺 / 补给");
        assert_eq!(TABS[0], "强化");
        assert_eq!(TABS[1], "装备铺");
        assert_eq!(TABS[2], "补给");
        assert_eq!(TAB_ENHANCE, 0);
        assert_eq!(TAB_GEAR, 1);
        assert_eq!(TAB_BUFF, 2);
        assert_eq!(GEAR_ROWS, shop::GEAR_SLOTS, "装备铺行数 = 数据层货位数");
        assert_eq!(BUFF_ROWS, shop::BUFF_SLOTS, "补给行数 = 数据层补给槽数");

        // 开着的面板切页签：**还开着**、`opened_at` 一个字节不动（不白送点击穿透保护）
        let mut hud = ShopHud {
            open: true,
            opened_at: 1234.5,
            tab: TAB_ENHANCE,
        };
        assert_eq!(hud.tab(), TAB_ENHANCE, "默认页是强化");
        hud.set_tab(TAB_GEAR);
        assert!(hud.is_open(), "切页签不许把面板关掉");
        assert_eq!(hud.opened_at, 1234.5, "切页签不许重置 opened_at（否则 0.15s 点击白穿透）");
        assert_eq!(hud.tab(), TAB_GEAR);
        // 脏值夹住，不 panic、不越界
        hud.set_tab(9);
        assert_eq!(hud.tab(), TAB_BUFF, "越界页签必须夹到最后一页（补给）");
        hud.set_tab(0);
        assert_eq!(hud.tab(), TAB_ENHANCE);
        // `Tab` 键三页循环（0 → 1 → 2 → 0），开合仍然不变
        hud.toggle_tab();
        assert_eq!(hud.tab(), TAB_GEAR);
        hud.toggle_tab();
        assert_eq!(hud.tab(), TAB_BUFF, "Tab 必须能到补给页");
        hud.toggle_tab();
        assert_eq!(hud.tab(), TAB_ENHANCE, "三页签必须循环回强化");
        assert!(hud.is_open(), "来回切页签也不许关面板");
        assert_eq!(hud.opened_at, 1234.5);

        // 关掉再打开 → 回到强化页（页签是会话内小状态，不跨开关记忆）
        hud.close();
        assert!(!hud.is_open());

        // 两个页签共用的行区几何完全相同：同一份 `row_rect`，切页签行位置不跳
        let lay = layout(414.0, 896.0, 0.6);
        for i in 0..ROWS {
            assert_eq!(lay.row_rect(i).1, lay.rows_top() + i as f32 * lay.row_h);
        }
    }

    /// 页签几何 + 装备铺点击：都在面板内、不压行区、买得起的发 `ShopBuyGear`，买不起的一条不发。
    #[test]
    fn gear_tab_geometry_and_click() {
        for (sw, sh, s) in [(414.0, 896.0, 0.6), (896.0, 414.0, 0.6), (1280.0, 813.0, 0.8)] {
            let lay = layout(sw, sh, s);
            let (px, py, pw, ph) = lay.rect;
            // 两个页签：在面板内、互不重叠、整个落在行区之上（绝不盖住第一行的购买按钮）
            let (t0x, t0y, t0w, t0h) = lay.tab_rect(0);
            let (t1x, t1y, t1w, t1h) = lay.tab_rect(1);
            assert!(t0x >= px && t0x + t0w <= px + pw + 0.5, "{sw}x{sh} 页签0 横向出界");
            assert!(t1x >= t0x + t0w, "{sw}x{sh} 页面签重叠");
            assert!(t1x + t1w <= px + pw + 0.5, "{sw}x{sh} 页签1 横向出界");
            assert!(t0y >= py && t0y + t0h <= py + ph + 0.5, "{sw}x{sh} 页签纵向出界");
            assert!(t1y + t1h <= py + ph + 0.5);
            assert!(t0h >= 20.0 * lay.ps, "{sw}x{sh} 页签太扁，手指按不到：{}", t0h);
            let (r0x, r0y, _, _) = lay.row_rect(0);
            assert!(t0y + t0h <= r0y + 0.01, "{sw}x{sh} 页签压住第一行（{t0y}+{t0h} vs {r0y}）");
            assert!(t1y + t1h <= r0y + 0.01);
            // 页签中心必须命中自己
            for i in 0..TABS.len() {
                let (cx, cy) = lay.tab_center(i);
                assert_eq!(lay.hit_tab(cx, cy), Some(i), "{sw}x{sh} 页签 {i} 中心没命中");
                assert_eq!(
                    point_action(&lay, TAB_ENHANCE, 9999, &[0u8; shop::SHOP_SLOTS], 1, cx, cy),
                    Outcome::Cmd(UiCmd::ShopTab(i as u8)),
                    "{sw}x{sh} 点页签 {i} 必须发 ShopTab({i})"
                );
            }
            // 装备铺三行：买得起 → ShopBuyGear(槽位)；买不起 → 什么都不发
            let rich = 99_999u32;
            for slot in 0..GEAR_ROWS as u8 {
                let (bx, by) = lay.buy_center(slot as usize);
                assert_eq!(
                    point_action(&lay, TAB_GEAR, rich, &[0u8; shop::SHOP_SLOTS], 1, bx, by),
                    Outcome::Cmd(UiCmd::ShopBuyGear(slot)),
                    "{sw}x{sh} 装备铺第 {slot} 行点购买必须发 ShopBuyGear({slot})"
                );
                // 同一颗按钮在**强化页**上绝不是装备指令（页签隔离）
                assert!(
                    !matches!(
                        point_action(&lay, TAB_ENHANCE, rich, &[0u8; shop::SHOP_SLOTS], 1, bx, by),
                        Outcome::Cmd(UiCmd::ShopBuyGear(_))
                    ),
                    "{sw}x{sh} 强化页不许发装备指令"
                );
            }
            // 装备铺只有 3 行：几何上存在的第 4 行必须点不出东西
            let (b3x, b3y) = lay.buy_center(GEAR_ROWS);
            assert_eq!(
                point_action(&lay, TAB_GEAR, rich, &[0u8; shop::SHOP_SLOTS], 1, b3x, b3y),
                Outcome::None,
                "{sw}x{sh} 装备铺第 4 行（无货位）不许发指令"
            );
            // 钱不够：一条都不发（不是发注定失败的指令）
            let poor = 1u32;
            let (bx, by) = lay.buy_center(0);
            assert_eq!(
                point_action(&lay, TAB_GEAR, poor, &[0u8; shop::SHOP_SLOTS], 1, bx, by),
                Outcome::None,
                "{sw}x{sh} 魂晶不够时装备铺不许发 ShopBuyGear"
            );
            assert_eq!(gear_row_cmd(shop::RowState::Poor, 0), None);
            assert!(gear_price_text(shop::RowState::Poor, 80, 30).contains("差"));
            assert_eq!(gear_buy_text(shop::RowState::Poor), "缺晶");
        }
    }

    /// 补给页（第三页签）：三个页签都能点到、三行买得起才发 `ShopBuyBuff(id)`、
    /// 已购/没钱一条都不发、**强化页与补给页互不串指令**（页签隔离）。
    #[test]
    fn buff_tab_routes_only_buy_buff() {
        for (sw, sh, s) in [(414.0, 896.0, 0.6), (896.0, 414.0, 0.6), (1280.0, 813.0, 0.8)] {
            let lay = layout(sw, sh, s);
            let none = [false; shop::BUFF_SLOTS];
            let zero_lv = [0u8; shop::SHOP_SLOTS];

            // ① 三个页签：中心命中自己，且第 3 个发 ShopTab(2)（补给页的唯一入口）
            for i in 0..TABS.len() {
                let (cx, cy) = lay.tab_center(i);
                assert_eq!(lay.hit_tab(cx, cy), Some(i), "{sw}x{sh} 页签 {i} 中心没命中");
                assert_eq!(
                    buff_point_action(&lay, 99_999, &none, cx, cy),
                    Outcome::Cmd(UiCmd::ShopTab(i as u8)),
                    "{sw}x{sh} 补给页点页签 {i} 必须发 ShopTab({i})"
                );
            }
            assert_eq!(TABS[TAB_BUFF as usize], "补给", "第三页签名字");

            // ② 三行买得起 → ShopBuyBuff(id)；本局已购 / 金币不够 → 一条都不发
            for i in 0..BUFF_ROWS {
                let (bx, by) = lay.buy_center(i);
                assert_eq!(
                    buff_point_action(&lay, 99_999, &none, bx, by),
                    Outcome::Cmd(UiCmd::ShopBuyBuff(i as u8)),
                    "{sw}x{sh} 补给第 {i} 行买得起必须发 ShopBuyBuff({i})"
                );
                let mut owned = none;
                owned[i] = true;
                assert_eq!(
                    buff_point_action(&lay, 99_999, &owned, bx, by),
                    Outcome::None,
                    "{sw}x{sh} 第 {i} 行本局已购不许再发指令"
                );
                // 页签隔离：同一颗按钮在**强化页**上绝不发补给指令
                assert!(
                    !matches!(
                        point_action(&lay, TAB_ENHANCE, 99_999, &zero_lv, 1, bx, by),
                        Outcome::Cmd(UiCmd::ShopBuyBuff(_))
                    ),
                    "{sw}x{sh} 强化页不许发 ShopBuyBuff"
                );
            }
            let (bx, by) = lay.buy_center(0);
            assert_eq!(
                buff_point_action(&lay, 0, &none, bx, by),
                Outcome::None,
                "{sw}x{sh} 金币为 0 时不许发 ShopBuyBuff"
            );
            // ③ 反向隔离：补给页的按钮走 `point_action` 时**绝不**花魂晶买强化（第 4 行空几何同理）
            assert_eq!(
                point_action(&lay, TAB_BUFF, 99_999, &zero_lv, 1, bx, by),
                Outcome::None,
                "{sw}x{sh} 补给页不许落进 ShopBuy（会花魂晶）"
            );
            let (b3x, b3y) = lay.buy_center(BUFF_ROWS);
            assert_eq!(
                buff_point_action(&lay, 99_999, &none, b3x, b3y),
                Outcome::None,
                "{sw}x{sh} 补给的第四行（无槽位）不许发指令"
            );
            // ④ 面板外 → 关（触屏唯一退出口）
            assert_eq!(
                buff_point_action(&lay, 99_999, &none, 0.0, 0.0),
                Outcome::Close,
                "{sw}x{sh} 点面板外必须关面板"
            );
        }
        // ⑤ 文案：没钱 → 差 N 金（灰）；已购 → 本局已购（灰）；可买 → 价格
        assert_eq!(buff_price_text(shop::RowState::Poor, 120, 30), "差 90 金");
        assert_eq!(buff_price_text(shop::RowState::Max, 120, 999), "本局已购");
        assert_eq!(buff_price_text(shop::RowState::Ready, 120, 999), "120金");
        assert_eq!(buff_buy_text(shop::RowState::Ready), "购买");
        assert_eq!(buff_buy_text(shop::RowState::Max), "已购");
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
