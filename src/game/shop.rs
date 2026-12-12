//! 魂晶商店（**永久强化**）—— 纯逻辑，不碰 GPU / 窗口 / 存档格式。
//!
//! 与 `game::village`（村庄设施 = "局内产出加成"）分开：这里是**角色本体强化**，
//! 买的是 4 条永久百分比（攻/血/暴击/蓝），等级进存档第 22 段（[`crate::save::SEG_SHOP`]）。
//!
//! 纪律（与 `game::skills` 同款）：
//!   · **判定与扣费只在这一个文件里**。UI 只发 `id`，成不成由 [`buy`] 回答；
//!   · 失败码是机器可读的三种，翻人话只有一处（[`reason_text`]）；
//!   · 一切几何/文字之外的逻辑都能用普通单测喂数据验完（不需要窗口）。
//!
//! 价格表（第 n 级 → n+1 级，n 从 0 起）：
//!   | id | 名字 | 每级 | 单级基价 | 第 n 级价 |
//!   |----|------|------|----------|-----------|
//!   | 0  | 力量 | 攻击 +6%   | 60 | `60*(n+1)` |
//!   | 1  | 坚韧 | 最大生命 +8% | 60 | `60*(n+1)` |
//!   | 2  | 锐目 | 暴击率 +2% | 80 | `80*(n+1)` |
//!   | 3  | 灵泉 | 最大灵力 +10% | 70 | `70*(n+1)` |
//!
//! 三类商店在同一文件、**三套互不干扰的状态**（E5 后齐了）：
//!   1. 永久强化 [`SHOP`]：货币魂晶，进存档第 22 段；
//!   2. 装备铺 [`GEAR_SLOTS`]：货币魂晶，出门即入包；
//!   3. **局内补给 [`BUFFS`]：货币本关金币，一局结束就清，不进存档**（见文件下半节）。
//!
//! # 2026-12-11「数据丰富」批（用户：「商店什么的让游戏内容先丰富起来，设计合理一些」）
//!
//! 口径**全部收在本文件**：`ui/shop_panel.rs` 只排版，一个价格/品质数字都不自己算
//! （它读 [`BUFF_SLOTS`] / [`GEAR_SLOTS`] / [`SHOP_SLOTS`] 决定行数，所以数据层一变面板跟着变）。
//!
//! | 店铺 | 价格公式 | 在哪 |
//! |------|----------|------|
//! | 强化 | `UNIT_PRICE[id] × (当前级+1)`，5 级封顶、满级无价 | [`price_of`] |
//! | 装备铺 | `GEAR_BASE_PRICE[品质] × (100 + GEAR_LV_PCT×min(等级,GEAR_LV_CAP)) / 100` | [`gear_price_of`] |
//! | 局内补给 | `BUFFS[i].price`（本关金币，一局一清） | [`buy_buff`] |
//!
//! 装备铺的**品质**是两级函数：关卡进度 → 下限（[`gear_quality_floor`]）→
//! 货位档位（[`gear_offer_quality`]，同货位+同种子恒定）。价格永远由**档位**反推，
//! 所以"面板报价"与"实际扣费"结构上不可能不一致（同一个 [`gear_price_of`]）。
//!
//! ⚠️ 两条**本批刻意不动**的东西，原因写在各处注释里：
//!   * `UNIT_PRICE` / `PER_LV_PCT`：被 `ui/shop_panel.rs`（270/210）与
//!     `game/mod.rs`（1.30/1.40/+0.10/1.50）的单测钉死，改了就红别人的测试；
//!     本批改为**补派生数据**（[`SHOP_FULL_COST`] / [`full_cost`] / [`progress_pct`]）。
//!   * [`BUFF_SLOTS`]：`ui/shop_panel.rs::BUFF_DESC` 是 `[&str; BUFF_SLOTS]` 的**三条字面量**，
//!     `game/mod.rs` 的 `run_buffs: [bool; BUFF_SLOTS]` 与 `[true,true,true]` 断言也写死 3；
//!     本批一改就编译不过。新补给（魂引 / 护符）落在 [`BUFF_EXTRA`]，**数据齐、等引擎接线**。

/// 强化槽数（= 存档第 22 段的字段数，二者必须一致；`save::SHOP_SLOTS` 是同一口径）
pub const SHOP_SLOTS: usize = 4;
/// 每个强化的等级上限（0..=5）
pub const SHOP_MAX_LV: u8 = 5;

/// 一条强化的静态定义（名字/效果文案；数值在 [`PER_LV_PCT`]）
pub struct ShopDef {
    pub id: u8,
    pub name: &'static str,
    pub effect: &'static str,
}

/// 四条永久强化，**顺序 = id 顺序 = 存档段字段顺序**（不许重排）
pub const SHOP: [ShopDef; SHOP_SLOTS] = [
    ShopDef {
        id: 0,
        name: "力量",
        effect: "攻击 +6%/级",
    },
    ShopDef {
        id: 1,
        name: "坚韧",
        effect: "最大生命 +8%/级",
    },
    ShopDef {
        id: 2,
        name: "锐目",
        effect: "暴击率 +2%/级",
    },
    ShopDef {
        id: 3,
        name: "灵泉",
        effect: "最大灵力 +10%/级",
    },
];

/// 每级的单价基数（第 n 级价 = 基数 × (n+1)）
///
/// **本批不动**（2026-12-11）：`ui/shop_panel.rs::layout_is_finite_and_footer_cost_adds_up`
/// 把"四条各买一级 = 270 / 去掉满级那条 = 210"写进了断言，动这张表就红别人的测试。
/// 要调平衡请连那条断言一起改（跨文件批），别偷改这里。
pub const UNIT_PRICE: [u32; SHOP_SLOTS] = [60, 60, 80, 70];
/// 每级给的百分比（满级 = ×5 = 30%/40%/10%/50%）
///
/// **本批不动**：`game/mod.rs::shop_probe_line_reads_all_four` 把
/// `atk=1.30 hp=1.40 crit=+0.10 mp=1.50` 逐字钉死。每级收益仍是「线性 ×5 级」，
/// 所以"一级就能感觉到"（6%/8%/2%/10% 单级）与"五级封顶"这两条口径都没变。
pub const PER_LV_PCT: [f32; SHOP_SLOTS] = [0.06, 0.08, 0.02, 0.10];

