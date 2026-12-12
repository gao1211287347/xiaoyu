//! src/game/village.rs —— 村庄升级系统（**长期目标层**，owner: village-upgrade）
//!
//! 这是游戏"跨局"的成长轴：**4 个设施 × 3 级**，用 `金币 + 魂晶` 升级，给**永久**（进存档、
//! `start_run()` 绝不清零）的小幅加成。以前所有成长都在一局内（等级/装备/词条），
//! 打完一局归零 → 玩家没有"明天再来的理由"。这一层就是那个理由。
//!
//! 依赖方向：本文件只看得见 `crate::game`（`Game` / `Player` / `BAG_CAP`）与 `crate::save`
//! 的**类型**，不碰 UI、不碰 world、不碰渲染。UI 侧只读 [`FacilityView`]，判断一律在这里做
//! （失败原因用稳定字符串码 `"MAX"` / `"NO_GOLD"` / `"NO_SHARDS"`，UI 只做展示）。
//!
//! ## 加成接线（7 条，全部真的生效，不是只显示）
//!
//! | 设施 | 效果 | 接线点 |
//! |---|---|---|
//! | `Forge` | 段奖励装备品质下限 +1/级 | `run.rs::grant_segment_reward`（`quality.max(forge_quality_floor())`） |
//! | `Hunters` | 击杀金币 +15%/级 | `Game::add_gold`（**唯一**金币入账口，只乘金币） |
//! | `Shrine` | 每局复活 +1/级 | `player::respawn`（先 `consume_revive()`，成功则本局继续） |
//! | `Storage` | 背包 +5 格/级 | `Player::bag_cap()`（`BAG_CAP` + 等级×5） |
//!
//! ## 花费曲线
//!
//! 一局（打满 3 段 + BOSS，约 10 分钟）的金币收入量级 ≈ **3500~4500**（击杀 360 只 × 均值 ~7
//! + 掉落金币 ~1500 + 宝箱 ~350 + 任务 220），魂晶 ≈ **60~80**（掉落 14% × 拾取 + 矿脉 + 宝箱，
//! 铁匠每级吃 8）。12 次升级合计 ≈ **58800 金 / 246 魂晶** → 约 **14~16 局**的金币收入量级，
//! 魂晶总量 ≈ 3~4 局（**单次最贵 44 < 一局收入**，所以魂晶永远只是"顺手攒得到"的辅料，
//! 不会变成硬门槛）。曲线形状：L1 便宜（半局就买得起，先给一次爽）→ L2 中等 → L3 贵（长期目标）。

use crate::game::Game;

/// 村庄设施（**存档第 19 段的顺序就是这里的编号**，只许在末尾追加）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Facility {
    Forge = 0,
    Hunters = 1,
    Shrine = 2,
    Storage = 3,
}

/// 单个设施对外视图（UI 只读这个，不需要也不应该去读 `Village` 内部）
#[derive(Clone, Debug, Default)]
pub struct FacilityView {
    /// `Facility as u8`（0 铁匠铺 / 1 猎人小屋 / 2 祭坛 / 3 仓库）
    pub kind: u8,
    /// 面板名（`铁匠铺` …）
    pub name: &'static str,
    /// 当前等级 `0..=3`
    pub level: u8,
    /// 等级上限（3）
    pub max_level: u8,
    /// 当前等级的加成说明（**0 级也有文案**）
    pub effect_text: String,
    /// 下一级效果；满级给空串
    pub next_effect_text: String,
    /// 下一级花费（金币）；满级给 0
    pub cost_gold: u32,
    /// 下一级花费（魂晶）；满级给 0
    pub cost_shards: u32,
    /// 资源够不够（只读快照，供 UI 置灰按钮）
    pub can_afford: bool,
}

/// 设施总数（= `Facility` 的取值个数）
pub const FACILITY_COUNT: usize = 4;
/// 单个设施最高等级（3 级封顶）
pub const MAX_LEVEL: u8 = 3;
/// 仓库每级 +5 格背包
pub const STORAGE_BAG_PER_LEVEL: usize = 5;
/// 猎人小屋每级 +15% 金币（**百分比整数**，避免浮点误差滚进存档与测试）
pub const HUNTERS_GOLD_PCT_PER_LEVEL: u32 = 15;
/// 铁匠铺：段奖励装备**强度**加成（%/级）——让 L1 也有可感变化
pub const FORGE_POWER_PCT_PER_LEVEL: u32 = 10;

// ------------------------------------------------------------------ 设施

impl Facility {
    /// 全部设施（面板顺序 = `Facility` 的编号顺序）
    pub const ALL: [Facility; FACILITY_COUNT] =
        [Facility::Forge, Facility::Hunters, Facility::Shrine, Facility::Storage];

