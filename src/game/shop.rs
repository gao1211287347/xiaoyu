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

#[cfg(test)]
mod shop_tests {
    use super::*;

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
}