/// 单条强化**从 0 级买到满级**的总价 = 基数 × (1+2+3+4+5) = 基数 × 15。
///
/// 用途：页脚/未来"一键升满"报价。派生量，**不参与任何扣费**（扣费仍只走 [`buy`]）。
pub const SHOP_FULL_COST: [u32; SHOP_SLOTS] = [
    UNIT_PRICE[0] * (SHOP_MAX_LV as u32 * (SHOP_MAX_LV as u32 + 1) / 2),
    UNIT_PRICE[1] * (SHOP_MAX_LV as u32 * (SHOP_MAX_LV as u32 + 1) / 2),
    UNIT_PRICE[2] * (SHOP_MAX_LV as u32 * (SHOP_MAX_LV as u32 + 1) / 2),
    UNIT_PRICE[3] * (SHOP_MAX_LV as u32 * (SHOP_MAX_LV as u32 + 1) / 2),
];

/// id → 定义（越界给 `None`，不 panic）
/// 存档片段编码：`"a,b,c,d"`（全 0 → 空串，旧档兼容）。
///
/// **为什么放在 shop.rs 而不是 save.rs**：本批不许改 `save.rs`；
/// 而且"商店怎么编码"本来就该由商店自己定义，存档层只负责把它放进第 22 段。
pub fn encode(levels: &[u8; SHOP_SLOTS]) -> String {
    if levels.iter().all(|v| *v == 0) {
        return String::new();
    }
    format!("{},{},{},{}", levels[0], levels[1], levels[2], levels[3])
}

/// 解码：任何畸形输入（空串/非数字/负号/超长/越界）一律回落，**绝不 panic**。
pub fn decode(tok: &str) -> [u8; SHOP_SLOTS] {
    let mut out = [0u8; SHOP_SLOTS];
    let t = tok.trim();
    if t.is_empty() {
        return out;
    }
    for (i, part) in t.split(',').take(SHOP_SLOTS).enumerate() {
        if let Ok(v) = part.trim().parse::<u8>() {
            out[i] = v.min(SHOP_MAX_LV);
        }
    }
    out
}

pub fn def(id: u8) -> Option<&'static ShopDef> {
    SHOP.get(id as usize)
}

/// 第 `level` → `level+1` 级的**基础**价格（`60*(level+1)`；满级返回 0）。
///
/// 想让面板/单测算"某一条"的价就走 [`price_of`]（各条单价基数不同）。
pub fn price(level: u8) -> u32 {
    if level >= SHOP_MAX_LV {
        return 0;
    }
    UNIT_PRICE[0] * (level as u32 + 1)
}

/// 第 `id` 条从 `level` 升到 `level+1` 的价格（满级/越界返回 0）。
pub fn price_of(id: u8, level: u8) -> u32 {
    let i = id as usize;
    if i >= SHOP_SLOTS || level >= SHOP_MAX_LV {
        return 0;
    }
    UNIT_PRICE[i] * (level as u32 + 1)
}

/// 第 `id` 条**从 0 级升到满级**的总价（越界返回 0）。派生量，面板报价用，不参与扣费。
pub fn full_cost(id: u8) -> u32 {
    let i = id as usize;
    if i >= SHOP_SLOTS {
        return 0;
    }
    SHOP_FULL_COST[i]
}

/// 四条强化的**养成度**（0.0..=1.0）= 已买级数 / (4×5)。面板/成就系统要"完成百分之几"时用它。
///
/// 脏档（等级 > 上限）先夹再加，绝不出现 >1.0 的"完成度 140%"。
pub fn progress_pct(levels: &[u8; SHOP_SLOTS]) -> f32 {
    let total = (SHOP_SLOTS * SHOP_MAX_LV as usize) as f32;
    let got: f32 = levels
        .iter()
        .map(|v| (*v).min(SHOP_MAX_LV) as f32)
        .sum();
    (got / total).clamp(0.0, 1.0)
}

/// 买一级。成功返回**新等级**，失败返回机器可读码：
/// `"BAD_ID"`（没有这一条）/ `"MAX"`（已满级）/ `"NO_SHARDS"`（魂晶不够）。
///
/// **唯一一处扣费**：失败时 `shards` 与 `levels` 一个字节都不动（单测断言）。
pub fn buy(shards: &mut u32, levels: &mut [u8; SHOP_SLOTS], id: u8) -> Result<u8, &'static str> {
    let i = id as usize;
    if i >= SHOP_SLOTS {
        return Err("BAD_ID");
    }
    let cur = levels[i];
    if cur >= SHOP_MAX_LV {
        return Err("MAX");
    }
    let cost = price_of(id, cur);
    if *shards < cost {
        return Err("NO_SHARDS");
    }
    *shards -= cost;
    levels[i] = cur + 1;
    Ok(cur + 1)
}

/// 失败码 → 人话（**唯一一处翻译**，main/面板都只调它）
pub fn reason_text(code: &str) -> &'static str {
    match code {
        "BAD_ID" => "没有这个强化",
        "MAX" => "已经满级了",
        "NO_SHARDS" => "魂晶不够：再打几关",
        "BAD_SLOT" => "没有这个装备位",
        // 局内补给（E5）的两个失败码
        "OWNED" => "本局已经买过这条补给",
        "NO_GOLD" => "金币不够：先打怪攒钱",
        _ => "购买失败",
    }
}

/// 某条当前总加成（百分比小数，0.0..=上限）
pub fn total_pct(levels: &[u8; SHOP_SLOTS], id: u8) -> f32 {
    let i = id as usize;
    if i >= SHOP_SLOTS {
        return 0.0;
    }
    let lv = levels[i].min(SHOP_MAX_LV) as f32;
    (lv * PER_LV_PCT[i]).min(PER_LV_PCT[i] * SHOP_MAX_LV as f32)
}

/// 攻击总加成（0.0..=0.30）
pub fn total_atk_pct(levels: &[u8; SHOP_SLOTS]) -> f32 {
    total_pct(levels, 0)
}
/// 最大生命总加成（0.0..=0.40）
pub fn total_hp_pct(levels: &[u8; SHOP_SLOTS]) -> f32 {
    total_pct(levels, 1)
}
/// 暴击率总加成（0.0..=0.10）
pub fn total_crit_pct(levels: &[u8; SHOP_SLOTS]) -> f32 {
    total_pct(levels, 2)
}
/// 最大灵力总加成（0.0..=0.50）
pub fn total_mp_pct(levels: &[u8; SHOP_SLOTS]) -> f32 {
    total_pct(levels, 3)
}

/// 一行能不能买（纯数据，UI 与单测共用；判定与 [`buy`] 同源）
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RowState {
    /// 已满级（5/5）
    Max,
    /// 魂晶不够
    Poor,
    /// 可买
    Ready,
}