    /// 编号 → 设施（越界返回 `None`；存档里读到脏值不许 panic）
    #[inline]
    pub fn from_index(i: u8) -> Option<Facility> {
        match i {
            0 => Some(Facility::Forge),
            1 => Some(Facility::Hunters),
            2 => Some(Facility::Shrine),
            3 => Some(Facility::Storage),
            _ => None,
        }
    }

    /// 设施编号（`Facility as u8` 的等价物，给存档 / 视图用）
    #[inline]
    pub fn index(self) -> u8 {
        self as u8
    }

    /// 面板名（UI 直接显示这个）
    pub fn name(self) -> &'static str {
        match self {
            Facility::Forge => "铁匠铺",
            Facility::Hunters => "猎人小屋",
            Facility::Shrine => "祭坛",
            Facility::Storage => "仓库",
        }
    }

    /// 从 `level` 升到 `level + 1` 的花费 `(金币, 魂晶)`；**满级返回 `(0, 0)`**。
    ///
    /// 三档递增（金币为主、魂晶少量），单条曲线见文件头：
    /// * Forge   1200/12 → 4200/22 → 11000/38（合计 16400 / 72）
    /// * Hunters  900/8  → 3200/16 →  9000/28（合计 13100 / 52）
    /// * Shrine  1500/14 → 5000/26 → 12500/44（合计 19000 / 84）
    /// * Storage  700/6  → 2600/12 →  7000/20（合计 10300 / 38）
    pub fn cost(self, level: u8) -> (u32, u32) {
        match (self, level) {
            (Facility::Forge, 0) => (1200, 12),
            (Facility::Forge, 1) => (4200, 22),
            (Facility::Forge, 2) => (11000, 38),
            (Facility::Hunters, 0) => (900, 8),
            (Facility::Hunters, 1) => (3200, 16),
            (Facility::Hunters, 2) => (9000, 28),
            (Facility::Shrine, 0) => (1500, 14),
            (Facility::Shrine, 1) => (5000, 26),
            (Facility::Shrine, 2) => (12500, 44),
            (Facility::Storage, 0) => (700, 6),
            (Facility::Storage, 1) => (2600, 12),
            (Facility::Storage, 2) => (7000, 20),
            // 满级 / 脏等级：没有下一级
            _ => (0, 0),
        }
    }

    /// 该等级下的**当前**加成说明（0 级也必须有文案，面板不能出现空格子）
    pub fn effect_text(self, level: u8) -> String {
        let lv = level.min(MAX_LEVEL);
        match self {
            Facility::Forge => {
                let q = lv; // 品质下限 = 等级
                // ⚠ L1 的"下限 = 稀有"与段奖励基准（本来就是稀有）平级 → 单看品质玩家感觉不到。
                // 所以 Forge 同时给"段奖励装备强度 +10%/级"，让 L1 也立刻有感知
                // （不去动段奖励基准品质 —— 那会削弱现有掉落）。
                let pct = FORGE_POWER_PCT_PER_LEVEL * lv as u32;
                if lv == 0 {
                    "段奖励装备：无加成".to_string()
                } else {
                    format!(
                        "段奖励装备品质下限：{}；强度 +{}%",
                        quality_name(q),
                        pct
                    )
                }
            }
            Facility::Hunters => format!(
                "击杀金币 +{}%",
                HUNTERS_GOLD_PCT_PER_LEVEL * lv as u32
            ),
            Facility::Shrine => format!("每局复活 {} 次", lv),
            Facility::Storage => format!("背包容量 {} 格", bag_cap_for_level(lv)),
        }
    }
}

// ------------------------------------------------------------------ 村庄状态

/// 品质下限 → 中文名（与 [`crate::game::Item::quality_name`] 同一套档位）
fn quality_name(q: u8) -> &'static str {
    match q {
        0 => "普通",
        1 => "稀有",
        2 => "传说",
        _ => "史诗",
    }
}

/// 背包容量（**基值 + 仓库等级 × 5**）。
///
/// 这是纯函数版：`save.rs` 解档时要在 `Game` 还不存在的情况下算出上限（决定背包段收几件），
/// 运行时一律走 [`Game::bag_cap`] / [`crate::game::Player::bag_cap`]。
#[inline]
pub fn bag_cap_for_level(storage_level: u8) -> usize {
    crate::game::BAG_CAP + STORAGE_BAG_PER_LEVEL * (storage_level.min(MAX_LEVEL) as usize)
}

/// 跨局永久状态：4 个设施的等级 + 本局剩余复活次数。
///
/// **等级进存档（第 19 段）；`revives_left` 不进**——它是"本局"的量，由 `start_run` 重置。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Village {
    levels: [u8; FACILITY_COUNT],
    /// 本局剩余复活次数（祭坛给的；`start_run` 重置成祭坛等级）
    revives_left: u8,
}

impl Village {
    /// 全 0（新档 / 老档）
    pub fn new() -> Self {
        Self::default()
    }

