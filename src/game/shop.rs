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
pub const UNIT_PRICE: [u32; SHOP_SLOTS] = [60, 60, 80, 70];
/// 每级给的百分比（满级 = ×5）
pub const PER_LV_PCT: [f32; SHOP_SLOTS] = [0.06, 0.08, 0.02, 0.10];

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

/// 品质公式：`1 + 玩家等级/5`，夹在 `1..=3`。
///
/// 即 Lv 1-4 → 稀有、Lv 5-9 → 传说、Lv 10+ → 史诗。
/// 下限是 1 而不是 0：花魂晶买到的**不该是普通**（普通满地掉，白花钱）。
pub fn gear_quality(player_level: u8) -> u8 {
    (1 + player_level / 5).min(3)
}

/// 价格公式：`60 + 20 * 玩家等级`（等级先夹到 0..=60 防溢出：`20*255` 也放得下 u32，
/// 但报价表不该被脏档刷出天文数字）。
///
/// ⚠️ **数字待实测魂晶收入后调**：60/20 现在只按「一关掉 ~40-80 晶、3 关够一件」粗估，
/// 不是平衡结论。等 `[shop]` 探针/实机跑出魂晶产出速率再改这里**一处**即可。
pub fn gear_price(player_level: u8) -> u32 {
    60 + 20 * player_level.min(60) as u32
}

/// 货位 → 装备位类型（越界给 `None`，不 panic）。生成装备时直接用这个，避免 UI/main 各抄一份。
pub fn gear_kind(slot: u8) -> Option<crate::game::ItemKind> {
    if slot as usize >= GEAR_SLOTS {
        return None;
    }
    Some(crate::game::item_kind_from_index(slot))
}