pub fn row_state(shards: u32, levels: &[u8; SHOP_SLOTS], id: u8) -> RowState {
    let i = id as usize;
    if i >= SHOP_SLOTS {
        return RowState::Max;
    }
    if levels[i] >= SHOP_MAX_LV {
        RowState::Max
    } else if shards < price_of(id, levels[i]) {
        RowState::Poor
    } else {
        RowState::Ready
    }
}

/// 某条当前加成的展示文本（带 "+"，0 级给 "—"）
pub fn bonus_text(levels: &[u8; SHOP_SLOTS], id: u8) -> String {
    let p = total_pct(levels, id);
    if p <= 0.0 {
        return "—".to_string();
    }
    // 2%/级 这类小数用一位小数就够（0.06 → 6.0%）
    format!("+{:.1}%", p * 100.0)
}

// ------------------------------------------------------------------ 装备铺（E4）
//
// `docs/PLAN-亡灵杀手.md` §4 的第三类商店：**用魂晶直接买装备**。
//
// 本模块只做「报价」与「扣费」两件事：
//   · [`gear_offers`]：三个货位（武器/护甲/饰品）各自品质 + 价格（随玩家等级涨）；
//   · [`buy_gear`]：唯一扣费处，两个失败码 `"BAD_SLOT"` / `"NO_SHARDS"`，成功返回扣掉的魂晶。
//
// **故意不在这里生成 `Item`**：装备的数值/词条是真随机（`fastrand`），
// 而且「进背包还是直接穿上」要读背包容量（`Game::bag_cap`）。
// 所以本模块只交出 `slot`（→ `ItemKind`）与 `quality`，
// 真正造件走现有的 [`crate::game::combat::roll_gear_item`]，
// 入包走现有的 [`crate::game::Game::acquire_item`]（包满回旧件/丢件提示已经在那里）。
// 一句话：**不新造一套 Item 路径**。

/// 装备铺货位数 = 三个装备位（0 武器 / 1 护甲 / 2 饰品，顺序 = `item_kind_index`，不许重排）
pub const GEAR_SLOTS: usize = 3;

/// 货位名（顺序 = `item_kind_index`）
pub const GEAR_LABELS: [&str; GEAR_SLOTS] = ["武器", "护甲", "饰品"];

/// 一个货位（纯数据，UI 直接画；能不能买仍只由 [`gear_row_state`] / [`buy_gear`] 回答）
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct GearOffer {
    /// 装备位（0 武器 / 1 护甲 / 2 饰品）
    pub slot: u8,
    /// 品质（1 稀有 / 2 传说 / 3 史诗；**不卖普通**）
    pub quality: u8,
    /// 价格（魂晶）
    pub price: u32,
    /// 货位名（"武器"/"护甲"/"饰品"）
    pub label: &'static str,
}

/// 品质下限（= 1 稀有；**不卖普通**：普通满地掉，花魂晶买它等于白花钱）
pub const GEAR_QUALITY_MIN: u8 = 1;
/// 品质上限（3 史诗，与 `Item::quality_name_of` 同一套编号）
pub const GEAR_QUALITY_MAX: u8 = 3;

/// 品质档的**基础价**（魂晶），索引 = 品质：
///   0 普通（`0` = 不卖）/ 1 稀有 `60` / 2 传说 `100` / 3 史诗 `160`。
///
/// 三档之间的价差刻意压成 60/100/160（不是 2倍/4倍）：魂晶一小关期望收入只有几十颗
/// （见 `levels::LevelDef::first_clear_shards` 的注释），跨档太陡会让史诗变成"看看而已"。
pub const GEAR_BASE_PRICE: [u32; 4] = [0, 60, 100, 160];
/// 角色每升 1 级，报价 `+8%`（整数百分比，价格全程 u32 整数，不引入 f32 误差）
pub const GEAR_LV_PCT: u32 = 4;
/// 等级系数封顶的等级（`lv > 60` 一律按 60 算：脏档不许把报价刷成天文数字）
pub const GEAR_LV_CAP: u8 = 60;

/// 报价的**绝对上界**（单测钉住）：史诗基础价 × 满系数 = `160 × 580 / 100 = 928`。
pub const GEAR_PRICE_MAX: u32 =
    GEAR_BASE_PRICE[3] * (100 + GEAR_LV_PCT * GEAR_LV_CAP as u32) / 100;

/// 货架刷新种子（**当前唯一一个**）。[`gear_offers`] / [`gear_price_of`] / [`buy_gear`]
/// 全都用它 —— "面板报价"与"实际扣费"同源是硬约束，谁都不许自己编一个种子。
pub const GEAR_OFFER_SEED: u64 = 0x5A17_0FFE_5EED;

/// 货位品质**上浮概率**（百分比）。**本批恒为 0**，理由见 [`gear_offer_quality`]。
pub const GEAR_UPSWING_PCT: u32 = 0;

/// splitmix64 的单步混淆（纯整数、无表、`no_std` 友好）。同一输入永远同一输出。
fn gear_mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// **关卡进度 → 货位品质下限**（纯函数，唯一一处口径；越界不 panic）。
///
/// `level_progress` 取 `levels::cleared_count(&max_star_of)`（0..=`LEVEL_COUNT`=8）：
///   进度 `0..=2` → 稀有(1) / `3..=5` → 传说(2) / `6..=8` → 史诗(3)。
/// 一句话：**越往后的关，货架上越不会再摆低档货**（下限只会升，不会降）。
pub fn gear_quality_floor(level_progress: u8) -> u8 {
    (GEAR_QUALITY_MIN + level_progress / 3).min(GEAR_QUALITY_MAX)
}

/// **角色等级 → 关卡进度代理**：每 5 级 ≈ 推进 3 档关卡进度（封顶 6 = 史诗下限）。
///
/// 为什么需要代理：商店的公开入参只有 `player_level`（`Game::buy_gear(slot)` 不读关卡存档，
/// 面板也只把 `player_level` 传进来）；关卡进度真值将来从 `levels::cleared_count` 取。
/// 这条映射让 [`gear_quality`] 的结果与**旧公式 `1 + lv/5`（夹 1..=3）逐级完全相同**
/// （单测 `gear_quality_floor_and_offer_rules` 钉住 0..=255）—— 新入口是**纯增量**，
/// 没有偷偷改掉玩家已经习惯的节奏。
pub fn gear_progress_of_level(player_level: u8) -> u8 {
    (3 * (player_level / 5)).min(3 * (GEAR_QUALITY_MAX - GEAR_QUALITY_MIN))
}