    /// 从存档的 4 个小整数还原（脏值夹到 `0..=MAX_LEVEL`）
    pub fn from_levels(v: [u8; FACILITY_COUNT]) -> Self {
        let mut s = Self::default();
        for (i, lv) in v.iter().enumerate() {
            s.levels[i] = (*lv).min(MAX_LEVEL);
        }
        s
    }

    /// 写存档用的 4 个小整数
    #[inline]
    pub fn levels(&self) -> [u8; FACILITY_COUNT] {
        self.levels
    }

    #[inline]
    pub fn level(&self, f: Facility) -> u8 {
        self.levels[f.index() as usize]
    }

    #[inline]
    pub fn set_level(&mut self, f: Facility, lv: u8) {
        self.levels[f.index() as usize] = lv.min(MAX_LEVEL);
    }

    /// 本局剩余复活次数
    #[inline]
    pub fn revives_left(&self) -> u8 {
        self.revives_left
    }

    #[inline]
    pub fn set_revives_left(&mut self, n: u8) {
        self.revives_left = n;
    }

    /// 背包容量（基值 + 仓库 × 5）
    #[inline]
    pub fn bag_cap(&self) -> usize {
        bag_cap_for_level(self.level(Facility::Storage))
    }

    /// 段奖励品质下限（= 铁匠铺等级）
    #[inline]
    pub fn quality_floor(&self) -> u8 {
        self.level(Facility::Forge).min(MAX_LEVEL)
    }

    /// 金币加成百分比（0 / 15 / 30 / 45）
    #[inline]
    pub fn gold_bonus_pct(&self) -> u32 {
        HUNTERS_GOLD_PCT_PER_LEVEL * self.level(Facility::Hunters) as u32
    }

    /// 金币入账换算：`base * (100 + 15*level) / 100`（整数下取整，0 级原样返回）
    #[inline]
    pub fn gold_gain(&self, base: u32) -> u32 {
        let pct = self.gold_bonus_pct();
        if pct == 0 {
            return base;
        }
        base.saturating_mul(100 + pct) / 100
    }
}

// ------------------------------------------------------------------ Game 侧实现

impl Game {
    /// 单个设施的对外视图（UI 只读这一个结构）
    pub fn facility_view(&self, f: Facility) -> FacilityView {
        let level = self.village.level(f).min(MAX_LEVEL);
        let (cost_gold, cost_shards) = f.cost(level);
        let maxed = level >= MAX_LEVEL;
        FacilityView {
            kind: f.index(),
            name: f.name(),
            level,
            max_level: MAX_LEVEL,
            effect_text: f.effect_text(level),
            next_effect_text: if maxed {
                String::new()
            } else {
                f.effect_text(level + 1)
            },
            cost_gold,
            cost_shards,
            can_afford: !maxed
                && self.player.gold >= cost_gold
                && self.player.shards >= cost_shards,
        }
    }

    /// 村庄面板数据（4 个设施，顺序 = `Facility::ALL`）
    pub fn village_view(&self) -> Vec<FacilityView> {
        Facility::ALL.iter().map(|f| self.facility_view(*f)).collect()
    }