/// 三个货位的当前报价（纯函数；同一等级下三件同品质同价，差别在"买哪个位"）。
pub fn gear_offers(player_level: u8) -> [GearOffer; GEAR_SLOTS] {
    let quality = gear_quality(player_level);
    let price = gear_price(player_level);
    let mut out = [GearOffer {
        slot: 0,
        quality,
        price,
        label: GEAR_LABELS[0],
    }; GEAR_SLOTS];
    for i in 0..GEAR_SLOTS {
        out[i] = GearOffer {
            slot: i as u8,
            quality,
            price,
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
    let price = gear_price(player_level);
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
    if shards < gear_price(player_level) {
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
// ⚠️ **价格待实测后调**：120/100/140 是按「一关毛收入约 150~250 金、买 1~2 个」粗估的，
// 不是平衡结论。要调只改下面这张表的 `price` 一处，面板与单测都跟着走。

/// 补给槽数（= `Game::run_buffs` 的字段数；数据层变了面板行数跟着变，单测会红）
pub const BUFF_SLOTS: usize = 3;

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
        price: 120,
    },
    BuffDef {
        id: 1,
        name: "坚韧",
        effect: "本局生命 +30%·补满",
        price: 100,
    },
    BuffDef {
        id: 2,
        name: "急行",
        effect: "本局冷却 -25%",
        price: 140,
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

/// id → 定义（越界给 `None`，不 panic）
pub fn buff_def(id: u8) -> Option<&'static BuffDef> {
    BUFFS.get(id as usize)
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
        // 价格是"本关金币"量级（120/100/140），不是魂晶量级（几百上千）
        assert_eq!(BUFFS.map(|d| d.price), [120, 100, 140], "补给价格：战意 120 / 坚韧 100 / 急行 140");
        // 倍率三条各不相同（复用到同一格 = 有一条白花钱）
        assert!((atk_mul(&[true, false, false]) - 1.25).abs() < 1e-6);
        assert!((hp_mul(&[false, true, false]) - 1.30).abs() < 1e-6);
        assert!((cd_mul(&[false, false, true]) - 0.75).abs() < 1e-6);
        assert!(buff_def(BUFF_SLOTS as u8).is_none(), "越界 id 必须没有定义");
    }

    /// 买一条：金币正好扣掉价格，位图对应位置亮
    #[test]
    fn buy_buff_deducts_gold() {
        let mut gold = 500u32;
        let mut owned = [false; BUFF_SLOTS];
        assert_eq!(buy_buff(&mut gold, &mut owned, BUFF_ATK), Ok(()));
        assert_eq!(gold, 500 - BUFFS[0].price, "金币必须正好扣掉价格");
        assert_eq!(owned, [true, false, false], "只亮买到的那一格");
        assert_eq!(buff_row_state(gold, &owned, BUFF_ATK), RowState::Max, "买到后行状态 = 已购");
        // 第二条（坚韧）还能买，价格独立
        assert_eq!(buy_buff(&mut gold, &mut owned, BUFF_HP), Ok(()));
        assert_eq!(gold, 500 - BUFFS[0].price - BUFFS[1].price);
        assert_eq!(owned, [true, true, false]);
    }

    /// 同一条买两次 → `"OWNED"`，且**金币一分不扣**（幂等，不重复收费）
    #[test]
    fn buy_buff_twice_is_owned() {
        let mut gold = 1000u32;
        let mut owned = [false; BUFF_SLOTS];
        assert_eq!(buy_buff(&mut gold, &mut owned, BUFF_CD), Ok(()));
        let after_first = gold;
        assert_eq!(buy_buff(&mut gold, &mut owned, BUFF_CD), Err("OWNED"));
        assert_eq!(gold, after_first, "重复购买不许再扣钱");
        assert!(owned[BUFF_CD as usize], "位图不许被第二次购买抹掉");
    }

    /// 金币不够 → `"NO_GOLD"`，`gold` 与 `owned` 一个字节都不动（与 `buy` 同一条纪律）
    #[test]
    fn buy_buff_rejects_poor() {
        let mut gold = BUFFS[0].price - 1;
        let mut owned = [false; BUFF_SLOTS];
        assert_eq!(buy_buff(&mut gold, &mut owned, BUFF_ATK), Err("NO_GOLD"));
        assert_eq!(gold, BUFFS[0].price - 1, "失败不许扣钱");
        assert_eq!(owned, [false, false, false], "失败不许点亮位图");
        assert_eq!(buff_row_state(gold, &owned, BUFF_ATK), RowState::Poor, "钱不够 → Poor（灰）");
        // 坏 id 两条路径都拒
        assert_eq!(buy_buff(&mut gold, &mut owned, 9), Err("BAD_ID"));
        assert_eq!(buff_row_state(gold, &owned, 9), RowState::Max, "越界 id 永远不可买");
        // 失败码有人话（唯一翻译处）
        assert_eq!(reason_text("OWNED"), "本局已经买过这条补给");
        assert_eq!(reason_text("NO_GOLD"), "金币不够：先打怪攒钱");
    }

    /// 没买任何补给 → 三个倍率都是 1.0（默认值绝不能悄悄给加成）
    #[test]
    fn buff_muls_default_one() {
        let none = [false; BUFF_SLOTS];
        assert_eq!(atk_mul(&none), 1.0);
        assert_eq!(hp_mul(&none), 1.0);
        assert_eq!(cd_mul(&none), 1.0);
        // 全买：三条互不串味（战意不影响冷却，急行不影响攻击）
        let all = [true; BUFF_SLOTS];
        assert_eq!(atk_mul(&all), 1.25);
        assert_eq!(hp_mul(&all), 1.30);
        assert_eq!(cd_mul(&all), 0.75);
        let only_cd = [false, false, true];
        assert_eq!(atk_mul(&only_cd), 1.0, "只买急行不许加攻击");
        assert_eq!(hp_mul(&only_cd), 1.0, "只买急行不许加生命");
    }


    #[test]
    fn prices_ramp_linearly() {
        // 基础价 60*(n+1)：60/120/180/240/300，满级 0
        assert_eq!(
            (0..=SHOP_MAX_LV).map(price).collect::<Vec<u32>>(),
            vec![60, 120, 180, 240, 300, 0],
            "基础价必须线性递增，满级返回 0"
        );
        // 每条各自的单价基数：60 / 60 / 80 / 70
        for id in 0..SHOP_SLOTS as u8 {
            for lv in 0..SHOP_MAX_LV {
                assert_eq!(
                    price_of(id, lv),
                    UNIT_PRICE[id as usize] * (lv as u32 + 1),
                    "id {id} 第 {lv} 级价不对"
                );
            }
            assert_eq!(price_of(id, SHOP_MAX_LV), 0, "id {id} 满级必须没有价格");
        }
        assert_eq!(price_of(9, 0), 0, "越界 id 不许给价格");
    }

    #[test]
    fn buy_deducts_shards_and_raises_level() {
        let mut shards = 200u32;
        let mut lv = [0u8; SHOP_SLOTS];
        assert_eq!(buy(&mut shards, &mut lv, 0), Ok(1), "第一次买力量必须成功");
        assert_eq!(shards, 140, "扣掉第 1 级价 60");
        assert_eq!(lv[0], 1);
        assert_eq!(buy(&mut shards, &mut lv, 0), Ok(2), "第二次买");
        assert_eq!(shards, 20, "第 2 级价 120（140-120）");
        assert_eq!(lv, [2, 0, 0, 0], "其它三条一个字节都不许动");
        // 越界 id
        assert_eq!(buy(&mut shards, &mut lv, 7), Err("BAD_ID"));
        assert_eq!(shards, 20);
    }

    #[test]
    fn buy_rejects_when_poor() {
        let mut shards = 59u32;
        let mut lv = [0u8; SHOP_SLOTS];
        assert_eq!(buy(&mut shards, &mut lv, 0), Err("NO_SHARDS"));
        assert_eq!(shards, 59, "魂晶不够时一分都不许扣");
        assert_eq!(lv, [0; SHOP_SLOTS], "魂晶不够时等级不许动");
        // 恰好够（边界）
        shards = 60;
        assert_eq!(buy(&mut shards, &mut lv, 0), Ok(1));
        assert_eq!(shards, 0);
        // 锐目单价 80：79 不够、80 够
        let mut s2 = 79u32;
        let mut l2 = [0u8; SHOP_SLOTS];
        assert_eq!(buy(&mut s2, &mut l2, 2), Err("NO_SHARDS"));
        s2 = 80;
        assert_eq!(buy(&mut s2, &mut l2, 2), Ok(1));
    }

    #[test]
    fn buy_caps_at_5() {
        let mut shards = u32::MAX;
        let mut lv = [0u8; SHOP_SLOTS];
        for want in 1..=SHOP_MAX_LV {
            assert_eq!(buy(&mut shards, &mut lv, 3), Ok(want), "第 {want} 级");
        }
        let left = shards;
        assert_eq!(buy(&mut shards, &mut lv, 3), Err("MAX"), "满级后不许再买");
        assert_eq!(shards, left, "满级后一分都不许扣");
        assert_eq!(lv[3], SHOP_MAX_LV);
        assert_eq!(row_state(shards, &lv, 3), RowState::Max);
        // 满级总价 = 70*(1+2+3+4+5) = 1050
        assert_eq!(u32::MAX - left, 1050, "灵泉满级总价应为 1050");
    }

    #[test]
    fn bonus_pct_scales_with_level() {
        let mut lv = [0u8; SHOP_SLOTS];
        for l in 0..=SHOP_MAX_LV {
            lv = [l; SHOP_SLOTS];
            let f = l as f32;
            assert!((total_atk_pct(&lv) - 0.06 * f).abs() < 1e-5, "攻击 {l} 级");
            assert!((total_hp_pct(&lv) - 0.08 * f).abs() < 1e-5, "生命 {l} 级");
            assert!((total_crit_pct(&lv) - 0.02 * f).abs() < 1e-5, "暴击 {l} 级");
            assert!((total_mp_pct(&lv) - 0.10 * f).abs() < 1e-5, "灵力 {l} 级");
        }
        // 满级（5 级）：30% / 40% / 10% / 50%
        let full = [SHOP_MAX_LV; SHOP_SLOTS];
        assert!((total_atk_pct(&full) - 0.30).abs() < 1e-5, "满级攻击 +30%");
        assert!((total_hp_pct(&full) - 0.40).abs() < 1e-5, "满级生命 +40%");
        assert!((total_crit_pct(&full) - 0.10).abs() < 1e-5, "满级暴击 +10%");
        assert!((total_mp_pct(&full) - 0.50).abs() < 1e-5, "满级灵力 +50%");
        // 脏档（超上限值）必须夹住，不许出现 +300% 攻击
        let dirty = [200u8; SHOP_SLOTS];
        assert!((total_atk_pct(&dirty) - 0.30).abs() < 1e-5, "脏档必须夹到上限");
        // 空档全 0
        assert_eq!(total_atk_pct(&[0; SHOP_SLOTS]), 0.0);
        assert_eq!(bonus_text(&[0; SHOP_SLOTS], 0), "—");
        assert_eq!(bonus_text(&[2, 0, 0, 0], 0), "+12.0%");
    }

    #[test]
    fn shop_segment_roundtrip() {
        // 复用现有 SEG_SHOP 编解码：买完之后过一遍 save 的编码/解码必须原样回来
        use crate::save;
        assert_eq!(save::SHOP_SLOTS, SHOP_SLOTS, "UI/逻辑层槽数必须与存档段一致");
        let mut shards = 5000u32;
        let mut lv = [0u8; SHOP_SLOTS];
        for (id, times) in [(0u8, 5usize), (1, 2), (2, 3), (3, 5)] {
            for _ in 0..times {
                buy(&mut shards, &mut lv, id).expect("钱够就必须买得成");
            }
        }
        assert_eq!(lv, [5, 2, 3, 5]);
        // 编解码用**本模块自带**的实现（存档层只负责把它放进 `SEG_SHOP` 那一段）
        let text = encode(&lv);
        assert_eq!(decode(&text), lv, "商店等级必须原样往返");
        // 全 0 → 空串（旧档兼容），解回来仍是全 0
        let text0 = encode(&[0; SHOP_SLOTS]);
        assert_eq!(text0, "", "全 0 必须编成空串（老档第 22 段是空的）");
        assert_eq!(decode(&text0), [0; SHOP_SLOTS]);
        // 畸形一律安全回落
        for bad in ["", "  ", "abc", "9", "1,2", "1,2,3,4,5,6", "-1,-2,-3,-4", "255,255,255,255"] {
            let d = decode(bad);
            for v in d.iter() {
                assert!(*v <= SHOP_MAX_LV, "坏档 {:?} 不许让等级越界", bad);
            }
        }
    }

    #[test]
    fn row_state_tracks_shards_and_cap() {
        let mut lv = [0u8; SHOP_SLOTS];
        assert_eq!(row_state(59, &lv, 0), RowState::Poor);
        assert_eq!(row_state(60, &lv, 0), RowState::Ready);
        lv[0] = SHOP_MAX_LV;
        assert_eq!(row_state(u32::MAX, &lv, 0), RowState::Max);
        assert_eq!(reaseg_guard(), 4);
    }

    /// 小锚点：槽数不许被谁偷偷改成 3 或 5（存档段字段数是硬约束）
    fn reaseg_guard() -> usize {
        SHOP.len()
    }

    // ------------------------------------------------ 装备铺（E4）

    /// 报价随等级涨：价格严格递增、品质单调不降且夹在 1..=3、三行货位名/序号固定。
    #[test]
    fn gear_offers_scale_with_level() {
        assert_eq!(GEAR_SLOTS, 3, "三个装备位：武器/护甲/饰品");
        assert_eq!(GEAR_LABELS, ["武器", "护甲", "饰品"], "货位顺序 = item_kind_index");
        let mut prev_price = 0u32;
        let mut prev_q = 0u8;
        for lv in 0..=60u8 {
            let offs = gear_offers(lv);
            for (i, o) in offs.iter().enumerate() {
                assert_eq!(o.slot, i as u8, "第 {i} 个货位 slot 自述必须等于下标");
                assert_eq!(o.label, GEAR_LABELS[i], "第 {i} 个货位名字不许错位");
            }
            let price = offs[0].price;
            assert_eq!(price, 60 + 20 * lv as u32, "Lv{lv} 价格必须严格按 60+20*lv");
            assert_eq!(offs[1].price, price, "同等级三件同价");
            assert_eq!(offs[2].price, price, "同等级三件同价");
            if lv > 0 {
                assert!(price > prev_price, "Lv{lv} 价格必须比上一级贵");
            }
            prev_price = price;
            let q = offs[0].quality;
            assert!((1..=3).contains(&q), "Lv{lv} 品质 {q} 越界（不卖普通、不超过史诗）");
            assert!(q >= prev_q, "Lv{lv} 品质 {q} 不许比上一级的 {prev_q} 低");
            assert_eq!(gear_quality(lv), q, "报价里的品质必须来自 `gear_quality`");
            prev_q = q;
        }
        // 三档品质的落点写死在这条边界上（改公式必须改这条断言，别悄悄漂）
        assert_eq!(gear_quality(0), 1, "0 级也是稀有起步");
        assert_eq!(gear_quality(4), 1, "Lv4 仍然稀有");
        assert_eq!(gear_quality(5), 2, "Lv5 升传说");
        assert_eq!(gear_quality(9), 2, "Lv9 仍然传说");
        assert_eq!(gear_quality(10), 3, "Lv10 史诗");
        assert_eq!(gear_quality(255), 3, "封顶史诗");
        // 货位 → ItemKind 必须与存档索引同一口径（买错位的装备是致命 bug）
        for slot in 0..GEAR_SLOTS as u8 {
            let k = gear_kind(slot).expect("0..2 必须有 ItemKind");
            assert_eq!(crate::game::item_kind_index(k), slot, "slot {slot} 与 ItemKind 反查不一致");
        }
        assert_eq!(gear_kind(3), None, "越界货位不许给类型");
    }

    /// 扣费精确：扣的就是报价，一次一分不多一分不少。
    #[test]
    fn buy_gear_deducts_exact_price() {
        for lv in [0u8, 1, 4, 5, 9, 10, 20] {
            let price = gear_price(lv);
            let mut shards = price + 7;
            assert_eq!(buy_gear(&mut shards, 1, lv), Ok(price), "Lv{lv} 返回值必须是实扣数");
            assert_eq!(shards, 7, "Lv{lv} 必须只扣 {price}");
        }
        // 恰好够 / 差 1 的边界
        let mut s = 80u32;
        assert_eq!(buy_gear(&mut s, 2, 1), Ok(80), "Lv1 价 80，刚好够就要买得成");
        assert_eq!(s, 0);
        // 三个货位同价：买哪件扣的数字一样
        let mut s2 = 1000u32;
        let mut paid = Vec::new();
        for slot in 0..GEAR_SLOTS as u8 {
            paid.push(buy_gear(&mut s2, slot, 3).expect("钱够就得成"));
        }
        assert_eq!(paid, vec![120, 120, 120], "Lv3 三件都是 120");
        assert_eq!(s2, 1000 - 360);
    }

    /// 钱不够：魂晶一个字节不动，且**不成功**（引擎侧不会因此白送一件装备）。
    #[test]
    fn buy_gear_rejects_poor() {
        let price = gear_price(2); // 100
        for slot in 0..GEAR_SLOTS as u8 {
            let mut shards = price - 1;
            assert_eq!(buy_gear(&mut shards, slot, 2), Err("NO_SHARDS"), "slot {slot}");
            assert_eq!(shards, price - 1, "钱不够时一分都不许扣");
            assert_eq!(gear_row_state(shards, slot, 2), RowState::Poor, "UI 也要看到 Poor");
        }
        let mut zero = 0u32;
        assert_eq!(buy_gear(&mut zero, 0, 0), Err("NO_SHARDS"));
        assert_eq!(zero, 0);
        assert_eq!(gear_row_state(price, 0, 2), RowState::Ready, "钱刚好够就是 Ready");
    }

    /// 没有这个货位：`BAD_SLOT`，且不扣钱。
    #[test]
    fn buy_gear_rejects_bad_slot() {
        let mut shards = 9999u32;
        for bad in [3u8, 4, 9, 255] {
            assert_eq!(buy_gear(&mut shards, bad, 1), Err("BAD_SLOT"), "slot {bad}");
            assert_eq!(shards, 9999, "坏货位不许扣钱");
            assert_eq!(gear_row_state(shards, bad, 1), RowState::Max, "坏货位永不可买");
            assert_eq!(gear_kind(bad), None);
        }
    }

    /// 端到端：`Game::buy_gear` 走现有的 roll + `acquire_item`，包满/比身上的弱都走原路径。
    #[test]
    fn buy_gear_item_lands_in_bag() {
        use crate::game::{Game, ItemKind};
        let mut g = Game::new(0x5EED_E4);
        g.player.items.clear();
        g.player.eq_weapon = None;
        g.player.eq_armor = None;
        g.player.eq_trinket = None;
        g.player.level = 1;
        g.player.shards = 10_000;
        let cap = g.bag_cap();

        // ① 空槽：买到的武器**直接穿上**（`acquire_item` 原有的"更强就换"语义）
        let bought = g.buy_gear(0).expect("钱够必须买得成");
        assert_eq!(bought.kind, ItemKind::Weapon);
        assert_eq!(bought.quality, shop_quality_at(1), "品质必须按玩家等级给");
        assert_eq!(g.player.shards, 10_000 - gear_price(1), "扣费精确一次");
        assert_eq!(
            g.player.eq_weapon.as_ref().map(|i| i.name.clone()),
            Some(bought.name.clone()),
            "空槽时买到的手里就该是它"
        );

        // ② 身上已有一件**强得多**的武器 → 买到的进背包，背包真的多一件
        g.player.eq_weapon = Some(crate::game::Item {
            kind: ItemKind::Weapon,
            quality: 3,
            power: 9_999.0,
            name: "测试巨剑".to_string(),
            affixes: [None; crate::game::MAX_AFFIX],
        });
        let before = g.player.items.len();
        let two = g.buy_gear(0).expect("钱够必须买得成");
        assert_eq!(g.player.items.len(), before + 1, "比身上的弱 → 必须落进背包");
        assert_eq!(
            g.player.items.last().map(|i| i.name.clone()),
            Some(two.name),
            "进包的就是刚买到的那件"
        );
        assert!(g.player.items.len() <= cap, "背包不许越过容量");

        // ③ 魂晶不够：报错、钱与背包都不动（引擎侧不许"先斩后奏"）
        g.player.shards = 1;
        let items_before = g.player.items.len();
        assert_eq!(g.buy_gear(1).err(), Some("NO_SHARDS"));
        assert_eq!(g.player.shards, 1, "钱不够时一分都不许扣");
        assert_eq!(g.player.items.len(), items_before, "钱不够时背包不许变");

        // ④ 坏货位：同样不动任何状态
        g.player.shards = 10_000;
        assert_eq!(g.buy_gear(9).err(), Some("BAD_SLOT"));
        assert_eq!(g.player.shards, 10_000);
        assert_eq!(g.player.items.len(), items_before);
        assert_eq!(gear_kind(9), None);
    }

    /// 测试用：把"玩家等级 → 品质"从 `GearOffer` 里读出来（避免单测自己再抄一遍公式）
    fn shop_quality_at(level: u8) -> u8 {
        gear_offers(level)[0].quality
    }
}