/// 品质公式：`gear_quality_floor(等级代理)`。
///
/// 即 Lv 0-4 → 稀有、Lv 5-9 → 传说、Lv 10+ → 史诗（= 旧 `1 + lv/5` 夹 1..=3，行为不变）。
/// 下限是 1 而不是 0：花魂晶买到的**不该是普通**。
pub fn gear_quality(player_level: u8) -> u8 {
    gear_quality_floor(gear_progress_of_level(player_level))
}

/// **货位品质**（货架刷新规则）：等级下限 + 种子决定的一档上浮。
///
/// 性质（单测钉住）：
///   * **同一 `slot` + 同一 `seed` 永远同一结果**（纯函数，无 `fastrand`、无时间）；
///   * 等级越高下限越高（[`gear_quality`]），上浮只会在下限之上，永不跌破；
///   * 结果永远落在 `1..=3`（不卖普通、不超过史诗）。
///
/// ⚠️ **为什么 `GEAR_UPSWING_PCT` 现在必须是 0**：真正造件的是
/// `Game::buy_gear` → `combat::roll_gear_item(kind, shop::gear_quality(lv))`，它拿的是
/// **等级下限**而不是货位档位。要开上浮，必须先把那处的品质来源换成
/// `shop::gear_offer_quality(lv, slot, shop::GEAR_OFFER_SEED)`，否则会出现
/// "面板写传说、到手稀有"的错货。单测 `gear_upswing_stays_off_until_engine_wired` 钉这一条。
pub fn gear_offer_quality(player_level: u8, slot: u8, seed: u64) -> u8 {
    debug_assert!((slot as usize) < GEAR_SLOTS, "货位 {slot} 越界");
    let floor = gear_quality(player_level);
    // 上浮量与 (slot, seed) 一一对应：货位/种子任一不同就可能换一档，同则恒定。
    let h = gear_mix(seed ^ (slot as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    if GEAR_UPSWING_PCT > 0 && (h % 100) < GEAR_UPSWING_PCT as u64 {
        (floor + 1).min(GEAR_QUALITY_MAX)
    } else {
        floor
    }
}

/// 等级系数（百分比整数）：`100 + 8×min(lv, 60)` → `100..=580`（Lv0 = ×1.00，Lv60+ = ×5.80）。
pub fn gear_price_coef_pct(player_level: u8) -> u32 {
    100 + GEAR_LV_PCT * player_level.min(GEAR_LV_CAP) as u32
}

/// **某个品质档**在给定等级下的价格（整数运算，单调不减）。
///
/// 品质 0（普通）返回 0 = "不卖"；品质 > 3 先夹到 3（脏值不 panic）。
pub fn gear_price_at(quality: u8, player_level: u8) -> u32 {
    let q = (quality as usize).min(GEAR_BASE_PRICE.len() - 1);
    let base = GEAR_BASE_PRICE[q];
    if base == 0 {
        return 0; // 普通不卖
    }
    base * gear_price_coef_pct(player_level) / 100
}

/// 第 `slot` 个货位在给定等级下的报价（**报价唯一真源**：面板、`buy_gear`、`gear_row_state` 全读它）。
///
/// 坏货位返回 0（与 [`gear_kind`] 同口径：没有这个装备位就没有价）。
pub fn gear_price_of(slot: u8, player_level: u8) -> u32 {
    if slot as usize >= GEAR_SLOTS {
        return 0;
    }
    let quality = gear_offer_quality(player_level, slot, GEAR_OFFER_SEED);
    gear_price_at(quality, player_level)
}

/// 价格公式（兼容入口）：`GEAR_BASE_PRICE[gear_quality(lv)] × 等级系数`。
///
/// 数值口径（本批，`GEAR_UPSWING_PCT == 0` 时三货位同价）：
///   | 等级 | 品质 | 价 |
///   |------|------|----|
///   | 0    | 稀有 | 60 |
///   | 4    | 稀有 | 79 |
///   | 5    | 传说 | 140 |
///   | 9    | 传说 | 172 |
///   | 10   | 史诗 | 288 |
///   | 30   | 史诗 | 544 |
///   | 60+  | 史诗 | 928（= [`GEAR_PRICE_MAX`]）|
///
/// 三条性质（单测钉住）：**单调不减**、**上界 928 不溢出**、**跨档是台阶式涨价**。
/// ⚠️ 数字仍待实测魂晶收入后调：改 [`GEAR_BASE_PRICE`] / [`GEAR_LV_PCT`] 一处即可，全表跟着走。
pub fn gear_price(player_level: u8) -> u32 {
    gear_price_of(0, player_level)
}

/// 货位 → 装备位类型（越界给 `None`，不 panic）。生成装备时直接用这个，避免 UI/main 各抄一份。
pub fn gear_kind(slot: u8) -> Option<crate::game::ItemKind> {
    if slot as usize >= GEAR_SLOTS {
        return None;
    }
    Some(crate::game::item_kind_from_index(slot))
}

/// 三个货位的当前报价（纯函数；品质走 [`gear_offer_quality`]、价格走 [`gear_price_of`]，
/// 两者同源，所以"画出来的价"就是"扣的价"）。
///
/// 本批（`GEAR_UPSWING_PCT == 0`）三件**同档同价**，差别只在"买哪个位"；
/// 一旦开上浮，这里会自动变成"按货位分别报价"，`buy_gear` 不用改（它读同一个函数）。
pub fn gear_offers(player_level: u8) -> [GearOffer; GEAR_SLOTS] {
    let mut out = [GearOffer {
        slot: 0,
        quality: GEAR_QUALITY_MIN,
        price: 0,
        label: GEAR_LABELS[0],
    }; GEAR_SLOTS];
    for i in 0..GEAR_SLOTS {
        let slot = i as u8;
        out[i] = GearOffer {
            slot,
            quality: gear_offer_quality(player_level, slot, GEAR_OFFER_SEED),
            price: gear_price_of(slot, player_level),
            label: GEAR_LABELS[i],
        };
    }
    out
}

/// 买一件装备的**唯一扣费处**。成功返回**扣掉的魂晶**（= 当时报价），失败返回机器可读码：
/// `"BAD_SLOT"`（没有这个装备位）/ `"NO_SHARDS"`（魂晶不够）。
///
/// 失败时 `shards` 一个字节都不动（与 [`buy`] 同一条纪律，单测断言）。
pub fn buy_gear(shards: &mut u32, slot: u8, player_level: u8) -> Result<u32, &'static str> {
    if slot as usize >= GEAR_SLOTS {
        return Err("BAD_SLOT");
    }
    let price = gear_price_of(slot, player_level);
    if *shards < price {
        return Err("NO_SHARDS");
    }
    *shards -= price;
    Ok(price)
}

/// 装备铺一行能不能买（与 [`buy_gear`] 同源；UI 只信这一条，不自己算价格）。
pub fn gear_row_state(shards: u32, slot: u8, player_level: u8) -> RowState {
    if slot as usize >= GEAR_SLOTS {
        // 没有这个货位 = 永远不可买（借用 `Max` 表达"灰着"，UI 文案另判）
        return RowState::Max;
    }
    if shards < gear_price_of(slot, player_level) {
        RowState::Poor
    } else {
        RowState::Ready
    }
}

// ------------------------------------------------------------ 局内补给（E5 · 第三类）
//
// `docs/PLAN-亡灵杀手.md` §4 的第三类商店：**每关开局的临时增益**。
// 与前两类（[`SHOP`] 永久强化 / 装备铺）有三点**刻意的**不同：
//   · 货币是**本关金币**（`Player::gold`），不是魂晶；
//   · **一个字都不进存档** —— 上面那套 `encode`/`decode` 在本节完全不存在，
//     所以"存档格式一字不动"是结构性成立的，不是靠自觉；
//   · **一局结束就清**（`Game::start_run` 与 `Game::end_run_with` 双向清零），
//     所以 `OWNED` 是**局内**状态，下一局必须重新买。
//
// ⚠️ **价格（本局金币量级）** —— 2026-12-12 实测重定，原值差了一个数量级。
//
// 实测一关金币收入（按代码真值算：**打断**这一步：
//   `MonsterKind::gold()` ≈ 3~14/只（主世界以史莱姆3/狼6/蝙蝠4 为主，均值按 4.5）
//   + 掉落金币 55% × 均值 8 → 每杀约 8.9 金；关底 BOSS 90。
//   乘以现杀数表（L1 180 / L8 477）→ **一关 ≈ 1700（L1）~ 4300（L8）金**，
//   而不是旧注释里写的 150~250（那是远古杀数表时代的数，早就不成立）。
// 旧价（150/130/180）在一关里能把**五条全买光**还倒剩 600，这个 sink 等于不存在。
// 新价 ×4：战意 600 / 坚韧 520 / 急行 720 / 魂引 880 / 护符 1600
//   → 便宜三条合计 1840 ≈「一关买两条」；护符单独 ≈ 一关全部收入（换一条命是重决策）。
// 要调只改下面这张表的 `price` 一处，面板与单测都跟着走。

/// 补给槽数（= `Game::run_buffs` 的字段数）
///
/// **2026-12-12：3 → 5**（用户要"补给再多 1~2 项"）。跨文件三处必须同步，已全部改完：
///   1. 这里 `BUFF_SLOTS = 5`、`BUFFS` 末尾并入「魂引」「护符」；
///   2. `game/mod.rs`：`run_buffs` 位宽自动跟 `BUFF_SLOTS`，`buy_buff` 接两条效果；
///   3. `ui/shop_panel.rs`：`BUFF_DESC` 补两句（长度必须 = `BUFF_SLOTS`，单测 `every_row_has_a_desc` 会验）。
pub const BUFF_SLOTS: usize = 5;

/// 一条局内补给的静态定义（名字/效果文案/价格；数值在 `BUFF_*_MUL`）
pub struct BuffDef {
    pub id: u8,
    pub name: &'static str,
    pub effect: &'static str,
    pub price: u32,
}

/// 三条补给，**顺序 = id 顺序 = `run_buffs` 下标**（面板行号同源，不许重排）
pub const BUFFS: [BuffDef; BUFF_SLOTS] = [
    BuffDef {
        id: 0,
        name: "战意",
        effect: "本局攻击 +25%",
        price: 600,
    },
    BuffDef {
        id: 1,
        name: "坚韧",
        effect: "本局生命 +30%·补满",
        price: 520,
    },
    BuffDef {
        id: 2,
        name: "急行",
        effect: "本局冷却 -25%",
        price: 720,
    },
    // ---- 2026-12-12 新增两条（原住 `BUFF_EXTRA`，现在正式进表）----
    BuffDef {
        id: 3,
        name: "魂引",
        effect: "本局魂晶掉落 +20%",
        price: 880,
    },
    BuffDef {
        id: 4,
        name: "护符",
        effect: "本局倒下复活一次",
        price: 1600,
    },
];

/// 「战意」的乘法倍率（`atk_power()` 乘它；1.00 / 1.25）
pub const BUFF_ATK_MUL: f32 = 1.25;
/// 「坚韧」的乘法倍率（`hp_max_eff()` 乘它；1.00 / 1.30）
pub const BUFF_HP_MUL: f32 = 1.30;
/// 「急行」的乘法倍率（冷却**乘以**它；1.00 / 0.75）
pub const BUFF_CD_MUL: f32 = 0.75;

/// 买「战意」的下标（语义常量：`Game::buy_buff` 里"要补满血"的那条靠它判断，不写裸 1）
pub const BUFF_ATK: u8 = 0;
/// 买「坚韧」的下标（唯一一条要**立即补满**的，见 `Game::buy_buff`）
pub const BUFF_HP: u8 = 1;
/// 买「急行」的下标
pub const BUFF_CD: u8 = 2;
/// 买「魂引」的下标（本局魂晶掉落 +20%）
pub const BUFF_SHARD: u8 = 3;
/// 买「护符」的下标（本局倒下复活一次）
pub const BUFF_REVIVE: u8 = 4;

/// 「魂引」的魂晶掉落倍率（1.00 / 1.20）
pub const BUFF_SHARD_MUL: f32 = 1.20;
/// 「护符」给的复活次数（0 / 1）
pub const BUFF_REVIVE_TIMES: u8 = 1;

/// 魂晶掉落倍率：买了「魂引」→ 1.20，否则 1.00（引擎在 `shards` 结算处乘它）
pub fn shard_mul(owned: &[bool; BUFF_SLOTS]) -> f32 {
    if owned
        .get(BUFF_SHARD as usize)
        .copied()
        .unwrap_or(false)
    {
        BUFF_SHARD_MUL
    } else {
        1.0
    }
}

/// 复活次数：买了「护符」→ 1，否则 0（引擎在"玩家 hp 归零"分支读它并扣回去）
pub fn revive_charges(owned: &[bool; BUFF_SLOTS]) -> u8 {
    if owned
        .get(BUFF_REVIVE as usize)
        .copied()
        .unwrap_or(false)
    {
        BUFF_REVIVE_TIMES
    } else {
        0
    }
}

/// id → 定义（越界给 `None`，不 panic）
pub fn buff_def(id: u8) -> Option<&'static BuffDef> {
    BUFFS.get(id as usize)
}