    /// 升级某设施；失败原因用稳定字符串码（UI 只做展示，不做判断）
    ///
    /// * `"MAX"` —— 已满级
    /// * `"NO_GOLD"` —— 金币不够
    /// * `"NO_SHARDS"` —— 魂晶不够
    ///
    /// 成功则**立即**扣资源、升一级，并把加成同步到运行时（背包上限 / 复活次数）。
    pub fn upgrade_facility(&mut self, f: Facility) -> Result<(), &'static str> {
        let lv = self.village.level(f).min(MAX_LEVEL);
        if lv >= MAX_LEVEL {
            return Err("MAX");
        }
        let (cost_gold, cost_shards) = f.cost(lv);
        if self.player.gold < cost_gold {
            return Err("NO_GOLD");
        }
        if self.player.shards < cost_shards {
            return Err("NO_SHARDS");
        }
        self.player.gold -= cost_gold;
        self.player.shards -= cost_shards;
        self.village.set_level(f, lv + 1);
        // 祭坛升级当场补一次（只在本局还没用掉时才补：已用掉的不重复发）
        if f == Facility::Shrine && self.village.revives_left() == lv {
            self.village.set_revives_left(lv + 1);
        }
        self.sync_village_bonus();
        self.log(format!(
            "{} 升到 {} 级（-{} 金 -{} 魂晶）：{}",
            f.name(),
            lv + 1,
            cost_gold,
            cost_shards,
            f.effect_text(lv + 1)
        ));
        self.push_text(
            self.village_marker_pos(),
            format!("{} Lv.{}", f.name(), lv + 1),
            macroquad::prelude::Color::from_rgba(255, 226, 128, 255),
        );
        crate::input::sfx(5);
        Ok(())
    }

    /// 设施升级时的飘字落点（村民旁边；没有 NPC 时退回玩家头顶）
    fn village_marker_pos(&self) -> macroquad::prelude::Vec3 {
        let p = self.player.pos;
        match self.npcs.first() {
            Some(n) => n.pos + macroquad::prelude::vec3(0.0, 2.6, 0.0),
            None => p + macroquad::prelude::vec3(0.0, 2.6, 0.0),
        }
    }

    /// 本局的复活剩余次数（祭坛给的）
    #[inline]
    pub fn revives_left(&self) -> u8 {
        self.village.revives_left()
    }

    /// 消耗一次复活（死亡时调用）；返回 `true` = **本局继续**，`false` = 没次数了 → 正常结束本局
    pub fn consume_revive(&mut self) -> bool {
        let left = self.village.revives_left();
        if left == 0 {
            return false;
        }
        self.village.set_revives_left(left - 1);
        true
    }

    /// 背包容量（基值 20 + 仓库等级 × 5）
    #[inline]
    pub fn bag_cap(&self) -> usize {
        self.village.bag_cap()
    }

    /// 段奖励装备品质下限（铁匠铺等级：0/1/2/3）
    #[inline]
    /// 铁匠铺：段奖励装备强度倍率（1.0 = 无加成；每级 +10%）
    pub fn forge_power_mul(&self) -> f32 {
        1.0 + (FORGE_POWER_PCT_PER_LEVEL * self.village.level(Facility::Forge) as u32) as f32 / 100.0
    }

    pub fn forge_quality_floor(&self) -> u8 {
        self.village.quality_floor()
    }

    /// 某设施当前等级（读用）
    #[inline]
    pub fn village_level(&self, f: Facility) -> u8 {
        self.village.level(f)
    }

    /// **金币唯一入账口**：猎人小屋加成在这里乘，返回**实际到账**的金币。
    ///
    /// 所有 `gold += n` 都必须走这里（击杀 / 掉落拾取 / 宝箱 / 任务 / 成就），否则会出现
    /// "面板写着 +15% 但某条路径没乘"的裂缝。**只乘金币**：经验与魂晶一个字都不碰。
    pub fn add_gold(&mut self, base: u32) -> u32 {
        // 顺序：村庄猎人小屋加成 → 装备词条「金币加成」（两者都是乘算，先小后大不影响结果）
        let mut got = self.village.gold_gain(base);
        let affix = self.player.gear_affixes().gold_gain;
        if affix > 0.0 {
            got = ((got as f32) * (1.0 + affix)).round() as u32;
        }
        self.player.gold = self.player.gold.saturating_add(got);
        got
    }

    /// 把村庄等级同步进运行时派生量（背包上限在 `Player` 上，物品闸门读它）。
    ///
    /// 三个调用点：`upgrade_facility`、`apply_save`（读档）、`reset_village`（开新档）。
    pub fn sync_village_bonus(&mut self) {
        self.player.bag_bonus = STORAGE_BAG_PER_LEVEL * self.village.level(Facility::Storage) as usize;
    }

    /// 开新档：设施归零（读档走 `apply_save`，不走这里）
    pub fn reset_village(&mut self) {
        self.village = Village::new();
        self.sync_village_bonus();
    }
}