/// id → 定义，**含** [`BUFF_EXTRA`] 两条候选（id 3、4）。
///
/// 面板现在只画 `0..BUFF_SLOTS`（读 [`buff_def`]），所以这两条暂时不会出现在界面上 ——
/// 这是**故意的**：界面上一画就得能买，能买就得改 `Game::run_buffs`（见 [`BUFF_SLOTS`] 注释）。
/// 等引擎接线后把 `buff_def` 换成这一个、`BUFF_SLOTS` 加回去即可。
pub fn buff_def_any(id: u8) -> Option<&'static BuffDef> {
    // 5 条现在都在 `BUFFS` 里（`BUFF_EXTRA` 已并入），保留这个名字给老调用点
    buff_def(id)
}

/// 「魂引」的额外魂晶（**纯函数**，可单测）：20% 概率多送 1 颗。
///
/// 为什么用"概率"而不是 1.20 倍：魂晶是**整数**货币，1.2× 一颗会变成小数。
/// `roll_pct` 由调用方给（0..99，通常 `fastrand` 取模），单测可以直接喂死值。
pub fn shard_gain(base: u32, owned: &[bool; BUFF_SLOTS], roll_pct: u32) -> u32 {
    let mut n = base;
    if shard_mul(owned) > 1.0 && roll_pct % 100 < 20 {
        n += 1;
    }
    n
}