// ------------------------------------------------------------------ 单测

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::{MonsterKind, Player};
    use macroquad::prelude::vec3;

    /// 一局的**金币**收入量级（击杀 360 只 × 均值 7 + 掉落 ~1500 + 宝箱 ~350 + 任务 220）。
    ///
    /// 花费曲线必须落在这个量级的 10~20 倍区间里（"不要一局买满"），这里把它写成常量，
    /// 单测直接量，免得以后手改花费时又飘。
    const RUN_GOLD_INCOME_LO: u32 = 3500;
    const RUN_GOLD_INCOME_HI: u32 = 4500;
    /// 一局**魂晶**收入量级（掉落 14% × 360 + 矿脉 + 宝箱，铁匠每级吃 8）
    const RUN_SHARD_INCOME_LO: u32 = 60;
    const RUN_SHARD_INCOME_HI: u32 = 80;

    fn game() -> Game {
        Game::new(0x5EED_2026)
    }

    /// 直接设等级（跳过扣钱），并把派生量同步进 Player
    fn set_level(g: &mut Game, f: Facility, lv: u8) {
        g.village.set_level(f, lv);
        g.sync_village_bonus();
    }

    /// ① 4 设施 × 3 级：花费递增、效果文案逐级变化、总成本 ≈ 10~20 局收入
    #[test]
    fn facility_costs_and_levels_are_monotonic() {
        let mut gold_total = 0u32;
        let mut shard_total = 0u32;
        for f in Facility::ALL {
            let mut prev_gold = 0u32;
            let mut prev_shards = 0u32;
            // 0..=MAX_LEVEL 都有文案（0 级是"未加成"，3 级是满级效果）
            let texts: Vec<String> = (0..=MAX_LEVEL).map(|lv| f.effect_text(lv)).collect();
            for lv in 0..MAX_LEVEL {
                let (c_gold, c_shards) = f.cost(lv);
                assert!(
                    c_gold > prev_gold,
                    "{} L{}→L{} 金币花费必须递增（{} 没有大于 {}）",
                    f.name(),
                    lv,
                    lv + 1,
                    c_gold,
                    prev_gold
                );
                assert!(
                    c_shards > prev_shards,
                    "{} L{}→L{} 魂晶花费必须递增（{} 没有大于 {}）",
                    f.name(),
                    lv,
                    lv + 1,
                    c_shards,
                    prev_shards
                );
                // 金币为主、魂晶为辅：最贵的一档也不许让魂晶变成硬门槛（单次 ≤ 一局收入）
                assert!(
                    c_shards <= RUN_SHARD_INCOME_LO,
                    "{} L{} 魂晶 {} 超过一局收入下限 {}：魂晶会变成硬门槛",
                    f.name(),
                    lv,
                    c_shards,
                    RUN_SHARD_INCOME_LO
                );
                assert!(
                    c_gold >= c_shards * 100,
                    "{} L{}：金币 {} 与魂晶 {} 的量级不对（金币必须是主货币）",
                    f.name(),
                    lv,
                    c_gold,
                    c_shards
                );
                prev_gold = c_gold;
                prev_shards = c_shards;
                gold_total += c_gold;
                shard_total += c_shards;
            }
            // 0~3 级文案必须两两不同（效果真的随等级变化，不是复制粘贴）
            assert_eq!(texts.len(), MAX_LEVEL as usize + 1);
            for i in 0..texts.len() {
                for j in (i + 1)..texts.len() {
                    assert_ne!(
                        texts[i], texts[j],
                        "{} 的 L{i} 与 L{j} 效果文案一样：{}",
                        f.name(),
                        texts[i]
                    );
                }
            }
            // 满级：花费归零、文案 = L3
            assert_eq!(f.cost(MAX_LEVEL), (0, 0), "{} 满级不该再报价", f.name());
            // 脏等级（> MAX_LEVEL）也按满级处理，不许越界或给空串
            assert_eq!(f.effect_text(9), texts[3], "{} 超上限等级按满级算", f.name());
            assert!(!texts[0].is_empty(), "{} 0 级也必须有加成说明", f.name());
        }

        // 总成本必须 ≈ 10~20 局收入（不是一局买满，也不是永远买不起）
        let lo = RUN_GOLD_INCOME_LO * 10;
        let hi = RUN_GOLD_INCOME_HI * 20;
        assert!(
            (lo..=hi).contains(&gold_total),
            "12 次升级金币合计 {gold_total} 不在 {lo}..={hi}（10~20 局收入）区间"
        );
        let shard_lo = RUN_SHARD_INCOME_LO * 2;
        let shard_hi = RUN_SHARD_INCOME_HI * 5;
        assert!(
            (shard_lo..=shard_hi).contains(&shard_total),
            "12 次升级魂晶合计 {shard_total} 不在 {shard_lo}..={shard_hi}（2~5 局收入）区间"
        );
        println!(
            "[village] 12 次升级合计 {gold_total} 金 / {shard_total} 魂晶 → 约 {:.1} 局（金）/ {:.1} 局（魂晶）",
            gold_total as f32 / RUN_GOLD_INCOME_HI as f32,
            shard_total as f32 / RUN_SHARD_INCOME_LO as f32
        );

        // 面板视图：4 条、编号 0..3、0 级也有 effect_text / next_effect_text
        let mut g = game();
        let v = g.village_view();
        assert_eq!(v.len(), FACILITY_COUNT, "面板必须是 4 个设施");
        for (i, fv) in v.iter().enumerate() {
            assert_eq!(fv.kind, i as u8, "面板顺序 = Facility 编号");
            assert_eq!(fv.level, 0, "新档全 0 级");
            assert_eq!(fv.max_level, MAX_LEVEL);
            assert!(!fv.effect_text.is_empty(), "0 级也要有当前效果说明");
            assert!(!fv.next_effect_text.is_empty(), "0 级必须给出下一级的效果说明");
            let (cg, cs) = Facility::from_index(fv.kind).unwrap().cost(0);
            assert_eq!((fv.cost_gold, fv.cost_shards), (cg, cs));
            assert!(!fv.can_afford, "空钱包不许显示买得起");
        }

        // 资源够了 → can_afford 翻真
        g.player.gold = 100_000;
        g.player.shards = 1_000;
        assert!(g.village_view().iter().all(|fv| fv.can_afford));
    }

    /// ② 升级扣资源、满级 `MAX`、资源不足 `NO_GOLD` / `NO_SHARDS`
    #[test]
    fn upgrade_consumes_resources_and_caps_at_max() {
        let mut g = game();
        g.player.gold = 0;
        g.player.shards = 0;
        assert_eq!(g.upgrade_facility(Facility::Forge), Err("NO_GOLD"), "没钱要报 NO_GOLD");
        assert_eq!(g.village_level(Facility::Forge), 0, "失败不许升级");

        let (c0, _) = Facility::Forge.cost(0);
        g.player.gold = c0;
        g.player.shards = 0;
        assert_eq!(g.upgrade_facility(Facility::Forge), Err("NO_SHARDS"), "缺魂晶要报 NO_SHARDS");
        assert_eq!((g.player.gold, g.village_level(Facility::Forge)), (c0, 0), "失败不许扣钱");

        // 富起来，逐级升到满
        g.player.gold = 200_000;
        g.player.shards = 5_000;
        for lv in 1..=MAX_LEVEL {
            let (cg, cs) = Facility::Forge.cost(lv - 1);
            let (bg, bs) = (g.player.gold, g.player.shards);
            assert_eq!(g.upgrade_facility(Facility::Forge), Ok(()));
            assert_eq!(g.player.gold, bg - cg, "L{lv} 要真扣 {cg} 金币");
            assert_eq!(g.player.shards, bs - cs, "L{lv} 要真扣 {cs} 魂晶");
            assert_eq!(g.village_level(Facility::Forge), lv, "等级要真涨");
        }
        assert_eq!(g.upgrade_facility(Facility::Forge), Err("MAX"), "满级必须报 MAX");
        let (bg, bs) = (g.player.gold, g.player.shards);
        assert_eq!(g.upgrade_facility(Facility::Forge), Err("MAX"));
        assert_eq!((g.player.gold, g.player.shards), (bg, bs), "满级失败不许扣资源");

        // 满级的视图：花费 0、没有下一级文案、不许再买
        let fv = g.facility_view(Facility::Forge);
        assert_eq!((fv.level, fv.cost_gold, fv.cost_shards), (MAX_LEVEL, 0, 0));
        assert!(fv.next_effect_text.is_empty(), "满级没有下一级效果");
        assert!(!fv.can_afford, "满级按钮必须灰掉");
    }

    /// ③ 铁匠铺 → 段奖励品质下限（3 级 → 品质 ≥ 3 = 史诗）
    #[test]
    fn forge_raises_segment_reward_quality_floor() {
        // 0 级对照：段 1 基准品质 1（稀有）
        let mut g0 = game();
        g0.grant_segment_reward(1);
        let base = g0.player.eq_weapon.as_ref().expect("段奖励会自动穿上更强的武器");
        assert_eq!(base.quality, 1, "0 级铁匠铺：段 1 奖励应是稀有");

        // 3 级：品质下限 3
        let mut g = game();
        set_level(&mut g, Facility::Forge, 3);
        let label = g.grant_segment_reward(1);
        let it = g.player.eq_weapon.as_ref().expect("段奖励会自动穿上更强的武器");
        assert!(
            it.quality >= 3,
            "铁匠铺 3 级：段奖励品质必须 ≥ 3，实际 {}（{}）",
            it.quality,
            label
        );
        assert_eq!(it.quality_name(), "史诗", "品质 3 的名称");
        assert!(label.starts_with("史诗"), "标签要写史诗，实际 {label}");

        // 关底段（seg 3）本来就是传说 2，3 级下也要被抬到 3
        let mut g2 = game();
        set_level(&mut g2, Facility::Forge, 3);
        g2.grant_segment_reward(3);
        let it2 = g2.player.eq_trinket.as_ref().expect("关底奖励饰品");
        assert!(it2.quality >= 3, "关底段在铁匠铺 3 级下也 ≥ 3，实际 {}", it2.quality);

        // 2 级：下限 2（关底段本来就是 2，段 1 也要被抬到 2）
        let mut g3 = game();
        set_level(&mut g3, Facility::Forge, 2);
        g3.grant_segment_reward(1);
        assert!(
            g3.player.eq_weapon.as_ref().unwrap().quality >= 2,
            "铁匠铺 2 级：段 1 奖励品质至少 2"
        );
    }

    /// ④ 猎人小屋：只乘金币，经验与魂晶一个不动
    #[test]
    fn hunters_increases_gold_only() {
        /// 杀一只魔像（非 BOSS：不触发成就/魂晶奖励，奖励路径最干净）
        fn kill_one(hunters_lv: u8) -> (u32, f32, u32) {
            let mut g = game();
            set_level(&mut g, Facility::Hunters, hunters_lv);
            g.monsters.clear();
            let pp = g.player.pos;
            let id = g.next_id;
            g.next_id += 1;
            let mut m = crate::game::monster::make_for_test(
                MonsterKind::Golem,
                pp + vec3(2.0, 0.0, 0.0),
                id,
            );
            m.atk_cd = 99.0;
            g.monsters.push(m);
            let (g0, s0) = (g.player.gold, g.player.shards);
            crate::game::combat::damage_monster(&mut g, 0, 1.0e6, false, pp);
            assert_eq!(g.kills, 1, "怪要真的被打死");
            (g.player.gold - g0, g.player.xp, g.player.shards - s0)
        }

        let (g0, xp0, s0) = kill_one(0);
        let (g1, xp1, s1) = kill_one(1);
        let (g2, xp2, s2) = kill_one(2);
        let (g3, xp3, s3) = kill_one(3);
        assert_eq!(g0, MonsterKind::Golem.gold(), "0 级：击杀金币就是原值");
        assert!(g1 > g0 && g2 > g1 && g3 > g2, "金币必须逐级上涨：{g0}/{g1}/{g2}/{g3}");
        // 15%/级（整数下取整）：14 → 16 / 18 / 20
        assert_eq!((g0, g1, g2, g3), (14, 16, 18, 20), "14 金 +15%/级 的取整结果");
        assert_eq!(xp1, xp0, "经验不许被金币加成污染");
        assert_eq!(xp2, xp0, "经验不许被金币加成污染");
        assert_eq!(xp3, xp0, "经验不许被金币加成污染");
        assert_eq!((s0, s1, s2, s3), (0, 0, 0, 0), "魂晶不许被金币加成污染");

        // 换算函数本身：100 → 100/115/130/145
        let mut g = game();
        for (lv, want) in [(0u8, 100u32), (1, 115), (2, 130), (3, 145)] {
            g.village.set_level(Facility::Hunters, lv);
            assert_eq!(g.village.gold_gain(100), want, "L{lv} 的 100 金换算");
        }
    }

    /// ⑤ 仓库：0 级 vs 3 级背包容量差 15，而且真的能装进去
    #[test]
    fn storage_raises_bag_cap() {
        let mut g = game();
        assert_eq!(g.bag_cap(), crate::game::BAG_CAP, "0 级仓库 = 基值");
        set_level(&mut g, Facility::Storage, 3);
        assert_eq!(
            g.bag_cap() - crate::game::BAG_CAP,
            3 * STORAGE_BAG_PER_LEVEL,
            "3 级仓库要 +15 格"
        );
        assert_eq!(g.bag_cap(), 35, "20 + 3×5");
        // Player 侧的闸门（acquire_item 读的是它）也要跟着涨
        assert_eq!(g.player.bag_cap(), g.bag_cap(), "Player::bag_cap 必须与 Game 同步");

        // 塞 30 件：0 级会停在 20，3 级要真的收下 30
        // （先占住饰品槽且强度极高 → 后面这些烂饰品一律"不更强"，只进背包不换装）
        fn jam_slot(g: &mut Game) {
            g.player.eq_trinket = Some(crate::game::Item {
                kind: crate::game::ItemKind::Trinket,
                quality: 2,
                power: 1.0e6,
                name: "占位".to_string(),
                affixes: [None; crate::game::MAX_AFFIX],
            });
        }
        let mut g3 = game();
        jam_slot(&mut g3);
        set_level(&mut g3, Facility::Storage, 3);
        for i in 0..30u32 {
            g3.player.acquire_item(crate::game::Item {
                kind: crate::game::ItemKind::Trinket,
                quality: 0,
                power: -1.0, // 不更强 → 一律进背包，不换装
                name: format!("测试{i}"),
                affixes: [None; crate::game::MAX_AFFIX],
            });
        }
        assert_eq!(g3.player.items.len(), 30, "3 级仓库要收得下 30 件");

        let mut g0 = game();
        jam_slot(&mut g0);
        for i in 0..30u32 {
            g0.player.acquire_item(crate::game::Item {
                kind: crate::game::ItemKind::Trinket,
                quality: 0,
                power: -1.0,
                name: format!("测试{i}"),
                affixes: [None; crate::game::MAX_AFFIX],
            });
        }
        assert_eq!(g0.player.items.len(), 20, "0 级仓库仍然只收 20 件");
    }

    /// ⑥ 祭坛：每局按等级发复活次数；`start_run` 重置；用完返回 false
    #[test]
    fn shrine_grants_revives_per_run() {
        let mut g = game();
        set_level(&mut g, Facility::Shrine, 3);
        g.start_run();
        assert_eq!(g.revives_left(), 3, "祭坛 3 级 → 本局 3 次复活");
        assert!(g.consume_revive(), "第 1 次");
        assert_eq!(g.revives_left(), 2);
        assert!(g.consume_revive(), "第 2 次");
        assert!(g.consume_revive(), "第 3 次");
        assert_eq!(g.revives_left(), 0);
        assert!(!g.consume_revive(), "用完必须返回 false（本局结束）");

        // 下一局重新发（不是一局用光就永久没了）
        g.start_run();
        assert_eq!(g.revives_left(), 3, "start_run 要按等级重新发");

        // 0 级祭坛：一局 0 次
        let mut g0 = game();
        g0.start_run();
        assert_eq!(g0.revives_left(), 0, "没升级祭坛就没有复活");
        assert!(!g0.consume_revive(), "没额度必须返回 false");

        // ---- 接线实测：真的走 `player::respawn` 那条死亡路径 ----
        let mut g2 = game();
        set_level(&mut g2, Facility::Shrine, 1);
        g2.start_run();
        g2.run.seg_kill = 7; // 本局进度标记：复活不许把它清掉
        g2.player.dead = true;
        g2.player.hp = 0.0;
        crate::game::player::respawn(&mut g2);
        assert!(!g2.player.dead, "有复活额度 → 必须站起来");
        assert_eq!(g2.revives_left(), 0, "复活一次要真的扣掉额度");
        assert!(g2.player.hp > 0.0, "站起来要回血");
        assert!(g2.player.invuln_t > 0.0, "复活要给无敌帧，否则等于白送");
        assert_eq!(g2.run.seg_kill, 7, "祭坛复活 = 本局继续，段进度不许被重置");

        // 没额度时走老路：回村口 + 本局结束 + 重开
        g2.player.dead = true;
        g2.player.hp = 0.0;
        crate::game::player::respawn(&mut g2);
        assert_eq!(g2.run.seg_kill, 0, "没额度 → 本局结束，段进度归零");
        // 新一局按祭坛等级重新发（1 级祭坛 → 又给 1 次）
        assert_eq!(g2.revives_left(), 1, "重开一局要按等级重新发复活次数");
    }

    /// ⑦ 设施等级跨局永久：`start_run` 绝不清零
    #[test]
    fn village_levels_not_reset_by_start_run() {
        let mut g = game();
        g.player.gold = 200_000;
        g.player.shards = 5_000;
        assert_eq!(g.upgrade_facility(Facility::Storage), Ok(()));
        assert_eq!(g.upgrade_facility(Facility::Hunters), Ok(()));
        assert_eq!(g.upgrade_facility(Facility::Shrine), Ok(()));
        let before = g.village.levels();
        assert_eq!(before, [0, 1, 1, 1], "三个设施各升一级");

        for _ in 0..3 {
            g.start_run();
            assert_eq!(g.village.levels(), before, "start_run 不许动设施等级");
            assert_eq!(g.bag_cap(), 25, "仓库加成在重开一局后仍然生效");
        }
        // 复活次数跟着祭坛等级（1）重新发
        assert_eq!(g.revives_left(), 1);
        // 死一次用掉，重开一局又回来
        assert!(g.consume_revive());
        assert_eq!(g.revives_left(), 0);
        g.start_run();
        assert_eq!(g.revives_left(), 1, "新一局重新发 1 次");
    }

    /// ⑧ 进存档再回来：`save_snapshot` → `apply_save` 两个方向都带设施等级
    #[test]
    fn village_levels_survive_roundtrip() {
        let mut g = game();
        set_level(&mut g, Facility::Forge, 2);
        set_level(&mut g, Facility::Shrine, 1);
        set_level(&mut g, Facility::Storage, 3);
        let d = g.save_snapshot();
        assert_eq!(d.village_levels, [2, 0, 1, 3], "存档要带 4 个等级");

        let mut g2 = game();
        assert_eq!(g2.village.levels(), [0, 0, 0, 0], "新实例从 0 开始");
        g2.apply_save(&d);
        assert_eq!(g2.village.levels(), [2, 0, 1, 3], "读档必须带回设施等级");
        assert_eq!(g2.bag_cap(), 35, "读档后仓库加成立刻生效（不是只显示）");
        assert_eq!(g2.player.bag_cap(), 35, "Player 侧派生量也要同步");
        assert_eq!(g2.forge_quality_floor(), 2, "铁匠铺下限跟着读回来");
        assert_eq!(g2.revives_left(), 1, "祭坛等级 → 本局复活数");
        // 老档（第 19 段缺失 → 全 0）不许把等级留在内存里
        let old = crate::save::SaveData {
            village_levels: [0; FACILITY_COUNT],
            ..d.clone()
        };
        g2.apply_save(&old);
        assert_eq!(g2.village.levels(), [0, 0, 0, 0], "老档 → 全 0，绝不沿用上一档");
        assert_eq!(g2.bag_cap(), crate::game::BAG_CAP);

        // Player::new 的默认值
        let p = Player::new(g.player.pos);
        assert_eq!(p.bag_cap(), crate::game::BAG_CAP);
    }
}