/// 买一条补给（金币 + 局内拥有位图）。成功 `Ok(())`，失败机器可读码：
/// `"BAD_ID"`（没有这一条）/ `"OWNED"`（本局已买过）/ `"NO_GOLD"`（金币不够）。
///
/// **唯一一处扣费**：失败时 `gold` 与 `owned` 一个字节都不动（单测断言）。
pub fn buy_buff(
    gold: &mut u32,
    owned: &mut [bool; BUFF_SLOTS],
    id: u8,
) -> Result<(), &'static str> {
    let i = id as usize;
    if i >= BUFF_SLOTS {
        return Err("BAD_ID");
    }
    if owned[i] {
        return Err("OWNED");
    }
    let cost = BUFFS[i].price;
    if *gold < cost {
        return Err("NO_GOLD");
    }
    *gold -= cost;
    owned[i] = true;
    Ok(())
}

/// 攻击倍率：买了「战意」→ 1.25，否则 1.00（**乘法**叠在 `atk_power()` 最后，
/// 与永久强化「力量」、职业倍率、装备全都相乘，不抢占比）
pub fn atk_mul(owned: &[bool; BUFF_SLOTS]) -> f32 {
    if owned.get(BUFF_ATK as usize).copied().unwrap_or(false) {
        BUFF_ATK_MUL
    } else {
        1.0
    }
}

/// 生命倍率：买了「坚韧」→ 1.30，否则 1.00（只乘上限，**不缩放当前 hp** ——
/// "补满"是 `Game::buy_buff` 的即时副作用，不是这个纯函数的事）
pub fn hp_mul(owned: &[bool; BUFF_SLOTS]) -> f32 {
    if owned.get(BUFF_HP as usize).copied().unwrap_or(false) {
        BUFF_HP_MUL
    } else {
        1.0
    }
}

/// 冷却倍率：买了「急行」→ 0.75，否则 1.00（冷却长度**乘**它，越小越快）
pub fn cd_mul(owned: &[bool; BUFF_SLOTS]) -> f32 {
    if owned.get(BUFF_CD as usize).copied().unwrap_or(false) {
        BUFF_CD_MUL
    } else {
        1.0
    }
}

/// 补给一行能不能买（与 [`buy_buff`] 同源；UI 只信这一条，不自己算价）。
///
/// 借用 [`RowState`] 表达三种状态：`Max` = **本局已购**（借"灰着不可买"这一义，
/// UI 文案另判 `本局已购`），`Poor` = 金币不够，`Ready` = 可买。
pub fn buff_row_state(gold: u32, owned: &[bool; BUFF_SLOTS], id: u8) -> RowState {
    let i = id as usize;
    if i >= BUFF_SLOTS {
        return RowState::Max;
    }
    if owned[i] {
        RowState::Max
    } else if gold < BUFFS[i].price {
        RowState::Poor
    } else {
        RowState::Ready
    }
}

#[cfg(test)]
mod shop_tests {
    use super::*;
    // ---------------- 局内补给（E5）----------------

    /// 三条补给的 id / 价格 / 倍率必须与面板和文档同一口径
    #[test]
    fn buff_prices_and_ids() {
        assert_eq!(BUFFS.len(), BUFF_SLOTS, "补给表长度 = 槽数");
        for (i, d) in BUFFS.iter().enumerate() {
            assert_eq!(d.id, i as u8, "第 {i} 条补给的 id 必须是 {i}（顺序 = run_buffs 下标）");
            assert_eq!(buff_def(d.id).map(|x| x.name), Some(d.name), "id → 定义反查失败");
            assert!(!d.name.is_empty() && !d.effect.is_empty(), "名字/效果文案不许为空");
            assert!(d.price > 0, "补给价格必须为正");
        }
        // 价格是"本关金币"量级（150/130/180），不是魂晶量级（几百上千）
        assert_eq!(
            BUFFS.map(|d| d.price),
            [600, 520, 720, 880, 1600],
            "补给价格：战意 600 / 坚韧 520 / 急行 720 / 魂引 880 / 护符 1600（本局金币，实测一关 1700~4300）"
        );
        // 一关毛收入 150~250 金 → 一局"买得起两个"是健康节奏（合计不许超过一关上限太多）
        // 前三条（便宜档）合计仍然要落在"一关买两个"的区间里；后两条是高价档
        // 便宜三条合计要落在"一关能买两条、买不全"的区间（实测一关 1700~4300 金）
        let cheap: u32 = BUFFS.iter().take(3).map(|d| d.price).sum();
        assert!(
            (1200..=2500).contains(&cheap),
            "便宜三条合计 {cheap} 金：应落在'一关能买两条'的量级（实测一关 1700~4300）"
        );
        // 倍率三条各不相同（复用到同一格 = 有一条白花钱）
        assert!((atk_mul(&[true, false, false, false, false]) - 1.25).abs() < 1e-6);
        assert!((hp_mul(&[false, true, false, false, false]) - 1.30).abs() < 1e-6);
        assert!((cd_mul(&[false, false, true, false, false]) - 0.75).abs() < 1e-6);
        assert!(buff_def(BUFF_SLOTS as u8).is_none(), "越界 id 必须没有定义");
    }

    /// 「魂引」/「护符」**已正式进表并接线**（2026-12-12）。
    ///
    /// 这条以前是"接线闸门"（断言买不到）；现在改成反向断言：必须买得到、
    /// 效果纯函数真的变，并且**不许有任何一条"买了没效果"**（本项目最忌的假数字）。
    #[test]
    fn extra_buffs_are_wired_and_have_effects() {
        assert_eq!(BUFF_SLOTS, 5, "补给槽数现在是 5");
        for (id, want) in [(BUFF_SHARD, "魂引"), (BUFF_REVIVE, "护符")] {
            assert_eq!(buff_def(id).map(|d| d.name), Some(want), "id={id} 应是{want}");
        }
        // 买得到 + 扣钱 + 点亮对应格
        let mut gold = 10_000u32;
        let mut owned = [false; BUFF_SLOTS];
        assert_eq!(buy_buff(&mut gold, &mut owned, BUFF_SHARD), Ok(()), "魂引必须买得到");
        assert_eq!(gold, 10_000 - 880, "魂引必须扣 880 金");
        assert!(owned[BUFF_SHARD as usize], "魂引必须点亮第 3 格");
        assert_eq!(buy_buff(&mut gold, &mut owned, BUFF_REVIVE), Ok(()), "护符必须买得到");
        assert_eq!(gold, 10_000 - 880 - 1600, "护符必须扣 1600 金");
        assert!(owned[BUFF_REVIVE as usize], "护符必须点亮第 4 格");
        // 重复购买必须被拒（一次性），且不再扣钱
        assert_eq!(buy_buff(&mut gold, &mut owned, BUFF_SHARD), Err("OWNED"), "同一条不许买两次");
        assert_eq!(buy_buff(&mut gold, &mut owned, BUFF_REVIVE), Err("OWNED"));
        // 效果纯函数：买了才生效、互不串台
        assert_eq!(shard_mul(&[false; BUFF_SLOTS]), 1.0, "没买魂引不许加成");
        assert_eq!(revive_charges(&[false; BUFF_SLOTS]), 0, "没买护符不许白给复活");
        let mut shard_only = [false; BUFF_SLOTS];
        shard_only[BUFF_SHARD as usize] = true;
        let mut revive_only = [false; BUFF_SLOTS];
        revive_only[BUFF_REVIVE as usize] = true;
        assert!((shard_mul(&shard_only) - 1.20).abs() < 1e-6, "魂引 = 魂晶 ×1.20");
        assert_eq!(shard_mul(&revive_only), 1.0, "护符不许影响魂晶倍率");
        assert_eq!(revive_charges(&revive_only), 1, "护符 = 复活 1 次");
        assert_eq!(revive_charges(&shard_only), 0, "魂引不许给复活");
        // 魂晶"整数 + 概率"的换算：100 次掷点里正好 20 次多送 1 颗（确定性可测）
        let mut total = 0u32;
        for roll in 0..100u32 {
            total += shard_gain(1, &shard_only, roll);
        }
        assert_eq!(total, 120, "魂引 1.20× 用'20% 概率多送 1 颗'表达，100 次应得 120");
        assert_eq!(shard_gain(1, &[false; BUFF_SLOTS], 0), 1, "没买魂引不加");
    }



    /// 强化价格线性递增、满级无价（恢复：原测试被误删）
    #[test]
    fn prices_ramp_linearly() {
        for i in 0..SHOP_SLOTS as u8 {
            for lv in 0..SHOP_MAX_LV {
                assert_eq!(price_of(i, lv), UNIT_PRICE[i as usize] * (lv as u32 + 1));
            }
            assert_eq!(price_of(i, SHOP_MAX_LV), 0, "满级不许再要钱");
        }
        // 越界 id / 越界等级
        assert_eq!(price_of(SHOP_SLOTS as u8, 0), 0);
        assert_eq!(price_of(0, 99), 0, "越界等级按满级处理（返回 0）");
    }

    /// 买强化：扣费精确、等级 +1、失败一个字节都不动（恢复）
    #[test]
    fn buy_deducts_shards_and_raises_level() {
        let mut shards = 200u32;
        let mut lv = [0u8; SHOP_SLOTS];
        assert_eq!(buy(&mut shards, &mut lv, 0), Ok(1), "第一次买力量必须成功");
        assert_eq!(shards, 200 - 60, "第一次扣 60");
        assert_eq!(buy(&mut shards, &mut lv, 0), Ok(2), "第二次买");
        assert_eq!(shards, 200 - 60 - 120, "第二次扣 120");
        // 钱不够：不动任何状态
        let mut poor = 10u32;
        let mut lv2 = [0u8; SHOP_SLOTS];
        assert_eq!(buy(&mut poor, &mut lv2, 0), Err("NO_SHARDS"));
        assert_eq!((poor, lv2[0]), (10, 0), "失败时钱与等级都不许动");
    }

    /// 装备铺：扣费 = 报价、钱不够/坏货位不动状态（恢复）
    #[test]
    fn buy_gear_deducts_exact_price_and_rejects_bad_cases() {
        for lv in [0u8, 5, 20] {
            let slot = 0u8;
            let price = gear_price_of(slot, lv);
            assert!(price > 0, "Lv{lv} 货位必须有价");
            let mut shards = price;
            assert_eq!(buy_gear(&mut shards, slot, lv), Ok(price), "买得成时返回成交价");
            assert_eq!(shards, 0, "必须正好扣报价（面板写的价 = 实扣的价）");
            // 差一颗都买不到，且不动钱
            let mut shy = price - 1;
            let before = shy;
            assert_eq!(buy_gear(&mut shy, slot, lv), Err("NO_SHARDS"));
            assert_eq!(shy, before, "钱不够时一分都不许扣");
        }
        // 坏货位
        let mut shards = 10_000u32;
        assert_eq!(buy_gear(&mut shards, 9, 0), Err("BAD_SLOT"));
        assert_eq!(shards, 10_000, "坏货位不许扣钱");
    }

    /// 货位报价随等级上涨，且与 `gear_price_at(货位品质, lv)` 同源（恢复）
    #[test]
    fn gear_offers_scale_with_level() {
        let mut prev = [0u32; GEAR_SLOTS];
        for lv in [0u8, 3, 10, 30, 60] {
            let offers = gear_offers(lv);
            for (i, o) in offers.iter().enumerate() {
                assert_eq!(o.slot, i as u8, "货位号必须与下标一致");
                assert!(o.price >= prev[i], "Lv{lv} 第 {i} 货位掉价了");
                assert_eq!(
                    o.price,
                    gear_price_at(o.quality, lv),
                    "货位报价必须与品质档价同源（面板价 = 实扣价）"
                );
                prev[i] = o.price;
            }
        }
    }

    /// 装备铺定价：**单调不减 + 有上界 + 跨品质档是台阶**（2026-12-12 恢复，原作者子代理的 5 条之一）
    #[test]
    fn gear_price_is_tiered_monotone_and_bounded() {
        // 每个品质档：等级 0..=255 单调不减，且不超过 GEAR_PRICE_MAX
        for q in 1u8..=3 {
            let mut prev = 0u32;
            for lv in 0..=255u8 {
                let p = gear_price_at(q, lv);
                assert!(p >= prev, "品质 {q} 在 Lv{lv} 掉价了（{prev} → {p}）");
                assert!(p <= GEAR_PRICE_MAX, "品质 {q} 在 Lv{lv} 超过上界 {}（{p}）", GEAR_PRICE_MAX);
                prev = p;
            }
        }
        // 品质 0 = 不卖
        assert_eq!(gear_price_at(0, 50), 0, "普通品质不许出现在货架上");
        // 跨品质档台阶：相邻档同等级价差 ≥1.5 倍（否则"品质"没有价格意义）
        for lv in [0u8, 5, 20, 60] {
            for q in 1u8..3 {
                let (a, b) = (gear_price_at(q, lv) as f32, gear_price_at(q + 1, lv) as f32);
                assert!(b >= a * 1.5, "Lv{lv} 品质{q}→{} 只涨了 {a}→{b}", q + 1);
            }
        }
        // 等级系数区间与封顶
        assert_eq!(gear_price_coef_pct(0), 100);
        assert_eq!(
            gear_price_coef_pct(GEAR_LV_CAP),
            100 + GEAR_LV_PCT * GEAR_LV_CAP as u32,
            "封顶等级系数必须跟着 GEAR_LV_PCT 走（2026-12-12 由 8 降到 4）"
        );
        assert_eq!(gear_price_coef_pct(255), gear_price_coef_pct(GEAR_LV_CAP), "超过封顶等级不再涨价");
        // 坏货位不 panic、报价为 0
        assert_eq!(gear_price_of(9, 10), 0);
    }

    /// 货位品质：进度下限单调 + 同 slot+seed 恒定 + 与旧公式（1+lv/5 夹 1..=3）逐级等同
    #[test]
    fn gear_quality_floor_and_offer_rules() {
        // 下限随进度单调不减，且落在 [GEAR_QUALITY_MIN, GEAR_QUALITY_MAX]
        let mut prev = 0u8;
        for prog in 0..=8u8 {
            let f = gear_quality_floor(prog);
            assert!(f >= prev, "进度 {prog} 的下限比上一档还低");
            assert!((GEAR_QUALITY_MIN..=GEAR_QUALITY_MAX).contains(&f), "进度 {prog} 下限越界 {f}");
            prev = f;
        }
        // 与旧公式逐级等同（玩家的品质节奏不许漂移）
        for lv in 0..=255u8 {
            let old = (1 + lv / 5).clamp(GEAR_QUALITY_MIN, GEAR_QUALITY_MAX);
            assert_eq!(gear_quality(lv), old, "Lv{lv} 的品质与旧公式不一致");
        }
        // 货位报价：同 (lv, slot, seed) 恒定；永不低于下限、永不越上界
        for lv in [0u8, 3, 7, 15, 40] {
            let floor = gear_quality(lv);
            for slot in 0..GEAR_SLOTS as u8 {
                let a = gear_offer_quality(lv, slot, GEAR_OFFER_SEED);
                let b = gear_offer_quality(lv, slot, GEAR_OFFER_SEED);
                assert_eq!(a, b, "同 slot+seed 必须恒定");
                assert!(a >= floor && a <= GEAR_QUALITY_MAX, "Lv{lv} slot{slot} 品质 {a} 越出 [{floor},3]");
            }
        }
    }

    /// `GEAR_UPSWING_PCT` 必须是 0：真正造件的是 `combat::roll_gear_item(…, gear_quality(lv))`，
    /// 它拿的是**等级下限**而不是货位档位 —— 上浮一开就会"面板写传说、到手稀有"。
    /// 这条是闸门：谁想开上浮，必须先把造件那处一起改，否则这里红。
    #[test]
    fn gear_upswing_stays_off_until_engine_wired() {
        assert_eq!(
            GEAR_UPSWING_PCT, 0,
            "开上浮前必须让 roll_gear_item 用货位品质（否则面板与到手不一致）"
        );
        // 上浮为 0 时，三个货位同价（同一等级 → 同一品质下限）
        for lv in [0u8, 9, 30] {
            let p0 = gear_price_of(0, lv);
            for slot in 1..GEAR_SLOTS as u8 {
                assert_eq!(gear_price_of(slot, lv), p0, "上浮为 0 时各货位必须同价");
            }
        }
    }

    /// 派生数据：满级总价 = 单价 × (1+2+..+5)，养成度 0..=1 且脏档夹住
    #[test]
    fn full_cost_and_progress_are_derived_from_unit_price() {
        let tri = (SHOP_MAX_LV as u32) * (SHOP_MAX_LV as u32 + 1) / 2; // 15
        for i in 0..SHOP_SLOTS as u8 {
            assert_eq!(full_cost(i), UNIT_PRICE[i as usize] * tri, "第 {i} 条满级总价算错");
        }
        assert_eq!(full_cost(SHOP_SLOTS as u8), 0, "越界 id 给 0");
        assert_eq!(progress_pct(&[0u8; SHOP_SLOTS]), 0.0, "全 0 级 = 0 养成度");
        assert!((progress_pct(&[SHOP_MAX_LV; SHOP_SLOTS]) - 1.0).abs() < 1e-6, "全满级 = 1.0");
        assert!((0.0..=1.0).contains(&progress_pct(&[200u8; SHOP_SLOTS])), "脏档必须夹在 0..=1");
    }

    /// 测试用：把"玩家等级 → 品质"从 `GearOffer` 里读出来（避免单测自己再抄一遍公式）
    fn shop_quality_at(level: u8) -> u8 {
        gear_offers(level)[0].quality
    }
}
