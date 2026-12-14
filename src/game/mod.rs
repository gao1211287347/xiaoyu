//! src/game/mod.rs —— 战斗与实体模块（owner: combat-ai）
//!
//! 契约 v2：依赖 `crate::world::{World, Block}`，**禁止**依赖 `crate::ui`。
//! 坐标系：右手 Y-up，1 方块 = 1 单位，玩家 `pos` 表示**脚底**位置（身高 1.8）。
//!
//! 内存纪律：`monsters <= 200`、`drops <= 100`、`texts <= 64`、`particles <= 300`、`log <= 8`，
//! 全部用 `retain`/`drain` 清理，任何 vec 都不会无限增长。

use macroquad::prelude::*;

use crate::world::{World, CHUNK};

mod batch;
mod caves;
#[cfg(not(target_arch = "wasm32"))]
mod collide_probe;
mod combat;
pub mod fx;
pub mod lights;
/// 技能树数据层（纯逻辑；A 批只落数据与解锁规则，玩法/特效在后续批次）
pub mod skills;
/// 魂晶商店（4 项永久强化 × 5 级；纯逻辑，UI 在 `ui/shop_panel.rs`）
pub mod shop;
/// 关卡表 + 星级 + 解锁链（纯逻辑；本批只落数据与判定，世界/刷怪接线在后续批次）
pub mod levels;
mod monster;
pub mod npc;
/// 剧情旁白 + NPC 对话文案 + 打字机（纯数据/纯逻辑；UI 只读，见 `dialogue::Talk`）
pub mod dialogue;
/// 主线任务链（8 步，纯逻辑、只读 `&Game`、**不进存档**；HUD 卡在 `ui::quest`）
pub mod quest;
/// 成绩榜（纯逻辑：排序/裁剪/编解码，10 条单测在文件内；2026-12-12 接线）
pub mod board;
mod player;
mod render;
pub mod run;
pub mod siege;
mod stats;
pub mod village;

pub use batch::Batch;
pub use fx::Particle;
pub use npc::{Npc, NpcKind};
pub use run::{RunEnd, RunEndReason, RunPhase, RunState, RunSummary};
pub use siege::{Siege, SiegePhase, Tower, TowerKind, TowerSlot};
pub use stats::*;
pub use village::{Facility, FacilityView, Village};

/// 一整天（昼→夜→昼）的秒数
pub const DAY_LEN: f32 = 300.0;

/// **环境光地板**（深夜最暗时的亮度，0..1）。
///
/// 0.18 → 0.27：夜里圈外几乎全黑，怪从黑暗里冒出来 = 玩家只觉得"被偷袭"，
/// 和"看得见才爽"直接冲突。0.27 是"看得见的夜晚"（可见怪轮廓，白天仍是 1.0，对比度没丢）。
/// 渲染侧同一曲线（`lights::ambient_for`）必须读这个常量，否则逻辑/画面会漂。
pub const DAYLIGHT_FLOOR: f32 = 0.27;

// ------------------------------------------------------------------ 角色档案

/// 角色档案：角色创建页写进 `localStorage('xsj_char')` 的 `name` + `cls`。
/// `Game::new_game_in_slot` 用它开新档。
#[derive(Clone, Debug, Default)]
pub struct Profile {
    pub name: String,
    pub class: Class,
}

impl Profile {
    /// 从角色创建页的 localStorage 档案读取（拿不到就退化为「勇者 / 战士」）
    pub fn from_char_json() -> Profile {
        let mut p = Profile::default();
        if let Some(j) = crate::input::read_char_json() {
            if let Some(n) = parse_name_json(&j) {
                p.name = n;
            }
            p.class = parse_class_json(Some(j));
        }
        p
    }

    /// 名字（空则回落）
    pub fn name_or(&self, fallback: &str) -> String {
        let n = self.name.trim();
        if n.is_empty() {
            fallback.to_string()
        } else {
            n.chars().take(12).collect()
        }
    }

    /// (name, class_index) — 给 save 层迁移旧档用
    pub fn into_saved(&self) -> (String, u8) {
        (self.name_or("勇者"), self.class.index() as u8)
    }
}

// ------------------------------------------------------------------ 玩家

#[derive(Clone, Debug)]
pub struct Player {
    /// 角色名（角色创建页输入；存档槽标题用）
    pub name: String,
    pub pos: Vec3,
    pub vel: Vec3,
    pub yaw: f32,
    pub hp: f32,
    pub hp_max: f32,
    pub mp: f32,
    pub mp_max: f32,
    pub level: u32,
    /// 职业（战士/法师/弓手/刺客/牧师/狂战士），来自角色创建页
    pub class: Class,
    pub xp: f32,
    pub gold: u32,
    /// 魂晶：掉落物统计，可用于后续装备升级
    pub shards: u32,
    /// 武器强化等级（铁匠处消耗魂晶提升）
    pub weapon_lv: u32,
    /// 装备等级（拾取装备掉落提升）
    pub gear_lv: u32,
    /// 背包（最多 [`Player::bag_cap`] 件）与三个装备槽
    pub items: Vec<Item>,
    /// 仓库（村庄设施）额外给的背包格数（`0 / 5 / 10 / 15`）。
    ///
    /// 由 `Game::sync_village_bonus()` 从村庄等级同步下来；`acquire_item` 这类
    /// **`Player` 自己判容量**的地方读 [`Player::bag_cap`]，所以这份冗余必须有。
    pub bag_bonus: usize,
    /// 商店永久强化等级的**只读镜像**（`Game.shop` 的副本，E2 批）。
    ///
    /// 为什么冗余一份：`atk_power()` / `crit_chance()` / `hp_max_eff()` / `mp_max_eff()`
    /// 全是 `Player` 自己的方法（面板、伤害、回血到处在叫），而等级住在 `Game.shop`。
    /// 由 [`Game::sync_shop_bonus`] 从 `Game.shop` 同步下来 —— 与 `bag_bonus`
    /// 同一条「派生量必须冗余一份」的纪律。**唯一写入口是 `sync_shop_bonus`**。
    pub shop: [u8; crate::save::SHOP_SLOTS],
    /// **局内补给位图**的只读镜像（`Game.run_buffs` 的副本，E5 批）。
    ///
    /// 为什么要冗余一份：`atk_power()` / `hp_max_eff()` / `skill_cd_len()` 全是
    /// `Player` 自己的方法（面板、伤害、回血到处在叫），而"买了没有"住在 `Game.run_buffs`。
    /// 与 `shop` / `bag_bonus` 同一条纪律：**唯一写入口是 [`Game::sync_run_buffs`]**，
    /// 其它任何地方直接写 `player.run_buffs` 都是 bug（面板会显示买了但伤害没变）。
    pub run_buffs: [bool; shop::BUFF_SLOTS],
    pub eq_weapon: Option<Item>,
    pub eq_armor: Option<Item>,
    pub eq_trinket: Option<Item>,
    /// 升级累积的永久强化
    pub atk_bonus: f32,
    pub hp_bonus: f32,
    pub speed_bonus: f32,
    pub cd_bonus: f32,
    pub atk_cd: f32,
    /// 挥击动画计时（0 = 未挥击，0..SWING_DUR 为一次挥击）
    pub swing: f32,
    pub dead: bool,

    // ---- 以下是手感/动画用的附加状态（不影响契约签名）----
    /// 跑步循环相位
    pub anim_t: f32,
    /// 是否在移动（UI 可用来切动画）
    pub moving: bool,
    /// 受击闪烁剩余时间
    pub hurt: f32,
    /// 冲刺冷却（秒）：0 表示可用
    pub dash_cd: f32,
    /// 冲刺剩余时长（>0 正在冲刺；期间锁定方向、不衰减速度）
    pub dash_t: f32,
    /// 无敌帧剩余（>0 期间不吃伤害）；冲刺 0.30s、普通受击后给一小段
    pub invuln_t: f32,
    /// 冲刺方向（起手时按朝向锁定，途中不跟鼠标/摇杆）
    pub dash_dir: Vec3,
    /// 技能冷却（第 2~5 格；第 1 格用 `skill_cd`）
    pub skill_cds: [f32; 4],
    /// 技能冷却（第 1 格 / 主技能）
    pub skill_cd: f32,
    /// 死亡后自动复活倒计时
    pub respawn_t: f32,
    /// 连击数
    pub combo: u32,
    /// 连击维持计时
    pub combo_t: f32,
    /// 本次挥击是否已结算伤害
    pub swing_fired: bool,
    /// main.rs / 触屏摇杆注入的移动向量
    pub in_axis: Vec2,
    /// 注入输入的「新鲜度」，超过 0.3s 未刷新则视为归零
    pub in_age: f32,
    /// 狂战士「击中回怒」：每次命中叠一层，缓慢衰减（最多 +30% 攻击）
    pub rage: f32,
    /// 技能**持续效果**计时器（D 批：血刃风暴 / 吸血领域 / 亡骨仆从 共用）。
    ///
    /// 为什么放 `Player` 而不是新造实体：这三个都是"以玩家为原点的定时伤害"，
    /// 用一份计时器 + 现有 `monsters`/`particles` 就能表达；造 aura / summon 实体系统
    /// 等于再造一份生成、寻路、生命周期与存档兼容。
    pub skill_fx: player::SkillFx,
}

impl Player {
    pub fn new(spawn: Vec3) -> Self {
        Self {
            name: "勇者".to_string(),
            pos: spawn,
            vel: Vec3::ZERO,
            yaw: 0.0,
            hp: stats::hp_max_for(1, Class::Warrior),
            hp_max: stats::hp_max_for(1, Class::Warrior),
            mp: stats::mp_max_for(1, Class::Warrior),
            mp_max: stats::mp_max_for(1, Class::Warrior),
            level: 1,
            class: Class::Warrior,
            xp: 0.0,
            gold: 0,
            shards: 0,
            weapon_lv: 0,
            gear_lv: 0,
            items: Vec::new(),
            bag_bonus: 0,
            shop: [0; crate::save::SHOP_SLOTS],
            run_buffs: [false; shop::BUFF_SLOTS],
            eq_weapon: None,
            eq_armor: None,
            eq_trinket: None,
            atk_bonus: 0.0,
            hp_bonus: 0.0,
            speed_bonus: 0.0,
            cd_bonus: 0.0,
            atk_cd: 0.0,
            swing: 0.0,
            dead: false,
            anim_t: 0.0,
            moving: false,
            hurt: 0.0,
            dash_cd: 0.0,
            dash_t: 0.0,
            invuln_t: 0.0,
            dash_dir: Vec3::ZERO,
            skill_cds: [0.0; 4],
            skill_cd: 0.0,
            respawn_t: 0.0,
            combo: 0,
            combo_t: 0.0,
            swing_fired: false,
            in_axis: Vec2::ZERO,
            in_age: 9.0,
            rage: 0.0,
            skill_fx: player::SkillFx::default(),
        }
    }

    /// 升到下一级需要的经验
    pub fn xp_need(&self) -> f32 {
        stats::xp_need(self.level)
    }

    /// 当前面板攻击力（等级成长 × 职业倍率 × 装备/强化 × **商店力量**）
    pub fn atk_power(&self) -> f32 {
        let base = stats::atk_for(self.level, self.class)
            * (1.0 + 0.07 * self.weapon_lv as f32)
            * (1.0 + 0.06 * self.gear_lv as f32)
            * (1.0 + self.atk_bonus)
            + self.gear_atk()
            + self.gear_affixes().atk; // 词条：攻击 +N（真接进伤害）
        // 商店「力量」：满级 +30%，**乘法**叠在最后（与装备/升级加成相乘，不抢占比）
        // E5 局内补给「战意」：本局攻击 ×1.25（乘法叠在最后，只在这一局有效）
        base * self.class_atk_mult()
            * (1.0 + shop::total_atk_pct(&self.shop))
            * shop::atk_mul(&self.run_buffs)
    }

    /// 职业动态攻击倍率。
    /// 狂战士：掉血越多攻击越高（最高 +60%），命中还会「回怒」再加最多 +30%；
    /// 其它职业恒为 1.0。
    pub fn class_atk_mult(&self) -> f32 {
        let cap = self.class.rage_max_bonus();
        if cap <= 0.0 {
            return 1.0;
        }
        let missing = (1.0 - (self.hp / self.hp_max.max(1.0)).clamp(0.0, 1.0)).clamp(0.0, 1.0);
        1.0 + cap * missing + self.rage.clamp(0.0, 0.30)
    }

    /// 按当前「等级 + 职业 + 永久强化 + 装备」重算生命/法力上限。
    /// 换职业、读档、升级之后都必须调一次，否则会出现 hp > hp_max。
    ///
    /// E2：`hp_max` / `mp_max` 存的是**基础值**（不含商店），裁剪用 `_eff()` 一组。
    pub fn refresh_caps(&mut self) {
        let hp_max = stats::hp_max_for(self.level, self.class) * (1.0 + self.hp_bonus)
            + self.gear_hp()
            + self.gear_affixes().hp; // 词条：生命 +N
        let mp_max = stats::mp_max_for(self.level, self.class);
        self.hp_max = hp_max;
        self.mp_max = mp_max;
        // 裁剪到**含商店**的真实上限：只压不拉（绝不因为重算上限而白送血/蓝）
        let hp_cap = self.hp_max_eff();
        let mp_cap = self.mp_max_eff();
        if self.hp > hp_cap {
            self.hp = hp_cap;
        }
        if self.mp > mp_cap {
            self.mp = mp_cap;
        }
    }

    /// **只读派生**：含商店「坚韧」的真实最大生命（`hp_max` 是基础值，满级 ×1.40）。
    ///
    /// 为什么单独一个函数：`hp_max` 是字段，升级/换职业/穿脱装备都会**重算**它，
    /// 所以不能在建号时乘一次就完；所有「上限」用途（加血 clamp / 回血比例 /
    /// 面板显示）都读这里。**当前血量 `hp` 不缩放** —— 否则买了坚韧会瞬间回满。
    pub fn hp_max_eff(&self) -> f32 {
        self.hp_max * (1.0 + shop::total_hp_pct(&self.shop)) * shop::hp_mul(&self.run_buffs)
    }

    /// **只读派生**：含商店「灵泉」的真实最大灵力（满级 ×1.50）。
    pub fn mp_max_eff(&self) -> f32 {
        self.mp_max * (1.0 + shop::total_mp_pct(&self.shop)) * (1.0 + self.gear_affixes().mp_max)
    }

    /// 三件已穿装备的词条汇总（定长遍历，零分配，可每帧调用）
    pub fn gear_affixes(&self) -> AffixSum {
        let mut a = AffixSum::default();
        for slot in [&self.eq_weapon, &self.eq_armor, &self.eq_trinket].into_iter().flatten() {
            for af in slot.affixes.iter().flatten() {
                match af.kind {
                    AffixKind::Atk => a.atk += af.value,
                    AffixKind::Hp => a.hp += af.value,
                    AffixKind::Speed => a.speed += af.value,
                    AffixKind::Crit => a.crit += af.value,
                    AffixKind::CritDmg => a.crit_dmg += af.value,
                    AffixKind::Cd => a.cd += af.value,
                    AffixKind::KillHeal => a.kill_heal += af.value,
                    AffixKind::BossDmg => a.boss_dmg += af.value,
                    AffixKind::XpGain => a.xp_gain += af.value,
                    AffixKind::GoldGain => a.gold_gain += af.value,
                    AffixKind::MpMax => a.mp_max += af.value,
                }
            }
        }
        // 上限：冷却缩减最多 45%，暴击率最多 +45%，避免词条堆到无敌
        a.cd = a.cd.min(0.45);
        a.crit = a.crit.min(0.45);
        a.xp_gain = a.xp_gain.min(0.60);
        a.gold_gain = a.gold_gain.min(0.80);
        a.mp_max = a.mp_max.min(0.60);
        a
    }

    /// UI 用的紧凑汇总：(攻击平值, 暴击率, 移速%, 冷却缩减)
    pub fn gear_affix_summary(&self) -> (f32, f32, f32, f32) {
        let a = self.gear_affixes();
        (a.atk, a.crit, a.speed, a.cd)
    }

    /// 当前暴击率（基础 + 职业 + 词条 + **商店锐目**）
    pub fn crit_chance(&self, base: f32) -> f32 {
        (stats::crit_chance_for(base, self.class)
            + self.gear_affixes().crit
            + shop::total_crit_pct(&self.shop)) // 商店「锐目」：满级 +0.10（加法，最后统一夹）
            .clamp(0.0, 0.85)
    }

    /// 当前暴击伤害倍率（职业 × (1 + 词条暴伤)）
    pub fn crit_dmg(&self) -> f32 {
        stats::crit_dmg_for(self.class) * (1.0 + self.gear_affixes().crit_dmg)
    }

    /// 技能冷却秒数（职业基础 × 永久强化 × 词条冷却缩减）
    pub fn skill_cd_len(&self, slot: usize) -> f32 {
        stats::skill_cd_for(slot, self.class)
            * (1.0 - self.cd_bonus).max(0.35)
            * (1.0 - self.gear_affixes().cd).max(0.55)
            // E5 局内补给「急行」：本局冷却 ×0.75
            * shop::cd_mul(&self.run_buffs)
    }

    /// 三件装备提供的攻击加成
    pub fn gear_atk(&self) -> f32 {
        [&self.eq_weapon, &self.eq_armor, &self.eq_trinket]
            .iter()
            .filter_map(|s| s.as_ref())
            .map(|it| it.power * if it.kind == ItemKind::Weapon { 1.0 } else { 0.5 })
            .sum()
    }

    /// 背包容量（**基值 `BAG_CAP` + 仓库等级 × 5**）。
    ///
    /// 物品进出的闸门只认这一个方法：`acquire_item` / `equip_from_bag` / `unequip` /
    /// 读档截断 / 存档编码闸门，全部走它或它的纯函数版
    /// `village::bag_cap_for_level`，绝不各写一份魔法数字。
    #[inline]
    pub fn bag_cap(&self) -> usize {
        BAG_CAP + self.bag_bonus
    }

    /// 三件装备提供的生命加成
    pub fn gear_hp(&self) -> f32 {
        [&self.eq_weapon, &self.eq_armor, &self.eq_trinket]
            .iter()
            .filter_map(|s| s.as_ref())
            .filter(|it| it.kind == ItemKind::Armor)
            .map(|it| it.power * 2.0)
            .sum()
    }

    /// 原生探针：`XSJ_GEAR_PROBE=1` 时打印这件装备的词条与汇总
    /// `[gear] rarity=2 entries=[atk+5,crit+3%] total_crit=0.11 total_atk=+14`
    #[cfg(not(target_arch = "wasm32"))]
    fn gear_probe(&self, it: &Item) {
        use std::sync::OnceLock;
        static ON: OnceLock<bool> = OnceLock::new();
        if !*ON.get_or_init(|| std::env::var("XSJ_GEAR_PROBE").is_ok()) {
            return;
        }
        let mut entries = String::new();
        for a in it.affixes.iter().flatten() {
            if !entries.is_empty() {
                entries.push(',');
            }
            if a.kind.is_pct() {
                entries.push_str(&format!("{}+{:.0}%", a.kind.short(), a.value * 100.0));
            } else {
                entries.push_str(&format!("{}+{:.0}", a.kind.short(), a.value));
            }
        }
        let sum = self.gear_affixes();
        println!(
            "[gear] rarity={} entries=[{}] total_crit={:.2} total_atk=+{:.0} total_hp=+{:.0} spd={:.2} cdr={:.2} heal={:.1} boss={:.2}",
            it.quality, entries, sum.crit, self.atk_power(), sum.hp, sum.speed, sum.cd, sum.kill_heal, sum.boss_dmg
        );
    }

    /// 拾取装备：进背包并自动穿更强的。
    ///
    /// 返回**被丢掉的旧件**（`None` = 什么都没丢）。以前背包满时旧件被静默丢弃，
    /// 玩家只看到「获得装备」却少了一件东西（A2）。现在把丢弃结果**作为返回值交出去**，
    /// 由 [`Game::acquire_item`] 统一落日志 + 写 [`Game::last_bag_drop`]；
    /// 直接调本函数的路径（如截图态）也不会有 `#[must_use]` 噪音。
    pub fn acquire_item(&mut self, item: Item) -> Option<Item> {
        #[cfg(not(target_arch = "wasm32"))]
        let probe_item = item.clone();
        // 满不满只在这里判一次：两处 push 读的是同一个 `cap`
        let cap = self.bag_cap();
        let mut dropped: Option<Item> = None;
        let slot = match item.kind {
            ItemKind::Weapon => &mut self.eq_weapon,
            ItemKind::Armor => &mut self.eq_armor,
            ItemKind::Trinket => &mut self.eq_trinket,
        };
        let better = slot.as_ref().map(|cur| item.power > cur.power).unwrap_or(true);
        if better {
            let old = slot.replace(item);
            if let Some(o) = old {
                if self.items.len() < cap {
                    self.items.push(o);
                } else {
                    dropped = Some(o); // 包满：旧件让位给更强的，但**不再无记录地丢**
                }
            }
        } else if self.items.len() < cap {
            self.items.push(item);
        }
        // 词条会改 hp_max（生命 +N），穿脱之后必须重算，否则出现 hp > hp_max
        self.refresh_caps();
        #[cfg(not(target_arch = "wasm32"))]
        self.gear_probe(&probe_item);
        dropped
    }

    /// 朝向单位向量（XZ 平面）
    pub fn facing(&self) -> Vec3 {
        vec3(self.yaw.sin(), 0.0, self.yaw.cos())
    }
}

// ------------------------------------------------------------------ 怪物

#[derive(Clone, Debug)]
pub struct Monster {
    pub id: u32,
    pub kind: MonsterKind,
    pub pos: Vec3,
    pub hp: f32,
    pub hp_max: f32,
    pub state: AiState,
    pub anim: f32,
    pub atk_cd: f32,

    // ---- 附加运行时状态 ----
    /// 击退/惯性速度
    pub vel: Vec3,
    pub yaw: f32,
    /// 当前状态已持续时长
    pub state_t: f32,
    /// 巡逻方向角
    pub wander: f32,
    /// 受击闪烁
    pub hurt: f32,
    /// 攻击前摇剩余（>0 表示正在抬手）
    pub atk_wind: f32,
    /// 体型系数（1.0 = 普通怪）
    pub size: f32,
    /// 死亡后尸体滞留时间
    pub dead_t: f32,
    /// 漂浮相位
    pub bob: f32,
    /// 出生点（用于脱战回巢）
    pub home: Vec3,
    /// 是否处于狂暴（BOSS 真字段，替代旧的 `size >= 3.0` 推断）
    pub enraged: bool,
    /// 受击闪白强度 1 → 0（0.12s 内衰减；渲染层只读，不写）
    pub flash: f32,
    /// 巡逻/撤退计时用的"第几条腿"（AI 分层用，闪烁/换向相位）
    pub leg: u16,
    /// BOSS 三阶段：是否已进入狂乱（血量 <20%，一次性触发）
    pub frenzy: bool,
    /// BOSS 全屏冲击波：冷却计时
    pub wave_cd: f32,
    /// BOSS 冲击波预警剩余（>0 表示地面圈正在预警，0.8s 后落地）
    pub wave_warn: f32,
    /// 撤退冷却（>0 期间不许再次进入撤退，防止 flee↔chase 每帧反复切）
    pub flee_cd: f32,
}

// ------------------------------------------------------- 飘字 / 掉落物

#[derive(Clone, Debug)]
pub struct FloatingText {
    pub pos: Vec3,
    pub text: String,
    pub life: f32,
    pub color: Color,
}

/// 成就定义
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Achievement {
    FirstBlood,
    Kill10,
    Kill50,
    Level5,
    Level10,
    Rich,
    BossSlay,
    Explorer,
}

impl Achievement {
    pub fn all() -> [Achievement; 8] {
        [
            Achievement::FirstBlood,
            Achievement::Kill10,
            Achievement::Kill50,
            Achievement::Level5,
            Achievement::Level10,
            Achievement::Rich,
            Achievement::BossSlay,
            Achievement::Explorer,
        ]
    }
    pub fn title(self) -> &'static str {
        match self {
            Achievement::FirstBlood => "首杀",
            Achievement::Kill10 => "猎手",
            Achievement::Kill50 => "屠戮者",
            Achievement::Level5 => "初露锋芒",
            Achievement::Level10 => "一方强者",
            Achievement::Rich => "小富",
            Achievement::BossSlay => "弑神者",
            Achievement::Explorer => "远行者",
        }
    }
    pub fn desc(self) -> &'static str {
        match self {
            Achievement::FirstBlood => "击败第一只魔物",
            Achievement::Kill10 => "累计击败 10 只",
            Achievement::Kill50 => "累计击败 50 只",
            Achievement::Level5 => "达到 Lv.5",
            Achievement::Level10 => "达到 Lv.10",
            Achievement::Rich => "累计持有 500 金币",
            Achievement::BossSlay => "击败深渊领主",
            Achievement::Explorer => "穿过传送门",
        }
    }
}

/// 装备槽类型
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ItemKind {
    Weapon,
    Armor,
    Trinket,
}

impl ItemKind {
    pub fn label(self) -> &'static str {
        match self {
            ItemKind::Weapon => "武器",
            ItemKind::Armor => "护甲",
            ItemKind::Trinket => "饰品",
        }
    }
    pub fn slot_name(self) -> &'static str {
        match self {
            ItemKind::Weapon => "剑",
            ItemKind::Armor => "甲",
            ItemKind::Trinket => "饰",
        }
    }
}

/// 槽位类型 → 存档码（0/1/2，写进 blob 的装备段；改顺序 = 改存档格式，别动）
pub fn item_kind_index(k: ItemKind) -> u8 {
    match k {
        ItemKind::Weapon => 0,
        ItemKind::Armor => 1,
        ItemKind::Trinket => 2,
    }
}

/// 存档码 → 槽位类型（脏数据夹到 0..=2，绝不 panic）
pub fn item_kind_from_index(i: u8) -> ItemKind {
    match i.min(2) {
        0 => ItemKind::Weapon,
        1 => ItemKind::Armor,
        _ => ItemKind::Trinket,
    }
}

/// 单件装备最多词条数
pub const MAX_AFFIX: usize = 3;

/// 装备品质上限（0 普通 / 1 稀有 / 2 传说 / 3 史诗）。
///
/// 3 档由**村庄铁匠铺 L3** 的「段奖励品质下限 3」产出；存档/读档都按这个上限夹，
/// 否则存进去 3 读回来 2（静默降级）。
pub const ITEM_QUALITY_MAX: u8 = 3;

/// 背包容量（`player.items` 上限）。
///
/// 这个数现在有**三条**消费方，必须只有一处定义：
/// 1. `acquire_item` / `equip_from_bag` / `unequip` 的进出闸门；
/// 2. `save.rs` 的背包段编码闸门（超出的丢弃并打日志，见 `encode_bag`）；
/// 3. 背包面板的格子数（`ui/bag.rs` 按 `items` 长度排版）。
/// 以前它是散在三处的魔法数字 `20`，改一处就会「存得进读不回」。
pub const BAG_CAP: usize = 20;

/// 背包丢弃来源（`BagDrop::source` 的取值）
pub const DROP_SRC_PICKUP: &str = "pickup";
pub const DROP_SRC_LOAD: &str = "load";

/// 最近一次「背包满 → 有东西被丢掉」的可读记录。
///
/// 两个产出点，**同一个机制**（都写进 [`Game::last_bag_drop`] 并 `log()` 一行）：
/// * [`DROP_SRC_PICKUP`]：`acquire_item` 时背包已满，**换下来的旧件**被丢（A2：以前静默丢）；
/// * [`DROP_SRC_LOAD`]：读档件数 > 容量被截断（A3：以前静默 `take(bag_cap())`）。
///
/// 只提供数据，不碰 UI：背包面板/飘字要提示就自己读这个字段。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BagDrop {
    /// 来源：`"pickup"` 拾取丢旧件 / `"load"` 读档截断
    pub source: &'static str,
    /// 丢了几件
    pub count: usize,
    /// 被丢的件名（顺序 = 被丢顺序）
    pub names: Vec<String>,
}

impl BagDrop {
    /// 一句给人看的话（`log()` 与 UI 提示共用，保证两边说法一致）
    pub fn message(&self) -> String {
        if self.count == 0 {
            return String::new();
        }
        match self.source {
            DROP_SRC_LOAD => format!("背包超出容量，已丢 {} 件：{}", self.count, self.names.join("、")),
            _ => format!("背包已满，丢弃 {}", self.names.join("、")),
        }
    }
}

/// 词条种类 → 存档码（= `AFFIX_POOL` 下标；**顺序即存档格式**，只在末尾追加新区）
pub fn affix_kind_index(k: AffixKind) -> u8 {
    match k {
        AffixKind::Atk => 0,
        AffixKind::Hp => 1,
        AffixKind::Speed => 2,
        AffixKind::Crit => 3,
        AffixKind::CritDmg => 4,
        AffixKind::Cd => 5,
        AffixKind::KillHeal => 6,
        AffixKind::BossDmg => 7,
        AffixKind::XpGain => 8,
        AffixKind::GoldGain => 9,
        AffixKind::MpMax => 10,
    }
}

/// 存档码 → 词条种类（脏数据落到 `Atk`，绝不 panic）
pub fn affix_kind_from_index(i: u8) -> AffixKind {
    AFFIX_POOL[(i as usize).min(AFFIX_POOL.len() - 1)]
}

/// 装备词条种类（池子，掉落时随机滚）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AffixKind {
    /// 攻击 +N（平值，直接进 atk_power）
    Atk,
    /// 生命 +N（平值，直接进 hp_max）
    Hp,
    /// 移速 +%（乘算）
    Speed,
    /// 暴击率 +%
    Crit,
    /// 暴击伤害 +%
    CritDmg,
    /// 技能冷却 −%
    Cd,
    /// 击杀回血 +N
    KillHeal,
    /// 对 BOSS 伤害 +%
    BossDmg,
    // ---- 2026-12-13 追加（**只在末尾追加**：存档码 = 池子下标，老档不受影响）----
    /// 经验 +%（乘算）
    XpGain,
    /// 金币 +%（乘算）
    GoldGain,
    /// 灵力上限 +%（乘算）
    MpMax,
}

/// 词条池（生成时用下标洗牌，保证同一件装备不出重复词条）
pub const AFFIX_POOL: [AffixKind; 11] = [
    AffixKind::Atk,
    AffixKind::Hp,
    AffixKind::Speed,
    AffixKind::Crit,
    AffixKind::CritDmg,
    AffixKind::Cd,
    AffixKind::KillHeal,
    AffixKind::BossDmg,
    AffixKind::XpGain,
    AffixKind::GoldGain,
    AffixKind::MpMax,
];

impl AffixKind {
    /// 词条名（面板/日志显示）
    pub fn name(self) -> &'static str {
        match self {
            AffixKind::Atk => "攻击",
            AffixKind::Hp => "生命",
            AffixKind::Speed => "移速",
            AffixKind::Crit => "暴击",
            AffixKind::CritDmg => "暴伤",
            AffixKind::Cd => "冷却缩减",
            AffixKind::KillHeal => "击杀回血",
            AffixKind::BossDmg => "对BOSS伤害",
            AffixKind::XpGain => "经验加成",
            AffixKind::GoldGain => "金币加成",
            AffixKind::MpMax => "灵力上限",
        }
    }
    /// 短标签（探针/紧凑显示用）
    pub fn short(self) -> &'static str {
        match self {
            AffixKind::Atk => "atk",
            AffixKind::Hp => "hp",
            AffixKind::Speed => "spd",
            AffixKind::Crit => "crit",
            AffixKind::CritDmg => "cdmg",
            AffixKind::Cd => "cdr",
            AffixKind::KillHeal => "heal",
            AffixKind::BossDmg => "boss",
            AffixKind::XpGain => "xp",
            AffixKind::GoldGain => "gold",
            AffixKind::MpMax => "mp",
        }
    }
    /// 是否百分比词条（显示用）
    pub fn is_pct(self) -> bool {
        matches!(
            self,
            AffixKind::Speed
                | AffixKind::Crit
                | AffixKind::CritDmg
                | AffixKind::Cd
                | AffixKind::BossDmg
                | AffixKind::XpGain
                | AffixKind::GoldGain
                | AffixKind::MpMax
        )
    }
    /// 品质缩放后的基准值（scale 见 [`quality_affix_count`] / [`quality_scale`]）
    fn base_value(self) -> f32 {
        match self {
            AffixKind::Atk => 3.4,
            AffixKind::Hp => 12.0,
            AffixKind::Speed => 0.030,
            AffixKind::Crit => 0.030,
            AffixKind::CritDmg => 0.10,
            AffixKind::Cd => 0.050,
            AffixKind::KillHeal => 2.4,
            AffixKind::BossDmg => 0.080,
            // 三项新词条都按"百分比"给基准（品质缩放后普通也有感）
            AffixKind::XpGain => 0.080,
            AffixKind::GoldGain => 0.100,
            AffixKind::MpMax => 0.090,
        }
    }
}

/// 品质 → 词条条数：普通 1 / 稀有 2 / 传说 3
#[inline]
pub fn quality_affix_count(quality: u8) -> usize {
    match quality {
        0 => 1,
        1 => 2,
        // 2=传说 / 3=史诗（村庄铁匠铺满级才给到）都是 3 条 —— 装备最多 MAX_AFFIX 条
        _ => 3,
    }
    .min(MAX_AFFIX)
}

/// 品质 → 数值缩放（普通小、传说大）
#[inline]
pub fn quality_scale(quality: u8) -> f32 {
    match quality {
        0 => 0.60,
        1 => 1.00,
        2 => 1.60,
        // 3 = 史诗：只由「铁匠铺 L3 → 段奖励品质下限 3」产出，比传说再高一档
        _ => 2.10,
    }
}

/// 一条词条
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affix {
    pub kind: AffixKind,
    pub value: f32,
}

impl Affix {
    /// 按品质滚 1~3 条不重复词条（顺序即掉落顺序，零堆分配）
    pub fn roll(quality: u8) -> [Option<Affix>; MAX_AFFIX] {
        let n = quality_affix_count(quality);
        let scale = quality_scale(quality);
        let mut pool = AFFIX_POOL;
        let mut len = pool.len();
        let mut out = [None; MAX_AFFIX];
        for slot in out.iter_mut().take(n) {
            // 不放回抽样：抽中的换到尾部后收缩可用长度（无重复词条、无分配）
            let j = fastrand::usize(..len);
            let kind = pool[j];
            len -= 1;
            pool[j] = pool[len];
            let jitter = 0.85 + fastrand::f32() * 0.30;
            *slot = Some(Affix {
                kind,
                value: kind.base_value() * scale * jitter,
            });
        }
        out
    }

    /// 面板文案：`暴击 +6%` / `攻击 +5`
    pub fn text(&self) -> String {
        if self.kind.is_pct() {
            format!("{} +{:.0}%", self.kind.name(), self.value * 100.0)
        } else {
            format!("{} +{:.0}", self.kind.name(), self.value)
        }
    }
}

/// 三件装备的词条汇总（每帧可算，零分配）
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AffixSum {
    /// 攻击 +N（平值）
    pub atk: f32,
    /// 生命 +N（平值）
    pub hp: f32,
    /// 移速 +%（0.04 = +4%）
    pub speed: f32,
    /// 暴击率 +%
    pub crit: f32,
    /// 暴击伤害 +%
    pub crit_dmg: f32,
    /// 技能冷却 −%
    pub cd: f32,
    /// 击杀回血 +N
    pub kill_heal: f32,
    /// 经验 +%（0.08 = +8%）
    pub xp_gain: f32,
    /// 金币 +%（0.10 = +10%）
    pub gold_gain: f32,
    /// 灵力上限 +%（0.09 = +9%）
    pub mp_max: f32,
    /// 对 BOSS 伤害 +%
    pub boss_dmg: f32,
}

impl AffixSum {
    /// 一条汇总文案：`暴击 +6% / 移速 +4% / 击杀回血 3`
    pub fn text(&self) -> String {
        let mut out = String::new();
        let mut add = |s: String| {
            if !out.is_empty() {
                out.push_str(" / ");
            }
            out.push_str(&s);
        };
        if self.atk > 0.01 {
            add(format!("攻击 +{:.0}", self.atk));
        }
        if self.hp > 0.01 {
            add(format!("生命 +{:.0}", self.hp));
        }
        if self.speed > 0.001 {
            add(format!("移速 +{:.0}%", self.speed * 100.0));
        }
        if self.crit > 0.001 {
            add(format!("暴击 +{:.0}%", self.crit * 100.0));
        }
        if self.crit_dmg > 0.001 {
            add(format!("暴伤 +{:.0}%", self.crit_dmg * 100.0));
        }
        if self.cd > 0.001 {
            add(format!("冷却 −{:.0}%", self.cd * 100.0));
        }
        if self.kill_heal > 0.01 {
            add(format!("击杀回血 {:.0}", self.kill_heal));
        }
        if self.boss_dmg > 0.001 {
            add(format!("对BOSS +{:.0}%", self.boss_dmg * 100.0));
        }
        out
    }
}

/// 一件装备
#[derive(Clone, Debug)]
pub struct Item {
    pub kind: ItemKind,
    pub quality: u8,
    pub power: f32,
    pub name: String,
    /// 词条（1~3 条，按品质滚；`None` = 空槽，定长避免堆分配）
    pub affixes: [Option<Affix>; MAX_AFFIX],
}

impl Item {
    /// 品质 → 颜色（**唯一一处配色**：`color()` 与商店面板的报价行共用，两处不许跑偏）
    pub fn quality_color(quality: u8) -> Color {
        match quality {
            3 => Color::new(0.80, 0.45, 1.0, 1.0),  // 史诗·紫
            2 => Color::new(1.0, 0.72, 0.20, 1.0),  // 传说·金
            1 => Color::new(0.55, 0.72, 1.0, 1.0),  // 稀有·蓝
            _ => Color::new(0.74, 0.70, 0.62, 1.0), // 普通·灰
        }
    }
    /// 品质 → 名字（同上：面板不另抄一份"稀有/传说/史诗"）
    pub fn quality_name_of(quality: u8) -> &'static str {
        match quality {
            3 => "史诗",
            2 => "传说",
            1 => "稀有",
            _ => "普通",
        }
    }
    pub fn color(&self) -> Color {
        Self::quality_color(self.quality)
    }
    pub fn quality_name(&self) -> &'static str {
        Self::quality_name_of(self.quality)
    }

    /// 运行时装备 → 存档结构（三件已穿装备进 blob 用）
    ///
    /// 只搬「还原所需」的字段：kind / 品质 / 强度 / 名字 / 词条。
    /// `fastrand` 滚动、`Color` 这类派生量一律不进存档（能算的别存）。
    pub fn to_save(&self) -> crate::save::EquipSave {
        crate::save::EquipSave {
            kind: item_kind_index(self.kind),
            quality: self.quality.min(ITEM_QUALITY_MAX),
            power: if self.power.is_finite() { self.power.max(0.0) } else { 0.0 },
            name: self.name.chars().take(16).collect(),
            affixes: self
                .affixes
                .iter()
                .flatten()
                .take(MAX_AFFIX)
                .map(|a| (affix_kind_index(a.kind), a.value))
                .collect(),
        }
    }

    /// 存档结构 → 运行时装备（读档用；脏数据夹紧，不 panic）
    pub fn from_save(e: &crate::save::EquipSave) -> Item {
        let mut affixes = [None; MAX_AFFIX];
        for (i, (k, v)) in e.affixes.iter().take(MAX_AFFIX).enumerate() {
            let value = if v.is_finite() { v.max(0.0) } else { 0.0 };
            affixes[i] = Some(Affix {
                kind: affix_kind_from_index(*k),
                value,
            });
        }
        Item {
            kind: item_kind_from_index(e.kind),
            quality: e.quality.min(ITEM_QUALITY_MAX),
            power: if e.power.is_finite() { e.power.max(0.0) } else { 0.0 },
            name: e.name.chars().take(16).collect(),
            affixes,
        }
    }
}

/// 传送门（走近传送到远处的怪物密集区）
#[derive(Clone, Copy, Debug)]
pub struct Portal {
    pub pos: Vec3,
    pub anim: f32,
    pub cd: f32,
}

/// 宝箱（走近自动开启）
#[derive(Clone, Copy, Debug)]
pub struct Chest {
    pub pos: Vec3,
    pub opened: bool,
    pub anim: f32,
}

/// 可采集矿脉实体：`CaveInfo.lodes` 在 game 侧的消费产物。
///
/// 世界（world-sim）只给坐标：矿脉本体是洞壁上的 `Crystal`/`Glow` 方块，
/// 位置就是那块方块自己（不是它旁边能站的那格）。这里把它变成**运行时实体**：
/// - **生成**：`caves::scan` 进洞时按坐标生成，`Game.lode_caves` 按洞穴锚点去重，
///   反复进出同一洞不会叠加；落点校验失败（chunk 还没加载 / 那格不是矿）不标记已刷。
/// - **可见**：`tick_lodes` 给近距离矿脉打地面呼吸光环 + 环境光（`lights.rs`），
///   洞里一眼能看出"这里有矿"。
/// - **采集**：靠近 1.6 格按交互键（`Game::try_mine_lode`）→ 给魂晶，实体立刻移除；
///   坐标进 `Game.lodes_mined` 并写进存档，读档后不再复活。
#[derive(Clone, Copy, Debug)]
pub struct Lode {
    /// 矿脉方块中心（世界坐标）
    pub pos: Vec3,
    /// 矿脉方块格坐标（去重 / 存档用的稳定键）
    pub key: (i32, i32, i32),
    /// 所属洞穴锚点（chunk 键）
    pub cave: (i32, i32),
    /// 脉冲相位（由坐标哈希派生，确定性；同洞多簇不同步闪）
    pub phase: f32,
}

/// 六态探针下标（打印顺序固定：idle/alrt/chse/atk/flee/dead）
#[inline]
pub fn ai_state_index(s: AiState) -> usize {
    match s {
        AiState::Idle => 0,
        AiState::Alert => 1,
        AiState::Chase => 2,
        AiState::Attack => 3,
        AiState::Flee => 4,
        AiState::Dead => 5,
    }
}

/// 六态名字（探针打印用；与 `ai_state_index` 同序）
#[inline]
pub fn ai_state_name(s: AiState) -> &'static str {
    match s {
        AiState::Idle => "idle",
        AiState::Alert => "alert",
        AiState::Chase => "chase",
        AiState::Attack => "attack",
        AiState::Flee => "flee",
        AiState::Dead => "dead",
    }
}

/// 卡态检测的单怪追踪（探针专用；`Vec` 线性查找即可，同屏最多 200 只）
#[derive(Clone, Copy, Debug)]
pub struct MobTrack {
    pub id: u32,
    /// 上一帧看到的状态
    pub state: AiState,
    /// 本状态内"连续没有位移/攻击"的秒数
    pub still: f32,
    /// 上一帧位置（判位移）
    pub pos: Vec3,
    /// 本段是否已告警（一段状态最多一条，避免刷屏）
    pub warned: bool,
}

/// 卡态观测的单怪记录（**只读统计**，不参与任何 AI 决策）。
///
/// 为什么不加在 `Monster` 上：`Monster { .. }` 的字段字面量还出现在
/// `src/main.rs:1927`（`XSJ_BOSS`）与 `src/game/lights.rs:649`（`boss_enraged_field`），
/// 两个文件都不在本次可改范围内，给 `Monster` 加字段会直接编译崩。
/// 所以卡态挂在 `Game` 侧表里、按 `id` 对齐 —— 语义与"怪自己带 `stuck_t`/`last_pos`"
/// 完全一致（同一帧同一处维护），只是存的位置从怪身上挪到了表里。
#[derive(Clone, Copy, Debug)]
pub struct MobStill {
    pub id: u32,
    /// 上一帧位置（只用来算 `step`）
    pub last_pos: Vec3,
    /// 本段"没动"窗口的锚点：与它比净位移是否够 [`AI_STUCK_MOVE`]
    pub anchor: Vec3,
    /// 连续"净位移 < [`AI_STUCK_MOVE`]"的秒数
    pub stuck_t: f32,
    /// 本帧 XZ 位移（格）。探针的 `avg_speed` 直接用它，不再额外存一份位置
    pub step: f32,

    // ---- 卡怪修复侧表（`monster::chase_step` 读写；**只影响移动，不影响 AI 决策**）----
    /// 贴墙侧滑的固定一侧（±1）。记住它才有"墙跟随"：不记住就每帧重新选边 = 原地抖
    pub slide_side: i8,
    /// 局部绕行航点（世界 XZ）与可用标志
    pub wp: Vec3,
    /// 航点是否有效（有效 = 本帧朝它走）
    pub wp_ok: bool,
    /// 航点重算倒计时（秒）
    pub wp_t: f32,
    /// 该怪一生已用掉几次"脱困瞬移"（上限见 `monster::UNSTUCK_PER_MOB`）
    pub unstuck_used: u8,
}

/// 卡态判据 A：**在 [`AI_STUCK_CHECK_S`] 窗口内累计净位移**小于这个值（格）算"没动"。
///
/// 注意这是**窗口内的净位移**，不是单帧位移：巡逻速度 0.5~2 格/秒 ÷ 60fps ≈ 0.008~0.03 格/帧，
/// 拿单帧位移当门禁等于"所有正常巡逻的怪都算卡住"（实测 `stuck=16/17` 的假阳性）。
pub const AI_STUCK_MOVE: f32 = 0.15;
/// 卡态判据 B：连续这么久（秒）没动才算 `stuck`
pub const AI_STUCK_CHECK_S: f32 = 2.0;

/// 扩散环特效（技能冲击波在 2D 下的表现）
#[derive(Clone, Copy, Debug)]
pub struct RingFx {
    pub pos: Vec3,
    pub r0: f32,
    pub r1: f32,
    pub life: f32,
    pub max_life: f32,
    pub color: Color,
    pub width: f32,
}

// ------------------------------------------------- 真实光源实体（火把 / 路灯）

/// 玩家放置的火把燃烧时长（秒）
pub const TORCH_LIFE: f32 = 90.0;
/// 同时存在的火把硬上限（含村庄路灯）
pub const TORCH_CAP: usize = 24;
/// 离玩家超过这么多格的火把直接回收（传送后不泄漏）
pub const TORCH_KEEP_DIST: f32 = 200.0;
/// 技能命中光爆的时长（秒）
pub const FLASH_LIFE: f32 = 0.18;
/// 受击顿帧时长（秒）：冻结玩家/怪物推进，特效与 UI 不冻
pub const HIT_STOP: f32 = 0.06;
/// 受击闪白衰减时长（秒）：monster.flash 1 → 0
pub const FLASH_DECAY: f32 = 0.12;
/// 屏抖衰减时长（秒）：shake = 1.0 恰好持续这么久，其余按比例
pub const SHAKE_DECAY: f32 = 0.25;
/// 同屏最多保留的命中光爆数
pub const FLASH_CAP: usize = 8;

// ------------------------------------------------- 矿脉实体（可采集）
/// 矿脉地面光环的呼吸周期（秒）
pub const LODE_PULSE_DT: f32 = 0.6;
/// 只有这个距离内的矿脉才打光环（格）：远了不打，省 rings 额度
pub const LODE_MARK_D: f32 = 14.0;
/// 这个距离内才冒魂光粒子（格）
pub const LODE_SPARK_D: f32 = 7.0;
/// 矿脉实体上限（正常玩到不了；真到了丢最远的，去重集合仍挡住重刷）
pub const LODE_CAP: usize = 160;
/// 采集交互半径（格）：与宝箱手感对齐（宝箱自动开 1.35，这里按交互键 1.6）
pub const LODE_REACH: f32 = 1.6;
/// 卡态告警阈值（秒）：同一状态连续这么久没有位移/攻击 → `[ai] stuck`
pub const AI_STUCK_SECS: f32 = 5.0;

// ------------------------------------------------- 爽快感（连杀 / 冲刺）
/// 连杀窗口（秒）：超过这么久没有新击杀 → 连杀清零（"断连立刻清零"）
pub const COMBO_WINDOW: f32 = 3.0;

/// 每多少连 +1 档伤害
pub const COMBO_STEP: u32 = 10;
/// 每档伤害加成
pub const COMBO_STEP_BONUS: f32 = 0.05;
/// 连杀伤害加成上限（100 连 = +50%，之后不再涨）
pub const COMBO_MAX_BONUS: f32 = 0.50;
/// 冲刺冷却（秒）
pub const DASH_CD: f32 = 3.0;
/// 冲刺持续（秒）
pub const DASH_TIME: f32 = 0.24;
/// 冲刺无敌帧（秒）：覆盖整个冲刺并多留 0.06s 余量
pub const DASH_INVULN: f32 = 0.30;
/// 冲刺速度（格/秒）：约 4 倍常速，"哧"一下就出去
pub const DASH_SPEED: f32 = 26.0;

/// 本帧命中汇总（给 gfx / UI 做打击反馈；`take_hit_fx` 取走即清零）
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct HitFx {
    /// 本帧命中次数
    pub n: u32,
    /// 本帧是否有暴击
    pub crit: bool,
    /// 本帧是否有"大命中"（暴击 / 击杀 / 单次 >60% 目标血量）
    pub big: bool,
    /// 本帧击杀数
    pub killed: u32,
}

/// 一个真实光源实体：村庄路灯（`lamp = true`，不熄灭）或玩家放置的火把。
#[derive(Clone, Copy, Debug)]
pub struct Torch {
    /// 世界坐标（脚底位置）
    pub pos: Vec3,
    /// 剩余燃烧秒数；路灯为 `f32::INFINITY`
    pub life: f32,
    /// 颜色倾向：0 = 暖橙篝火，1 = 冷蓝魂火
    pub tint: u8,
    /// 村庄路灯：由昼夜决定亮/灭，不会被回收
    pub lamp: bool,
    /// 闪烁相位种子（确定性）
    pub seed: u32,
}

impl Torch {
    /// 归一化色温 0..1（0 = 纯暖橙，1 = 冷蓝）
    #[inline]
    pub fn tint_k(&self) -> f32 {
        (self.tint as f32 / 255.0).clamp(0.0, 1.0)
    }

    /// 剩余燃烧比例 0..1（路灯恒为 1）
    #[inline]
    pub fn fuel(&self) -> f32 {
        if self.lamp || !self.life.is_finite() {
            1.0
        } else {
            (self.life / TORCH_LIFE).clamp(0.0, 1.0)
        }
    }
}

/// 技能/普攻命中的一次性光爆（短生命强光，交给 `lights` 而不是另建渲染）
#[derive(Clone, Copy, Debug)]
pub struct HitFlash {
    pub pos: Vec3,
    /// 剩余秒数
    pub life: f32,
    /// 初始秒数（求 t 用）
    pub max_life: f32,
    /// 基础颜色；`a` 当作强度系数
    pub color: Color,
    /// 暴击叠加的白光层（更亮）
    pub strong: bool,
}

impl HitFlash {
    /// 生命进度 0..1（0 = 刚生成，1 = 熄灭）
    #[inline]
    pub fn t(&self) -> f32 {
        if self.max_life <= 0.0 {
            1.0
        } else {
            (1.0 - self.life / self.max_life).clamp(0.0, 1.0)
        }
    }
}

/// 投射物：敌方法术（骷髅法师火球）+ 玩家普攻（箭矢 / 法术弹 / 圣光）
#[derive(Clone, Copy, Debug)]
pub struct Projectile {
    pub pos: Vec3,
    pub vel: Vec3,
    pub dmg: f32,
    pub life: f32,
    /// true = 玩家发射，false = 敌方
    pub friendly: bool,
    /// 形态：0 敌方法术 / 1 箭矢 / 2 法术弹 / 3 圣光（给 render2d 选颜色）
    pub kind: u8,
    /// 还能穿透几个目标（0 = 命中即消失）
    pub pierce: u8,
    /// 生成时已判定的暴击
    pub crit: bool,
    /// 命中半径
    pub radius: f32,
    /// 追踪强度（0 = 直线飞行）
    pub homing: f32,
    /// 上一帧命中的怪物 id（防止穿透弹反复打同一只）
    pub last_hit: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct Drop {
    pub pos: Vec3,
    pub kind: DropKind,
    pub life: f32,
    /// 品质：0 普通 / 1 稀有 / 2 传说（影响颜色与收益）
    pub quality: u8,
}

// ------------------------------------------------------- 模式开关（正常 / 守村）

/// 游戏模式。**互斥**：`Siege` 期间 `run.phase` 必须是 `Idle`（见 `Game::start_siege`）。
///
/// 只做"开关"，不改 `run.rs` 的阶段机 —— 守村是会话内的独立玩法，退出即清。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GameMode {
    /// 正常游玩（一局 = 三段 + 关底 BOSS）
    #[default]
    Normal,
    /// 守村模式（塔防）
    Siege,
}

// ------------------------------------------------------------------ Game

/// 自动前往的到达半径（格）：够近就停，别顶着目标原地抖
const AUTO_ARRIVE_R: f32 = 2.5;
/// 自动前往「卡住」判据（秒）：这么久几乎没位移就算被挡住
const AUTO_STUCK_T: f32 = 1.2;
/// 自动前往最长时长（秒）：防止绕圈绕到天荒地老
const AUTO_MAX_T: f32 = 25.0;

pub struct Game {
    pub player: Player,
    pub monsters: Vec<Monster>,
    pub world: World,
    pub texts: Vec<FloatingText>,
    pub drops: Vec<Drop>,
    pub log: Vec<(String, f32)>,
    pub particles: Vec<Particle>,
    /// 村庄 NPC（铁匠 / 行商）
    pub npcs: Vec<Npc>,
    /// 敌方投射物
    pub projectiles: Vec<Projectile>,
    /// 技能扩散环
    pub rings: Vec<RingFx>,
    /// 已达成成就
    pub achievements: Vec<Achievement>,
    /// 宝箱
    pub chests: Vec<Chest>,
    /// 洞里已生成的可采集矿脉（`CaveInfo.lodes` 的实体化；采集后立刻移除）
    pub lodes: Vec<Lode>,
    /// 传送门
    pub portals: Vec<Portal>,
    /// 真实光源实体（村庄路灯 + 玩家放置的火把）；`<= TORCH_CAP`
    pub torches: Vec<Torch>,
    /// 技能命中光爆（`<= FLASH_CAP`，寿命 0.18s）
    pub flashes: Vec<HitFlash>,
    /// 顿帧剩余秒数（>0 时冻结玩家/怪物推进，特效与 UI 不冻）
    hit_stop_t: f32,
    /// 屏抖强度 0..1（线性衰减，1.0 恰好持续 0.25s）
    shake: f32,
    /// 顿帧累计触发次数（诊断/验收用）
    hit_stop_count: u32,
    /// 暴击命中累计次数（诊断/验收用）
    crit_count: u32,
    /// 怪物累计进入"察觉"次数（诊断/验收用：证明 Alert 分支真的被走到）
    alert_count: u32,
    /// 累计进入"撤退"次数（诊断/验收用）
    flee_count: u32,
    /// 累计"风筝后撤"帧数（诊断/验收用：证明远程怪真的在保持距离）
    kite_frames: u32,
    /// 已采集的矿脉坐标（去重；换槽/重开世界时清空）
    lodes_mined: std::collections::HashSet<(i32, i32, i32)>,
    /// 累计采集次数（探针用）
    lode_count: u32,
    /// 累计采到的魂晶（探针用）
    lode_shards: u32,
    /// 已生成矿脉实体的洞穴锚点（去重：同一洞反复进出不许叠加）
    lode_caves: std::collections::HashSet<(i32, i32)>,
    /// 累计生成过的矿脉实体数（探针用）
    lode_spawned: u32,
    /// 矿脉地面光环的脉冲计时
    lode_marker_t: f32,
    /// 六态 AI 探针：每个状态的累计"怪物·帧"数（顺序见 [`ai_state_index`]）
    ai_frames: [u32; 6],
    /// 六态 AI 探针：已采样帧数
    ai_probe_frames: u32,
    /// 六态 AI 探针：卡态告警累计条数
    ai_stuck: u32,
    /// 六态 AI 探针：逐怪卡态追踪（只在探针开启时才增长；正常游玩为空）
    ai_tracks: Vec<MobTrack>,
    /// 卡态观测侧表（`stuck_t` / `last_pos` / `step`）：**只在 `monster::update` 里维护**，
    /// 与 `ai_tracks` 的区别是它常驻（`ai_stuck_report()` 任何时刻都能读，不依赖探针开关）
    mob_still: Vec<MobStill>,
    /// 当前连杀数（3s 内连续击杀累加；断连立刻清零）
    combo_kill: u32,
    /// 连杀窗口剩余（秒）：<=0 时下一帧把 `combo_kill` 清零
    combo_win: f32,
    /// 本帧命中汇总（`take_hit_fx` 取走并清零）
    hit_fx: HitFx,
    /// 波次：本局第几次波次 / 累计放出的怪 / 单波最大只数
    wave_n: u32,
    wave_mobs: u32,
    wave_max: u32,
    /// 波次计时（到点放一波）
    wave_t: f32,
    /// 一局已进行秒数（`start_run` 归零；波次密度按它推进）
    run_t: f32,
    /// 一局的壳：阶段 / 段进度 / 段用时 / 战利品（`run.rs`；**不进存档**）
    run: run::RunTrack,
    /// 当前模式（正常 / 守村）。守村模式的全部状态在 `siege` 里（**会话内，不进存档**）
    pub mode: GameMode,
    /// 守村模式（塔防）状态：村血 / 波次 / 塔位 / 累计开火（`siege.rs`；**不进存档**）
    pub siege: siege::Siege,
    /// 探针：历史最高连杀 / 累计命中次数
    combo_max: u32,
    hit_total: u32,
    // ---- 个人最佳（跨会话，进存档；`start_run()` 绝不清零）----
    //
    // 结算面板原来只有"本局"数字，玩家无从判断好坏（审计结论）。这四项由
    // `run::Game::commit_best_records()` 在一局收尾时更新，10 秒自动存档会带下去。
    /// 历史最高连杀（0 = 还没记录）
    pub best_combo: u32,
    /// 历史最短通关用时（秒；**0 = 还没通关过**）
    pub best_run_t: f32,
    /// 历史最高单局击杀（0 = 还没记录）
    pub best_kills: u32,
    /// 通关次数（「第 N 次通关」/「首次通关」）
    pub runs_cleared: u32,
    /// 探针：出现过的怪 id / 其中"进过可视矩形"的 id（可见性比例取证）
    vis_all: std::collections::HashSet<u32>,
    vis_on: std::collections::HashSet<u32>,
    /// 洞穴扫描计时（`caves::tick` 限频用）
    cave_t: f32,
    /// 已刷过的洞穴锚点（chunk 键）。**只增不淘汰**：洞穴位置由 seed 确定、总量有限，
    /// 淘汰会导致"跑远再回来又刷一遍"。仅在超过安全上限时整表清空并打日志。
    cave_done: std::collections::HashSet<(i32, i32)>,
    /// 洞穴内容累计刷出的宝箱 / 怪（诊断用）
    cave_chests_spawned: u32,
    cave_monsters_spawned: u32,
    /// 是否处于触摸设备模式（一旦收到触摸就为 true；触摸模式下禁用"全屏鼠标点击攻击"）
    pub touch_mode: bool,
    /// 累计游戏时间
    pub time: f32,
    /// 当前存档槽累计游玩秒数（跨会话，写入存档）
    pub playtime: f32,
    /// 当前所在存档槽 1..=3
    pub slot: u8,
    /// 内存状态来自哪个槽（`None` = 本会话还没载入过任何存档，内存里是**全新 Lv.1 状态**）。
    ///
    /// 写盘闸门：`None` 时**任何**自动/隐式写盘都必须跳过，否则等于拿新号清空用户档
    /// （P0：上次玩 slot1 → 这次选 slot2 → slot1 被写成 Lv.1 新档）。
    /// 只有「载入某槽成功后」或「在该槽开新档后」才置 `Some(槽号)`。
    pub state_from_slot: Option<u8>,
    /// 昼夜相位 0..1（0 = 清晨，0.75 之后入夜）
    pub day: f32,
    /// 击杀数
    pub kills: u32,
    /// 居中横幅：(主标题, 副标题, 剩余秒数)
    pub banner: Option<(String, String, f32)>,
    /// 任务：击杀目标 / 已完成 / 阶段
    pub quest_kill: u32,
    pub quest_target: u32,
    pub quest_stage: u8,
    /// 主线（`quest::CHAIN`）哪几步的奖励已经发过 —— **会话内状态，不进存档**。
    /// 判据（`QuestStep::check`）一旦为真就永远为真，所以必须记"领过没"才不重复发奖。
    pub quest_claimed: quest::Claimed,
    /// 结局旁白是否已经播过（第 8 关通关那一刻播一次；会话内记忆，不进存档）
    pub story_end_shown: bool,
    /// 首次死亡是否已经播过指引（`GUIDE_LINES[3]`；只播一次，避免反复说教）
    pub first_death_seen: bool,
    /// 首次击杀 BOSS 是否已经播过指引（`GUIDE_LINES[5]`）
    pub first_boss_seen: bool,
    /// 首次进守村是否已经播过指引（`GUIDE_LINES[4]`）
    pub first_siege_seen: bool,
    /// **本局拿到的首通奖励魂晶**（0 = 这局不是首通）。给结算横幅读，会话内状态、不进存档。
    /// 判据只有一处：`record_level_result` 里"结算前 `stars[i] == 0`"。
    pub first_clear_shards_got: u32,

    // ---- 内部状态 ----
    /// 上一帧从 Camera3D 推断出的相机朝向（让 WASD 相对相机）
    pub(crate) cam_yaw: std::cell::Cell<f32>,
    pub(crate) cam_yaw_user: f32,
    pub(crate) spawn_t: f32,
    pub(crate) boss_t: f32,
    pub(crate) stream_t: f32,
    /// 上一帧是否夜晚（用于昼夜切换提示）
    was_night: bool,
    last_landmark: Option<(i32, i32)>,
    /// 世界加载半径（自适应画质会调小）
    pub view_radius: i32,
    /// 同屏怪物目标数（自适应画质会调小）
    /// **时停**：有面板开着时由 `main` 每帧写入（世界冻结，UI 照常）
    pub ui_paused: bool,
    /// 全局累计时间（秒）。**不受"面板时停"影响**，专门给"最近 N 秒"这类窗口用
    /// （连放技能闪屏就是靠它算窗口，面板开着时也会正常过期）。
    pub clock: f32,
    /// 最近几次技能施放的时刻（环形，容量 8）+ 已写入次数。
    skill_cast_t: [f32; 8],
    skill_cast_n: u32,
    /// **自动前往**（任务引导的"自己走过去"）：`(目标x, 目标z, 已走时长, 卡住计时, 上帧位置)`。
    /// 会话内状态、不进存档；手动输入/开面板/到达/卡住都会清掉。
    pub auto_go: Option<(f32, f32, f32, f32, (f32, f32))>,
    /// **本机成绩榜**（会话内，不进存档）：每次通关往 `board::top_n` 里塞一条。
    /// 只读来源全在 `record_level_result` 那一处，UI 只负责画。
    pub board: Vec<board::BoardEntry>,
    pub monster_target: usize,
    /// 外部（触屏按钮/UI）请求攻击 / 技能槽位，由 player::update 消费
    pub(crate) atk_req: bool,
    pub(crate) skill_req: Option<u8>,
    pub(crate) next_id: u32,
    /// 开局后补一次职业同步（防止角色创建在 wasm 启动之后才落盘）
    class_synced: bool,
    /// 村庄设施等级（**跨局永久，进存档第 19 段；`start_run()` 绝不清零**）
    pub village: Village,
    // ---- 亡灵杀手批（进存档第 20~22 段；`start_run()` 绝不清零）----
    //
    // 三者与 `village` 同一语义：**跨局永久**、`apply_save` 无条件覆盖、
    // `new_game_in_slot` 清零。区别只是"谁在什么时候改它们"：
    // * `skills` 由技能面板/解锁判定改（数据层在 `game::skills`）；
    // * `stars` 由结算写（[`Game::set_level_stars`]，**只取 max，不降级**）；
    // * `shop` 本批只是占位（E 批接商店）。
    /// 技能树状态（解锁位图 + 4 槽当前装备）
    pub skills: skills::Skills,
    /// 8 关历史最高星级（每关 `0..=3`）
    pub stars: [u8; levels::LEVEL_COUNT],
    /// 商店永久强化等级（`crate::save::SHOP_SLOTS` 项；本批占位全 0）
    pub shop: [u8; crate::save::SHOP_SLOTS],
    // ---- 当前关（B2：一局要读关卡表了）----
    //
    // 1..=8，`Game::new` = 1。**跨局永久、进存档**：但它不是 `SaveData` 的新字段
    // （`siege.rs` 的编译期闸门钉死了字段集合），而是塞进既有第 21 段尾部的子字段
    // `"33021000~3"` —— 段数仍是 22，老档（无子字段）读出来 = 1。
    // 写盘走 `save::store_slot_with_level`，读盘走 `save::load_slot_level`。
    pub level: u8,
    /// 最近一次「背包满 → 丢东西」的可读记录（A2 拾取丢旧件 / A3 读档截断）。
    /// `None` = 本局还没发生过丢弃。**只提供数据**，UI 下一批自己读来提示。
    pub last_bag_drop: Option<BagDrop>,
    /// 最近一次「本局结束」的一次性可观测事件（C8：死亡结束以前同帧被 `start_run()`
    /// 抹掉，UI 永远看不到 `phase=5` → 结算面板不弹）。UI 取走后应调
    /// [`Game::take_run_end`] 清掉，避免重复弹。
    pub last_run_end: Option<RunEnd>,
    // ---- 局内补给（E5 · 第三类商店）----
    /// 本局买到的补给位图（`shop::BUFF_SLOTS` 项）。**永远不进存档**：
    /// `start_run()` 清零（新的一局重新买）、`end_run_with()` 也清零（防"下一局白拿"）。
    /// 三个倍率函数（`shop::atk_mul` / `hp_mul` / `cd_mul`）只读它。
    pub run_buffs: [bool; shop::BUFF_SLOTS],
    // ---- 对话（文案批；**会话内状态，不进存档**）----
    /// 当前正在进行的一句 NPC 对话。`None` = 没在说话。
    ///
    /// 推进（打字机）由 `npc::update(dt)` 做，UI 只读不写 —— 所以帧率/掉帧
    /// 不影响吐字速度，也不会出现"UI 改了游戏状态"这类回灌。
    pub talk: Option<dialogue::Talk>,
    /// 每位 NPC（按 `dialogue::NpcKind::index()`）下一句该说第几句：交互一次 +1 取模。
    /// **不随机**：同一个存档 + 同一串操作永远得到同一句。
    pub talk_line: [u8; dialogue::NPC_COUNT],
}

impl Game {
    pub fn new(seed: u64) -> Self {
        // 探针复现：`XSJ_SEED=<u64>` 固定全局 RNG（怪物/掉落/箱子的随机都在 fastrand 上）。
        // 不设则完全不碰——线上与正常游玩行为一字不变。
        #[cfg(not(target_arch = "wasm32"))]
        {
            if let Ok(v) = std::env::var("XSJ_SEED") {
                if let Ok(s) = v.parse::<u64>() {
                    fastrand::seed(s);
                }
            }
        }
        let mut world = World::new(seed);
        let mut sp = world.spawn_point();
        let cx = (sp.x / CHUNK as f32).floor() as i32;
        let cz = (sp.z / CHUNK as f32).floor() as i32;
        world.ensure_loaded(ivec2(cx, cz), 2);
        sp.y = world.surface_y(sp.x, sp.z);

        let mut g = Self {
            player: Player::new(sp),
            monsters: Vec::with_capacity(64),
            world,
            texts: Vec::new(),
            drops: Vec::new(),
            log: Vec::new(),
            particles: Vec::new(),
            npcs: Vec::new(),
            projectiles: Vec::new(),
            rings: Vec::new(),
            achievements: Vec::new(),
            chests: Vec::new(),
            lodes: Vec::new(),
            portals: Vec::new(),
            torches: Vec::with_capacity(TORCH_CAP),
            flashes: Vec::with_capacity(FLASH_CAP),
            hit_stop_t: 0.0,
            shake: 0.0,
            hit_stop_count: 0,
            crit_count: 0,
            alert_count: 0,
            flee_count: 0,
            kite_frames: 0,
            lodes_mined: std::collections::HashSet::new(),
            lode_count: 0,
            lode_shards: 0,
            lode_caves: std::collections::HashSet::new(),
            lode_spawned: 0,
            lode_marker_t: 0.0,
            ai_frames: [0; 6],
            ai_probe_frames: 0,
            ai_stuck: 0,
            ai_tracks: Vec::new(),
            mob_still: Vec::new(),
            combo_kill: 0,
            combo_win: 0.0,
            hit_fx: HitFx::default(),
            wave_n: 0,
            wave_mobs: 0,
            wave_max: 0,
            wave_t: 0.0,
            run_t: 0.0,
            run: run::RunTrack::default(),
            mode: GameMode::Normal,
            siege: siege::Siege::default(),
            combo_max: 0,
            hit_total: 0,
            best_combo: 0,
            best_run_t: 0.0,
            best_kills: 0,
            runs_cleared: 0,
            vis_all: std::collections::HashSet::new(),
            vis_on: std::collections::HashSet::new(),
            cave_t: 0.0,
            cave_done: std::collections::HashSet::new(),
            cave_chests_spawned: 0,
            cave_monsters_spawned: 0,
            touch_mode: false,
            time: 0.0,
            playtime: 0.0,
            slot: crate::save::active_slot(),
            state_from_slot: None, // 全新状态：本会话还没载入过存档，绝不写盘
            day: 0.22,
            kills: 0,
            banner: None,
            quest_kill: 0,
            quest_target: 5,
            quest_stage: 0,
            quest_claimed: quest::Claimed::new(),
            story_end_shown: false,
            first_death_seen: false,
            first_boss_seen: false,
            first_siege_seen: false,
            first_clear_shards_got: 0,
            cam_yaw: std::cell::Cell::new(0.0),
            cam_yaw_user: 0.0,
            spawn_t: 0.0,
            boss_t: 0.0,
            stream_t: 0.0,
            was_night: false,
            last_landmark: None,
            view_radius: 3,
            ui_paused: false,
            clock: 0.0,
            skill_cast_t: [0.0; 8],
            skill_cast_n: 0,
            auto_go: None,
            board: Vec::new(),
            monster_target: 22,
            atk_req: false,
            skill_req: None,
            next_id: 1,
            class_synced: false,
            village: Village::new(),
            // 亡灵杀手批（第 20~22 段）：全新实例 = 默认技能树 / 0 星 / 0 强化。
            // 与 `village` 同一条纪律：`Game::new` 是"全新 Lv.1 状态"，不许带任何槽的残留。
            skills: skills::Skills::default(),
            stars: [0; levels::LEVEL_COUNT],
            shop: [0; crate::save::SHOP_SLOTS],
            level: 1,
            last_bag_drop: None,
            last_run_end: None,
            // E5：全新实例没有任何局内补给（`new` 末尾的 `start_run()` 会再清一次，双保险）
            run_buffs: [false; shop::BUFF_SLOTS],
            talk: None,
            talk_line: [0; dialogue::NPC_COUNT],
        };
        npc::spawn_all(&mut g);
        // 村庄路灯（世界种子确定性布局，3~5 盏）
        g.spawn_village_lamps();
        // 出生点附近先放 3 个宝箱
        for i in 0..3 {
            let a = i as f32 * 2.1;
            let (x, z) = (sp.x + a.cos() * 7.0, sp.z + a.sin() * 7.0);
            if g.world.walkable(x, z) {
                let y = g.world.surface_y(x, z);
                g.chests.push(Chest { pos: vec3(x, y, z), opened: false, anim: 0.0 });
            }
        }
        monster::spawn_initial(&mut g, 18);
        // 角色档案：名字 + 职业（来自角色创建页），随后对齐上限
        let prof = Profile::from_char_json();
        g.player.name = prof.name_or("勇者");
        g.set_class(prof.class);
        g.player.refresh_caps();
        // E2：回满要回「含商店加成」的真实上限（`hp_max` 只是基础值）
        g.player.hp = g.player.hp_max_eff();
        g.player.mp = g.player.mp_max_eff();
        let (nm, cn, sl) = (g.player.name.clone(), g.player.class.name(), g.slot);
        g.log(format!("{nm}（{cn}）· {sl} 号存档"));
        g.log("进入斗罗大陆·方块位面，杀怪升级吧");
        // 一局的壳：开局即"进洞"，从第 1 段开始（0:00）
        g.start_run();
        g
    }

    // -------------------------------------------------------- 主循环

    /// **native 验收探针**：`XSJ_FX_DEMO=1` 时每 45 帧自动放一个技能（shock→whirl→dash→heal 轮换）。
    ///
    /// 为什么需要它：技能特效只有"放出去"才看得见，而自动截图脚本按不了键；
    /// 有了这个钩子，任何一批特效改动都能用同一机位同一帧号拍 before/after，
    /// 而不是靠人手动试（本项目今晚已经有两次"以为生效其实没生效"的教训）。
    #[cfg(not(target_arch = "wasm32"))]
    pub fn fx_demo_tick(&mut self) {
        use std::sync::atomic::{AtomicU32, Ordering};
        use std::sync::OnceLock;
        static ON: OnceLock<bool> = OnceLock::new();
        if !*ON.get_or_init(|| std::env::var("XSJ_FX_DEMO").is_ok()) {
            return;
        }
        static F: AtomicU32 = AtomicU32::new(0);
        let f = F.fetch_add(1, Ordering::Relaxed);
        if f % 45 != 10 {
            return;
        }
        // 走**真实释放路径**（`request_skill` → 正常 CD/蓝耗/伤害/特效），
        // 不另造一套"演示专用"的技能调用 —— 否则截出来的东西不代表玩家看到的。
        let slot = ((f / 45) % 4) as u8 + 1;
        self.request_skill(slot);
    }

    pub fn update(&mut self, dt: f32) {
        // 这个时钟只服务"最近 N 秒"窗口（技能闪屏），**面板时停时也走**，
        // 否则开着面板放技能会让闪光一直挂着。
        self.clock += dt;
        let dt = dt.clamp(0.0, 0.05);
        if dt <= 0.0 {
            return;
        }
        self.time += dt;
        self.day = (self.day + dt / DAY_LEN) % 1.0;
        // **时停**（用户 2026-12-11：「一进局怪太多根本没时间看背包/地图/NPC 对话」）：
        // 有任何面板开着就冻结世界推进 —— 本局计时不走、怪不动、不刷怪、掉落不落。
        // 与顿帧（`tick_hit_feel`）分开：顿帧是几十毫秒的打击感，时停是玩家主动阅读。
        // 注意 `playtime`（总游玩时长）在时停里也不涨，否则"玩了多久"会被看面板灌水。
        if self.ui_paused {
            // 光效/飘字/UI 计时照常（否则画面会像卡死）
            self.tick_frenzy(dt * 0.0); // 连杀窗口冻结（不能靠墙偷连杀）
            // 探针在时停里也要照常出数（否则"时停真的停了"这件事没法取证）
            #[cfg(not(target_arch = "wasm32"))]
            self.native_run_probe(dt);
            return;
        }
        self.playtime += dt;
        // 一局的壳推进（本局时钟 / 段内兜底 / 关底 BOSS 存活检查）。
        // 注意：`run_t` 由 `run_tick` 维护（Idle 时不计时），这里别再自己 +dt。
        self.run_tick(dt);
        // 开局 2 秒补一次职业同步（角色创建若晚于 wasm 启动也能对上）
        if !self.class_synced && self.time > 2.0 {
            self.class_synced = true;
            self.sync_class();
        }

        // ---- 顿帧 / 屏抖 ----
        // 冻结的是"推进"（玩家位移与冷却、怪物位移与 AI、投射物、掉落），
        // 特效（粒子/飘字/扩散环/火把/光爆）和 UI 时间照常走，否则既没有打击感又会卡 UI。
        let frozen = self.tick_hit_feel(dt);
        // 连杀窗口 / 冲刺 / 无敌帧：纯计时，顿帧期间也要走（否则连杀窗口会被冻住）
        self.tick_frenzy(dt);

        if !frozen {
            // **自动前往**：每帧把方向喂给输入轴（与摇杆同一入口），到达/卡住/超时自动停。
            // 放在 `player::update` 之前 —— 它读的就是 `player.in_axis`。
            if let Some((tx, tz, t, stuck, last)) = self.auto_go {
                let from = (self.player.pos.x, self.player.pos.z);
                let moved = ((from.0 - last.0).powi(2) + (from.1 - last.1).powi(2)).sqrt();
                let t2 = t + dt;
                let stuck2 = if moved < 0.02 { stuck + dt } else { 0.0 };
                match Self::steer_to(from, (tx, tz), AUTO_ARRIVE_R) {
                    None => {
                        self.auto_go = None;
                        self.log("已到达目标附近");
                        self.show_banner("已到达", "就在附近了");
                    }
                    Some(_) if stuck2 > AUTO_STUCK_T => {
                        self.auto_go = None;
                        self.log("自动前往中断：路被挡住了");
                        self.show_banner("自动前往中断", "路被挡住了 —— 手动绕一下吧");
                    }
                    Some(_) if t2 > AUTO_MAX_T => {
                        self.auto_go = None;
                        self.log("自动前往中断：超时");
                        self.show_banner("自动前往中断", "走了太久，先停一下");
                    }
                    Some((dx, dz)) => {
                        self.set_move_input(vec2(dx, dz));
                        self.auto_go = Some((tx, tz, t2, stuck2, from));
                    }
                }
            }
            player::update(self, dt);
            monster::update(self, dt);
            // 守村模式里怪由波次刷（村外一圈），生态刷怪关掉，否则两套刷怪互相污染
            if self.mode == GameMode::Normal {
                monster::spawner(self, dt);
            }
            // 守村模式推进：村口啃血 / 波次 / 塔开火 / 赢输（与 `run.rs` 无关）
            siege::tick(self, dt);
            combat::update_drops(self, dt);
        }
        // 走近地标：弹一次横幅（同名地标只提示一次）
        if let Some((name, cx, cz)) = self.world.landmark_near(self.player.pos.x, self.player.pos.z) {
            if self.last_landmark != Some((cx, cz)) {
                self.last_landmark = Some((cx, cz));
                self.show_banner(format!("发现 · {}", name), "此处是远古遗迹");
                self.log(format!("发现地标：{}", name));
                crate::input::sfx(7);
            }
        }

        // 昼夜切换提示 + 音效
        let night = self.is_night();
        if night != self.was_night {
            self.was_night = night;
            if night {
                self.show_banner("夜幕降临", "魔物变得更强、更密集");
                self.log("夜幕降临：怪物攻击 +30%，刷新更快");
            } else {
                self.show_banner("黎明到来", "魔物退回阴影");
                self.log("天亮了");
            }
        }
        if !frozen {
            npc::update(self, dt);
            combat::update_projectiles(self, dt);
        }
        if let Some((_, _, t)) = &mut self.banner {
            *t -= dt;
            if *t <= 0.0 {
                self.banner = None;
            }
        }
        self.tick_quest();
        self.tick_achievements();
        if !frozen {
            self.tick_chests(dt);
            self.tick_portals(dt);
            caves::tick(self, dt);
        }
        self.tick_torches(dt);
        self.tick_flashes(dt);
        self.tick_lodes(dt);
        fx::update(self, dt);
        for r in self.rings.iter_mut() {
            r.life -= dt;
        }
        self.rings.retain(|r| r.life > 0.0);

        // 世界分块流式加载/卸载（由玩家位置驱动）
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.native_siege_autopilot(dt);
            self.native_siege_probe(dt);
            self.native_combat_probe(dt);
            self.native_ai_probe(dt);
            self.native_ai_state_probe(dt);
            self.native_run_probe(dt);
            self.native_level_probe();
            self.native_shop_probe();
            self.native_quest_probe();
        }

        self.stream_t += dt;
        if self.stream_t >= 1.0 {
            self.stream_t = 0.0;
            let cx = (self.player.pos.x / CHUNK as f32).floor() as i32;
            let cz = (self.player.pos.z / CHUNK as f32).floor() as i32;
            let r = self.view_radius.max(1);
            self.world.ensure_loaded(ivec2(cx, cz), r);
            self.world.unload_far(ivec2(cx, cz), r + 2);
        }

        // 主线奖励：**每帧末尾**结算一次（幂等 —— 已经领过的步一字节都不发）
        self.claim_quest_rewards();
    }

    /// 原生验收探针（we 是 wasm 构建里编译不进去的死代码）：`XSJ_COMBAT_PROBE=1` 时每 4 秒打一行
    /// `[combat]` 统计，供 `XSJ_FIGHT=1 XSJ_SIM=w XSJ_AUTOSHOT=400` 自动战斗取证。只输出，不影响逻辑。
    #[cfg(not(target_arch = "wasm32"))]
    fn native_combat_probe(&self, dt: f32) {
        use std::sync::atomic::{AtomicU32, Ordering};
        use std::sync::OnceLock;
        static ON: OnceLock<bool> = OnceLock::new();
        if !*ON.get_or_init(|| std::env::var("XSJ_COMBAT_PROBE").is_ok()) {
            return;
        }
        static ACC: AtomicU32 = AtomicU32::new(0);
        let ms = ACC.load(Ordering::Relaxed) + (dt * 1000.0) as u32;
        if ms < 4000 {
            ACC.store(ms, Ordering::Relaxed);
            return;
        }
        ACC.store(0, Ordering::Relaxed);
        println!(
            "[combat] t={:.1} lv={} xp={:.0}/{:.0} kills={} hitstop={} crits={} shake={:.2} hp={:.0}/{:.0} mobs={}",
            self.time,
            self.player.level,
            self.player.xp,
            self.player.xp_need(),
            self.kills,
            self.hit_stop_count,
            self.crit_count,
            self.shake,
            self.player.hp,
            self.player.hp_max_eff(),
            self.monster_count(),
        );
        // 最近怪距离（诊断"怪不追"是距离问题还是状态机问题）
        let pp = self.player.pos;
        let mut near = f32::MAX;
        let mut near_kind = "none";
        for m in self.monsters.iter() {
            if m.state == AiState::Dead {
                continue;
            }
            let d = flat_dist(m.pos, pp);
            if d < near {
                near = d;
                near_kind = m.kind.name();
            }
        }
        println!(
            "[combat] near={:.1} kind={} alerts={} flees={} kites={}",
            near, near_kind, self.alert_count, self.flee_count, self.kite_frames
        );
        // AI 状态分布（六态计数，栈上数组，零分配；格式固定好 grep）
        let mut c = [0u32; 6];
        for m in self.monsters.iter() {
            let i = match m.state {
                AiState::Idle => 0,
                AiState::Alert => 1,
                AiState::Chase => 2,
                AiState::Attack => 3,
                AiState::Flee => 4,
                AiState::Dead => 5,
            };
            c[i] += 1;
        }
        println!(
            "[combat] ai idle={} alrt={} chse={} atk={} flee={} dead={}",
            c[0], c[1], c[2], c[3], c[4], c[5]
        );
        // 爽快度取证：平均每波怪数 / 小怪平均死亡所需命中数 / 最高连杀
        let (wn, wm, wmax) = self.wave_stats();
        let (cmax, hits, kills) = self.combat_stats();
        println!(
            "[frenzy] waves={} wave_mobs={} avg_wave={:.2} wave_max={} hits={} kills={} hits_per_kill={:.2} combo_max={} combo_now={} combo_bonus={:.2}",
            wn,
            wm,
            if wn > 0 { wm as f32 / wn as f32 } else { 0.0 },
            wmax,
            hits,
            kills,
            if kills > 0 { hits as f32 / kills as f32 } else { 0.0 },
            cmax,
            self.combo_kill,
            self.combo_bonus()
        );
        // BOSS 够不够看：存活 BOSS 的血量百分比 + 阶段（TTK 取证用）
        let boss = self
            .monsters
            .iter()
            .find(|m| m.kind == MonsterKind::Boss && m.state != AiState::Dead)
            .map(|m| (m.hp / m.hp_max.max(1.0) * 100.0, m.frenzy as u8 + m.enraged as u8));
        match boss {
            Some((pct, ph)) => println!("[frenzy] boss_hp={:.0}% boss_phase_flag={}", pct, ph),
            None => println!("[frenzy] boss_hp=none"),
        }
        let all = self.vis_all.len().max(1);
        println!(
            "[vis] spawned={} onscreen={} ratio={:.0}%",
            self.vis_all.len(),
            self.vis_on.len(),
            self.vis_on.len() as f32 * 100.0 / all as f32
        );
    }

    /// 六态 AI 探针：每帧累计"怪物·帧"分布 + 卡态检测（只累加，不改 AI 逻辑）。
    ///
    /// 返回本帧**新冒出**的卡态告警 `(id, state, 连续无活动秒数)`，由调用方打印；
    /// 纯函数式接口是为了单测能直接断言（不依赖 stdout / 环境变量）。
    ///
    /// 卡态判据：同一状态连续 `AI_STUCK_SECS`（5s）内既没有位移（>0.02 格）
    /// 也没有攻击动作（`atk_wind > 0` 抬手）→ 告警。
    /// **排除两类设计上的静止**：尸体（`Dead`，等 `dead_t` 消失）与超出 LOD 的怪
    ///（>92 格 AI 根本不更新）——否则这两类会天天假告警。
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(crate) fn ai_probe_step(&mut self, dt: f32) -> Vec<(u32, AiState, f32)> {
        let mut out: Vec<(u32, AiState, f32)> = Vec::new();
        self.ai_probe_frames = self.ai_probe_frames.wrapping_add(1);
        if self.monsters.is_empty() {
            return out;
        }
        let pp = self.player.pos;
        // 先快照（避免借用冲突）：(id, state, pos, 是否在抬手, 距玩家)
        let mut snap: Vec<(u32, AiState, Vec3, bool, f32)> =
            Vec::with_capacity(self.monsters.len());
        let mut frames = [0u32; 6];
        for m in self.monsters.iter() {
            frames[ai_state_index(m.state)] += 1;
            snap.push((m.id, m.state, m.pos, m.atk_wind > 0.0, flat_dist(m.pos, pp)));
        }
        for i in 0..6 {
            self.ai_frames[i] = self.ai_frames[i].saturating_add(frames[i]);
        }

        for &(id, state, pos, winding, dist) in snap.iter() {
            // 设计上的静止：不参与卡态判定，但把计时清零（状态恢复后重新计时）
            let skip = state == AiState::Dead || dist > monster::LOD_D;
            match self.ai_tracks.iter_mut().find(|t| t.id == id) {
                None => self.ai_tracks.push(MobTrack {
                    id,
                    state,
                    still: 0.0,
                    pos,
                    warned: false,
                }),
                Some(t) => {
                    if skip {
                        t.state = state;
                        t.still = 0.0;
                        t.pos = pos;
                        t.warned = false;
                        continue;
                    }
                    if t.state != state {
                        // 换状态：新的"卡态观察段"从零开始
                        t.state = state;
                        t.still = 0.0;
                        t.pos = pos;
                        t.warned = false;
                    } else if winding || flat_dist(pos, t.pos) > 0.02 {
                        // 有攻击动作 / 有位移 → 这段不算卡住
                        t.still = 0.0;
                        t.pos = pos;
                    } else {
                        t.still += dt;
                        if t.still > AI_STUCK_SECS && !t.warned {
                            t.warned = true;
                            out.push((id, state, t.still));
                        }
                    }
                }
            }
        }
        // 每 60 帧清一次已离场的怪（回收后不留追踪）
        if self.ai_probe_frames % 60 == 0 {
            let ids: Vec<u32> = snap.iter().map(|s| s.0).collect();
            self.ai_tracks.retain(|t| ids.contains(&t.id));
        }
        self.ai_stuck = self.ai_stuck.saturating_add(out.len() as u32);
        out
    }

    /// 六态探针累计汇总：(帧数, [idle,alert,chase,attack,flee,dead] 怪物·帧, 卡态告警数)
    pub fn ai_probe_summary(&self) -> (u32, [u32; 6], u32) {
        (self.ai_probe_frames, self.ai_frames, self.ai_stuck)
    }

    // ------------------------------------------------------------ 卡态 / 状态分布探针
    //
    // 这一组**全部只读**：只读 `monsters[].state` / `monsters[].pos` 和 `mob_still` 侧表，
    // 一个 AI 字段都不写、一个阈值都不改。实测结论见 STATUS / 报告。

    /// AI 的"猎物点"：守村模式是村中心（与 `monster::update` 里的 `siege_prey` 同一规则），
    /// 其余模式是玩家。只用于卡态/速度统计的距离过滤，不参与 AI。
    fn ai_prey_point(&self) -> Vec3 {
        if self.mode == GameMode::Siege && self.siege.active() {
            self.siege.center_pos()
        } else {
            self.player.pos
        }
    }

    /// 当前**每个 `AiState` 变体**的怪数量（顺序见 [`ai_state_index`]）。
    ///
    /// 这里是**穷尽 match、不带 `_` 兜底**：`AiState` 将来新增变体 → 本函数编译失败
    /// → 强制补统计，不会静悄悄地"漏掉一态导致 n 对不上"。
    pub fn ai_state_counts(&self) -> [u32; 6] {
        let mut c = [0u32; 6];
        for m in self.monsters.iter() {
            let i = match m.state {
                AiState::Idle => 0,
                AiState::Alert => 1,
                AiState::Chase => 2,
                AiState::Attack => 3,
                AiState::Flee => 4,
                AiState::Dead => 5,
            };
            c[i] = c[i].saturating_add(1);
        }
        c
    }

    /// **卡态报告（只读）**：`(stuck 数, 全场最长"连续不动"秒数)`。
    ///
    /// `stuck` 判据：连续 [`AI_STUCK_CHECK_S`]（2.0s）**在窗口内的累计净位移** <
    /// [`AI_STUCK_MOVE`]（0.15 格）—— 只看净位移，不看单帧位移。**排除三类设计上的静止**，否则天天假报警：
    /// - `Attack`：站桩抬手/读条，原地不动就是它的正确表现；
    /// - `Dead`：尸体等 `dead_t` 消失；
    /// - 超出 [`monster::LOD_D`]：AI 根本不更新，站着是设计行为。
    pub fn ai_stuck_report(&self) -> (usize, f32) {
        let prey = self.ai_prey_point();
        let mut n = 0usize;
        let mut max_stuck = 0.0f32;
        for m in self.monsters.iter() {
            if matches!(m.state, AiState::Attack | AiState::Dead) {
                continue;
            }
            if flat_dist(m.pos, prey) > monster::LOD_D {
                continue;
            }
            if let Some(r) = self.mob_still.iter().find(|r| r.id == m.id) {
                if r.stuck_t >= AI_STUCK_CHECK_S {
                    n += 1;
                }
                max_stuck = max_stuck.max(r.stuck_t);
            }
        }
        (n, max_stuck)
    }

    /// 本帧"参与 AI 更新的怪"的平均位移速度（格/秒）。只读；`dt <= 0` 时返回 0。
    pub fn ai_avg_speed(&self, dt: f32) -> f32 {
        if dt <= 0.0 {
            return 0.0;
        }
        let prey = self.ai_prey_point();
        let mut sum = 0.0f32;
        let mut n = 0u32;
        for m in self.monsters.iter() {
            if m.state == AiState::Dead || flat_dist(m.pos, prey) > monster::LOD_D {
                continue;
            }
            if let Some(r) = self.mob_still.iter().find(|r| r.id == m.id) {
                sum += r.step;
                n += 1;
            }
        }
        if n == 0 {
            0.0
        } else {
            sum / n as f32 / dt
        }
    }

    /// `[ai] hug=/detour=` 两个新列（**纯只读**，不改变任何逻辑）：
    ///
    /// * `hug`    = 当前被判为"贴墙蹭"的怪数（口径见 `monster::hug_active_count`）
    /// * `detour` = 正在走绕行航点的怪数（`MobStill::wp_ok`，即层 3 真的在带路）
    ///
    /// 两个数一起看才有意义：`detour` 高但 `hug` 也高 = 在绕、但绕不出去（换侧还没生效）；
    /// `detour` 掉到 0 而 `near` 不涨 = 层 3 交白卷，问题在搜索而不在绕行。
    #[cfg(not(target_arch = "wasm32"))]
    fn ai_route_probe(&self) -> (u32, u32) {
        let hug = monster::hug_active_count();
        let detour = self.mob_still.iter().filter(|r| r.wp_ok).count() as u32;
        (hug, detour)
    }

    /// `[ai]` **状态分布 + 卡态**行：`XSJ_AI_PROBE=1` 时每 60 帧一条（native only）。
    ///
    /// ```
    /// [ai] n=24 idle=2 alert=1 chase=14 attack=3 flee=0 dead=0 stuck=1 seek=4 max_stuck_s=3.4 avg_speed=2.8
    /// ```
    /// 列义：`n` 全场怪数；六态是**当前各变体的即时数量**（穷尽 match，和恒为 `n`）；
    /// `seek` = alert + chase（"已经盯上/正在追"的合计，玩家最关心的那一列）；
    /// `stuck` 见 [`Game::ai_stuck_report`]；`avg_speed` 见 [`Game::ai_avg_speed`]。
    #[cfg(not(target_arch = "wasm32"))]
    fn native_ai_state_probe(&mut self, dt: f32) {
        use std::sync::atomic::{AtomicU32, Ordering};
        use std::sync::OnceLock;
        static ON: OnceLock<bool> = OnceLock::new();
        if !*ON.get_or_init(|| std::env::var("XSJ_AI_PROBE").is_ok()) {
            return;
        }
        static FR: AtomicU32 = AtomicU32::new(0);
        let f = FR.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        if f % 60 != 0 {
            return;
        }
        let c = self.ai_state_counts();
        let n: u32 = c.iter().sum();
        let (stuck, max_stuck) = self.ai_stuck_report();
        let v = self.ai_avg_speed(dt);
        let (hug, detour) = self.ai_route_probe();
        println!(
            "[ai] n={} idle={} alert={} chase={} attack={} flee={} dead={} stuck={} seek={} max_stuck_s={:.1} avg_speed={:.1} hug={} detour={}",
            n,
            c[0],
            c[1],
            c[2],
            c[3],
            c[4],
            c[5],
            stuck,
            c[1] + c[2],
            max_stuck,
            v,
            hug,
            detour
        );
        // 层 3 的诊断行（**纯只读**）：有怪在蹭墙但一个都没在绕行时，逼问两段搜索各自给了什么。
        // 开法同 `XSJ_AI_PROBE`；只在 (`hug>0 && detour==0`) 时打，正常战斗一行都不会多。
        if hug > 0 && detour == 0 {
            let prey = self.ai_prey_point();
            let ids = monster::hug_ids();
            for m in self.monsters.iter().filter(|m| ids.contains(&m.id)).take(3) {
                let st = self.mob_still.iter().find(|r| r.id == m.id);
                println!(
                    "[ai] route_where id={} pos=({:.1},{:.1}) wp_ok={} wp=({:.1},{:.1}) wp_t={:.2} {}",
                    m.id,
                    m.pos.x,
                    m.pos.z,
                    st.map(|r| r.wp_ok).unwrap_or(false),
                    st.map(|r| r.wp.x).unwrap_or(0.0),
                    st.map(|r| r.wp.z).unwrap_or(0.0),
                    st.map(|r| r.wp_t).unwrap_or(0.0),
                    monster::route_probe_line(&self.world, m.pos, prey)
                );
            }
        }
        if stuck == 0 {
            return;
        }
        // 卡态定位（**纯只读**）：卡的是哪只、卡在哪、朝猎物方向那一步能不能走。
        // 目的只有一个：报告里能写"卡在村口/树边/水边"而不是只给一个数字。
        let prey = self.ai_prey_point();
        let mut shown = 0u32;
        for m in self.monsters.iter() {
            if shown >= 3 {
                break;
            }
            if matches!(m.state, AiState::Attack | AiState::Dead) {
                continue;
            }
            let r = match self.mob_still.iter().find(|r| r.id == m.id) {
                Some(r) => *r,
                None => continue,
            };
            if r.stuck_t < AI_STUCK_CHECK_S {
                continue;
            }
            let dir = flat(prey - m.pos).normalize_or_zero();
            // 单帧真实步长（不是 0.35 的大步）：卡住的机制就是"这一步跨不出去"
            let stepd = m.kind.speed() * 0.02;
            let bx = self.world.blocker_at(m.pos.x + dir.x * stepd, m.pos.z);
            let bz = self.world.blocker_at(m.pos.x, m.pos.z + dir.z * stepd);
            let own = self.world.blocker_at(m.pos.x, m.pos.z);
            let tx = m.pos.x.floor() as i32;
            let tz = m.pos.z.floor() as i32;
            let h = self.world.height_at(tx, tz);
            let top = self.world.block(tx, h, tz);
            println!(
                "[ai] stuck_where id={} kind={} state={} pos=({:.2},{:.2}) dist={:.1} dir=({:.2},{:.2}) own={:?} block_x={:?} block_z={:?} top={:?} stuck_s={:.1}",
                m.id,
                m.kind.name(),
                ai_state_name(m.state),
                m.pos.x,
                m.pos.z,
                flat_dist(m.pos, prey),
                dir.x,
                dir.z,
                own,
                bx,
                bz,
                top,
                r.stuck_t
            );
            shown += 1;
        }
    }

    /// `XSJ_COMBAT_PROBE=1`（或 `XSJ_AI_PROBE=1`）时的六态报告：卡态即时打，
    /// 累计分布每 60 帧一行（600 帧 = 10s → 末尾那行就是终值）。
    #[cfg(not(target_arch = "wasm32"))]
    fn native_ai_probe(&mut self, dt: f32) {
        use std::sync::OnceLock;
        static ON: OnceLock<bool> = OnceLock::new();
        if !*ON.get_or_init(|| {
            std::env::var("XSJ_COMBAT_PROBE").is_ok() || std::env::var("XSJ_AI_PROBE").is_ok()
        }) {
            return;
        }
        // 可见性：刷怪环在框外，所以要证明"它们多久跑进屏幕"
        {
            let (hw, hh) = monster::view_half_tiles();
            let pp = self.player.pos;
            let snap: Vec<(u32, f32, f32)> = self
                .monsters
                .iter()
                .map(|m| (m.id, (m.pos.x - pp.x).abs(), (m.pos.z - pp.z).abs()))
                .collect();
            for (id, dx, dz) in snap {
                self.vis_all.insert(id);
                if dx <= hw && dz <= hh {
                    self.vis_on.insert(id);
                }
            }
        }
        for (id, st, secs) in self.ai_probe_step(dt) {
            println!("[ai] stuck mob={} state={} {:.1}s", id, ai_state_name(st), secs);
        }
        // 内存取证：每 300 帧打一次各实体计数（泄漏判据 = 单调增长而非稳态波动）
        if self.ai_probe_frames % 300 == 0 {
            println!(
                "[mem] frame={} mobs={} drops={} particles={} texts={} proj={} rings={} torches={} chunks={} world_mem_kb={}",
                self.ai_probe_frames,
                self.monsters.len(),
                self.drops.len(),
                self.particles.len(),
                self.texts.len(),
                self.projectiles.len(),
                self.rings.len(),
                self.torches.len(),
                self.world.loaded_chunk_count(),
                self.world.memory_bytes() / 1024,
            );
        }
        if self.ai_probe_frames % 60 != 0 {
            return;
        }
        let (f, a, stuckn) = self.ai_probe_summary();
        let tot = a.iter().sum::<u32>().max(1) as f32;
        println!(
            "[ai] frames={} mobs={} idle={} alrt={} chse={} atk={} flee={} dead={} mobframes={} stuck={}",
            f,
            self.monster_count(),
            a[0],
            a[1],
            a[2],
            a[3],
            a[4],
            a[5],
            a.iter().sum::<u32>(),
            stuckn
        );
        println!(
            "[ai] pct idle={:.1} alrt={:.1} chse={:.1} atk={:.1} flee={:.1} dead={:.1}",
            a[0] as f32 * 100.0 / tot,
            a[1] as f32 * 100.0 / tot,
            a[2] as f32 * 100.0 / tot,
            a[3] as f32 * 100.0 / tot,
            a[4] as f32 * 100.0 / tot,
            a[5] as f32 * 100.0 / tot
        );
    }


    pub fn draw(&self, cam: &Camera3D) {
        render::draw_entities(self, cam);
    }

    pub fn camera_target(&self) -> Vec3 {
        self.player.pos + vec3(0.0, 1.35, 0.0)
    }

    /// 移动输入注入（移动端虚拟摇杆 / 触屏）。传 `Vec2::ZERO` 表示松开。
    pub fn set_move_input(&mut self, dir: Vec2) {
        let l = dir.length();
        let d = if l > 1.0 { dir / l } else { dir };
        self.player.in_axis = d;
        self.player.in_age = 0.0;
    }

    /// 显式指定相机朝向（可选；不调用则从 `Camera3D` 自动推断）
    pub fn set_camera_yaw(&mut self, yaw: f32) {
        self.cam_yaw_user = yaw;
        // 关键：player 模块读的是这个 Cell，之前忘了同步 → 移动方向永远按 yaw=0 计算，
        // 表现为"画面在转、人物却按固定世界方向走"，玩家会觉得地图/操作是反的。
        self.cam_yaw.set(yaw);
    }

    /// 当前相机朝向（UI 画小地图用，保证地图方向与视角一致）
    pub fn camera_yaw(&self) -> f32 {
        self.cam_yaw.get()
    }

    pub fn player_hud(&self) -> (f32, f32, f32, f32, u32, f32, f32) {
        let p = &self.player;
        // 面板显示的是**含商店加成**的真实上限（E2）：否则买了坚韧血条还是原来那根
        (p.hp, p.hp_max_eff(), p.mp, p.mp_max_eff(), p.level, p.xp, p.xp_need())
    }

    // ------------------------------------------------------ 职业

    /// 当前职业
    pub fn class(&self) -> Class {
        self.player.class
    }

    /// 职业名（UI 直接显示）
    pub fn class_name(&self) -> &'static str {
        self.player.class.name()
    }

    /// 从角色存档（localStorage 'xsj_char' 的 cls / name）同步职业与名字
    pub fn sync_class(&mut self) {
        let prof = Profile::from_char_json();
        if !prof.name.trim().is_empty() {
            self.player.name = prof.name_or("勇者");
        }
        self.set_class(prof.class);
    }

    /// 设定职业并重算上限；返回是否真的发生了变化
    pub fn set_class(&mut self, cls: Class) -> bool {
        if self.player.class == cls {
            // 即使是同一个职业，也先把上限对齐（读档 / 改版后可能过期）
            self.player.refresh_caps();
            return false;
        }
        // 比例按**含商店加成**的真实上限算（E2）：否则换职业会把 40% 的血直接吃掉
        let cap0 = self.player.hp_max_eff();
        let ratio = if cap0 > 0.01 {
            (self.player.hp / cap0).clamp(0.05, 1.0)
        } else {
            1.0
        };
        self.player.class = cls;
        self.player.refresh_caps();
        // 按比例保留当前血量：换职业既不该白送满血，也不该瞬间暴毙
        let cap1 = self.player.hp_max_eff();
        self.player.hp = (cap1 * ratio).max(1.0).min(cap1);
        self.player.mp = self.player.mp_max_eff();
        self.push_text(
            self.player.pos + vec3(0.0, 2.5, 0.0),
            cls.name().to_string(),
            cls.color(),
        );
        self.show_banner(cls.name(), cls.tagline());
        true
    }

    // -------------------------------------------------- 附加查询 / 动作

    /// 触屏「攻击」按钮
    pub fn request_attack(&mut self) {
        self.atk_req = true;
    }

    /// 触屏/UI 请求释放某个技能槽（1..=4）
    pub fn request_skill(&mut self, slot: u8) {
        self.skill_req = Some(slot.clamp(1, 4));
    }

    // -------------------------------------------------- 背包 ↔ 装备槽（只有搬进搬出，不碰数值）

    /// **拾取装备的游戏侧唯一入口**（战斗掉落 / 段奖励都走这里）。
    ///
    /// 包满时被丢的旧件不再无声消失（A2）：这里把它写进 [`Game::last_bag_drop`]
    /// （UI 下一批可读）并 `log()` 一行「背包已满，丢弃 <名字>」。
    /// 返回值 = 被丢的旧件（`None` = 没丢东西），给需要精确知道丢了什么的调用方。
    pub fn acquire_item(&mut self, item: Item) -> Option<Item> {
        let dropped = self.player.acquire_item(item);
        if let Some(old) = &dropped {
            let ev = BagDrop {
                source: DROP_SRC_PICKUP,
                count: 1,
                names: vec![old.name.clone()],
            };
            self.log(ev.message());
            self.last_bag_drop = Some(ev);
        }
        dropped
    }

    /// 取走「最近一次丢弃」记录（取走即清 `None`；不想清就直接读字段）
    pub fn take_bag_drop(&mut self) -> Option<BagDrop> {
        self.last_bag_drop.take()
    }

    /// 取走「本局结束」事件（**取走即清**：UI 拿它弹一次结算面板，重复调不会重复弹）
    pub fn take_run_end(&mut self) -> Option<RunEnd> {
        self.last_run_end.take()
    }
    //
    // 面板要的就是这两条：**取出一件、放进某槽，槽里原有的那件回背包**。
    // 数值怎么算（`gear_atk` / `gear_hp` / 词条汇总）一个字都不动；
    // 唯一必须顺带做的是 `refresh_caps()` —— 词条里有「生命 +N」，
    // 穿了不重算就会出现 hp > hp_max（`acquire_item` 里同一条理由）。

    /// 背包第 `idx` 件 → 对应装备槽；该槽原有装备回背包。
    /// 越界返回 `false`（背包没变）。背包与槽位都是 `Vec`/`Option`，交换不涉及容量问题：
    /// 取出一件再放回一件，长度只会 ≤ [`Game::bag_cap`]。
    pub fn equip_from_bag(&mut self, idx: usize) -> bool {
        let cap = self.bag_cap();
        let p = &mut self.player;
        if idx >= p.items.len() {
            return false;
        }
        let item = p.items.remove(idx);
        let kind = item.kind;
        let old = {
            let slot = match kind {
                ItemKind::Weapon => &mut p.eq_weapon,
                ItemKind::Armor => &mut p.eq_armor,
                ItemKind::Trinket => &mut p.eq_trinket,
            };
            slot.replace(item)
        };
        if let Some(o) = old {
            // 刚腾出一格，所以这里不会触发上限；仍然判一次，避免以后改上限时越界
            if p.items.len() < cap {
                p.items.push(o);
            }
        }
        p.refresh_caps();
        true
    }

    /// 卸下某槽（0=武器 1=护甲 2=饰品）回背包；槽为空 / 槽号非法 / 背包已满（[`Game::bag_cap`]）
    /// 返回 `false` 且**什么都不改**（宁可卸不下来，也不把装备丢进虚空）。
    pub fn unequip(&mut self, slot: u8) -> bool {
        let cap = self.bag_cap();
        let p = &mut self.player;
        if p.items.len() >= cap {
            return false;
        }
        let taken = match slot {
            0 => p.eq_weapon.take(),
            1 => p.eq_armor.take(),
            2 => p.eq_trinket.take(),
            _ => return false,
        };
        match taken {
            Some(it) => {
                p.items.push(it);
                p.refresh_caps();
                true
            }
            None => false,
        }
    }

    /// 槽位（1..=4）当前装备的技能 id（越界一律按 1 号，绝不 panic）。
    ///
    /// 技能分发是**按 id** 的（`player::try_cast`），槽位只是键位；
    /// UI 要显示"这个键放的是哪个技能"也读这里。
    pub fn equipped_id_at(&self, slot: u8) -> u8 {
        let i = (slot.clamp(1, 4) - 1) as usize;
        skills::SkillSlot::from_index(i)
            .map(|s| self.skills.equipped_id(s))
            .unwrap_or(1)
    }

    /// 技能冷却秒数（**按技能 id**）：基数按 id 取，折扣（永久强化 × 词条）与老逻辑一致。
    pub fn skill_cd_len_for_id(&self, id: u8) -> f32 {
        // E5 局内补给「急行」：本局冷却 ×0.75（`player::cd_len_for_id` 不许改，
        // 折扣就叠在 `Game` 这一层 —— 与 `skill_cd_len` 同一口径，两条路都不漏）
        player::cd_len_for_id(id, &self.player) * shop::cd_mul(&self.run_buffs)
    }

    /// 槽位冷却比例 0..=1（0 = 可用）
    pub fn skill_cd_frac_at(&self, slot: u8) -> f32 {
        // 分母必须是**这个槽当前装备的技能的冷却**（换装后 HUD 的扇形长度才对得上）
        let len = |s: u8| self.skill_cd_len_for_id(self.equipped_id_at(s)).max(0.01);
        let cd = match slot {
            0 => self.player.skill_cd / SKILL_CDS[0],
            1 => self.player.skill_cd / len(1),
            2 => self.player.skill_cds[0] / len(2),
            3 => self.player.skill_cds[1] / len(3),
            _ => self.player.skill_cds[2] / len(4),
        };
        cd.clamp(0.0, 1.0)
    }

    /// 某槽位是否可用（冷却好了且蓝够）
    pub fn slot_ready(&self, slot: u8) -> bool {
        if self.player.dead {
            return false;
        }
        self.skill_cd_frac_at(slot) <= 0.0 && self.player.mp >= self.skill_cost_at(slot)
    }

    /// 导出可持久化的成长数据
    /// 任务进度检查（每帧调用，成本极低）
    /// 加一个扩散环
    pub fn push_ring(&mut self, pos: Vec3, r0: f32, r1: f32, life: f32, color: Color, width: f32) {
        if self.rings.len() >= 24 {
            self.rings.remove(0);
        }
        self.rings.push(RingFx { pos, r0, r1, life, max_life: life, color, width });
    }

    /// 解锁成就（不重复）
    pub fn unlock(&mut self, a: Achievement) {
        if self.achievements.contains(&a) {
            return;
        }
        self.achievements.push(a);
        self.show_banner(format!("成就解锁 · {}", a.title()), a.desc());
        self.log(format!("成就解锁：{}（{}）", a.title(), a.desc()));
        crate::input::sfx(5);
        crate::input::vibrate(20);
        // 小奖励（金币走 `add_gold`：猎人小屋加成对所有金币入账生效）
        self.add_gold(30);
        self.player.shards += 2;
    }

    pub(crate) fn tick_achievements(&mut self) {
        if self.kills >= 1 {
            self.unlock(Achievement::FirstBlood);
        }
        if self.kills >= 10 {
            self.unlock(Achievement::Kill10);
        }
        if self.kills >= 50 {
            self.unlock(Achievement::Kill50);
        }
        if self.player.level >= 5 {
            self.unlock(Achievement::Level5);
        }
        if self.player.level >= 10 {
            self.unlock(Achievement::Level10);
        }
        if self.player.gold >= 500 {
            self.unlock(Achievement::Rich);
        }
    }

    /// 弹一条居中横幅
    pub fn show_banner(&mut self, title: impl Into<String>, sub: impl Into<String>) {
        self.banner = Some((title.into(), sub.into(), 2.6));
    }

    pub(crate) fn tick_quest(&mut self) {
        if self.quest_stage == 0 && self.kills >= self.quest_target {
            self.quest_stage = 1;
            self.add_gold(40);
            self.player.shards += 3;
            self.push_text(
                self.player.pos + vec3(0.0, 2.8, 0.0),
                "任务完成：+40 金币 +3 魂晶".to_string(),
                Color::from_rgba(255, 220, 120, 255),
            );
            self.log("任务完成：初入荒野（5 杀）→ 去找铁匠强化武器");
            fx::ring(self, self.player.pos + vec3(0.0, 0.3, 0.0), Color::from_rgba(255, 210, 110, 255), 26, 8.0);
        }
        if self.quest_stage == 1 && self.player.weapon_lv >= 1 {
            self.quest_stage = 2;
            self.quest_target = 20;
            self.add_gold(60);
            self.log("任务完成：第一把好剑 → 继续变强（累计 20 杀）");
        }
        if self.quest_stage == 2 && self.kills >= self.quest_target {
            self.quest_stage = 3;
            self.add_gold(120);
            self.log("任务完成：荒野试炼（20 杀）→ 深渊领主在等你");
        }
    }

    /// **主线奖励落地**（唯一发放入口）：把 [`quest::pending_claims`]（已完成但没领的步）
    /// 逐个 `mark` + 发奖。
    ///
    /// 幂等：`Claimed::mark` 返回 `false` 就等于"早就领过"，一字节都不发 —— 所以
    /// `update` 每帧调一次也不会重复到账（判据 `check` 只读且一旦为真永远为真）。
    ///
    /// 进账只走三条既有通道：金币 [`Game::add_gold`]（吃猎人小屋加成）、
    /// 魂晶 `player.shards`、回血 `player.hp = hp_max_eff()`。**不进存档**。
    ///
    /// 返回本帧实际发放的步数（单测/探针用；线上忽略返回值）。
    pub fn claim_quest_rewards(&mut self) -> usize {
        let pending = quest::pending_claims(self, &self.quest_claimed);
        if pending.is_empty() {
            return 0;
        }
        let mut paid = 0usize;
        for id in pending {
            // 幂等闸门：只有"首次领取"才发奖
            if !self.quest_claimed.mark(id) {
                continue;
            }
            let r = quest::reward_of(id);
            let title = quest::step(id).map(|s| s.title).unwrap_or("");
            if r.gold > 0 {
                self.add_gold(r.gold);
            }
            if r.shards > 0 {
                self.player.shards = self.player.shards.saturating_add(r.shards);
            }
            if r.heal {
                self.player.hp = self.player.hp_max_eff();
            }
            self.log(format!(
                "任务完成：{} +{}金 +{}魂晶",
                title, r.gold, r.shards
            ));
            self.show_banner("任务完成", format!("{} · +{}金 +{}魂晶", title, r.gold, r.shards));
            paid += 1;
        }
        paid
    }

    /// `[quest]` 探针（**native only**）：`XSJ_QUEST_PROBE=1` 时每 60 帧一行。
    /// 与 `[level]` / `[shop]` / `[ai]` 探针同一条纪律：只读、不改变任何逻辑。
    #[cfg(not(target_arch = "wasm32"))]
    fn native_quest_probe(&self) {
        use std::sync::atomic::{AtomicU32, Ordering};
        use std::sync::OnceLock;
        static ON: OnceLock<bool> = OnceLock::new();
        if !*ON.get_or_init(|| std::env::var("XSJ_QUEST_PROBE").is_ok()) {
            return;
        }
        static FR: AtomicU32 = AtomicU32::new(0);
        let f = FR.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        if f % 60 != 0 {
            return;
        }
        println!("{}", quest::probe_line(self, &self.quest_claimed));
    }

    /// 传送门：走近传送到远处（怪物密集区），并刷新怪物
    pub(crate) fn tick_portals(&mut self, dt: f32) {
        let pp = self.player.pos;
        for p in self.portals.iter_mut() {
            p.anim += dt;
            p.cd = (p.cd - dt).max(0.0);
        }
        // 维持 2 个传送门
        if self.portals.len() < 2 {
            for _ in 0..8 {
                let a = fastrand::f32() * std::f32::consts::TAU;
                let r = 26.0 + fastrand::f32() * 30.0;
                let (x, z) = (pp.x + a.cos() * r, pp.z + a.sin() * r);
                if self.world.walkable(x, z) {
                    let y = self.world.surface_y(x, z);
                    self.portals.push(Portal { pos: vec3(x, y, z), anim: 0.0, cd: 0.0 });
                    break;
                }
            }
        }
        // 传送
        let mut jump: Option<Vec3> = None;
        for p in self.portals.iter() {
            if p.cd <= 0.0 && !self.player.dead && flat_dist(p.pos, pp) < 1.3 {
                jump = Some(p.pos);
                break;
            }
        }
        if let Some(from) = jump {
            // 目标点：离当前位置 120~170 格
            let mut target = None;
            for _ in 0..40 {
                let a = fastrand::f32() * std::f32::consts::TAU;
                let r = 120.0 + fastrand::f32() * 50.0;
                let (x, z) = (pp.x + a.cos() * r, pp.z + a.sin() * r);
                if self.world.walkable(x, z) {
                    target = Some((x, z));
                    break;
                }
            }
            if let Some((x, z)) = target {
                let y = self.world.surface_y(x, z);
                self.player.pos = vec3(x, y, z);
                self.player.vel = Vec3::ZERO;
                for p in self.portals.iter_mut() {
                    if flat_dist(p.pos, from) < 1.0 {
                        p.cd = 2.5;
                    }
                }
                // 落地即刷一批怪
                let c = self.player.pos;
                for _ in 0..8 {
                    monster::spawn_near(self, c, 10.0, 26.0);
                }
                fx::ring(self, c + vec3(0.0, 0.3, 0.0), Color::new(0.75, 0.45, 1.0, 0.9), 28, 9.0);
                crate::input::sfx(7);
                self.log("穿过传送门，来到荒野深处");
                self.unlock(Achievement::Explorer);
            }
        }
    }

    /// 宝箱：走近自动开（手机上不需要额外按钮）
    pub(crate) fn tick_chests(&mut self, dt: f32) {
        let pp = self.player.pos;
        let mut opened: Vec<usize> = Vec::new();
        for (i, c) in self.chests.iter_mut().enumerate() {
            c.anim += dt;
            if !c.opened && flat_dist(c.pos, pp) < 1.35 && !self.player.dead {
                c.opened = true;
                opened.push(i);
            }
        }
        for i in opened {
            let p = self.chests[i].pos;
            // 掉落：金币 + 有时装备/魂晶
            let gold = self.add_gold(25 + fastrand::u32(0..40));
            self.push_text(p + vec3(0.0, 2.2, 0.0), format!("+{} 金", gold), Color::from_rgba(245, 205, 75, 255));
            if fastrand::f32() < 0.45 {
                self.drops.push(Drop {
                    pos: p + vec3(0.0, 0.5, 0.0),
                    kind: DropKind::Gear,
                    life: 25.0,
                    quality: if fastrand::f32() < 0.15 { 2 } else if fastrand::f32() < 0.45 { 1 } else { 0 },
                });
            }
            if fastrand::f32() < 0.5 {
                self.drops.push(Drop { pos: p + vec3(0.3, 0.5, 0.0), kind: DropKind::Shard, life: 25.0, quality: 0 });
            }
            fx::burst(self, p + vec3(0.0, 0.6, 0.0), Color::from_rgba(255, 214, 96, 255), 20, 5.5);
            self.push_ring(p, 0.2, 2.2, 0.45, Color::new(1.0, 0.85, 0.3, 0.85), 3.0);
            crate::input::sfx(7);
            self.log(format!("开启宝箱，获得 {} 金币", gold));
        }
        // 清理远处已开的箱子 + 定期在附近补新的
        let pp2 = self.player.pos;
        self.chests.retain(|c| !c.opened || flat_dist(c.pos, pp2) < 40.0);
        if self.chests.len() < 4 {
            for _ in 0..6 {
                let a = fastrand::f32() * std::f32::consts::TAU;
                let r = 18.0 + fastrand::f32() * 22.0;
                let (x, z) = (pp2.x + a.cos() * r, pp2.z + a.sin() * r);
                if self.world.walkable(x, z) {
                    let y = self.world.surface_y(x, z);
                    self.chests.push(Chest { pos: vec3(x, y, z), opened: false, anim: 0.0 });
                    break;
                }
            }
        }
    }

    // ------------------------------------------------ 光源实体（火把 / 路灯）

    /// 村庄路灯：位置由 `world.seed()` 确定性派生（同一世界永远同一布局），3~5 盏。
    ///
    /// 换槽 / 重开世界时先清掉旧路灯，避免叠加。玩家放置的火把保留（它们是玩家的资产，
    /// 会被 [`Game::tick_torches`] 按存活时间与距离自然回收）。
    pub(crate) fn spawn_village_lamps(&mut self) {
        self.torches.retain(|t| !t.lamp && t.life > 0.0);
        let seed = self.world.seed();
        let sp = self.world.spawn_point();
        // 黄金角散布：角度不扎堆，且同种子完全可复现
        let base = (hash64(seed ^ 0x51ED_2701) % 1000) as f32 / 1000.0 * std::f32::consts::TAU;
        let want = 3 + (hash64(seed ^ 0x4C41_4D50) % 3) as usize; // 3..=5
        let mut placed = 0usize;
        let mut k = 0usize;
        while placed < want && k < 96 {
            let h = hash64(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15).wrapping_add(k as u64));
            let ang = base + k as f32 * 2.399_963_1; // 黄金角
            let r = 5.0 + (h % 128) as f32 * 0.055; // 5.0 .. ~12.0 格
            k += 1;
            let (x, z) = (sp.x + ang.cos() * r, sp.z + ang.sin() * r);
            if !self.world.walkable(x, z) {
                continue;
            }
            let y = self.world.surface_y(x, z);
            // 必须露天（头顶 2 格不是实心块），否则路灯会被房子埋进去
            if self.world.block(x.floor() as i32, y as i32 + 2, z.floor() as i32).solid() {
                continue;
            }
            // 两盏之间至少 2.5 格，避免挤成一团
            if self
                .torches
                .iter()
                .any(|t| t.lamp && flat_dist(t.pos, vec3(x, y, z)) < 2.5)
            {
                continue;
            }
            self.torches.push(Torch {
                pos: vec3(x, y, z),
                life: f32::INFINITY,
                tint: 0,
                lamp: true,
                seed: 0x8000 + placed as u32,
            });
            placed += 1;
        }
    }

    /// 玩家放置一根火把（世界 XZ 坐标）。燃烧 [`TORCH_LIFE`] 秒，总数硬上限 [`TORCH_CAP`]。
    ///
    /// - 落点不可站（水里/实心块里）时贴到最近的可站位置，失败则取消并返回 `false`；
    /// - 满 24 盏时挤掉**最旧的玩家火把**（路灯不会被挤掉）。
    pub fn place_torch(&mut self, pos: Vec2) -> bool {
        let (x, z) = if self.world.walkable(pos.x, pos.y) {
            (pos.x, pos.y)
        } else {
            // 螺旋找最近可落点（8 方向 × 3 圈，确定性）
            let mut found = None;
            'search: for ring in 1..=3 {
                let d = ring as f32 * 0.6;
                for i in 0..8 {
                    let a = i as f32 * std::f32::consts::FRAC_PI_4;
                    let (tx, tz) = (pos.x + a.cos() * d, pos.y + a.sin() * d);
                    if self.world.walkable(tx, tz) {
                        found = Some((tx, tz));
                        break 'search;
                    }
                }
            }
            match found {
                Some(v) => v,
                None => {
                    self.log("这里点不着火把");
                    return false;
                }
            }
        };
        // 满员：挤掉最旧的玩家火把（life 最大的非路灯）
        if self.torches.len() >= TORCH_CAP {
            let mut oldest: Option<(usize, f32)> = None;
            for (i, t) in self.torches.iter().enumerate() {
                if t.lamp {
                    continue;
                }
                if oldest.map(|(_, l)| t.life > l).unwrap_or(true) {
                    oldest = Some((i, t.life));
                }
            }
            if let Some((i, _)) = oldest {
                self.torches.remove(i);
            } else {
                return false; // 全是路灯（理论上不会到 24 盏）
            }
        }
        let y = self.world.surface_y(x, z);
        let seed = self.next_id.wrapping_mul(2_654_435_761) ^ (x.to_bits() as u32);
        self.next_id += 1;
        self.torches.push(Torch {
            pos: vec3(x, y, z),
            life: TORCH_LIFE,
            tint: 0,
            lamp: false,
            seed,
        });
        crate::input::sfx(6);
        true
    }

    /// 当前存活光源实体数（路灯 + 火把）
    pub fn torch_count(&self) -> usize {
        self.torches.len()
    }

    /// 洞穴内容已刷出的（宝箱, 巢穴怪）累计数（诊断/验收用）
    pub fn cave_spawned(&self) -> (u32, u32) {
        (self.cave_chests_spawned, self.cave_monsters_spawned)
    }

    /// 当前生效的装备词条汇总（UI 属性面板用；零分配，可每帧调）
    pub fn gear_affixes(&self) -> AffixSum {
        self.player.gear_affixes()
    }

    /// UI 紧凑汇总：(攻击平值, 暴击率, 移速%, 冷却缩减)
    pub fn gear_affix_summary(&self) -> (f32, f32, f32, f32) {
        self.player.gear_affix_summary()
    }

    /// 一件提高可读性的汇总文案：`暴击 +6% / 移速 +4% / 击杀回血 3`
    pub fn gear_affix_text(&self) -> String {
        self.player.gear_affixes().text()
    }

    /// 当前 BOSS 是否处于狂暴（UI 用；任意一只在场 BOSS 狂暴即为 true）
    /// BOSS 阶段：0 场上无 BOSS / 1 普通 / 2 狂暴(<50%) / 3 狂乱(<20%)
    pub fn boss_phase(&self) -> u8 {
        match self
            .monsters
            .iter()
            .find(|m| m.kind == MonsterKind::Boss && m.state != AiState::Dead)
        {
            None => 0,
            Some(b) => {
                if b.frenzy {
                    3
                } else if b.enraged {
                    2
                } else {
                    1
                }
            }
        }
    }

    /// 冲击波预警：返回 (位置, 剩余秒, 半径格) 供渲染层画地面圈
    pub fn boss_telegraph(&self) -> Option<(Vec3, f32, f32)> {
        self.monsters
            .iter()
            .find(|m| m.kind == MonsterKind::Boss && m.state != AiState::Dead && m.wave_warn > 0.0)
            .map(|m| (m.pos, m.wave_warn, monster::BOSS_WAVE_R))
    }

    pub fn boss_enraged(&self) -> bool {
        self.monsters
            .iter()
            .any(|m| m.kind == MonsterKind::Boss && m.state != AiState::Dead && m.enraged)
    }

    // ---------------------------------------------------- 打击感（hit feel）

    /// 受击顿帧：还在顿帧则返回剩余秒数，否则 0。
    ///
    /// UI 层可以用它做"停顿感"提示（例如血条轻微一顿）；`> 0` 表示本帧
    /// 玩家与怪物都没有推进，但特效/UI 时间照常。
    pub fn hit_stop(&self) -> f32 {
        self.hit_stop_t
    }

    /// 屏抖强度 0..1：受击 0.35 / 暴击 0.8 / BOSS 阶段转换 1.0，
    /// 线性衰减，峰值 1.0 恰好持续 [`SHAKE_DECAY`]（0.25s）。
    pub fn shake_k(&self) -> f32 {
        self.shake
    }

    /// 累计触发过多少次顿帧（验收/诊断用，只增不减）
    pub fn hit_stop_count(&self) -> u32 {
        self.hit_stop_count
    }

    /// 累计暴击命中次数（诊断/验收用，只增不减）
    pub fn crit_count(&self) -> u32 {
        self.crit_count
    }

    // ---------------------------------------------------- 连杀 / 冲刺（爽快感契约）

    /// 取走本帧命中汇总并清零（main / UI / gfx 每帧调一次）。
    pub fn take_hit_fx(&mut self) -> HitFx {
        let fx = self.hit_fx;
        self.hit_fx = HitFx::default();
        fx
    }

    /// 当前连杀数（3s 内连续击杀；UI 读这个）
    pub fn combo(&self) -> u32 {
        self.combo_kill
    }

    /// 当前伤害加成 0.0~0.5：每 `COMBO_STEP`(10) 连 +5%，100 连封顶 +50%
    pub fn combo_bonus(&self) -> f32 {
        let steps = self.combo_kill / COMBO_STEP;
        (steps as f32 * COMBO_STEP_BONUS).min(COMBO_MAX_BONUS)
    }

    /// 断连（死亡 / 主动重置）：连杀与窗口一起清零
    pub fn break_combo(&mut self) {
        self.combo_kill = 0;
        self.combo_win = 0.0;
    }

    /// 击杀时喂给连杀（内部：kill_monster 调）
    pub(crate) fn combo_on_kill(&mut self, n: u32) {
        self.combo_kill = self.combo_kill.saturating_add(n);
        self.combo_win = COMBO_WINDOW;
        if self.combo_kill > self.combo_max {
            self.combo_max = self.combo_kill;
        }
    }

    /// 连杀窗口 / 冲刺 / 无敌帧计时（纯计时，测试可直接调）。
    pub(crate) fn tick_frenzy(&mut self, dt: f32) {
        if self.combo_win > 0.0 {
            self.combo_win -= dt;
            if self.combo_win <= 0.0 {
                self.combo_win = 0.0;
                self.combo_kill = 0; // 断连立刻清零
            }
        }
        let p = &mut self.player;
        p.dash_cd = (p.dash_cd - dt).max(0.0);
        p.dash_t = (p.dash_t - dt).max(0.0);
        p.invuln_t = (p.invuln_t - dt).max(0.0);
    }

    /// 触发一次冲刺（Shift / 技能 3 格都走这里）。成功返回 true。
    ///
    /// 冷却 `DASH_CD`(3s)，无敌帧 `DASH_INVULN`(0.30s)；方向按当前朝向锁定。
    ///
    /// **无敌帧只许延长、不许缩短**（B6）：祭坛复活给的是 `REVIVE_INVULN_T`(2.5s)，
    /// 以前这里是硬赋值 → 复活后一帧内冲刺就把 2.5s 砍成 0.30s（等于白送额度）。
    pub fn request_dash(&mut self) -> bool {
        if self.player.dead || self.player.dash_cd > 0.0 || self.player.dash_t > 0.0 {
            return false;
        }
        let yaw = self.player.yaw;
        self.player.dash_dir = vec3(yaw.cos(), 0.0, yaw.sin());
        self.player.dash_t = DASH_TIME;
        self.player.invuln_t = self.player.invuln_t.max(DASH_INVULN);
        self.player.dash_cd = DASH_CD;
        self.player.vel = self.player.dash_dir * DASH_SPEED;
        let p = self.player.pos;
        fx::dust(self, p + vec3(0.0, 0.2, 0.0), Color::from_rgba(200, 220, 255, 220));
        crate::input::sfx(4);
        true
    }

    /// 是否处于无敌帧（受击结算用）
    pub fn invulnerable(&self) -> bool {
        self.player.invuln_t > 0.0
    }

    /// 波次统计（探针用）：(波次数, 累计怪数, 单波最大)
    pub fn wave_stats(&self) -> (u32, u32, u32) {
        (self.wave_n, self.wave_mobs, self.wave_max)
    }

    /// 连杀/命中统计（探针用）：(历史最高连杀, 累计命中, 累计击杀)
    pub fn combat_stats(&self) -> (u32, u32, u32) {
        (self.combo_max, self.hit_total, self.kills)
    }

    /// 推进打击感时钟，返回本帧是否处于顿帧。
    ///
    /// 纯状态、不碰 macroquad，测试可以直接调用：闪白衰减放在顿帧**外面**，
    /// 这样那一下白光在冻结期间会继续"亮 → 灭"，而不是卡成死白。
    pub(crate) fn tick_hit_feel(&mut self, dt: f32) -> bool {
        let frozen = self.hit_stop_t > 0.0;
        if frozen {
            self.hit_stop_t = (self.hit_stop_t - dt).max(0.0);
        }
        self.shake = (self.shake - dt / SHAKE_DECAY).max(0.0);
        for m in self.monsters.iter_mut() {
            if m.flash > 0.0 {
                m.flash = (m.flash - dt / FLASH_DECAY).max(0.0);
            }
        }
        frozen
    }

    /// 触发一次打击感：顿帧 + 屏抖。连击重叠时只刷新、不累加时长（否则会卡成长停顿）。
    pub(crate) fn hit_feel(&mut self, crit: bool) {
        if self.hit_stop_t <= 0.0 {
            self.hit_stop_count += 1;
        }
        if self.hit_stop_t < HIT_STOP {
            self.hit_stop_t = HIT_STOP;
        }
        let amp = if crit { 0.8 } else { 0.35 };
        if self.shake < amp {
            self.shake = amp;
        }
    }

    /// BOSS 阶段转换：最大屏抖（0.25s）
    pub(crate) fn boss_shake(&mut self) {
        self.shake = 1.0;
    }

    /// 一次命中光爆。`crit = true` 时额外叠一层更亮的白光（强度 1.6）。
    pub fn flash_hit(&mut self, pos: Vec3, color: Color, crit: bool) {
        let p = vec3(pos.x, pos.y, pos.z);
        push_flash(&mut self.flashes, p, color, false);
        if crit {
            push_flash(&mut self.flashes, p, Color::new(1.0, 1.0, 1.0, 1.6), true);
        }
    }

    /// 火把生命周期：烧尽、超距回收、上限硬约束（每帧调用，无堆分配）
    pub(crate) fn tick_torches(&mut self, dt: f32) {
        let pp = self.player.pos;
        for t in self.torches.iter_mut() {
            if t.lamp {
                continue;
            }
            t.life -= dt;
            // 超距（传送走了）直接烧尽，不占槽位
            if flat_dist(t.pos, pp) > TORCH_KEEP_DIST {
                t.life = 0.0;
            }
        }
        self.torches.retain(|t| t.lamp || t.life > 0.0);
        // 硬上限兜底（理论上 place_torch 已经卡住，这里防外部直接 push）
        while self.torches.len() > TORCH_CAP {
            let mut oldest: Option<(usize, f32)> = None;
            for (i, t) in self.torches.iter().enumerate() {
                if t.lamp {
                    continue;
                }
                if oldest.map(|(_, l)| t.life > l).unwrap_or(true) {
                    oldest = Some((i, t.life));
                }
            }
            match oldest {
                Some((i, _)) => {
                    self.torches.remove(i);
                }
                None => break,
            }
        }
    }

    /// 命中光爆寿命推进
    pub(crate) fn tick_flashes(&mut self, dt: f32) {
        for f in self.flashes.iter_mut() {
            f.life -= dt;
        }
        self.flashes.retain(|f| f.life > 0.0);
    }

    /// 触屏/键盘统一交互入口：**先看脚下有没有矿脉**（1.6 格内），没有才和 NPC 对话。
    pub fn npc_interact(&mut self) {
        // 说话中：交互键只推进/关闭对话（先于采矿，也先于交易）
        if self.talk.is_some() {
            if let Some((idx, dist)) = npc::nearest(self) {
                if dist <= 2.8 {
                    npc::interact(self, idx);
                    return;
                }
            }
            // 走远了也要能点掉：直接关
            self.talk = None;
            return;
        }
        if self.try_mine_lode() {
            return;
        }
        if let Some((idx, dist)) = npc::nearest(self) {
            if dist <= 2.8 {
                npc::interact(self, idx);
            }
        }
    }

    /// 采集脚下 1.6 格内的矿脉（水晶/微光方块）；成功返回 true。
    ///
    /// 每处矿脉只采一次（`lodes_mined` 去重，换槽/重开世界清空）。
    /// 采集后给 1~3 块魂晶 + 飘字 + 音效 + 震动 + 粒子。
    pub fn try_mine_lode(&mut self) -> bool {
        if self.player.dead {
            return false;
        }
        let pp = self.player.pos;
        let pcx = (pp.x.floor() as i32).div_euclid(CHUNK);
        let pcz = (pp.z.floor() as i32).div_euclid(CHUNK);
        // 优先用手上的矿脉实体（进洞时由 caves::scan 生成，带坐标校验与去重）；
        // 实体还没生成（例如 chunk 刚加载）时退回 world 原始数据，保证交互手感不丢。
        let mut best: Option<(f32, (i32, i32, i32))> = None;
        for l in self.lodes.iter() {
            let d = flat_dist(l.pos, pp);
            if d > LODE_REACH {
                continue;
            }
            if best.map(|(bd, _)| d < bd).unwrap_or(true) {
                best = Some((d, l.key));
            }
        }
        if best.is_none() {
            let caves = self.world.caves_in_range(pcx - 2, pcz - 2, pcx + 2, pcz + 2);
            for c in caves.iter() {
                for &(lx, ly, lz) in c.lodes.iter() {
                    if self.lodes_mined.contains(&(lx, ly, lz)) {
                        continue;
                    }
                    let d = flat_dist(vec3(lx as f32 + 0.5, ly as f32, lz as f32 + 0.5), pp);
                    if d > LODE_REACH {
                        continue;
                    }
                    if best.map(|(bd, _)| d < bd).unwrap_or(true) {
                        best = Some((d, (lx, ly, lz)));
                    }
                }
            }
        }
        let Some((_, key)) = best else {
            return false;
        };
        self.mine_lode(key);
        true
    }

    /// 实际采集某个矿脉坐标（探针/测试也走这里，保证同一入口）
    pub(crate) fn mine_lode(&mut self, key: (i32, i32, i32)) -> bool {
        if !self.lodes_mined.insert(key) {
            return false; // 挖过了
        }
        let (lx, ly, lz) = key;
        // 采完实体立刻消失（世界那格方块是别人的地形，这里只负责"可采集物"消失）
        self.lodes.retain(|l| l.key != key);
        // 1~3 块魂晶（按坐标哈希，确定性）
        let n = 1 + (hash64(
            (lx as u64).wrapping_mul(0x9E37_79B9)
                ^ (ly as u64).wrapping_mul(0x85EB_CA6B)
                ^ (lz as u64).wrapping_mul(0xC2B2_AE35),
        ) % 3) as u32;
        self.player.shards += n;
        self.lode_count += 1;
        self.lode_shards += n;
        let pos = vec3(lx as f32 + 0.5, ly as f32 + 0.9, lz as f32 + 0.5);
        self.push_text(pos, format!("+{} 魂晶", n), Color::from_rgba(150, 220, 255, 255));
        fx::burst(self, pos, Color::from_rgba(130, 210, 255, 255), 14, 4.5);
        self.push_ring(pos, 0.2, 1.6, 0.35, Color::new(0.55, 0.85, 1.0, 0.9), 2.5);
        crate::input::sfx(5);
        crate::input::vibrate(18);
        self.log(format!("采集矿脉：+{} 魂晶", n));
        #[cfg(not(target_arch = "wasm32"))]
        {
            use std::sync::OnceLock;
            static ON: OnceLock<bool> = OnceLock::new();
            if *ON.get_or_init(|| {
                std::env::var("XSJ_CAVE_PROBE").is_ok()
                    || std::env::var("XSJ_COMBAT_PROBE").is_ok()
                    || std::env::var("XSJ_CAVE_TP").is_ok()
            }) {
                println!(
                    "[lode] collected={} at=({},{},{}) gold=+{} total_shards={} alive_left={} spawned={}",
                    self.lode_count,
                    lx,
                    ly,
                    lz,
                    n,
                    self.lode_shards,
                    self.lodes.len(),
                    self.lode_spawned
                );
            }
        }
        true
    }

    /// 矿脉实体可见性：近距离矿脉打呼吸光环 + 偶尔冒两颗魂光。
    ///
    /// 为什么不用贴图：`render2d.rs` 属渲染路径负责人，这里只用 game 侧已有的
    /// 特效通道（`rings` 地面环 / `particles` 粒子）表达"这里能采"，零新增绘制接口。
    pub(crate) fn tick_lodes(&mut self, dt: f32) {
        if self.lodes.is_empty() {
            return;
        }
        self.lode_marker_t += dt;
        if self.lode_marker_t < LODE_PULSE_DT {
            return;
        }
        self.lode_marker_t = 0.0;
        let pp = self.player.pos;
        for i in 0..self.lodes.len() {
            let l = self.lodes[i];
            let d = flat_dist(l.pos, pp);
            if d > LODE_MARK_D {
                continue;
            }
            // 收缩环：半径从外向内收，配合 alpha 衰减 = 一次"呼吸"
            let k = 0.45 + 0.55 * (l.phase + self.time * 2.4).sin().abs();
            self.push_ring(
                l.pos,
                1.05,
                0.34,
                LODE_PULSE_DT * 0.95,
                Color::new(0.40, 0.94, 1.0, 0.55 + 0.35 * k),
                2.4,
            );
            // 内圈固定亮环（外圈收缩时它一直在，保证"矿在这儿"始终有一圈实线）
            self.push_ring(
                l.pos,
                0.44,
                0.44,
                LODE_PULSE_DT * 0.95,
                Color::new(0.62, 0.98, 1.0, 0.30 + 0.30 * k),
                1.6,
            );
            // 最近的几处冒魂光（青色小方块，肉眼可见的"矿在闪"）
            if d < LODE_SPARK_D {
                fx::burst(
                    self,
                    l.pos + vec3(0.0, 0.45, 0.0),
                    Color::from_rgba(170, 240, 255, 255),
                    3,
                    1.3,
                );
            }
        }
    }

    /// 已生成 / 已采 / 存活矿脉实体数（探针用）
    pub fn lode_entities(&self) -> (u32, u32, usize) {
        (self.lode_spawned, self.lode_count, self.lodes.len())
    }

    /// 已生成过矿脉实体的洞穴数（探针用：证明"同一洞反复进出不叠加"）
    pub fn lode_cave_count(&self) -> usize {
        self.lode_caves.len()
    }

    /// 当前附近未采的矿脉实体坐标（探针用；按距离排序，最多 `max` 条）
    pub fn lode_entities_near(&self, max: usize) -> Vec<(i32, i32, i32)> {
        let pp = self.player.pos;
        let mut v: Vec<(f32, (i32, i32, i32))> =
            self.lodes.iter().map(|l| (flat_dist(l.pos, pp), l.key)).collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        v.into_iter().take(max).map(|(_, k)| k).collect()
    }

    /// 已采/未采统计（探针用）：(已采, 附近未采)
    pub fn lode_stats(&self) -> (u32, usize) {
        let (px, pz) = (self.player.pos.x, self.player.pos.z);
        let pcx = (px.floor() as i32).div_euclid(CHUNK);
        let pcz = (pz.floor() as i32).div_euclid(CHUNK);
        let mut left = 0usize;
        for c in self.world.caves_in_range(pcx - 3, pcz - 3, pcx + 3, pcz + 3).iter() {
            for &k in c.lodes.iter() {
                if !self.lodes_mined.contains(&k) {
                    left += 1;
                }
            }
        }
        (self.lode_count, left)
    }

    /// 当前任务文案（HUD 显示）
    pub fn quest_text(&self) -> (String, String) {
        match self.quest_stage {
            0 => (
                "初入荒野".to_string(),
                format!("击杀 {} / {} 只魔物", self.kills.min(self.quest_target), self.quest_target),
            ),
            1 => (
                "第一把好剑".to_string(),
                format!("回村找铁匠强化武器（魂晶 {}）", self.player.shards),
            ),
            2 => (
                "荒野试炼".to_string(),
                format!("累计击杀 {} / {}", self.kills.min(self.quest_target), self.quest_target),
            ),
            _ => ("深渊领主".to_string(), "击败每 90 秒出现的 BOSS".to_string()),
        }
    }

    pub fn save_snapshot(&self) -> crate::save::SaveData {
        crate::save::SaveData {
            name: self.player.name.clone(),
            class: self.player.class.index() as u8,
            level: self.player.level,
            xp: self.player.xp,
            gold: self.player.gold,
            shards: self.player.shards,
            weapon_lv: self.player.weapon_lv,
            gear_lv: self.player.gear_lv,
            kills: self.kills,
            achievements_count: self.achievements.len() as u32,
            playtime: self.playtime,
            updated_at: crate::save::clock().max(self.playtime),
            // 已采矿脉记账：排序后写盘 → 同状态同字节（存档可 diff、可复现）
            lodes_mined: {
                let mut v: Vec<(i32, i32, i32)> = self.lodes_mined.iter().copied().collect();
                v.sort_unstable();
                v
            },
            // 三件已穿装备（完整信息：kind / 品质 / 强度 / 名字 / 词条）。
            eq_weapon: self.player.eq_weapon.as_ref().map(Item::to_save),
            eq_armor: self.player.eq_armor.as_ref().map(Item::to_save),
            eq_trinket: self.player.eq_trinket.as_ref().map(Item::to_save),
            // 背包（换下来的旧件 / 备件）：**顺序即面板顺序**，面板看到几件就存几件。
            // 只存前 `BAG_CAP` 件，超出由 `save::encode_bag` 打日志并丢弃（长度闸门在存档层，
            // 这里不再截一次，避免「截了但没声」）。
            bag: self.player.items.iter().map(Item::to_save).collect(),
            // 个人最佳（第 18 段）：这是"结算面板有对手"的唯一数据来源，
            // 10 秒自动存档(`autosave` → `save_snapshot`)会把它们带下去。
            best_combo: self.best_combo,
            best_run_t: self.best_run_t,
            best_kills: self.best_kills,
            runs_cleared: self.runs_cleared,
            // 村庄设施（第 19 段）：**跨局永久**，`start_run()` 绝不清零。
            village_levels: self.village.levels(),
            // 技能树（第 20 段）/ 关卡星级（第 21 段）/ 商店强化（第 22 段）：
            // 与村庄同一条"跨局永久"，`start_run()` 绝不清零，只由各自的入口改。
            skills: self.skills,
            stars: self.stars,
            shop: self.shop,
        }
    }

    // ------------------------------------------------ 关卡星级（亡灵杀手批）

    /// 当前可玩的关卡定义（= [`Game::unlocked_level`] 那一关；表越界兜底第 1 关）。
    pub fn current_level(&self) -> &'static levels::LevelDef {
        levels::level_def(self.unlocked_level()).unwrap_or(&levels::LEVELS[0])
    }

    /// 最高可玩关卡 id（1..=8；首关恒开，第 N 关要求第 N-1 关 ≥1 星）。
    pub fn unlocked_level(&self) -> u8 {
        levels::unlocked_level(&self.stars)
    }

    /// 8 关星级合计（技能/商店的"星数门槛"读它）。
    pub fn total_stars(&self) -> u8 {
        levels::total_stars(&self.stars)
    }

    /// 已通关（≥1 星）的关数。
    pub fn cleared_levels(&self) -> u8 {
        levels::cleared_count(&self.stars)
    }

    /// 切换当前关（clamp 到 1..=8）。**不会**替玩家验证解锁 —— 那是 [`Game::can_play`]
    /// 的事，UI 想拦就拦，数据层不偷偷改关卡（不然读档/调试都测不了后面的关）。
    pub fn set_level(&mut self, lv: u8) {
        self.level = lv.clamp(1, levels::LEVEL_COUNT as u8);
    }

    /// 解锁链的唯一出口：**最高可玩关**（首关恒开，第 N 关要求第 N-1 关 ≥1 星）。
    ///
    /// 只读，不碰 UI：关卡选择列表按它标"锁"。它就是
    /// [`levels::unlocked_level`] 的薄封装（run/UI 共用同一条判定）。
    pub fn next_level(&self) -> u8 {
        levels::unlocked_level(&self.stars)
    }

    /// 第 `lv` 关现在能不能打：表里有这一关 **且** 已在解锁链里。
    pub fn can_play(&self, lv: u8) -> bool {
        levels::level_def(lv).is_some() && lv <= self.next_level()
    }

    /// 记一关的成绩（**唯一允许改 `stars` 的入口**）。
    ///
    /// 取 max、**不降级**：重复打同一关打得再差也不会把历史星级抹掉
    /// （结算面板显示的是"最好成绩"，与 `best_*` 四项同一语义）。
    /// 返回该关**当前**星级（不是本局星级）。
    pub fn set_level_stars(&mut self, level: u8, stars: u8) -> u8 {
        if levels::level_def(level).is_none() {
            return 0;
        }
        let i = level as usize - 1;
        let before_next = levels::unlocked_level(&self.stars);
        self.stars[i] = self.stars[i].max(stars.min(levels::STAR_MAX)).min(levels::STAR_MAX);
        let cur = self.stars[i];
        // 解锁是玩家唯一能感知的长期进度 → 那一刻打一行日志（不是每局都打）
        let after_next = levels::unlocked_level(&self.stars);
        if after_next > before_next {
            let nm = levels::level_def(after_next).map(|d| d.name).unwrap_or("");
            self.log(format!("第 {after_next} 关「{nm}」已解锁"));
        }
        cur
    }

    /// 结算入口：按本局结果算星级并记账（`set_level_stars` 的薄封装）。
    ///
    /// * `hp_frac`：通关时的 `hp/hp_max`
    /// * `run_t`：本局用时（秒）
    ///
    /// 返回本局拿到的星级（0..=3；没通关一律 0，且**不写档**）。
    pub fn record_level_result(
        &mut self,
        level: u8,
        cleared: bool,
        hp_frac: f32,
        run_t: f32,
    ) -> u8 {
        let Some(def) = levels::level_def(level) else {
            return 0;
        };
        let s = levels::stars_for(def, cleared, hp_frac, run_t);
        if s == 0 {
            return 0;
        }
        // **首通奖励**（用户 2026-12-10 定的口径）：结算前这关还是 0 星 = 第一次通关，
        // 发 `level.first_clear_shards`；再打同一关一分不发（`stars` 已在存档里，
        // 不需要新存档段）。发放点只有这一处，重复发放由这条单测钉死。
        self.first_clear_shards_got = 0;
        let i = level as usize - 1;
        if self.stars.get(i).copied().unwrap_or(0) == 0 {
            let bonus = levels::first_clear_shards(level);
            if bonus > 0 {
                self.player.shards = self.player.shards.saturating_add(bonus);
                self.first_clear_shards_got = bonus;
                self.log(format!("首通奖励：第 {level} 关 +{bonus} 魂晶"));
            }
        }
        let cur = self.set_level_stars(level, s);
        // 入榜：用**这一局**的实际成绩（关卡/星级/用时/击杀/连杀），去重后只留前 12。
        // 会话内数据（不进存档），所以"榜"是本次开机以来的战绩。
        let entry = board::BoardEntry::new(level, self.stars[i], run_t, self.run.kills, self.combo_max);
        board::top_n(&mut self.board, entry, 12);
        // 全区榜上报（wasm 侧才真发，native 是 no-op；失败静默，绝不影响游戏）
        crate::input::board_submit(level, self.stars[i], run_t, self.run.kills, self.combo_max);
        cur
    }

    /// `[level]` 探针行（**纯函数**，native 探针与单测共用同一条格式）。
    ///
    /// ```
    /// [level] cur=3 next=4 stars=33021000 skills=5/12 shop=0,0,0,0 kills=[92,118,145] par=102
    /// ```
    /// 列义：`cur` = 当前正在打的关（[`Game::level`]）；`next` = 最高可玩关（解锁链）；
    /// `stars` = 8 关星级**明细**（一位一关，`"33021000"` 这种）；`skills` = 已解锁 / 总数；
    /// `shop` = 四项商店强化等级；`kills` = 本关三波杀数（关卡表原文，未按画质档修正）；
    /// `par` = 本关 ★★★ 的目标用时。
    pub fn level_probe_line(&self) -> String {
        let def = levels::level_def(self.level).unwrap_or(&levels::LEVELS[0]);
        let stars: String = self
            .stars
            .iter()
            .map(|&s| (b'0' + s.min(levels::STAR_MAX)) as char)
            .collect();
        format!(
            "[level] cur={} next={} stars={} skills={}/{} shop={},{},{},{} kills=[{},{},{}] par={:.0}",
            self.level,
            self.next_level(),
            stars,
            self.skills.unlocked_count(),
            skills::SKILLS.len(),
            self.shop[0],
            self.shop[1],
            self.shop[2],
            self.shop[3],
            def.kills[0],
            def.kills[1],
            def.kills[2],
            def.par_time
        )
    }

    /// `[level]` 探针（**native only**）：`XSJ_LEVEL_PROBE=1` 时每 60 帧一行。
    /// 与 `[ai]` / `[gpu]` 探针同一条纪律：只读、不改变任何逻辑。
    #[cfg(not(target_arch = "wasm32"))]
    fn native_level_probe(&self) {
        use std::sync::atomic::{AtomicU32, Ordering};
        use std::sync::OnceLock;
        static ON: OnceLock<bool> = OnceLock::new();
        if !*ON.get_or_init(|| std::env::var("XSJ_LEVEL_PROBE").is_ok()) {
            return;
        }
        static FR: AtomicU32 = AtomicU32::new(0);
        let f = FR.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        if f % 60 != 0 {
            return;
        }
        println!("{}", self.level_probe_line());
    }

    // ------------------------------------------------ 商店永久强化（E2 批）

    /// 把 `Game.shop` 的等级同步进 `Player` 的只读镜像，并把 `hp` / `mp`
    /// **裁剪**到含商店加成的真实上限以内（**不加满**）。
    ///
    /// 调用点（唯一三处 + 买完）：
    /// * 买完 —— [`Game::buy_shop`] 内部；
    /// * 读档 —— [`Game::apply_save`] 设完 `self.shop` 之后；
    /// * 开新档 —— [`Game::new_game_in_slot`] 把 `self.shop` 清零之后。
    ///
    /// 为什么只裁剪不加满：买「坚韧」的瞬间如果按新上限回满，等于花钱顺带全量治疗；
    /// 反过来降级（测试直接改 `shop`）时必须把超出的血裁下来，否则 `hp > 上限` 会
    /// 让血条画到框外、`hp/hp_max` 比例 >1（结算面板会算出 >100% 的 HP）。
    pub fn sync_shop_bonus(&mut self) {
        self.player.shop = self.shop;
        let hp_cap = self.player.hp_max_eff();
        let mp_cap = self.player.mp_max_eff();
        if self.player.hp > hp_cap {
            self.player.hp = hp_cap;
        }
        if self.player.mp > mp_cap {
            self.player.mp = mp_cap;
        }
    }

    /// 买一级商店强化（**唯一入口**，UI 只发 id）：判定/扣费在 [`shop::buy`]，
    /// 成功后立刻 [`Game::sync_shop_bonus`] 让加成与上限当帧生效。
    ///
    /// 失败时魂晶与等级一个字节都不动（与 `shop::buy` 单测同一条纪律）。
    pub fn buy_shop(&mut self, id: u8) -> Result<u8, &'static str> {
        let lv = shop::buy(&mut self.player.shards, &mut self.shop, id)?;
        self.sync_shop_bonus();
        let name = shop::def(id).map(|d| d.name).unwrap_or("强化");
        let pct = shop::total_pct(&self.shop, id);
        self.log(format!("{name} Lv.{lv}（{}+{:.1}%）", name, pct * 100.0));
        Ok(lv)
    }

    /// **局内补给**（E5 · 第三类商店）：花**本关金币**买一条本局增益。
    ///
    /// 职责切分（与 [`Game::buy_shop`] 同款）：
    ///   · 判定/扣费 → [`shop::buy_buff`]（失败码 `"BAD_ID"` / `"OWNED"` / `"NO_GOLD"`，
    ///     失败时金币与位图一个字节都不动）；
    ///   · 倍率 → [`shop::atk_mul`] / [`shop::hp_mul`] / [`shop::cd_mul`]，本方法**不存数值**；
    ///   · 「坚韧」的补满 → 本方法（局内补给与永久强化唯一的区别：买完当场补满到新上限，
    ///     要的就是即时爽感；那条路是"只压不拉"，这条路是"主动拉满"）。
    ///
    /// 返回 `Ok(())` 表示已买到；补给**绝不写存档**（`run_buffs` 不在 `SaveData` 里）。
    pub fn buy_buff(&mut self, id: u8) -> Result<(), &'static str> {
        shop::buy_buff(&mut self.player.gold, &mut self.run_buffs, id)?;
        // 同步到 Player 镜像（倍率/上限都读那里）。**唯一写入口**，见 `sync_run_buffs`。
        self.sync_run_buffs();
        let def = shop::buff_def(id);
        let name = def.map(|d| d.name).unwrap_or("补给");
        let effect = def.map(|d| d.effect).unwrap_or("?");
        if id == shop::BUFF_HP {
            // 先补满再 log：日志里的数值就是补完之后的真实血量
            self.player.hp = self.player.hp_max_eff();
            self.log(format!(
                "本局补给：{name}（{effect}）→ 生命上限 {:.0}，已补满",
                self.player.hp_max_eff()
            ));
        } else {
            self.log(format!("本局补给：{name}（{effect}）"));
        }
        Ok(())
    }

    /// 清空本局补给（`start_run()` 与 `end_run_with()` 都调，双向防"下一局白拿"）。
    ///
    /// 顺带把当前血量夹回**不含补给**的上限：「坚韧」+30% 拿掉之后，hp 不许留在旧上限之上
    /// （否则下一局开局就是"超标血量"，等于变相白拿）。**只压不拉**，与 `refresh_caps` 同一口径。
    pub fn clear_run_buffs(&mut self) {
        self.run_buffs = [false; shop::BUFF_SLOTS];
        self.sync_run_buffs();
    }

    /// `Game.run_buffs` → `Player.run_buffs` 的**唯一同步点**（与 [`Game::sync_shop_bonus`]
    /// 逐字同款：同步完立即把 hp 夹回真实上限，所以「坚韧」一拿掉当帧就生效）。
    pub fn sync_run_buffs(&mut self) {
        self.player.run_buffs = self.run_buffs;
        let cap = self.player.hp_max_eff();
        if self.player.hp > cap {
            self.player.hp = cap;
        }
    }

    /// 装备铺：花魂晶买一件指定装备位的装备（**唯一入口**，UI 只发 slot）。
    ///
    /// 职责切分（与 [`Game::buy_shop`] 同款）：
    ///   · 判定/扣费 → [`shop::buy_gear`]（失败码 `"BAD_SLOT"` / `"NO_SHARDS"`，失败一个字节都不动）；
    ///   · 造件 → 现有的 `combat::roll_gear_item`（品质由 `shop::gear_quality` 给，**不新造 Item**）；
    ///   · 入包 → 现有的 [`Game::acquire_item`]（更强的直接穿、包满时回旧件/丢件提示已实现）。
    ///
    /// 返回买到的那件（`Ok` 一定已经入包或上手，`Err` 时魂晶与背包都没变）。
    pub fn buy_gear(&mut self, slot: u8) -> Result<Item, &'static str> {
        // 玩家等级是 u32（角色等级），商店报价按 u8 算：脏档先夹住
        let lv = self.player.level.min(u8::MAX as u32) as u8;
        let kind = shop::gear_kind(slot).ok_or("BAD_SLOT")?;
        // 先扣费再看结果：`buy_gear` 失败会原样返回，扣费一分不发生
        let paid = shop::buy_gear(&mut self.player.shards, slot, lv)?;
        let quality = shop::gear_quality(lv);
        let item = combat::roll_gear_item(kind, quality, 0.0);
        self.acquire_item(item.clone());
        self.log(format!(
            "买到 {} {}（−{} 晶）",
            item.quality_name(),
            item.name,
            paid
        ));
        Ok(item)
    }

    /// `[shop]` 探针的一行文本（**纯函数**，单测直接断言；native/wasm 都能编译）。
    pub fn shop_probe_line(&self) -> String {
        format!(
            "[shop] lv={},{},{},{} atk={:.2} hp={:.2} crit=+{:.2} mp={:.2}",
            self.shop[0],
            self.shop[1],
            self.shop[2],
            self.shop[3],
            1.0 + shop::total_atk_pct(&self.shop),
            1.0 + shop::total_hp_pct(&self.shop),
            shop::total_crit_pct(&self.shop),
            1.0 + shop::total_mp_pct(&self.shop),
        )
    }

    /// `[shop]` 探针（**native only**）：`XSJ_SHOP_PROBE=1` 时每 60 帧一行。
    /// 与 `[level]` / `[ai]` / `[gpu]` 探针同一条纪律：只读、不改变任何逻辑。
    #[cfg(not(target_arch = "wasm32"))]
    fn native_shop_probe(&self) {
        use std::sync::atomic::{AtomicU32, Ordering};
        use std::sync::OnceLock;
        static ON: OnceLock<bool> = OnceLock::new();
        if !*ON.get_or_init(|| std::env::var("XSJ_SHOP_PROBE").is_ok()) {
            return;
        }
        static FR: AtomicU32 = AtomicU32::new(0);
        let f = FR.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        if f % 60 != 0 {
            return;
        }
        println!("{}", self.shop_probe_line());
    }

    /// 应用读档数据（重算上限并回满，避免出现 hp > hp_max 的怪状态）
    pub fn apply_save(&mut self, d: &crate::save::SaveData) {
        // 村庄设施：与装备/背包同一条「**无条件覆盖**」语义 —— 老档没有第 19 段 → 全 0，
        // 绝不沿用上一槽/上一局的等级。**必须在算背包容量之前**恢复（容量跟着仓库等级走）。
        self.village = Village::from_levels(d.village_levels);
        self.sync_village_bonus();
        // 技能树 / 星级 / 商店：**无条件覆盖**（老档缺段 → `decode_slot` 已给默认值：
        // 默认技能树、0 星、0 强化）。这里绝不做 `|=` 合并 —— 否则切槽会把上一槽的
        // 星级与解锁带进新槽（和当年"新档继承旧槽设施等级"同一类串号 bug）。
        self.skills = d.skills;
        self.stars = d.stars;
        self.shop = d.shop;
        // 商店等级进 `Player` 的只读镜像并在本档上限内裁剪一次（E2）。
        // 必须在下面的 `refresh_caps` / 回满之前 —— 否则 `hp_max_eff()` 还按上一槽算。
        self.sync_shop_bonus();
        // 本局复活数跟着祭坛等级走（读档 = 新的一局准备好了）
        let shrine_lv = self.village.level(Facility::Shrine);
        self.village.set_revives_left(shrine_lv);
        let bag_cap = self.bag_cap();
        let mut bag_drop: Option<BagDrop> = None;
        {
            let p = &mut self.player;
            if !d.name.trim().is_empty() {
                p.name = d.name.chars().take(12).collect();
            }
            p.class = Class::from_index(d.class as u32);
            p.level = d.level.max(1);
            p.xp = d.xp.max(0.0);
            p.gold = d.gold;
            p.shards = d.shards;
            p.weapon_lv = d.weapon_lv;
            p.gear_lv = d.gear_lv;
            // 装备：**无条件覆盖**（包括覆盖成 None）。
            // 这是「切槽串号」的根治点：载入哪个槽，身上就只剩那个槽的东西；
            // 老档没有装备字段 → 读出 None → 这里清空，而不是把上一槽的装备带过来。
            p.eq_weapon = d.eq_weapon.as_ref().map(Item::from_save);
            p.eq_armor = d.eq_armor.as_ref().map(Item::from_save);
            p.eq_trinket = d.eq_trinket.as_ref().map(Item::from_save);
            // 背包：和装备同一条语义 —— **无条件覆盖**。
            // 该槽没有背包段（老档）→ 空 `d.bag` → 这里清空，绝不沿用上一槽的旧件；
            // 有背包段 → 逐件还原（顺序保持，面板所见即存档所见）。
            // 截断按**该档的仓库等级**算（`self.village` 已在上面从 `d` 恢复），
            // 不能用常量 `BAG_CAP`：仓库 3 级存进去 35 件，读回来只留 20 件就是丢东西。
            // A3：真被截断时**不许再无声** —— 丢几件、丢哪几件写进 `last_bag_drop` + 日志。
            p.items = d.bag.iter().take(bag_cap).map(Item::from_save).collect();
            if d.bag.len() > bag_cap {
                let lost: Vec<String> = d
                    .bag
                    .iter()
                    .skip(bag_cap)
                    .map(|e| {
                        let n = e.name.trim();
                        if n.is_empty() {
                            format!("{} 号件", e.kind)
                        } else {
                            n.to_string()
                        }
                    })
                    .collect();
                bag_drop = Some(BagDrop {
                    source: DROP_SRC_LOAD,
                    count: lost.len(),
                    names: lost,
                });
            }
            // 装备词条会改 hp_max（生命 +N）→ 必须在装好之后重算，再回满
            // （回满要回**含商店加成**的真实上限，否则读档后永远差那 40%）
            p.refresh_caps();
            p.hp = p.hp_max_eff();
            p.mp = p.mp_max_eff();
        }
        if let Some(ev) = bag_drop {
            self.log(ev.message());
            self.last_bag_drop = Some(ev);
        }
        self.kills = d.kills;
        self.playtime = d.playtime.max(0.0);
        // 个人最佳：与装备/背包同一条「**无条件覆盖**」语义 ——
        // 老档没有第 18 段 → 读出全 0 → 这里覆盖成"还没记录"，绝不沿用上一槽的纪录。
        self.best_combo = d.best_combo;
        self.best_run_t = if d.best_run_t.is_finite() && d.best_run_t > 0.0 {
            d.best_run_t
        } else {
            0.0
        };
        self.best_kills = d.best_kills;
        self.runs_cleared = d.runs_cleared;
        // 已采矿脉：读档后不许复活（进洞生成实体时会按这张表跳过）
        self.lodes_mined = d.lodes_mined.iter().copied().collect();
        self.lodes.retain(|l| !self.lodes_mined.contains(&l.key));
        // 成就是里程碑：按数量从定义表里重建（保证面板 n/8 与存档一致）
        self.achievements.clear();
        let all = Achievement::all();
        let n = (d.achievements_count as usize).min(all.len());
        for a in all.iter().take(n) {
            self.achievements.push(*a);
        }
        self.log(format!(
            "欢迎回来，{} Lv.{} 武器+{}",
            self.player.name, self.player.level, self.player.weapon_lv
        ));
    }

    // ------------------------------------------------------ 存档槽（账号）

    /// 槽位摘要（给槽位选择界面；空槽返回 None）
    pub fn slot_summary(n: u8) -> Option<crate::save::SlotSummary> {
        crate::save::slot_summary(n)
    }

    /// 三个槽的摘要（空槽为 None）
    pub fn all_slot_summaries() -> [Option<crate::save::SlotSummary>; crate::save::SLOT_COUNT] {
        crate::save::all_slot_summaries()
    }

    /// 当前选中槽（1..=3，持久化在 `xsj_slot_active`）
    pub fn active_slot() -> u8 {
        crate::save::active_slot()
    }

    /// 设置当前选中槽（不发存档；切槽请用 `load_from_slot`，它会先写回当前槽）
    pub fn set_active_slot(n: u8) {
        crate::save::set_active_slot(n);
    }

    /// 删槽（1..=3）
    pub fn delete_slot(n: u8) {
        crate::save::delete_slot(n);
    }

    /// 本实例所在的槽
    pub fn current_slot(&self) -> u8 {
        self.slot
    }

    /// 把当前进度写进指定槽，并把该槽设为当前槽
    pub fn save_to_slot(&mut self, n: u8) -> bool {
        let n = n.clamp(1, crate::save::SLOT_COUNT as u8);
        let d = self.save_snapshot();
        // 第 21 段尾部子字段 `~L`：当前关跟着存档走（老档没有它就是第 1 关）
        crate::save::store_slot_with_level(n, &d, self.level);
        crate::save::set_active_slot(n);
        self.slot = n;
        true
    }

    /// 自动存档（写当前槽；main.rs 每 10 秒调一次即可）
    ///
    /// 闸门：本会话还没载入过任何存档时（`state_from_slot == None`）直接返回。
    /// 此刻 `self.slot` 只是「上次活动槽」的遗留值，内存里却是全新 Lv.1 状态，
    /// 写进去就是把用户档清空（与切槽写回同一个病）。
    pub fn autosave(&mut self) {
        if self.state_from_slot.is_none() {
            return;
        }
        let n = self.slot.clamp(1, crate::save::SLOT_COUNT as u8);
        let d = self.save_snapshot();
        crate::save::store_slot_with_level(n, &d, self.level);
    }

    /// 切槽读档：先把当前状态写回当前槽（仅当它真的来自某个槽）→ 重置世界 → 载入目标槽。
    /// 槽为空返回 false（此时不动 active / slot / 内存状态）。
    pub fn load_from_slot(&mut self, n: u8) -> bool {
        let n = n.clamp(1, crate::save::SLOT_COUNT as u8);
        let prev_slot = self.slot;
        // 只有内存状态真的来自某个槽才允许写回；全新状态写回 = 清空用户档（P0）
        if n != self.slot && self.state_from_slot.is_some() {
            self.save_to_slot(self.slot);
        }
        let Some(d) = crate::save::load_slot(n) else {
            self.log(format!("{n} 号存档是空的"));
            self.slot = prev_slot; // 空槽失败：不切槽，避免后续写盘写错槽
            return false;
        };
        crate::save::set_active_slot(n);
        self.slot = n;
        self.reset_world_state();
        self.apply_save(&d);
        // 当前关不跟 `SaveData` 走（它不是档字段），从第 21 段尾部子字段读回来：
        // 老档/无子字段 → 1。**必须在 `apply_save` 之后**（先把星级装回来，再定关）。
        self.set_level(crate::save::load_slot_level(n));
        self.state_from_slot = Some(n); // 载入成功：从现在起内存状态可安全写盘
        self.save_to_slot(n);
        self.log(format!("已载入 {n} 号存档"));
        true
    }

    /// 在该槽开新档（覆盖），并立刻进入该槽
    pub fn new_game_in_slot(&mut self, n: u8, profile: Profile) {
        let n = n.clamp(1, crate::save::SLOT_COUNT as u8);
        self.slot = n;
        crate::save::set_active_slot(n);
        let sp = self.world.spawn_point();
        let y = self.world.surface_y(sp.x, sp.z);
        let mut p = Player::new(vec3(sp.x, y, sp.z));
        p.name = profile.name_or("勇者");
        p.class = profile.class;
        p.refresh_caps();
        p.hp = p.hp_max;
        p.mp = p.mp_max;
        self.player = p;
        self.playtime = 0.0;
        // 【P0】村庄设施等级是**跨局永久、进存档**的量，`reset_world_state` 故意不碰它
        // （它要保住"读档不丢设施"）。但开新档必须把它清回 0：否则下面 `save_to_slot`
        // 会把**上一槽**的 `[0,0,3,3]` 落进新档 → 新角色一出生就带 3 级祭坛（3 次复活）
        // + 3 级仓库（35 格），白送跨局永久成长（探针实测）。
        // 顺序要紧：清零 + 同步派生量必须在 `save_to_slot` **之前**，且得赶在
        // `reset_world_state`（它末尾 `start_run()` 按祭坛等级发复活次数）之前。
        self.village = Village::new();
        self.sync_village_bonus();
        // 技能树 / 星级 / 商店同理：**新档必须清零**（和上面村庄是同一个坑：
        // 不清就把上一槽的星级、已解锁技能、商店强化落进新档 → 新角色一出生就满配）。
        // 顺序要紧：清零必须在 `save_to_slot` 之前。
        self.skills = skills::Skills::default();
        self.stars = [0; levels::LEVEL_COUNT];
        self.shop = [0; crate::save::SHOP_SLOTS];
        // 镜像同步：新档必须"商店 0 级"当帧就成立（否则 `atk_power()` 还按上一槽算）
        self.sync_shop_bonus();
        self.level = 1;
        self.reset_world_state();
        self.save_to_slot(n);
        self.state_from_slot = Some(n); // 新档就是该槽的状态：此后 autosave 可写
        let (nm, cn) = (self.player.name.clone(), self.player.class.name());
        self.push_text(
            self.player.pos + vec3(0.0, 2.6, 0.0),
            format!("新角色 {nm}"),
            Color::from_rgba(255, 240, 180, 255),
        );
        self.show_banner(format!("{nm} · {cn}"), format!("已写入 {n} 号存档"));
        self.log(format!("{nm}（{cn}）已写入 {n} 号存档"));
    }

    /// 重置世界运行时状态（换槽 / 开新档）：怪、掉落、飘字、粒子、投射物、扩散环、
    /// 宝箱、传送门、NPC、成就、任务里程碑全部清空并重新铺初始内容。
    ///
    /// **故意不碰 `self.player`**（含三件装备）：玩家的状态归存档管，越权清会造出
    /// 「读档读到一半被清空」的窗口。两个调用点各自负责到底——
    /// * [`Game::load_from_slot`]：紧接着 `apply_save`，由它**无条件覆盖**装备（含覆盖成空）；
    /// * [`Game::new_game_in_slot`]：直接 `self.player = Player::new(..)` 整只换新。
    ///
    /// 所以「切槽串号」不靠这里清，靠 `apply_save` 的覆盖语义 + 老档读出空装备来根治。
    pub fn reset_world_state(&mut self) {
        self.monsters.clear();
        self.drops.clear();
        self.texts.clear();
        self.particles.clear();
        self.projectiles.clear();
        self.rings.clear();
        self.chests.clear();
        self.portals.clear();
        self.torches.clear();
        self.flashes.clear();
        self.cave_t = 0.0;
        self.cave_done.clear();
        self.lodes.clear();
        self.lode_caves.clear();
        self.lode_spawned = 0;
        self.lode_marker_t = 0.0;
        self.lodes_mined.clear();
        self.lode_count = 0;
        self.lode_shards = 0;
        self.cave_chests_spawned = 0;
        self.cave_monsters_spawned = 0;
        self.npcs.clear();
        self.achievements.clear();
        self.banner = None;
        self.kills = 0;
        self.quest_kill = 0;
        self.quest_target = 5;
        self.quest_stage = 0;
        self.boss_t = 0.0;
        self.spawn_t = 0.0;
        self.stream_t = 0.0;
        self.day = 0.22;
        self.was_night = false;
        self.next_id = 1;
        // 个人最佳：**跟着槽走**，所以换槽 / 开新档时必须先清成"还没记录"。
        // 这里清、`apply_save` 随后覆盖 = 与装备/背包同一套语义（老档读出 0 就是 0）；
        // 开新档走 `new_game_in_slot` 不清就直接写盘，那会把上一槽的纪录带进新角色。
        self.best_combo = 0;
        self.best_run_t = 0.0;
        self.best_kills = 0;
        self.runs_cleared = 0;
        // 「背包满丢弃」是**上一次拾取/读档**的一次性提示：换槽 / 开新档时清掉，
        // 免得 UI 读到上一局/上一槽留下的旧记录（读档自己会在 `apply_save` 里重新置位）。
        self.last_bag_drop = None;
        // 「本局结束」事件同样清掉：换槽 = 另一份档的结算，不该弹给新档。
        // （注意：死亡路径**不走这里** —— 它是 `end_run_with` 之后直调 `start_run()`，
        //   `start_run` 绝不清这两个字段，否则 C8 又变回隐形结算。）
        self.last_run_end = None;

        let sp = self.world.spawn_point();
        npc::spawn_all(self);
        // 路灯按世界种子重建（reset 后 next_id 归零，火把 seed 也能复现）
        self.spawn_village_lamps();
        for i in 0..3 {
            let a = i as f32 * 2.1;
            let (x, z) = (sp.x + a.cos() * 7.0, sp.z + a.sin() * 7.0);
            if self.world.walkable(x, z) {
                let y = self.world.surface_y(x, z);
                self.chests.push(Chest {
                    pos: vec3(x, y, z),
                    opened: false,
                    anim: 0.0,
                });
            }
        }
        // 守村模式是会话内状态：换槽 / 开新档回正常模式（塔位/村血一并清掉，不进存档）
        self.mode = GameMode::Normal;
        self.siege = siege::Siege::default();
        monster::spawn_initial(self, 18);
        // 换槽 / 开新档 = 新的一局（run 是会话内状态，不进存档）
        self.start_run();
    }

    pub fn monster_count(&self) -> usize {
        self.monsters.iter().filter(|m| m.state != AiState::Dead).count()
    }

    /// 0 = 深夜，1 = 正午
    ///
    /// `DAYLIGHT_FLOOR` 是深夜地板（旧值 0.18 太黑：圈外几乎全黑，怪从黑暗里冒出来
    /// 玩家只觉得"被偷袭"）。抬到 0.27 = "看得见的夜晚"，白天仍是 1.0 —— 昼夜对比没丢。
    pub fn daylight(&self) -> f32 {
        let s = (self.day * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2).sin();
        (DAYLIGHT_FLOOR + (1.0 - DAYLIGHT_FLOOR) * ((s + 1.0) * 0.5)).clamp(0.0, 1.0)
    }

    pub fn is_night(&self) -> bool {
        self.day > 0.72 || self.day < 0.04
    }

    /// UI 的 UiCmd::Respawn 可以直接调这个
    pub fn respawn(&mut self) {
        player::respawn(self);
    }

    pub fn skill_ready(&self) -> bool {
        self.player.skill_cd <= 0.0 && self.player.mp >= self.skill_cost_at(1)
    }

    pub fn skill_cd_frac(&self) -> f32 {
        (self.player.skill_cd / stats::skill_cd_for(1, self.player.class).max(0.01)).clamp(0.0, 1.0)
    }

    /// 普攻冷却比例 0..=1（UI 画普攻扇形用，已含职业攻速加成）
    pub fn attack_cd_frac(&self) -> f32 {
        (self.player.atk_cd / stats::attack_cd_for(self.player.class).max(0.01)).clamp(0.0, 1.0)
    }

    /// 某槽位的实际蓝耗（含职业倍率 + 该槽**已装备技能**的权重，UI 显示用）。
    ///
    /// 与 `player::try_cast` 扣的是同一个函数（`player::skill_cost_for_id`），
    /// 否则 HUD 显示 25 而实际扣 29，玩家会觉得"蓝条吞了"。
    pub fn skill_cost_at(&self, slot: u8) -> f32 {
        player::skill_cost_for_id(self.equipped_id_at(slot), slot.min(4) as usize, self.player.class)
    }

    // ------------------------------------------------------ 内部工具

    pub(crate) fn push_text(&mut self, pos: Vec3, text: String, color: Color) {
        if self.texts.len() >= TEXT_CAP {
            self.texts.remove(0);
        }
        self.texts.push(FloatingText {
            pos,
            text,
            life: 0.95,
            color,
        });
    }

    /// 朝 `target` 的单位方向（**纯函数**，单测可喂）：距离 ≤ `arrive_r` 给 `None`。
    fn steer_to(from: (f32, f32), target: (f32, f32), arrive_r: f32) -> Option<(f32, f32)> {
        let (dx, dz) = (target.0 - from.0, target.1 - from.1);
        let d = (dx * dx + dz * dz).sqrt();
        if !d.is_finite() || d <= arrive_r.max(0.0) {
            return None;
        }
        Some((dx / d, dz / d))
    }

    /// 自动走去 `(x, z)`：返回 `false` = 已经在那儿。
    pub fn auto_walk_to(&mut self, x: f32, z: f32) -> bool {
        if !x.is_finite() || !z.is_finite() {
            return false;
        }
        let from = (self.player.pos.x, self.player.pos.z);
        if Self::steer_to(from, (x, z), AUTO_ARRIVE_R).is_none() {
            return false;
        }
        self.auto_go = Some((x, z, 0.0, 0.0, from));
        self.log(format!("自动前往：({x:.0}, {z:.0})"));
        true
    }

    /// 记一次技能施放（`player::try_cast` 成功时调用一次）。
    pub(crate) fn note_skill_cast(&mut self) {
        let i = (self.skill_cast_n as usize) % self.skill_cast_t.len();
        self.skill_cast_t[i] = self.clock;
        self.skill_cast_n = self.skill_cast_n.wrapping_add(1);
    }

    /// 最近 `window` 秒内施放了几次技能（**纯查询**，不改状态）。
    /// 环形缓冲最多记住 8 次，所以返回值上限是 8 —— 够用，且不会随对局变长而涨内存。
    pub fn recent_skill_casts(&self, window: f32) -> u32 {
        if window <= 0.0 || self.skill_cast_n == 0 {
            return 0;
        }
        let n = (self.skill_cast_n as usize).min(self.skill_cast_t.len());
        self.skill_cast_t[..n]
            .iter()
            .filter(|t| self.clock - **t <= window)
            .count() as u32
    }

    /// 取消自动前往
    pub fn cancel_auto_walk(&mut self) {
        self.auto_go = None;
    }

    pub(crate) fn log(&mut self, msg: impl Into<String>) {
        self.log.push((msg.into(), 6.0));
        let n = self.log.len();
        if n > LOG_CAP {
            self.log.drain(0..n - LOG_CAP);
        }
    }

    pub(crate) fn add_xp(&mut self, amount: f32) {
        // 词条「经验加成」真生效（乘在入账前，不是只显示）
        self.player.xp += amount * (1.0 + self.player.gear_affixes().xp_gain);
        let mut guard = 0;
        while self.player.xp >= self.player.xp_need() && guard < 8 {
            guard += 1;
            let need = self.player.xp_need();
            self.player.xp -= need;
            self.player.level += 1;
            let lv = self.player.level;
            let hp_max = stats::hp_max_for(lv, self.player.class) * (1.0 + self.player.hp_bonus)
                + self.player.gear_hp();
            let mp_max = stats::mp_max_for(lv, self.player.class);
            {
                let p = &mut self.player;
                p.hp_max = hp_max;
                p.mp_max = mp_max;
                // 升级回满要回到**含商店加成**的真实上限（E2）
                p.hp = p.hp_max_eff();
                p.mp = p.mp_max_eff();
            }
            // 随机永久强化（roguelike 风格升级奖励）
            let roll = fastrand::f32();
            let (label, txt) = if roll < 0.30 {
                self.player.atk_bonus += 0.05;
                ("攻击", "攻击 +5%")
            } else if roll < 0.55 {
                self.player.hp_bonus += 0.12;
                let nm = stats::hp_max_for(lv, self.player.class) * (1.0 + self.player.hp_bonus);
                self.player.hp_max = nm;
                // 抽到体质也是"升级回满"，同样要回**含商店加成**的真实上限（E2）
                self.player.hp = self.player.hp_max_eff();
                ("体质", "最大生命 +12%")
            } else if roll < 0.75 {
                self.player.speed_bonus += 0.06;
                ("身法", "移动速度 +6%")
            } else if roll < 0.92 {
                self.player.cd_bonus += 0.08;
                ("魂力", "技能冷却 -8%")
            } else {
                self.player.atk_bonus += 0.10;
                ("觉醒", "攻击 +10%（稀有）")
            };
            let pos = self.player.pos + vec3(0.0, 2.2, 0.0);
            let cls_name = self.player.class.name();
            self.push_text(
                pos,
                format!("升级！Lv.{lv} · {cls_name}"),
                Color::from_rgba(255, 235, 120, 255),
            );
            self.push_text(pos + vec3(0.0, 0.7, 0.0), format!("{}：{}", label, txt), Color::from_rgba(180, 235, 255, 255));
            self.show_banner(format!("升级 Lv.{lv} · {cls_name}"), format!("{}：{}", label, txt));
            fx::ring(
                self,
                self.player.pos + vec3(0.0, 0.4, 0.0),
                Color::from_rgba(255, 220, 120, 255),
                26,
                9.0,
            );
            self.log(format!("升级到 Lv.{lv}，属性提升并回满状态"));
            crate::input::sfx(5);
            crate::input::vibrate(24);
        }
    }
}

// ------------------------------------------------------------------ 工具

/// 64 位整数混合哈希（splitmix64 尾部；确定性，用于路灯布局派生）
#[inline]
pub(crate) fn hash64(mut x: u64) -> u64 {
    x ^= x >> 33;
    x = x.wrapping_mul(0xff51_afd7_ed55_8ccd);
    x ^= x >> 33;
    x = x.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    x ^= x >> 33;
    x
}

/// 压入一次光爆（超过 `FLASH_CAP` 时丢最旧的；`Vec::remove(0)` 在 ≤8 元素上不分配）
#[inline]
fn push_flash(v: &mut Vec<HitFlash>, pos: Vec3, color: Color, strong: bool) {
    if v.len() >= FLASH_CAP {
        v.remove(0);
    }
    v.push(HitFlash {
        pos,
        life: FLASH_LIFE,
        max_life: FLASH_LIFE,
        color,
        strong,
    });
}

/// 去掉 Y 分量
#[inline]
pub(crate) fn flat(v: Vec3) -> Vec3 {
    vec3(v.x, 0.0, v.z)
}

/// XZ 平面距离
#[inline]
pub(crate) fn flat_dist(a: Vec3, b: Vec3) -> f32 {
    let (dx, dz) = (a.x - b.x, a.z - b.z);
    (dx * dx + dz * dz).sqrt()
}

/// 角度归一化到 -PI..PI
#[inline]
pub(crate) fn wrap_pi(mut a: f32) -> f32 {
    const PI: f32 = std::f32::consts::PI;
    const TAU: f32 = std::f32::consts::TAU;
    while a > PI {
        a -= TAU;
    }
    while a < -PI {
        a += TAU;
    }
    a
}

/// 角度最短路径插值
#[inline]
pub(crate) fn lerp_angle(cur: f32, target: f32, t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    cur + wrap_pi(target - cur) * t
}

/// 指数逼近系数（帧率无关）
#[inline]
pub(crate) fn approach_k(rate: f32, dt: f32) -> f32 {
    1.0 - (-rate * dt).exp()
}

#[inline]
pub(crate) fn rnd(a: f32, b: f32) -> f32 {
    a + fastrand::f32() * (b - a)
}

// ------------------------------------------------------------------ 打击感测试

#[cfg(test)]
mod hit_feel_tests {
    use super::*;

    /// 顿帧：0.06s 内 tick_hit_feel 返回 true（update 里就是靠这个布尔跳过玩家/怪物推进），
    /// 期间时间与特效照走（由调用点保证），结束后自动解除。屏抖 0.25s 线性衰减到 0。
    #[test]
    fn hit_stop_window_and_shake_decay() {
        let mut g = Game::new(0x5EED_2026);
        assert_eq!(g.hit_stop(), 0.0, "初始不该在顿帧");
        assert_eq!(g.shake_k(), 0.0);

        g.hit_feel(false); // 普攻
        assert!((g.hit_stop() - HIT_STOP).abs() < 1e-6, "顿帧应为 0.06s");
        assert!((g.shake_k() - 0.35).abs() < 1e-6, "普攻屏抖 0.35");
        assert_eq!(g.hit_stop_count(), 1);

        // 顿帧覆盖 4 帧（0.064s ≥ 0.06s），第 5 帧起解冻
        for i in 0..4 {
            assert!(g.tick_hit_feel(0.016), "第 {} 帧应处于顿帧", i + 1);
        }
        assert_eq!(g.hit_stop(), 0.0, "剩余秒数已归零");
        assert!(!g.tick_hit_feel(0.016), "第 5 帧应解冻");

        // 屏抖：0.35 → 0 需要 0.0875s ≈ 6 帧，10 帧后必然归零
        for _ in 0..10 {
            g.tick_hit_feel(0.016);
        }
        assert_eq!(g.shake_k(), 0.0, "屏抖应衰减到 0");

        // 连击重叠只刷新时长，不叠加成长停顿，也不重复计数
        g.hit_feel(true);
        for _ in 0..2 {
            g.tick_hit_feel(0.016);
        }
        let cnt = g.hit_stop_count();
        g.hit_feel(false); // 顿帧未结束时再来一次
        assert!(g.hit_stop() <= HIT_STOP + 1e-6, "顿帧不能被叠加超过 0.06s");
        assert_eq!(g.hit_stop_count(), cnt, "重叠期间不重复计数");
    }

    /// 受击闪白 1 → 0（0.12s）、暴击屏抖 0.8、暴击/顿帧计数只增
    #[test]
    fn flash_and_crit_shake() {
        let mut g = Game::new(0x5EED_2026);
        let pp = g.player.pos;
        monster::spawn_near(&mut g, pp, 2.0, 3.0);
        let idx = g.monsters.len() - 1;
        g.monsters[idx].hp = 9999.0;
        g.monsters[idx].hp_max = 9999.0;

        combat::damage_monster(&mut g, idx, 10.0, true, pp);
        assert_eq!(g.monsters[idx].flash, 1.0, "命中当帧闪白满值");
        assert!((g.shake_k() - 0.8).abs() < 1e-6, "暴击屏抖 0.8");
        assert_eq!(g.crit_count(), 1);
        assert_eq!(g.hit_stop_count(), 1);

        // 0.12s（8 帧）内衰减到 0，且顿帧期间也在衰减（闪白不能被冻住）
        for _ in 0..8 {
            g.tick_hit_feel(0.016);
        }
        assert_eq!(g.monsters[idx].flash, 0.0, "0.12s 内闪白应衰减到 0");

        // 非暴击：屏抖 0.35，暴击计数不增
        for _ in 0..20 {
            g.tick_hit_feel(0.016);
        }
        assert_eq!(g.shake_k(), 0.0);
        combat::damage_monster(&mut g, idx, 10.0, false, pp);
        assert!((g.shake_k() - 0.35).abs() < 1e-6, "普攻屏抖 0.35");
        assert_eq!(g.crit_count(), 1, "非暴击不该加暴击计数");
    }

    /// BOSS 阶段转换：最大屏抖 1.0
    #[test]
    fn boss_phase_shake() {
        let mut g = Game::new(0x5EED_2026);
        g.boss_shake();
        assert!((g.shake_k() - 1.0).abs() < 1e-6);
        for _ in 0..16 {
            g.tick_hit_feel(0.016); // 0.256s
        }
        assert_eq!(g.shake_k(), 0.0, "1.0 恰好 0.25s 衰减完");
    }
}

// ------------------------------------------------------------------ 存档解析

/// 从角色存档 JSON（`{"name":"勇者","cls":0,...}`）里取职业。
/// 手动解析，和 main.rs 的 `jnum` 保持一致，不引入额外依赖。
pub fn parse_class_json(json: Option<String>) -> Class {
    let Some(j) = json else {
        return Class::default();
    };
    let pat = "\"cls\":";
    if let Some(i) = j.find(pat) {
        let rest = &j[i + pat.len()..];
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(n) = digits.parse::<u32>() {
            return Class::from_index(n);
        }
    }
    Class::default()
}

/// 从角色存档 JSON 里取 `name`（最长 12 字，空则 None）
pub fn parse_name_json(j: &str) -> Option<String> {
    let pat = "\"name\":\"";
    let i = j.find(pat)?;
    let rest = &j[i + pat.len()..];
    let end = rest.find('"')?;
    let s = rest[..end].trim();
    if s.is_empty() {
        None
    } else {
        Some(s.chars().take(12).collect())
    }
}

// ------------------------------------------------------------------ 装备词条测试

#[cfg(test)]
mod affix_tests {
    use super::*;

    fn item(kind: ItemKind, q: u8) -> Item {
        Item {
            kind,
            quality: q,
            power: 6.0,
            name: "测试".to_string(),
            affixes: Affix::roll(q),
        }
    }

    /// ① 词条条数随品质：普通 1 / 稀有 2 / 传说 3，且同一件不出重复词条
    #[test]
    fn affix_count_by_quality() {
        for q in 0..=2u8 {
            for _ in 0..40 {
                let it = item(ItemKind::Weapon, q);
                let n = it.affixes.iter().flatten().count();
                assert_eq!(n, quality_affix_count(q), "品质 {q} 应滚 {} 条词条，实得 {n}", quality_affix_count(q));
                // 不重复
                let ks: Vec<AffixKind> = it.affixes.iter().flatten().map(|a| a.kind).collect();
                for i in 0..ks.len() {
                    for j in i + 1..ks.len() {
                        assert_ne!(ks[i], ks[j], "同一件装备不该出重复词条");
                    }
                }
                // 数值随品质放大：传说均值 > 普通均值
                let sum: f32 = it.affixes.iter().flatten().map(|a| a.value).sum();
                assert!(sum > 0.0, "词条数值必须为正");
            }
        }
        // 品质缩放：传说单条 = 普通单条 × 2.67（1.6/0.6）
        assert!((quality_scale(2) / quality_scale(0) - 1.6 / 0.6).abs() < 1e-5);
    }

    /// ② 词条真的加到属性上（攻击/生命/暴击/暴伤/移速/冷缩/击杀回血/对 BOSS 伤害）
    #[test]
    fn affix_really_affects_stats() {
        let mut g = Game::new(0x5EED_2026);
        let base_atk = g.player.atk_power();
        let base_hp = g.player.hp_max;
        let base_crit = g.player.crit_chance(0.10);
        let base_crit_dmg = g.player.crit_dmg();

        // 造一件"全词条"传说装备：手工塞 3 条保证覆盖攻击+暴击
        let mut w = item(ItemKind::Weapon, 2);
        w.affixes = [
            Some(Affix { kind: AffixKind::Atk, value: 40.0 }),
            Some(Affix { kind: AffixKind::Crit, value: 0.05 }),
            Some(Affix { kind: AffixKind::CritDmg, value: 0.50 }),
        ];
        g.player.acquire_item(w);

        assert!(g.player.atk_power() > base_atk + 30.0, "攻击词条必须加进 atk_power（{base_atk} → {}）", g.player.atk_power());
        assert!((g.player.crit_chance(0.10) - base_crit).abs() > 0.04, "暴击率词条必须进 crit_chance");
        assert!(g.player.crit_dmg() > base_crit_dmg * 1.4, "暴伤词条必须进 crit_dmg");

        // 护甲：生命词条 → hp_max
        let mut a = item(ItemKind::Armor, 2);
        a.affixes = [
            Some(Affix { kind: AffixKind::Hp, value: 60.0 }),
            Some(Affix { kind: AffixKind::Speed, value: 0.08 }),
            Some(Affix { kind: AffixKind::Cd, value: 0.10 }),
        ];
        g.player.acquire_item(a);
        assert!(g.player.hp_max > base_hp + 50.0, "生命词条必须进 hp_max（{base_hp} → {}）", g.player.hp_max);
        assert!(g.player.hp <= g.player.hp_max, "穿戴后不能 hp > hp_max");
        let sum = g.gear_affixes();
        assert!(sum.speed > 0.05 && sum.cd > 0.05, "移速/冷缩词条必须进汇总");

        // 技能冷却真的变短
        let plain_cd = stats::skill_cd_for(1, g.player.class) * (1.0 - g.player.cd_bonus).max(0.35);
        assert!(g.player.skill_cd_len(1) < plain_cd, "冷缩词条必须缩短技能冷却");

        // 击杀回血 / 对 BOSS 伤害
        let mut t = item(ItemKind::Trinket, 2);
        t.affixes = [
            Some(Affix { kind: AffixKind::KillHeal, value: 5.0 }),
            Some(Affix { kind: AffixKind::BossDmg, value: 0.20 }),
            None,
        ];
        g.player.acquire_item(t);
        let sum = g.gear_affixes();
        assert!((sum.kill_heal - 5.0).abs() < 1e-4, "击杀回血必须进汇总");
        assert!((sum.boss_dmg - 0.20).abs() < 1e-4, "对 BOSS 伤害必须进汇总");

        // 汇总文案（UI 直接用）
        let text = g.gear_affix_text();
        assert!(text.contains("攻击") || text.contains("暴击"), "汇总文案应含词条：{text}");

        // 探针 API 形状
        let (atk, crit, spd, cdr) = g.gear_affix_summary();
        assert!(atk > 30.0 && crit >= 0.05 && spd > 0.05 && cdr > 0.05);
    }
}

// ------------------------------------------------------------------ 六态 AI 探针测试
//
// 数字必须可复现：这里不依赖 stdout / 环境变量，直接把 `ai_probe_step` 当纯累加器喂
// 固定步长，所以断言的是**精确值**（这也是 600 帧长跑"同命令两次一致"的机器证明）。

#[cfg(test)]
mod ai_probe_tests {
    use super::*;
    use macroquad::prelude::vec3;

    /// 造 n 只贴着玩家的怪（位置/状态由调用方覆盖）
    fn mobs_near(g: &mut Game, n: usize) -> Vec<u32> {
        let pp = g.player.pos;
        g.monsters.clear();
        monster::spawn_at(g, pp + vec3(3.0, 0.0, 0.0), n);
        assert_eq!(g.monsters.len(), n, "应该刷出 {n} 只怪");
        for (i, m) in g.monsters.iter_mut().enumerate() {
            m.pos = pp + vec3(3.0 + i as f32, 0.0, 0.0);
            m.state = AiState::Idle;
            m.atk_wind = 0.0;
        }
        g.monsters.iter().map(|m| m.id).collect()
    }

    /// 六态分布：每个状态每帧给每只怪记 1 帧（130 帧 × 3 只 = 390 怪物·帧）
    #[test]
    fn ai_probe_frame_distribution() {
        let mut g = Game::new(0x5EED_2026);
        mobs_near(&mut g, 3);
        let st = [AiState::Idle, AiState::Chase, AiState::Attack];
        for (i, m) in g.monsters.iter_mut().enumerate() {
            m.state = st[i];
        }
        for _ in 0..130 {
            assert!(g.ai_probe_step(1.0 / 60.0).is_empty(), "2.17s 内不该有卡态告警");
        }
        let (f, a, stuck) = g.ai_probe_summary();
        assert_eq!(f, 130, "采样帧数");
        assert_eq!((a[0], a[2], a[3]), (130, 130, 130), "idle/chase/attack 各 130 怪物·帧");
        assert_eq!((a[1], a[4], a[5]), (0, 0, 0), "alert/flee/dead 为 0");
        assert_eq!(a.iter().sum::<u32>(), 390);
        assert_eq!(stuck, 0);
    }

    /// 卡态：同一状态连续 5s 无位移/攻击 → 只告警一次，阈值落在 5.0~5.2s
    #[test]
    fn ai_probe_stuck_fires_once_after_5s() {
        let mut g = Game::new(0x5EED_2026);
        mobs_near(&mut g, 1);
        g.monsters[0].state = AiState::Chase;
        let mut warns = 0;
        let mut at = 0.0f32;
        for _ in 0..600 {
            // 10s：怪物一动不动
            for (_, s, secs) in g.ai_probe_step(1.0 / 60.0) {
                assert_eq!(s, AiState::Chase);
                warns += 1;
                at = secs;
            }
        }
        assert_eq!(warns, 1, "同一段卡态只许告警一次（不刷屏）");
        assert!(at > AI_STUCK_SECS && at < AI_STUCK_SECS + 0.2, "阈值应在 5s 后第一帧触发，实得 {at:.3}s");
        assert_eq!(g.ai_probe_summary().2, 1);
    }

    /// 不算卡态的三类：有位移 / 有攻击抬手 / 尸体 / LOD 之外
    #[test]
    fn ai_probe_ignores_active_dead_and_far() {
        let mut g = Game::new(0x5EED_2026);
        let ids = mobs_near(&mut g, 3);
        let pp = g.player.pos;
        g.monsters[0].state = AiState::Chase; // 每帧位移 0.05 格 → 不算卡
        g.monsters[1].state = AiState::Dead; // 尸体：等 dead_t 消失，不算卡
        g.monsters[2].state = AiState::Idle; // 远处（LOD 外，AI 本来就不更新）
        g.monsters[2].pos = pp + vec3(200.0, 0.0, 0.0);
        let mut warns = 0;
        for _ in 0..600 {
            g.monsters[0].pos.x += 0.05;
            g.monsters[1].pos.x = g.monsters[1].pos.x; // 尸体完全静止
            warns += g.ai_probe_step(1.0 / 60.0).len();
        }
        assert_eq!(warns, 0, "位移/尸体/LOD 外都不该报卡态（id={ids:?}）");
        assert_eq!(g.ai_probe_summary().2, 0);
    }

    /// 抬手（atk_wind>0）算"有攻击事件"：攻击状态的怪不会被误判卡住
    #[test]
    fn ai_probe_attack_wind_is_activity() {
        let mut g = Game::new(0x5EED_2026);
        mobs_near(&mut g, 1);
        g.monsters[0].state = AiState::Attack;
        let mut warns = 0;
        for _ in 0..600 {
            g.monsters[0].atk_wind = 0.3; // 原地抬手，不位移
            warns += g.ai_probe_step(1.0 / 60.0).len();
        }
        assert_eq!(warns, 0, "抬手属于攻击事件，不该报卡态");
    }

    /// 换状态会重置卡态计时：4s 静止 + 切状态 + 4s 静止 → 仍不告警
    #[test]
    fn ai_probe_state_change_resets_still_timer() {
        let mut g = Game::new(0x5EED_2026);
        mobs_near(&mut g, 1);
        g.monsters[0].state = AiState::Chase;
        let mut warns = 0;
        for _ in 0..240 {
            warns += g.ai_probe_step(1.0 / 60.0).len(); // 4s
        }
        g.monsters[0].state = AiState::Flee;
        for _ in 0..240 {
            warns += g.ai_probe_step(1.0 / 60.0).len(); // 又 4s
        }
        assert_eq!(warns, 0, "换状态后重新计时，两段各 4s 都不该告警");
    }
}

// ------------------------------------------------------------------ 存档槽安全测试（P0）

// 病灶：`Game::new()` 是**全新 Lv.1 状态**（不读档），而 `self.slot` 初值是上次活动槽。
// 旧代码在 `load_from_slot` 里无条件 `save_to_slot(self.slot)` 写回，
// 于是「上次玩 slot1 → 这次选 slot2」会把 slot1 覆盖成 Lv.1 新档（用户档永久丢失）。
// `autosave()`（main.rs 每 10 秒调用）是同病的第二个入口。
#[cfg(test)]
mod save_slot_tests {
    use super::*;
    use crate::save;

    /// 测试会改 thread-local 存档缓冲区：先备份 3 槽 + active，结束（含 panic）后还原，
    /// 绝不污染真实槽位。
    struct SlotBackup {
        slots: [Option<save::SaveData>; save::SLOT_COUNT],
        active: u8,
    }

    impl SlotBackup {
        fn take() -> Self {
            let mut slots: [Option<save::SaveData>; save::SLOT_COUNT] = Default::default();
            for (i, s) in slots.iter_mut().enumerate() {
                *s = save::load_slot(i as u8 + 1);
            }
            Self { slots, active: save::active_slot() }
        }
    }

    impl std::ops::Drop for SlotBackup {
        fn drop(&mut self) {
            for (i, s) in self.slots.iter().enumerate() {
                let n = i as u8 + 1;
                match s {
                    Some(d) => save::store_slot(n, d),
                    None => save::delete_slot(n),
                }
            }
            save::set_active_slot(self.active);
        }
    }

    /// 一个有内容的档（Lv.9 / 999 金 / 44 魂晶 / 武器+3 / 77 杀）
    fn rich_save(name: &str) -> save::SaveData {
        save::SaveData {
            name: name.to_string(),
            class: 2,
            level: 9,
            xp: 123.5,
            gold: 999,
            shards: 44,
            weapon_lv: 3,
            gear_lv: 2,
            kills: 77,
            achievements_count: 4,
            playtime: 600.0,
            updated_at: 601.0,
            lodes_mined: vec![(1, 2, 3), (-9, 8, 7)],
            eq_weapon: None,
            eq_armor: None,
            eq_trinket: None,
            bag: Vec::new(),
            // 有内容的档也带上个人最佳（让"读档不丢最佳"这条在整档比对里被覆盖到）
            best_combo: 14,
            best_run_t: 480.5,
            best_kills: 58,
            runs_cleared: 3,
            // 有内容的档也带上村庄等级（让"读档不丢设施"这条在整档比对里被覆盖到）
            village_levels: [2, 0, 1, 0],
            // 亡灵杀手批：技能树 / 星级 / 商店也带上（让"读档不丢这三样"覆盖到）
            skills: {
                let mut s = crate::game::skills::Skills::default();
                s.unlocked_mask |= 1 << (5 - 1);
                s.equipped = [5, 2, 3, 4];
                s
            },
            stars: [3, 1, 0, 0, 0, 0, 0, 0],
            shop: [1, 2, 0, 0],
        }
    }

    /// 整档逐字段比对（SaveData 的 Debug 覆盖全部字段，含 lodes_mined 顺序）
    fn dbg(d: &save::SaveData) -> String {
        format!("{d:?}")
    }

    /// 复现线上事故：上次玩 slot1 → 这次选 slot2（空槽）→ slot1 必须原封不动。
    /// 改之前这条必然失败（slot1 被写成 Lv.1 新档）。
    #[test]
    fn switch_slot_does_not_overwrite_previous_slot_on_fresh_start() {
        let _bak = SlotBackup::take();
        save::clear_all();
        save::store_slot(1, &rich_save("老角色"));
        save::set_active_slot(1); // 上次活动槽 = 1
        let before = dbg(&save::load_slot(1).expect("slot1 应先有档"));

        // 模拟 App::new()：全新 Game，未载入任何存档
        let mut g = Game::new(0x5EED_2026);
        assert_eq!(g.current_slot(), 1, "初值应是上次活动槽");
        assert_eq!(g.player.level, 1, "Game::new 是全新 Lv.1 状态");

        // 选另一个角色（2 号槽是空的）
        let ok = g.load_from_slot(2);
        assert!(!ok, "空槽读档应返回 false");

        let after = dbg(&save::load_slot(1).expect("slot1 被清空了（P0 复发）"));
        assert_eq!(before, after, "切槽不得把未载入的全新状态写回原槽");
        // 空槽失败后不动 active，避免后续写盘写错槽
        assert_eq!(save::active_slot(), 1, "空槽读档失败不该改 active");
        assert_eq!(g.current_slot(), 1, "空槽读档失败不该改 self.slot");
    }

    /// ② 个人最佳必须真的被 **10 秒自动存档**带下去（不是只活在内存里）
    ///
    /// 链路：`commit_best_records`（run.rs）→ `Game.best_*` → `save_snapshot()` →
    /// `store_slot` → blob 第 18 段。这条测的就是后三跳。
    #[test]
    fn best_records_ride_the_autosave() {
        let _bak = SlotBackup::take();
        save::clear_all();
        let mut d = rich_save("老角色");
        // 老档（有内容但第 18 段全 0）→ 载入后历史最佳为空
        d.best_combo = 0;
        d.best_run_t = 0.0;
        d.best_kills = 0;
        d.runs_cleared = 0;
        save::store_slot(1, &d);
        save::set_active_slot(1);

        let mut g = Game::new(0x5EED_2026);
        assert!(g.load_from_slot(1), "1 号槽有档");
        assert_eq!((g.best_combo, g.best_kills, g.runs_cleared), (0, 0, 0), "老档没有纪录");

        // 打出一局成绩并结算（走真实收尾路径）
        g.combo_max = 17;
        g.run.kills = 63;
        g.run_t = 421.5;
        g.run.boss_down = true;
        g.end_run();
        g.autosave(); // main.rs 每 10s 调一次

        let back = save::load_slot(1).expect("档还在");
        assert_eq!(back.best_combo, 17, "最高连杀必须落进第 18 段");
        assert_eq!(back.best_run_t, 421.5, "最短通关用时必须落进第 18 段");
        assert_eq!(back.best_kills, 63, "最高击杀必须落进第 18 段");
        assert_eq!(back.runs_cleared, 1, "通关次数必须落进第 18 段");
        // 再载回来：内存侧也是这几项（不是只写不读）
        assert!(g.load_from_slot(1));
        assert_eq!(
            (g.best_combo, g.best_run_t, g.best_kills, g.runs_cleared),
            (17, 421.5, 63, 1),
            "读档必须把个人最佳带回来"
        );
    }

    /// 第二个入口：未载入态直接 autosave() 必须是 no-op。
    /// 载入成功之后 autosave 才允许落盘。
    #[test]
    fn autosave_is_noop_before_first_load() {
        let _bak = SlotBackup::take();
        save::clear_all();
        save::store_slot(1, &rich_save("老角色"));
        save::set_active_slot(1);
        let before = dbg(&save::load_slot(1).expect("slot1 应先有档"));

        let mut g = Game::new(0x5EED_2026);
        g.autosave(); // 启动后第一次自动存档（main.rs 每 10s 一调）
        let after = dbg(&save::load_slot(1).expect("slot1 被清空了（P0 复发）"));
        assert_eq!(before, after, "未载入前的 autosave 不许落盘");

        // 正常载入后，autosave 必须照常工作
        assert!(g.load_from_slot(1), "1 号槽有档，应载入成功");
        assert_eq!(g.player.level, 9, "应真的读到了 slot1 的档");
        g.player.gold = 1234;
        g.autosave();
        assert_eq!(save::load_slot(1).map(|d| d.gold), Some(1234), "载入后 autosave 应生效");
    }

    /// 开新档（选新角色）后：新槽写新档，旧槽不许被动。
    #[test]
    fn new_game_in_slot_keeps_other_slots() {
        let _bak = SlotBackup::take();
        save::clear_all();
        save::store_slot(1, &rich_save("老角色"));
        save::set_active_slot(1);
        let before = dbg(&save::load_slot(1).expect("slot1 应先有档"));

        let mut g = Game::new(0x5EED_2026);
        let mut prof = Profile::default();
        prof.name = "新角色".to_string();
        prof.class = Class::Mage;
        g.new_game_in_slot(2, prof);

        assert_eq!(dbg(&save::load_slot(1).expect("slot1 被清空")), before, "旧槽不许被覆盖");
        let slot2 = save::load_slot(2).expect("2 号槽应已写入");
        assert_eq!(slot2.name, "新角色");
        assert_eq!(slot2.level, 1);
        // 开新档后 autosave 对 2 号槽生效
        g.player.gold = 55;
        g.autosave();
        assert_eq!(save::load_slot(2).map(|d| d.gold), Some(55));
        assert_eq!(dbg(&save::load_slot(1).expect("slot1 被清空")), before);
    }

    // ---------------------------------------------------------- 村庄设施跨槽（P0）

    /// 【P0】跨槽设施串档：在 1 号槽把村庄升满 → **同一槽**开新档 → 新角色必须是 0 级设施、
    /// 20 格背包、0 次复活；落盘的那份新档读回来也不许变回 3 级。
    ///
    /// 改之前这条必然失败：`new_game_in_slot` 不重置 `self.village`、`reset_world_state`
    /// 也不碰它，于是紧接着 `save_to_slot` 把**旧槽**的 `[3,3,3,3]` 落进新档 →
    /// 新角色一出生就有 3 级祭坛（3 次复活）+ 3 级仓库（35 格）＝白送跨局永久成长。
    #[test]
    fn new_game_in_slot_resets_village_levels() {
        let _bak = SlotBackup::take();
        save::clear_all();
        let mut g = Game::new(0x5EED_2026);
        let mut prof = Profile::default();
        prof.name = "老角色".to_string();
        g.new_game_in_slot(1, prof);
        // 老玩家：四个设施全升满（绕过扣钱，直接设等级 + 同步派生量 + 重发复活）
        for f in crate::game::Facility::ALL {
            g.village.set_level(f, crate::game::village::MAX_LEVEL);
        }
        g.sync_village_bonus();
        g.start_run();
        g.save_to_slot(1);
        assert_eq!(
            save::load_slot(1).expect("1 号槽应有档").village_levels,
            [3, 3, 3, 3],
            "前置：升满的设施应先落进 1 号槽"
        );
        assert_eq!(g.bag_cap(), 35, "前置：仓库 3 级 → 35 格");
        assert_eq!(g.revives_left(), 3, "前置：祭坛 3 级 → 本局 3 次复活");

        // 同一槽开新档（选新角色）
        let mut prof2 = Profile::default();
        prof2.name = "新角色".to_string();
        prof2.class = Class::Mage;
        g.new_game_in_slot(1, prof2);

        assert_eq!(
            g.village.levels(),
            [0u8; 4],
            "开新档必须把村庄设施等级清零，不许继承上一槽/上一局的等级"
        );
        assert_eq!(g.bag_cap(), BAG_CAP, "新角色背包容量必须回到 20");
        assert_eq!(g.bag_cap(), 20);
        assert_eq!(g.revives_left(), 0, "新角色不许白送祭坛复活次数");
        assert_eq!(
            save::load_slot(1).expect("1 号槽应有档").village_levels,
            [0u8; 4],
            "落盘的新档不许把旧槽的设施等级带下去"
        );

        // 再从该槽 load 回来也不能是 3 级（读档不能把白送的成长捞回来）
        let mut g2 = Game::new(0x5EED_2026);
        assert!(g2.load_from_slot(1), "1 号槽应能载入");
        assert_eq!(g2.village.levels(), [0u8; 4], "读回新档不该有设施等级");
        assert_eq!(g2.bag_cap(), 20, "读回新档背包容量应为 20");
        assert_eq!(g2.revives_left(), 0, "读回新档不该有复活次数");
    }

    ///  ***B 批（亡灵杀手：关卡 + 存档接线）***
    /// 开新档必须把**技能树 / 星级 / 商店**清零（今晚踩过的同一个坑：新档继承旧槽）；
    /// 且从该槽读回来也不许把旧槽的这三样捞回来。落盘那一份同样要是默认值。
    #[test]
    fn new_game_in_slot_clears_stars_and_skills() {
        let _bak = SlotBackup::take();
        save::clear_all();
        let mut g = Game::new(0x5EED_2026);
        let mut prof = Profile::default();
        prof.name = "老角色".to_string();
        g.new_game_in_slot(1, prof);
        // 老玩家：解锁 id 5/7/9、装到槽 1、通关 3 关拿 6 星、商店升 2 项
        g.skills.unlocked_mask |= 1 << (5 - 1) | 1 << (7 - 1) | 1 << (9 - 1);
        g.skills.equipped = [5, 2, 7, 4];
        g.set_level_stars(1, 3);
        g.set_level_stars(2, 2);
        g.set_level_stars(3, 1);
        g.shop = [2, 1, 0, 0];
        g.start_run();
        g.save_to_slot(1);
        let disk = save::load_slot(1).expect("1 号槽应有档");
        assert_eq!(disk.stars, [3, 2, 1, 0, 0, 0, 0, 0], "前置：星级应先落进 1 号槽");
        assert_eq!(disk.shop, [2, 1, 0, 0], "前置：商店应先落进 1 号槽");
        assert!(disk.skills.is_unlocked(9), "前置：解锁位图应先落进 1 号槽");
        assert_eq!(g.total_stars(), 6);
        assert_eq!(g.unlocked_level(), 4, "前置：1~3 关有星 → 第 4 关已开");

        // 同一槽开新档（选新角色）
        let mut prof2 = Profile::default();
        prof2.name = "新角色".to_string();
        prof2.class = Class::Mage;
        g.new_game_in_slot(1, prof2);

        assert_eq!(g.stars, [0u8; 8], "开新档必须把 8 关星级清零");
        assert_eq!(g.shop, [0u8; crate::save::SHOP_SLOTS], "开新档必须把商店清零");
        assert_eq!(
            g.skills,
            skills::Skills::default(),
            "开新档必须把技能树退回默认（4 个老技能）"
        );
        assert_eq!(g.total_stars(), 0, "新角色 0 星");
        assert_eq!(g.unlocked_level(), 1, "新角色只能进第 1 关");
        let now = save::load_slot(1).expect("1 号槽应有档");
        assert_eq!(now.stars, [0u8; 8], "落盘的新档不许把旧槽星级带下去");
        assert_eq!(now.shop, [0u8; crate::save::SHOP_SLOTS], "落盘的新档不许带商店");
        assert_eq!(now.skills, skills::Skills::default(), "落盘的新档技能树要默认");

        // 再从该槽 load 回来也不能把这三样捞回来
        let mut g2 = Game::new(0x5EED_2026);
        assert!(g2.load_from_slot(1), "1 号槽应能载入");
        assert_eq!(g2.stars, [0u8; 8], "读回新档不该有星级");
        assert_eq!(g2.shop, [0u8; crate::save::SHOP_SLOTS], "读回新档不该有商店强化");
        assert_eq!(g2.skills, skills::Skills::default(), "读回新档技能树要默认");
    }

    /// **首通奖励魂晶**（用户 2026-12-10 定的口径：首通 150~800、重复不变）。
    ///
    /// 两条硬约束：①第一次通关发、第二次一分不发（客户端不许靠重打刷首通）
    /// ②`first_clear_shards_got` 是横幅读的字段，非首通时必须清零，否则结算面板会
    /// 挂着上一局的数字（"横幅说 +N 就必须真发 N"那条规矩的反向）。
    #[test]
    fn first_clear_award_pays_exactly_once() {
        let mut g = Game::new(0x5EED_2026);
        g.stars = [0u8; levels::LEVEL_COUNT];
        let before = g.player.shards;
        assert_eq!(g.record_level_result(1, true, 1.0, 10.0), 3, "首通满血飞快 = 3 星");
        let bonus = levels::first_clear_shards(1);
        assert!(bonus >= 150, "第 1 关首通奖励应 ≥150");
        assert_eq!(g.player.shards, before + bonus, "首通必须真发 {bonus} 魂晶");
        assert_eq!(g.first_clear_shards_got, bonus, "横幅字段应等于实发数");

        // 第二次通关（哪怕打得更好）：一分不发，字段归零
        let mid = g.player.shards;
        assert_eq!(g.record_level_result(1, true, 1.0, 10.0), 3);
        assert_eq!(g.player.shards, mid, "重复通关不许再发首通奖励");
        assert_eq!(g.first_clear_shards_got, 0, "非首通的横幅字段必须清零");

        // 没通关（0 星）也不许发
        let j = g.player.shards;
        assert_eq!(g.record_level_result(2, false, 1.0, 10.0), 0);
        assert_eq!(g.player.shards, j, "没通关不许发首通奖励");
        assert_eq!(g.first_clear_shards_got, 0);

        // 另一关的首通照发（按关卡表各自一份）
        let k0 = g.player.shards;
        g.record_level_result(2, true, 1.0, 10.0);
        assert_eq!(g.player.shards, k0 + levels::first_clear_shards(2), "第 2 关首通按自己的价发");
    }

    /// 首通奖励的经济账（文档化断言）：8 关首通合计应把"打通一轮"从 ~600 拉到 ~3.9k
    #[test]
    fn first_clear_awards_total_keeps_economy_sane() {
        let total: u32 = (1..=levels::LEVEL_COUNT as u8)
            .map(levels::first_clear_shards)
            .sum();
        assert_eq!(total, 3270, "8 关首通奖励合计变了 → 请同步更新 TODO 的经济账");
        // 与实测一关掉落（kills×14% + 1，首轮约 525）相加后，要能摸到商店满级的一半
        assert!(total + 525 > 4050 / 2, "首通奖励没让经济账改善");
    }

    /// ***B 批*** 星级记账：取 max、不降级；越界关卡不许 panic；探针行格式钉死。
    #[test]
    fn set_level_stars_never_downgrades_and_probe_line_is_stable() {
        let mut g = Game::new(0x5EED_2026);
        assert_eq!(g.set_level_stars(1, 3), 3);
        assert_eq!(g.set_level_stars(1, 1), 3, "打得差也不许把 3 星降成 1 星");
        assert_eq!(g.set_level_stars(1, 9), 3, "脏星级夹到 3");
        assert_eq!(g.set_level_stars(0, 3), 0, "0 关不存在 → 0，不许 panic");
        assert_eq!(g.set_level_stars(9, 3), 0, "第 9 关不存在 → 0，不许 panic");
        // 解锁链：1 星第 1 关 → 第 2 关开
        assert_eq!(g.unlocked_level(), 2);
        assert_eq!(g.current_level().id, 2, "当前关 = 最高可玩关");
        assert_eq!(g.current_level().name, "黄沙荒径");
        assert_eq!(g.cleared_levels(), 1);
        // 结算入口：没通关 0 星且不写档；满血 + 达标时间 = 3 星
        assert_eq!(g.record_level_result(2, false, 1.0, 10.0), 0);
        assert_eq!(g.stars[1], 0, "没通关不许写星级");
        assert_eq!(g.record_level_result(2, true, 1.0, 90.0), 3, "满血 + 飞快 = 3 星");
        assert_eq!(g.stars[1], 3);
        assert_eq!(g.total_stars(), 6);
        // 探针行（`XSJ_LEVEL_PROBE=1` 打的就是这一条）
        g.skills.unlocked_mask |= 1 << (5 - 1);
        let line = g.level_probe_line();
        assert_eq!(
            line,
            "[level] cur=1 next=3 stars=33000000 skills=5/12 shop=0,0,0,0 kills=[47,60,73] par=90",
            "探针行格式与列义不许漂（B2：cur/星级明细/kills/par）"
        );
        assert!(line.starts_with("[level] "), "探针前缀");
        println!("{line}");
    }

    // ---------------------------------------------------------- 装备跨槽（串号 / 丢档）

    /// 造一件带词条的装备
    fn gear(kind: ItemKind, quality: u8, power: f32, name: &str, af: &[(AffixKind, f32)]) -> Item {
        let mut affixes = [None; MAX_AFFIX];
        for (i, (k, v)) in af.iter().take(MAX_AFFIX).enumerate() {
            affixes[i] = Some(Affix { kind: *k, value: *v });
        }
        Item {
            kind,
            quality,
            power,
            name: name.to_string(),
            affixes,
        }
    }

    /// 槽1 建一套装备并存盘 → 切槽2（真档）→ 身上必须为空 → 切回槽1 → 三件原样恢复。
    ///
    /// 改动前实测（同一脚本跑旧逻辑）：
    /// * 存盘后 `slot1.eq_weapon = None`，重开后等级 9 还在、**装备没了** → 战利品蒸发；
    /// * `load_from_slot(2)` 之后身上仍挂着槽1 的「玄铁剑」→ **串号成立**。
    /// 这条测试就是那两个症状的回归锁。
    #[test]
    fn switching_slot_does_not_carry_equipment() {
        let _bak = SlotBackup::take();
        save::clear_all();
        // 两个槽都得是**真档**：空槽会走「读档失败不切槽」分支，测不出串号
        save::store_slot(1, &rich_save("槽一"));
        save::store_slot(2, &rich_save("槽二"));
        save::set_active_slot(1);

        // 槽位 / 词条的存档码必须一一对应（改顺序 = 改存档格式，这里先把它焊死）
        for (i, k) in [ItemKind::Weapon, ItemKind::Armor, ItemKind::Trinket].into_iter().enumerate() {
            assert_eq!(item_kind_index(k) as usize, i);
            assert_eq!(item_kind_from_index(i as u8), k);
        }
        for (i, k) in AFFIX_POOL.iter().enumerate() {
            assert_eq!(affix_kind_index(*k) as usize, i);
            assert_eq!(affix_kind_from_index(i as u8), *k);
        }

        let weapon = gear(ItemKind::Weapon, 2, 12.5, "龙牙", &[(AffixKind::Atk, 5.5), (AffixKind::Crit, 0.05)]);
        let armor = gear(ItemKind::Armor, 1, 9.0, "玄铁甲", &[(AffixKind::Hp, 50.0)]);
        let trinket = gear(ItemKind::Trinket, 2, 6.25, "护心镜", &[(AffixKind::Cd, 0.08)]);

        let mut g = Game::new(0x5EED_2026);
        assert!(g.load_from_slot(1), "槽1 有档");
        for it in [weapon.clone(), armor.clone(), trinket.clone()] {
            g.player.acquire_item(it);
        }
        assert!(g.player.eq_weapon.is_some() && g.player.eq_armor.is_some() && g.player.eq_trinket.is_some());
        g.autosave();

        // 「存了」必须是真的：三件都进了 blob，且词条/品质没走样
        let s1 = save::load_slot(1).expect("槽1 存档");
        assert_eq!(s1.eq_weapon.as_ref(), Some(&weapon.to_save()), "武器存进 blob 后必须逐字段相同");
        assert_eq!(s1.eq_armor.as_ref(), Some(&armor.to_save()), "护甲存进 blob 后必须逐字段相同");
        assert_eq!(s1.eq_trinket.as_ref(), Some(&trinket.to_save()), "饰品存进 blob 后必须逐字段相同");

        let hp_max_slot1 = g.player.hp_max;

        // 切到槽2：身上必须为空（不许把槽1 的三件带过来）
        assert!(g.load_from_slot(2), "槽2 有档");
        assert!(
            g.player.eq_weapon.is_none() && g.player.eq_armor.is_none() && g.player.eq_trinket.is_none(),
            "切槽后身上还挂着 {:?} → 跨槽串号",
            [&g.player.eq_weapon, &g.player.eq_armor, &g.player.eq_trinket].map(|s| s.as_ref().map(|i| i.name.clone()))
        );
        // 槽2 的存档里也不许出现槽1 的装备（重开页面不能把槽1 的装备写进槽2）
        let s2 = save::load_slot(2).expect("槽2 存档");
        assert!(s2.eq_weapon.is_none() && s2.eq_armor.is_none() && s2.eq_trinket.is_none());
        // 装备真进了数值：槽1 有「生命 +50」的甲，切回前记一下槽2 的白板血量
        let hp_max_slot2 = g.player.hp_max;
        assert!(hp_max_slot1 > hp_max_slot2, "装备词条必须真进 hp_max（{hp_max_slot1} vs {hp_max_slot2}）");

        // 切回槽1：三件原样恢复
        assert!(g.load_from_slot(1));
        assert_eq!(g.player.eq_weapon.as_ref().map(Item::to_save), Some(weapon.to_save()));
        assert_eq!(g.player.eq_armor.as_ref().map(Item::to_save), Some(armor.to_save()));
        assert_eq!(g.player.eq_trinket.as_ref().map(Item::to_save), Some(trinket.to_save()));
        assert!((g.player.hp_max - hp_max_slot1).abs() < 1e-3, "血量上限也要跟着装备回来");
        // E2：`rich_save` 自带 `shop=[1,2,0,0]` → 读档回满要回**含商店加成**的真实上限
        assert_eq!(g.player.hp, g.player.hp_max_eff(), "读档回满（含商店坚韧）");
        assert!(g.player.hp_max_eff() > g.player.hp_max, "槽1 有 2 级坚韧 → 真实上限必须高于基础值");

        // 老档（没有装备字段）→ 必须清空身上的装备，而不是沿用上一次的
        let old = rich_save("老档");
        assert!(old.eq_weapon.is_none() && old.eq_armor.is_none() && old.eq_trinket.is_none());
        g.apply_save(&old);
        assert!(
            g.player.eq_weapon.is_none() && g.player.eq_armor.is_none() && g.player.eq_trinket.is_none(),
            "老档没有装备字段时必须清空装备，不许沿用上一槽的"
        );
    }
}

// ------------------------------------------------------------------ 爽快感（连杀 / 波次 / 冲刺）测试
//
// 全部是确定性断言：不读 stdout、不依赖环境变量、不等肉眼。

#[cfg(test)]
mod frenzy_tests {
    use super::*;
    use macroquad::prelude::vec3;

    /// 把一只指定种类的怪放到玩家旁边并返回下标
    fn put_mob(g: &mut Game, kind: MonsterKind) -> usize {
        let pp = g.player.pos;
        let id = g.next_id;
        g.next_id += 1;
        let mut m = monster::make_for_test(kind, pp + vec3(1.2, 0.0, 0.0), id);
        m.state = AiState::Chase;
        g.monsters.push(m);
        g.monsters.len() - 1
    }

    /// 小怪必须 1 下死：用**当前初始武器伤害的最低 roll**（×0.8）打一次就死，
    /// 而且换最弱职业（牧师，atk ×0.80）也得一下带走。
    #[test]
    fn small_mob_dies_in_one_hit() {
        for cls in [Class::Warrior, Class::Priest, Class::Assassin] {
            let mut g = Game::new(0x5EED_2026);
            g.monsters.clear();
            g.player.class = cls;
            g.player.refresh_caps();
            let idx = put_mob(&mut g, MonsterKind::Slime);
            // 挥击伤害 = atk * rand(0.8..1.3)，取最低 roll
            let worst = g.player.atk_power() * 0.8;
            let pp = g.player.pos;
            combat::damage_monster(&mut g, idx, worst, false, pp);
            assert_eq!(
                g.monsters[idx].state,
                AiState::Dead,
                "{:?} 最低伤害 {:.2} 也该一下打死小怪（血量 {:.1}）",
                cls,
                worst,
                MonsterKind::Slime.hp()
            );
            assert_eq!(g.kills, 1, "击杀计数");
        }
    }

    /// 连杀：3 秒内没有新击杀就清零，加成同时归零
    #[test]
    fn combo_breaks_after_3s() {
        let mut g = Game::new(0x5EED_2026);
        g.monsters.clear();
        for _ in 0..3 {
            let idx = put_mob(&mut g, MonsterKind::Bat);
            let pp = g.player.pos;
            combat::damage_monster(&mut g, idx, 999.0, false, pp);
        }
        assert_eq!(g.combo(), 3, "3 连");
        assert!(g.combo_bonus() > -1.0); // 占位（<10 连没有加成）
        assert_eq!(g.combo_bonus(), 0.0, "3 连还没到第一档");

        // 2.9s 内再击杀：窗口刷新，不清零
        g.tick_frenzy(COMBO_WINDOW - 0.1);
        assert_eq!(g.combo(), 3, "窗口内不该清");
        let idx = put_mob(&mut g, MonsterKind::Bat);
        let pp = g.player.pos;
        combat::damage_monster(&mut g, idx, 999.0, false, pp);
        assert_eq!(g.combo(), 4);

        // 跨过 3s：立刻清零
        g.tick_frenzy(COMBO_WINDOW + 0.05);
        assert_eq!(g.combo(), 0, "3s 无击杀必须清零");
        assert_eq!(g.combo_bonus(), 0.0, "加成同时归零");

        // break_combo 立即可用
        g.combo_on_kill(7);
        assert_eq!(g.combo(), 7);
        g.break_combo();
        assert_eq!(g.combo(), 0);
        assert_eq!(g.combo_bonus(), 0.0);
    }

    /// 加成封顶：100 连 +0.50，200 连仍 +0.50
    #[test]
    fn combo_bonus_caps_at_50pct() {
        let mut g = Game::new(0x5EED_2026);
        g.combo_on_kill(9);
        assert!((g.combo_bonus() - 0.0).abs() < 1e-6, "9 连还不够一档");
        g.combo_on_kill(1); // 10 连
        assert!((g.combo_bonus() - 0.05).abs() < 1e-6, "10 连 = +5%");
        g.combo_on_kill(40); // 50 连
        assert!((g.combo_bonus() - 0.25).abs() < 1e-6, "50 连 = +25%");
        g.combo_on_kill(50); // 100 连
        assert!((g.combo_bonus() - 0.50).abs() < 1e-6, "100 连 = +50%");
        g.combo_on_kill(100); // 200 连
        assert!((g.combo_bonus() - 0.50).abs() < 1e-6, "200 连仍然 +50%（封顶）");
        // 加成必须真进结算：100 连时同一发伤害更高
        assert_eq!(COMBO_MAX_BONUS, 0.50);
    }

    /// 一波 4~8 只，而且真的成群（不是散点）
    #[test]
    fn wave_spawns_4_to_8() {
        let mut g = Game::new(0x5EED_2026);
        for i in 0..24 {
            g.monsters.clear();
            let n = monster::spawn_wave(&mut g);
            assert!(
                (monster::WAVE_MIN..=monster::WAVE_MAX).contains(&n),
                "第 {i} 波只数 {n} 越界（应 4..=8）"
            );
            assert_eq!(g.monsters.len(), n, "进 g.monsters 的数量应与返回值一致");
            // 成群：所有怪都在同一个群体中心 8 格内
            let c = g.monsters[0].pos;
            for m in g.monsters.iter() {
                assert!(
                    flat_dist(m.pos, c) < 8.0,
                    "同一波的怪应该扎堆（最远 {:.1} 格）",
                    flat_dist(m.pos, c)
                );
            }
            // 一波最多 1 只精英
            let elites = g
                .monsters
                .iter()
                .filter(|m| m.kind.elite())
                .count();
            assert!(elites <= 1, "一波最多 1 只精英，实得 {elites}");
        }
        let (wn, wm, wmax) = g.wave_stats();
        assert_eq!(wn, 24);
        assert!((monster::WAVE_MIN as u32..=monster::WAVE_MAX as u32).contains(&wmax));
        assert!(wm >= wn * monster::WAVE_MIN as u32);
    }

    /// 冲刺：无敌窗口内不掉血，窗口外正常掉血；CD 期间不能再冲
    #[test]
    fn dash_has_invuln_window() {
        let mut g = Game::new(0x5EED_2026);
        g.monsters.clear();
        g.player.hp = g.player.hp_max;
        let hp0 = g.player.hp;
        let from = g.player.pos + vec3(3.0, 0.0, 0.0);

        assert!(!g.invulnerable(), "平时不是无敌");
        assert!(g.request_dash(), "第一次冲刺应该成功");
        assert!(g.invulnerable(), "冲刺瞬间进入无敌");
        assert!((g.player.dash_cd - DASH_CD).abs() < 1e-6, "CD 应为 {DASH_CD}s");
        assert!(!g.request_dash(), "CD 期间不能连冲");

        // 无敌窗口内挨打：不掉血
        combat::monster_hit_player(&mut g, 50.0, from);
        assert_eq!(g.player.hp, hp0, "冲刺无敌帧内不该掉血");

        // 走出无敌窗口（0.30s 后）：正常掉血
        g.tick_frenzy(DASH_INVULN + 0.02);
        assert!(!g.invulnerable());
        combat::monster_hit_player(&mut g, 50.0, from);
        assert!(g.player.hp < hp0, "无敌结束后必须正常吃伤害");

        // CD 走完可以再冲
        g.tick_frenzy(DASH_CD);
        assert!(g.request_dash(), "CD 结束后可以再冲");
    }

    /// **B6**：复活后的 2.5s 无敌不许被冲刺砍短。
    ///
    /// 旧代码 `request_dash` 里是硬赋值 `invuln_t = DASH_INVULN` → 复活后一帧内冲刺，
    /// 2.5s 立刻变 0.30s（探针已证实）＝祭坛额度白送。现在只许延长：`max(DASH_INVULN)`。
    #[test]
    fn dash_does_not_shorten_revive_invuln() {
        let mut g = Game::new(0x5EED_2026);
        g.monsters.clear();
        // 站到"刚被祭坛复活"的状态
        g.player.invuln_t = player::REVIVE_INVULN_T;
        assert_eq!(g.player.invuln_t, 2.5);
        g.player.dash_cd = 0.0;
        g.player.dash_t = 0.0;
        assert!(g.request_dash(), "复活后应能冲刺（不然手感也不对）");
        assert!(
            g.player.invuln_t >= player::REVIVE_INVULN_T,
            "冲刺不许缩短复活无敌：{:.2}s 应 ≥ {}s",
            g.player.invuln_t,
            player::REVIVE_INVULN_T
        );
        // 反向：无敌比冲刺帧**短**时，冲刺仍然要把它抬到 DASH_INVULN（不能变成"冲刺没无敌"）
        g.player.invuln_t = 0.05;
        g.player.dash_cd = 0.0;
        g.player.dash_t = 0.0;
        assert!(g.request_dash(), "第二次冲刺");
        assert!(
            (g.player.invuln_t - DASH_INVULN).abs() < 1e-6,
            "短无敌要被抬到 {DASH_INVULN}s，实得 {:.3}",
            g.player.invuln_t
        );
    }
}

// ------------------------------------------------------------------ 同屏怪数上限测试
//
// 目的：把"最坏组合（夜晚 + 高等级 + 最高画质档）"的密度焊死在上限内，
// 防止以后有人调 CROWD_MUL / 夜晚倍率 / 等级系数时把手机压死。

#[cfg(test)]
mod population_tests {
    use super::*;

    /// 最坏组合下的目标数与实际刷怪量都不许超过 `MONSTER_CAP`
    #[test]
    fn monster_population_never_exceeds_cap() {
        let mut g = Game::new(0x5EED_2026);
        g.day = 0.85; // 夜晚
        g.player.level = 30; // 高等级（加成封顶在 20 级）
        g.monster_target = 30; // 最高画质档

        // 公式层：目标数直接截断到硬上限
        let target = monster::crowd_target(&g);
        assert!(
            target <= MONSTER_CAP,
            "最坏组合目标数 {target} 超过硬上限 {}",
            MONSTER_CAP
        );
        assert_eq!(target, MONSTER_CAP, "最坏组合应该刚好贴住上限");

        // 行为层：600 次"波次 + 散点"交替刷怪，一只都不回收（最恶劣），计数不许越界
        g.monsters.clear();
        for i in 0..600 {
            g.run_t = i as f32 * 0.1; // 让波次间隔一路收紧到最密
            if i % 2 == 0 {
                monster::spawn_wave(&mut g);
            } else {
                let p = g.player.pos;
                monster::spawn_near(&mut g, p, 9.0, 40.0);
            }
            assert!(
                g.monsters.len() <= MONSTER_CAP,
                "第 {i} 次刷怪后 {} 只，超过上限 {}",
                g.monsters.len(),
                MONSTER_CAP
            );
        }
        assert!(g.monster_count() <= MONSTER_CAP);

        // spawner 本体（含回收 + 波次 + BOSS）连跑 600 帧：同样不许越界
        for _ in 0..600 {
            monster::spawner(&mut g, 1.0 / 60.0);
            assert!(
                g.monsters.len() <= MONSTER_CAP,
                "spawner 跑出 {} 只，超过上限 {}",
                g.monsters.len(),
                MONSTER_CAP
            );
        }
    }

    /// 夜晚不再与等级相乘顶穿：夜晚只 +20%，且等级加成 20 级封顶
    #[test]
    fn night_and_level_bonus_are_bounded() {
        let mut g = Game::new(0x5EED_2026);
        g.monster_target = 30;
        g.player.level = 10;
        g.day = 0.25; // 白天
        let day10 = monster::crowd_target(&g);
        g.day = 0.85; // 夜晚
        let night10 = monster::crowd_target(&g);
        assert_eq!(day10, 64, "白天 10 级最坏档应贴住 64");
        assert_eq!(night10, 64, "夜晚 10 级也贴住 64（旧公式是 105）");

        // 等级封顶：20 级与 30 级的目标数必须相同
        g.player.level = 20;
        let lv20 = monster::crowd_target(&g);
        g.player.level = 30;
        let lv30 = monster::crowd_target(&g);
        assert_eq!(lv20, lv30, "等级加成 20 级封顶（{lv20} vs {lv30}）");

        // 低级时上限不该提前生效（否则割草没手感）
        g.player.level = 1;
        g.day = 0.25;
        let lv1 = monster::crowd_target(&g);
        assert!(lv1 < MONSTER_CAP, "1 级白天不该贴顶（{lv1}）");
        assert!(lv1 >= 40, "1 级白天也要够密（{lv1}）");
    }
}

// ------------------------------------------------------------------ 背包 ↔ 装备槽
#[cfg(test)]
mod bag_equip_tests {
    use super::*;

    fn item(kind: ItemKind, power: f32, name: &str) -> Item {
        Item {
            kind,
            quality: 0,
            power,
            name: name.to_string(),
            affixes: Affix::roll(0),
        }
    }

    /// 背包放 2 件武器 → 装备第 1 件（槽里是它、背包少一件）；
    /// 再装备第 2 件 → 槽里换成第 2、**第 1 回背包**（不是消失，也不是叠加）。
    #[test]
    fn equip_from_bag_swaps_into_slot() {
        let mut g = Game::new(0x5EED_2026);
        g.player.items.clear();
        g.player.eq_weapon = None;
        g.player.items.push(item(ItemKind::Weapon, 5.0, "铁剑"));
        g.player.items.push(item(ItemKind::Weapon, 9.0, "钢剑"));
        assert_eq!(g.player.items.len(), 2);

        // 第 1 件（背包下标 0 = 铁剑）→ 武器槽
        assert!(g.equip_from_bag(0), "下标在范围内必须成功");
        assert_eq!(
            g.player.eq_weapon.as_ref().map(|i| i.name.as_str()),
            Some("铁剑"),
            "槽里必须正好是刚点的那件"
        );
        assert_eq!(g.player.items.len(), 1, "背包要少一件");
        assert_eq!(
            g.player.items[0].name.as_str(),
            "钢剑",
            "剩下的是没被点的那件"
        );

        // 再点背包里剩下的钢剑（现在它是下标 0）→ 钢剑上身，铁剑回背包
        assert!(g.equip_from_bag(0));
        assert_eq!(
            g.player.eq_weapon.as_ref().map(|i| i.name.as_str()),
            Some("钢剑")
        );
        assert_eq!(g.player.items.len(), 1, "背包里必须有且只有换下来的铁剑");
        assert_eq!(g.player.items[0].name.as_str(), "铁剑", "旧件必须回背包");
        // 型号对得上：装备槽不会串型（剑进武器槽）
        assert_eq!(g.player.eq_weapon.as_ref().unwrap().kind, ItemKind::Weapon);
    }

    /// 卸下 → 回背包；空槽卸下返回 false
    #[test]
    fn unequip_returns_to_bag() {
        let mut g = Game::new(0x5EED_2026);
        g.player.items.clear();
        g.player.eq_weapon = Some(item(ItemKind::Weapon, 7.0, "短剑"));
        g.player.eq_armor = Some(item(ItemKind::Armor, 4.0, "皮甲"));
        g.player.eq_trinket = None;

        assert!(g.unequip(0), "武器槽有东西，必须能卸");
        assert!(g.player.eq_weapon.is_none(), "卸完槽必须是空的");
        assert_eq!(g.player.items.len(), 1);
        assert_eq!(g.player.items[0].name.as_str(), "短剑");

        assert!(g.unequip(1));
        assert_eq!(g.player.items.len(), 2);
        assert_eq!(g.player.items[1].name.as_str(), "皮甲", "后卸的排在后面");

        assert!(!g.unequip(2), "空饰品槽卸不下来");
        assert!(!g.unequip(9), "非法槽号返回 false，不 panic");
        assert_eq!(g.player.items.len(), 2, "无效调用不许改背包");
    }

    /// 越界 / 非法下标：返回 false，背包与槽位一件不动
    #[test]
    fn equip_from_bag_rejects_out_of_range() {
        let mut g = Game::new(0x5EED_2026);
        g.player.items.clear();
        g.player.eq_weapon = Some(item(ItemKind::Weapon, 3.0, "木剑"));
        g.player.items.push(item(ItemKind::Weapon, 6.0, "铁剑"));

        for bad in [1usize, 2, 99, usize::MAX] {
            assert!(!g.equip_from_bag(bad), "越界下标 {bad} 必须返回 false");
        }
        assert_eq!(g.player.items.len(), 1, "失败的调用不许动背包");
        assert_eq!(
            g.player.eq_weapon.as_ref().map(|i| i.name.as_str()),
            Some("木剑"),
            "失败的调用不许动装备槽"
        );
        // 空背包也不行（下标 0 也越界）
        g.player.items.clear();
        assert!(!g.equip_from_bag(0));
    }

    /// **A2**：背包满时拾取更强的装备 → 旧件被丢**必须有声**（日志 + `last_bag_drop`），
    /// 不许再像以前那样静默消失（玩家只看到「获得装备」却少一件东西）。
    #[test]
    fn acquire_item_full_bag_logs_drop() {
        let mut g = Game::new(0x5EED_2026);
        g.player.items.clear();
        g.player.eq_weapon = None;
        // 上身一件弱武器，背包塞满到上限
        g.player.eq_weapon = Some(item(ItemKind::Weapon, 3.0, "旧木剑"));
        for i in 0..g.bag_cap() {
            g.player.items.push(item(ItemKind::Trinket, 1.0 + i as f32, "占位"));
        }
        assert_eq!(g.player.items.len(), g.bag_cap(), "前置：背包正好满");
        assert_eq!(g.last_bag_drop, None, "前置：还没发生过丢弃");
        let log_n = g.log.len();

        // 拾取更强的武器：自动穿上 → 换下来的「旧木剑」没格子放 → 被丢
        let dropped = g.acquire_item(item(ItemKind::Weapon, 40.0, "钢牙剑"));

        assert_eq!(
            dropped.as_ref().map(|i| i.name.as_str()),
            Some("旧木剑"),
            "返回值必须是被丢的那件旧装备"
        );
        assert_eq!(
            g.player.eq_weapon.as_ref().map(|i| i.name.as_str()),
            Some("钢牙剑"),
            "更强的那件必须上身"
        );
        let ev = g
            .last_bag_drop
            .as_ref()
            .expect("满包丢弃必须置 last_bag_drop（供 UI/测试读）");
        assert_eq!(ev.count, 1, "丢了 1 件");
        assert_eq!(ev.names, vec!["旧木剑".to_string()], "记的名字要能对上是哪件");
        assert_eq!(ev.source, DROP_SRC_PICKUP);
        assert!(
            ev.message().contains("背包已满") && ev.message().contains("旧木剑"),
            "可读文案应带「背包已满，丢弃 旧木剑」，实得：{}",
            ev.message()
        );
        // 真的落进日志（不是只写字段）
        assert!(g.log.len() > log_n, "丢弃必须落一行日志");
        assert!(
            g.log.iter().any(|(m, _)| m.contains("背包已满") && m.contains("旧木剑")),
            "日志里应有「背包已满，丢弃 旧木剑」"
        );
        // 取走即清（UI 弹一次提示用）
        assert!(g.take_bag_drop().is_some());
        assert_eq!(g.last_bag_drop, None, "take_bag_drop 取走后要清空");
    }

    /// **A3**：读档件数 > 容量 → 截断必须落日志 + 记进可读字段（以前静默 `take(bag_cap())`）。
    #[test]
    fn load_truncates_bag_with_log() {
        let mut g = Game::new(0x5EED_2026);
        // 仓库 0 级 → 容量 20；档里塞 35 件 → 必须截到 20 且明说丢了 15 件
        let mut d = crate::save::SaveData {
            name: "超载哥".to_string(),
            class: 0,
            level: 3,
            xp: 0.0,
            gold: 0,
            shards: 0,
            weapon_lv: 0,
            gear_lv: 0,
            kills: 0,
            achievements_count: 0,
            playtime: 0.0,
            updated_at: 0.0,
            lodes_mined: Vec::new(),
            eq_weapon: None,
            eq_armor: None,
            eq_trinket: None,
            bag: (0..35)
                .map(|i| crate::save::EquipSave {
                    kind: 2,
                    quality: 0,
                    power: 1.0 + i as f32,
                    name: format!("件{i}"),
                    affixes: Vec::new(),
                })
                .collect(),
            best_combo: 0,
            best_run_t: 0.0,
            best_kills: 0,
            runs_cleared: 0,
            village_levels: [0; 4],
            skills: crate::game::skills::Skills::default(),
            stars: [0; crate::game::levels::LEVEL_COUNT],
            shop: [0; crate::save::SHOP_SLOTS],
        };
        assert_eq!(d.bag.len(), 35);
        assert_eq!(g.bag_cap(), 20, "前置：仓库 0 级 → 20 格");

        g.apply_save(&d);

        assert_eq!(g.player.items.len(), 20, "必须截到容量");
        let ev = g
            .last_bag_drop
            .as_ref()
            .expect("截断必须置 last_bag_drop（A3）");
        assert_eq!(ev.source, DROP_SRC_LOAD);
        assert_eq!(ev.count, 15, "35 - 20 = 丢掉 15 件");
        assert_eq!(ev.names.first().map(String::as_str), Some("件20"), "记的第一件是第 21 件");
        assert!(
            ev.message().contains("超出容量") && ev.message().contains("15"),
            "可读文案应带件数，实得：{}",
            ev.message()
        );
        assert!(
            g.log.iter().any(|(m, _)| m.contains("背包超出容量") && m.contains("15")),
            "截断必须落一行日志说明丢了几件"
        );

        // 不超容量时不许误报（干净档不该有丢弃记录）
        let mut clean = Game::new(0x5EED_2026);
        d.bag.truncate(3);
        clean.apply_save(&d);
        assert_eq!(clean.player.items.len(), 3);
        assert_eq!(clean.last_bag_drop, None, "没超容量就不许记丢弃");
    }
}

// ------------------------------------------------------------------ BOSS TTK / 奖励一致性测试
//
// 目标：把"关底高潮"的击杀时间钉在 20~30s（三档攻击力）、三阶段不被跳过、
// 且横幅文案与实际发放一致（不许再出现"说了但不发"的假数字）。

#[cfg(test)]
mod boss_tests {
    use super::*;
    use macroquad::prelude::vec3;

    /// 把玩家调到"面板 atk ≈ want"的装备/强化组合（只动玩家数值，不改公式）
    fn player_with_atk(g: &mut Game, level: u32, want: f32) {
        g.player.level = level.clamp(1, 40);
        g.player.weapon_lv = 0;
        g.player.gear_lv = 0;
        g.player.atk_bonus = 0.0;
        g.player.refresh_caps();
        let base = g.player.atk_power().max(1.0);
        // atk_power 对 atk_bonus 是线性的（×(1+bonus)），反解即可
        g.player.atk_bonus = (want / base) - 1.0;
        g.player.refresh_caps();
    }

    /// BOSS 血量必须跟着 DPS 走：atk 30/60/108 三档的击杀时间都落在 20~30s
    #[test]
    fn boss_ttk_scales_with_dps() {
        let cases = [(1u32, 30.0f32, 480.0f32), (4, 60.0, 552.0), (12, 108.0, 744.0)];
        let mut rows = Vec::new();
        for (lv, atk, floor) in cases {
            let mut g = Game::new(0x5EED_2026);
            player_with_atk(&mut g, lv, atk);
            let real_atk = g.player.atk_power();
            assert!(
                (real_atk - atk).abs() < atk * 0.05,
                "构造攻击力失败：want={atk:.1} got={real_atk:.1}"
            );
            let dps = monster::player_dps_est(&g);
            let hp = monster::boss_hp_for_game(&g);
            let ttk = hp / dps;
            rows.push((lv, real_atk, dps, hp, ttk));
            assert!(
                (20.0..=30.0).contains(&ttk),
                "atk={real_atk:.0} lv={lv}: BOSS 血量 {hp:.0} / DPS {dps:.0} = {ttk:.1}s，超出手感区间"
            );
            // 地板保护：厚血不能低于旧公式
            assert!(hp >= floor, "atk={real_atk:.0}: 血量 {hp:.0} 低于地板 {floor:.0}");
        }
        for (lv, atk, dps, hp, ttk) in rows {
            // 报告用的估算表（cargo test -- --nocapture 可见）
            println!("[boss] lv={lv} atk={atk:.0} dps={dps:.0} hp={hp:.0} ttk={ttk:.1}s");
        }
    }

    /// 厚血下三阶段仍按**血量百分比**触发，不会被跳过
    #[test]
    fn boss_three_phases_still_reachable() {
        let mut g = Game::new(0x5EED_2026);
        player_with_atk(&mut g, 12, 108.0);
        g.monsters.clear();
        let pp = g.player.pos;
        let id = g.next_id;
        g.next_id += 1;
        let mut m = monster::make_for_test(MonsterKind::Boss, pp + vec3(3.0, 0.0, 0.0), id);
        let hp = monster::boss_hp_for_game(&g);
        m.hp = hp;
        m.hp_max = hp;
        m.state = AiState::Chase;
        m.atk_cd = 99.0; // 别让 BOSS 在这条测试里打死玩家，只验证阶段切换
        g.monsters.push(m);

        // 一阶段：满血
        assert!(!g.monsters[0].enraged && !g.monsters[0].frenzy);
        // 打到 45%：二阶段（狂暴）
        let idx = 0;
        let burst = hp * 0.55;
        combat::damage_monster(&mut g, idx, burst, false, pp);
        monster::update(&mut g, 0.016);
        assert!(g.monsters[idx].enraged, "血量 {:.0}/{:.0} 应已进入狂暴", g.monsters[idx].hp, hp);
        assert!(!g.monsters[idx].frenzy, "45% 还不该狂乱");
        // 打到 15%：三阶段（狂乱）
        let hp_now = g.monsters[idx].hp;
        combat::damage_monster(&mut g, idx, hp_now - hp * 0.15, false, pp);
        monster::update(&mut g, 0.016);
        assert!(g.monsters[idx].frenzy, "15% 必须进狂乱（厚血不能跳过阶段）");
        assert!(g.monsters[idx].hp > 0.0, "此时还没死，三阶段真的被走到");
    }

    /// 横幅文案 == 实际发放（BOSS 写了 +1 魂晶 就必须真发）
    #[test]
    fn boss_award_matches_banner() {
        let mut g = Game::new(0x5EED_2026);
        g.monsters.clear();
        let pp = g.player.pos;
        let id = g.next_id;
        g.next_id += 1;
        let mut m = monster::make_for_test(MonsterKind::Boss, pp + vec3(2.0, 0.0, 0.0), id);
        m.hp = 10.0;
        m.hp_max = 10.0;
        g.monsters.push(m);
        // 成就奖励自带 +2 魂晶+30 金，会污染"横幅 vs 实发"的对照 → 先解锁掉
        g.unlock(Achievement::BossSlay);
        let (shards0, gold0) = (g.player.shards, g.player.gold);

        combat::damage_monster(&mut g, 0, 999.0, false, pp);
        assert_eq!(g.monsters[0].state, AiState::Dead);
        let (title, sub, _) = g.banner.clone().expect("击杀 BOSS 应该弹横幅");
        assert!(sub.contains("魂晶"), "横幅文案应写明魂晶：{sub}");
        assert_eq!(g.player.shards, shards0 + 1, "横幅说 +1 魂晶 就必须真发 1 魂晶");
        assert_eq!(g.player.gold, gold0 + MonsterKind::Boss.gold(), "金币要真发");
        assert!(!title.is_empty());
    }

    /// 拾取魂晶的飘字必须写"魂晶"（旧版只写 +MP，把主资源藏了）
    #[test]
    fn shard_pickup_label_matches_resource() {
        let mut g = Game::new(0x5EED_2026);
        g.drops.clear();
        g.texts.clear();
        let pp = g.player.pos;
        g.player.shards = 0;
        g.drops.push(Drop {
            pos: pp + vec3(0.2, 0.0, 0.0),
            kind: DropKind::Shard,
            life: 20.0,
            quality: 0,
        });
        combat::update_drops(&mut g, 0.016);
        assert_eq!(g.player.shards, 1, "拾取魂晶必须加 shards");
        let joined: String = g.texts.iter().map(|t| t.text.clone()).collect::<Vec<_>>().join(" | ");
        assert!(joined.contains("魂晶"), "飘字必须写魂晶，实得：{joined}");
        assert!(!joined.trim().is_empty());
    }

    /// 刷怪环：每一只都必须"在可见矩形外 + 不贴脸"
    #[test]
    fn wave_spawn_ring_is_in_visible_band() {
        let mut g = Game::new(0x5EED_2026);
        let (half_w, half_h) = monster::view_half_tiles();
        let ring = monster::spawn_ring(half_w, half_h);
        let pad = 2.0 + 2.4 + 1.0; // 出框 pad + 群内散开 + 余量
        for i in 0..20 {
            g.monsters.clear();
            let pp = g.player.pos;
            let n = monster::spawn_wave(&mut g);
            assert!(n >= monster::WAVE_MIN, "第 {i} 波只数 {n}");
            for m in g.monsters.iter() {
                let d = flat_dist(m.pos, pp);
                assert!(
                    d >= monster::SPAWN_RING_MIN_FLOOR,
                    "第 {i} 波有怪刷在 {d:.2} 格（< {:.1} 贴脸）",
                    monster::SPAWN_RING_MIN_FLOOR
                );
                assert!(
                    d <= monster::SPAWN_RING_HARD_MAX + pad,
                    "第 {i} 波有怪刷在 {d:.2} 格（超上限）"
                );
                assert!(
                    !ring.is_outside(half_w, half_h, m.pos.x - pp.x, m.pos.z - pp.z) == false,
                    "第 {i} 波有怪刷在可见矩形内（凭空出现）"
                );
            }
        }
        // 默认测试视口（1024×600）下环上限必须 ≤ 16（手机/桌面都在"屏幕外沿"）
        assert!(ring.max <= 16.0 + 0.01, "可见 1024x600 时 ring_max={:.2} 应 ≤16", ring.max);
    }
}

// ------------------------------------------------------------------ 本局收尾可观测性（C8）
//
// 病灶：死亡未复活时 `player::respawn` 里 `end_run()` 之后**同帧** `start_run()`，
// 于是 `run.phase` 从没被 UI 看到过 `5`（Cleared）→ 死亡局的结算面板永远不弹，
// 只有 BOSS 超时的 `abort_run` 会弹；而 `best_kills` / `best_combo` 却已经被写掉了
// （探针 120/33）——「纪录被隐形更新 + 面板不弹」。
// 修法：`end_run` 把一份快照挂到 `Game::last_run_end`，UI 下一批用 `take_run_end()` 取。

#[cfg(test)]
mod run_end_tests {
    use super::*;
    use crate::game::run::BOSS_TIMEOUT;
    use macroquad::prelude::vec3;

    /// **C8**：死亡（无复活额度）→ 结束事件被置位**一次**，且个人最佳真的更新。
    #[test]
    fn death_ends_run_observable() {
        let mut g = Game::new(0x5EED_2026);
        // 祭坛 0 级 → 没有复活额度 → 死亡走"结束本局"分支
        g.village.set_level(Facility::Shrine, 0);
        g.start_run();
        assert_eq!(g.revives_left(), 0, "前置：0 级祭坛没有复活额度");
        assert!(g.last_run_end.is_none(), "前置：还没结束过任何一局");

        // 打出一局有成绩的进度（击杀 7 / 连杀 5），确保"纪录被更新"这条能被观测
        g.run.kills = 7;
        g.combo_max = 5;
        g.run_t = 88.0;
        assert_eq!(g.run_state().phase, 1, "前置：正在第 1 段");

        // 死亡 → 复活流程：没有额度就会 end_run + start_run（同帧）
        g.player.dead = true;
        g.player.hp = 0.0;
        g.respawn();

        // ① 事件被置位：原因 = 死亡，快照带上本局成绩与结算后的历史最佳
        let ev = g
            .last_run_end
            .as_ref()
            .expect("死亡结束必须留下可观测事件（否则结算面板还是不弹）");
        assert_eq!(ev.reason, RunEndReason::Death, "原因应为死亡");
        assert!(!ev.cleared, "死亡局不算通关");
        assert_eq!(ev.kills, 7);
        assert_eq!(ev.combo_max, 5);
        assert!(ev.run_t >= 88.0, "本局用时 ≥ 已推进的 88s，实得 {:.1}", ev.run_t);
        assert!(ev.line().contains("阵亡"), "可读文案应带「阵亡」，实得：{}", ev.line());
        // ② 纪录真的更新了（旧版"隐形更新"的那个事实，现在有事件做见证）
        assert_eq!(g.best_kills, 7, "best_kills 应被结算成 7");
        assert_eq!(g.best_combo, 5, "best_combo 应被结算成 5");
        assert_eq!(ev.best_kills, 7, "快照里的历史最佳应与 Game 字段一致");

        // ③ "一次性"：同帧已经重开一局（phase 回到 1），但事件不会被 start_run 抹掉
        assert_eq!(g.run_state().phase, 1, "同帧已重开新局（这正是以前看不到 phase=5 的原因）");
        let ev2 = g.take_run_end().expect("取走事件");
        assert_eq!(ev2.reason, RunEndReason::Death);
        assert!(g.last_run_end.is_none(), "取走后必须清空，避免重复弹面板");
        assert!(g.take_run_end().is_none(), "同一局只置位一次，不许重复消费");

        // ④ BOSS 超时那条老路径也走同一机制（不同的 reason）：
        // BOSS **活着**且超过 BOSS_TIMEOUT → abort_run → end_run_with(BossTimeout)
        g.monsters.clear();
        let pp = g.player.pos;
        let id = g.next_id;
        g.next_id += 1;
        let mut m = monster::make_for_test(MonsterKind::Boss, pp + vec3(6.0, 0.0, 0.0), id);
        m.state = AiState::Chase;
        g.monsters.push(m);
        g.run.phase = RunPhase::Boss;
        g.run.boss_id = Some(id);
        g.run.boss_t = BOSS_TIMEOUT;
        g.run.boss_down = false;
        g.last_run_end = None;
        g.run_tick(0.0);
        let ev3 = g.last_run_end.as_ref().expect("BOSS 超时也要留事件");
        assert_eq!(ev3.reason, RunEndReason::BossTimeout);
        assert_eq!(ev3.reason.code(), "boss_timeout");
        assert_eq!(g.run_state().phase, 5, "超时收尾后应进 Cleared");
    }
}

// ---------------------------------------------------------- 商店加成接线（E2 批）
//
// 本批**只接线**：4 项强化的数据/价格/购买早就在 `game::shop`，但一分钱都没进战斗数值。
// 所以这里的每一条都断言「数值真的变了」——只断言"函数能跑、不 panic"是抓不到
// "接了线但没生效"的（本项目有过这种历史：文件写了、没 import、也没编译）。
#[cfg(test)]
mod shop_bonus_tests {
    use super::*;

    /// 干净局面：1 级战士（`class_atk_mult()` 恒 1.0 → 攻击倍率只反映商店加成），
    /// 满血满蓝，商店 0 级。**不碰磁盘**（`Game::new` 不写档）。
    fn fresh() -> Game {
        let mut g = Game::new(0x5EED_2026);
        g.player.class = Class::Warrior;
        g.player.refresh_caps();
        g.player.hp = g.player.hp_max_eff();
        g.player.mp = g.player.mp_max_eff();
        g
    }

    /// 力量：满级必须让 `atk_power()` 正好 ×1.30（不是"变大了"这种糊过去的断言）
    #[test]
    fn atk_power_grows_with_forge_level() {
        let mut g = fresh();
        let atk0 = g.player.atk_power();
        assert!(atk0 > 0.0, "前置：1 级战士攻击力必须为正");
        g.shop = [shop::SHOP_MAX_LV, 0, 0, 0];
        g.sync_shop_bonus();
        let atk1 = g.player.atk_power();
        assert!(
            (atk1 / atk0 - 1.30).abs() < 1e-3,
            "满级力量必须 ×1.30（{atk0} → {atk1}，比值 {}）",
            atk1 / atk0
        );
    }

    /// 锐目：满级给 `crit_chance(0.0)` 加 **0.10**（加法），并且 0.85 的夹子仍在
    #[test]
    fn crit_chance_adds_flat_pct() {
        let mut g = fresh();
        let c0 = g.player.crit_chance(0.0);
        g.shop = [0, 0, shop::SHOP_MAX_LV, 0];
        g.sync_shop_bonus();
        let c1 = g.player.crit_chance(0.0);
        assert!(c1 > c0, "满级锐目必须让暴击率变大（{c0} → {c1}）");
        assert!((c1 - c0 - 0.10).abs() < 1e-5, "满级锐目必须是加法 +0.10（{c0} → {c1}）");
        // 夹子：基础值给到爆表也必须停在 0.85
        assert!((g.player.crit_chance(5.0) - 0.85).abs() < 1e-6, "暴击率仍必须夹在 0.85");
    }

    /// 坚韧：`hp_max_eff()` ×1.40，但**当前血量不许凭空增加**（否则买东西＝免费回血）
    #[test]
    fn hp_max_eff_scales_but_current_hp_does_not_jump() {
        let mut g = fresh();
        let hp_base = g.player.hp_max;
        assert!((g.player.hp_max_eff() - hp_base).abs() < 1e-3, "前置：空商店真实上限 == 基础值");
        // 半血（跑图途中的常态）
        g.player.hp = hp_base * 0.5;
        let hp_before = g.player.hp;
        g.shop = [0, shop::SHOP_MAX_LV, 0, 0];
        g.sync_shop_bonus();
        let eff = g.player.hp_max_eff();
        assert!((eff / hp_base - 1.40).abs() < 1e-3, "满级坚韧真实上限 ×1.40（{hp_base} → {eff}）");
        assert!(
            (g.player.hp - hp_before).abs() < 1e-6,
            "买东西不许让当前血量跳（{hp_before} → {}）",
            g.player.hp
        );
        assert!(
            (g.player.hp_max - hp_base).abs() < 1e-6,
            "`hp_max` 字段仍是基础值（升级/装备会重算它，`_eff()` 才含商店）"
        );
    }

    /// 灵泉：`mp_max_eff()` ×1.50，当前蓝同样不许跳
    #[test]
    fn mp_max_eff_scales() {
        let mut g = fresh();
        let mp_base = g.player.mp_max;
        assert!((g.player.mp_max_eff() - mp_base).abs() < 1e-3, "前置：空商店灵力上限 == 基础值");
        g.player.mp = 1.0;
        g.shop = [0, 0, 0, shop::SHOP_MAX_LV];
        g.sync_shop_bonus();
        let eff = g.player.mp_max_eff();
        assert!((eff / mp_base - 1.50).abs() < 1e-3, "满级灵泉灵力上限 ×1.50（{mp_base} → {eff}）");
        assert!((g.player.mp - 1.0).abs() < 1e-6, "蓝也不许跳（{}）", g.player.mp);
        // 蓝回复的 clamp 走的是 `mp_max_eff()`：按基础上限回蓝会在 1.50 上限前断供
        g.player.mp = eff;
        assert!(g.player.mp > mp_base, "前置：含加成的上限必须高于基础值");
        g.shop = [0; shop::SHOP_SLOTS];
        g.sync_shop_bonus();
        assert!((g.player.mp - mp_base).abs() < 1e-3, "降级后蓝必须被裁到新上限（{eff} → {}）", g.player.mp);
    }

    /// 升满再降级（等价于读了低等级档）：`hp` 必须被裁进新上限，不许 hp > 上限
    #[test]
    fn sync_clamps_hp_into_new_ceiling() {
        let mut g = fresh();
        let base = g.player.hp_max;
        g.shop = [0, shop::SHOP_MAX_LV, 0, 0];
        g.sync_shop_bonus();
        let full = g.player.hp_max_eff();
        assert!(full > base + 1.0, "前置：满级坚韧真实上限必须明显更高（{base} → {full}）");
        g.player.hp = full; // 满血（含加成）
        g.shop = [0; shop::SHOP_SLOTS];
        g.sync_shop_bonus();
        assert!((g.player.hp_max_eff() - base).abs() < 1e-3, "降级后真实上限回到基础值");
        assert!(
            (g.player.hp - base).abs() < 1e-3,
            "超上限的血必须被裁到新上限（{full} → {}）",
            g.player.hp
        );
        assert!(g.player.hp <= g.player.hp_max_eff() + 1e-3, "裁剪后绝不许可 hp > 上限");
    }

    /// 走真实入口 `buy_shop`（判定/扣费在 `shop::buy`）：买完三个派生值必须都变
    #[test]
    fn buy_then_sync_updates_effective_stats() {
        let mut g = fresh();
        g.player.shards = 100_000;
        let a0 = g.player.atk_power();
        let h0 = g.player.hp_max_eff();
        let c0 = g.player.crit_chance(0.0);
        let m0 = g.player.mp_max_eff();
        for id in 0..shop::SHOP_SLOTS as u8 {
            assert_eq!(g.buy_shop(id), Ok(1), "id={id} 钱够就必须买得成");
        }
        assert_eq!(g.shop, [1, 1, 1, 1], "四个槽各 1 级");
        assert_eq!(g.player.shop, [1, 1, 1, 1], "买完必须同步进 Player 的只读镜像");
        assert!(g.player.atk_power() > a0 + 1e-3, "攻击必须真变大（{a0} → {}）", g.player.atk_power());
        assert!(g.player.hp_max_eff() > h0 + 1e-3, "真实生命上限必须真变大（{h0} → {}）", g.player.hp_max_eff());
        assert!(g.player.crit_chance(0.0) > c0 + 1e-6, "暴击率必须真变大（{c0} → {}）", g.player.crit_chance(0.0));
        assert!(g.player.mp_max_eff() > m0 + 1e-3, "真实灵力上限必须真变大（{m0} → {}）", g.player.mp_max_eff());
        // 失败路径：满级后 Err("MAX")，魂晶一分都不许扣
        g.shop = [shop::SHOP_MAX_LV; shop::SHOP_SLOTS];
        g.sync_shop_bonus();
        let shards = g.player.shards;
        assert_eq!(g.buy_shop(0), Err("MAX"), "满级不许再买");
        assert_eq!(g.player.shards, shards, "满级后一分都不许扣");
    }

    /// `[shop]` 探针行格式钉死（列义漂了，`XSJ_SHOP_PROBE` 的取证就白跑）
    #[test]
    fn shop_probe_line_reads_all_four() {
        let mut g = fresh();
        let empty = g.shop_probe_line();
        assert_eq!(empty, "[shop] lv=0,0,0,0 atk=1.00 hp=1.00 crit=+0.00 mp=1.00", "空商店探针行");
        g.shop = [shop::SHOP_MAX_LV; shop::SHOP_SLOTS];
        g.sync_shop_bonus();
        let full = g.shop_probe_line();
        assert_eq!(full, "[shop] lv=5,5,5,5 atk=1.30 hp=1.40 crit=+0.10 mp=1.50", "满级探针行");
        println!("{empty}");
        println!("{full}");
    }
}

#[cfg(test)]
mod run_buff_tests {
    use super::*;

    /// 干净局面（与 `shop_bonus_tests::fresh` 同款）：1 级战士、满血、0 补给。
    fn fresh() -> Game {
        let mut g = Game::new(0x5EED_2027);
        g.player.class = Class::Warrior;
        g.player.refresh_caps();
        g.player.hp = g.player.hp_max_eff();
        g.player.mp = g.player.mp_max_eff();
        g.run_buffs = [false; shop::BUFF_SLOTS];
        g.sync_run_buffs();
        g
    }

    /// **关键**：`start_run()` 之后三个补给必须全 false（否则上一局的战意/坚韧白带到下一局）
    #[test]
    fn run_start_clears_buffs() {
        let mut g = fresh();
        g.player.gold = 10_000;
        for id in 0..shop::BUFF_SLOTS as u8 {
            assert_eq!(g.buy_buff(id), Ok(()), "钱够时第 {id} 条必须买得到");
        }
        assert_eq!(g.run_buffs, [true; shop::BUFF_SLOTS], "前置：每一条都买到了");
        assert_eq!(g.player.run_buffs, [true; shop::BUFF_SLOTS], "镜像必须同步");
        g.start_run();
        assert_eq!(
            g.run_buffs, [false; shop::BUFF_SLOTS],
            "start_run() 必须清空本局补给（新的一局要重新买）"
        );
        assert_eq!(g.player.run_buffs, [false; shop::BUFF_SLOTS], "Player 镜像也必须清空");
        // 清完之后倍率回到 1.0
        assert_eq!(shop::atk_mul(&g.player.run_buffs), 1.0);
        assert_eq!(shop::cd_mul(&g.player.run_buffs), 1.0);
    }

    /// `end_run()` 也清：收尾后任何 buff 都不许留到下一局（"下一局白拿"的第二个入口）
    #[test]
    fn end_run_clears_buffs() {
        let mut g = fresh();
        g.player.gold = 10_000;
        assert_eq!(g.buy_buff(shop::BUFF_HP), Ok(()));
        assert!(g.run_buffs[shop::BUFF_HP as usize], "前置：坚韧买到了");
        g.end_run();
        assert_eq!(g.run_buffs, [false; shop::BUFF_SLOTS], "end_run() 必须清空补给");
        // 拿掉「坚韧」后血量夹回不含补给的上限：不许留在旧上限之上
        assert!(
            g.player.hp <= g.player.hp_max_eff() + 1e-3,
            "清补给后 hp 必须夹回真实上限（{} > {}）",
            g.player.hp,
            g.player.hp_max_eff()
        );
    }

    /// **关键**：`atk_power()` 真的 ×1.25（不是"变大了"，是正好 1.25 倍）
    #[test]
    fn buff_atk_actually_applies() {
        let mut g = fresh();
        let atk0 = g.player.atk_power();
        assert!(atk0 > 0.0, "前置：1 级战士攻击力必须为正");
        g.player.gold = 3_000; // 2026-12-12 补给重定价后：战意 600 / 坚韧 520 / 急行 720
        assert_eq!(g.buy_buff(shop::BUFF_ATK), Ok(()));
        let atk1 = g.player.atk_power();
        assert!(
            (atk1 / atk0 - 1.25).abs() < 1e-4,
            "战意必须让 atk_power 正好 ×1.25（{atk0} → {atk1}，比值 {}）",
            atk1 / atk0
        );
    }

    /// 「坚韧」：上限 ×1.30，并且**当场补满到新上限**（局内补给的即时爽感）
    #[test]
    fn buff_hp_max_and_refill_immediately() {
        let mut g = fresh();
        let hp0 = g.player.hp_max_eff();
        g.player.hp = hp0 * 0.4; // 掉血状态
        g.player.gold = 3_000; // 2026-12-12 补给重定价后：战意 600 / 坚韧 520 / 急行 720
        assert_eq!(g.buy_buff(shop::BUFF_HP), Ok(()));
        let hp1 = g.player.hp_max_eff();
        assert!((hp1 / hp0 - 1.30).abs() < 1e-4, "坚韧必须 ×1.30（{hp0} → {hp1}）");
        assert!(
            (g.player.hp - hp1).abs() < 1e-3,
            "买坚韧必须当场补满到新上限（{} != {}）",
            g.player.hp,
            hp1
        );
    }

    /// 「急行」：两条冷却路径（`skill_cd_len` / `skill_cd_len_for_id`）都必须 ×0.75
    #[test]
    fn buff_cd_applies_on_both_cd_paths() {
        let mut g = fresh();
        let slot_cd0 = g.player.skill_cd_len(1);
        let id_cd0 = g.skill_cd_len_for_id(1);
        g.player.gold = 3_000; // 2026-12-12 补给重定价后：战意 600 / 坚韧 520 / 急行 720
        assert_eq!(g.buy_buff(shop::BUFF_CD), Ok(()));
        let slot_cd1 = g.player.skill_cd_len(1);
        let id_cd1 = g.skill_cd_len_for_id(1);
        assert!((slot_cd1 / slot_cd0 - 0.75).abs() < 1e-4, "槽位冷却必须 ×0.75（{slot_cd0} → {slot_cd1}）");
        assert!((id_cd1 / id_cd0 - 0.75).abs() < 1e-4, "按 id 的冷却必须 ×0.75（{id_cd0} → {id_cd1}）");
    }

    /// 失败路径：钱不够时 `Game::buy_buff` 透传 `"NO_GOLD"` 且不改任何状态
    #[test]
    fn buy_buff_through_game_rejects_poor() {
        let mut g = fresh();
        g.player.gold = 0;
        let atk0 = g.player.atk_power();
        let hp0 = g.player.hp_max_eff();
        assert_eq!(g.buy_buff(shop::BUFF_ATK), Err("NO_GOLD"));
        assert_eq!(g.buy_buff(9), Err("BAD_ID"));
        assert_eq!(g.run_buffs, [false; shop::BUFF_SLOTS], "失败不许点亮");
        assert_eq!(g.player.atk_power(), atk0, "失败不许改攻击");
        assert_eq!(g.player.hp_max_eff(), hp0, "失败不许改上限");
    }
}

#[cfg(test)]
mod ui_pause_tests {
    use super::*;

    /// 时停标志默认必须是 false —— 否则一进游戏世界就冻住（曾经把这类"默认值写反"
    /// 当成小事，结果整局不动）。
    #[test]
    fn ui_paused_defaults_off() {
        let g = Game::new(0x5EED_2026);
        assert!(!g.ui_paused, "新游戏不许默认时停");
    }

    // 注：`Game::update()` 内部会碰 macroquad（`tick_*` 系列要帧上下文），
    // 单测里调它会撞 `THREAD_ID.is_some()` 断言 —— 所以"时停真的冻住了世界"
    // 这条用端到端探针取证（`XSJ_MAP=1 XSJ_RUN_PROBE=1` → `[run] t=` 不涨），
    // 不用单测硬凑。本项目一贯纪律：纯函数才单测，帧上下文的东西走探针。
}

#[cfg(test)]
mod auto_walk_tests {
    use super::*;

    /// 方向：朝目标、单位长度；到达半径内给 None（别顶着目标原地抖）
    #[test]
    fn steer_to_is_unit_and_stops_at_arrive_radius() {
        let from = (0.0f32, 0.0f32);
        // 正东：单位向量 (1,0)
        let d = Game::steer_to(from, (10.0, 0.0), 2.5).expect("10 格外必须有方向");
        assert!((d.0 - 1.0).abs() < 1e-6 && d.1.abs() < 1e-6, "实际 {d:?}");
        // 斜向：长度必须是 1
        let d2 = Game::steer_to(from, (3.0, 4.0), 0.5).expect("5 格外必须有方向");
        assert!(((d2.0 * d2.0 + d2.1 * d2.1).sqrt() - 1.0).abs() < 1e-6, "不是单位向量：{d2:?}");
        // 到达半径内 / 就在原点上 → None
        assert!(Game::steer_to(from, (1.0, 1.0), 2.5).is_none(), "1.41 格 < 2.5 应算到达");
        assert!(Game::steer_to(from, (0.0, 0.0), 0.0).is_none(), "原地不该给方向");
        // 脏坐标（NaN）不许给出方向
        assert!(Game::steer_to(from, (f32::NAN, 0.0), 2.5).is_none());
    }

    /// `auto_walk_to`：太近不给走、正常给走并落进 `auto_go`、脏坐标不接
    #[test]
    fn auto_walk_to_sets_and_rejects() {
        let mut g = Game::new(0x5EED_2026);
        let (px, pz) = (g.player.pos.x, g.player.pos.z);
        assert!(!g.auto_walk_to(px, pz), "原地不该开始自动前往");
        assert!(g.auto_go.is_none());
        assert!(!g.auto_walk_to(f32::NAN, pz), "NaN 目标不许接");
        assert!(g.auto_go.is_none());
        // 40 格外：应接受
        assert!(g.auto_walk_to(px + 40.0, pz), "40 格外必须接受");
        let (tx, tz, t, stuck, _last) = g.auto_go.expect("应已记录目标");
        assert!((tx - (px + 40.0)).abs() < 1e-3 && (tz - pz).abs() < 1e-3);
        assert_eq!((t, stuck), (0.0, 0.0), "计时应从 0 开始");
        // 取消
        g.cancel_auto_walk();
        assert!(g.auto_go.is_none(), "取消后必须清空");
    }
}

#[cfg(test)]
mod affix_pool_tests {
    use super::*;

    /// 池子与存档码必须一一对应、且**只在末尾追加**（老存档码不许位移）
    #[test]
    fn affix_pool_indices_are_stable_and_complete() {
        for (i, k) in AFFIX_POOL.iter().enumerate() {
            assert_eq!(affix_kind_index(*k), i as u8, "第 {i} 个词条的下标漂了");
            assert_eq!(affix_kind_from_index(i as u8), *k, "下标 {i} 反查失败");
        }
        // 老八种的码必须还是 0..=7（这是"不动老档"的硬条件）
        assert_eq!(affix_kind_index(AffixKind::Atk), 0);
        assert_eq!(affix_kind_index(AffixKind::Hp), 1);
        assert_eq!(affix_kind_index(AffixKind::BossDmg), 7);
        // 新增三种在末尾
        assert_eq!(affix_kind_index(AffixKind::XpGain), 8);
        assert_eq!(affix_kind_index(AffixKind::GoldGain), 9);
        assert_eq!(affix_kind_index(AffixKind::MpMax), 10);
        // 每种都有名字/短标签，且互不重复（面板与探针都靠它）
        let mut names = Vec::new();
        let mut shorts = Vec::new();
        for k in AFFIX_POOL.iter() {
            assert!(!k.name().is_empty() && !k.short().is_empty());
            assert!(!names.contains(&k.name()), "名字重复：{}", k.name());
            assert!(!shorts.contains(&k.short()), "短标签重复：{}", k.short());
            names.push(k.name());
            shorts.push(k.short());
            // 基准值必须为正（0 就是"这词条没意义"）
            assert!(k.base_value() > 0.0, "{} 的基准值必须 > 0", k.name());
        }
    }

    /// 词条真的进派生量（不是只显示）：灵力上限/经验/金币三条都要有可见效果
    #[test]
    fn new_affixes_actually_apply() {
        let mut g = Game::new(0x5EED_2026);
        let base_mp = g.player.mp_max_eff();
        g.player.eq_weapon = Some(Item {
            kind: ItemKind::Weapon,
            quality: 2,
            power: 10.0,
            name: "测试剑".to_string(),
            affixes: [
                Some(Affix { kind: AffixKind::MpMax, value: 0.20 }),
                Some(Affix { kind: AffixKind::XpGain, value: 0.50 }),
                Some(Affix { kind: AffixKind::GoldGain, value: 0.50 }),
            ],
        });
        assert!(
            g.player.mp_max_eff() > base_mp * 1.15,
            "灵力上限词条没生效：{base_mp} → {}",
            g.player.mp_max_eff()
        );
        // 经验：+50% 后入账的 xp 应约等于 1.5 倍（升级会扣 xp，所以用小值避免升级）
        g.player.level = 1;
        g.player.xp = 0.0;
        g.add_xp(10.0);
        assert!((g.player.xp - 15.0).abs() < 0.01, "经验词条没生效：{}", g.player.xp);
        // 金币：+50% 后 base=100 应得 150（村庄 0 级不加成）
        g.player.gold = 0;
        let got = g.add_gold(100);
        assert_eq!(got, 150, "金币词条没生效：{got}");
    }
}

#[cfg(test)]
mod skill_cast_window_tests {
    use super::*;

    /// 环形窗口：只数"最近 window 秒"，超过窗口的不算；容量 8，不会随对局变长
    #[test]
    fn recent_skill_casts_counts_only_the_window() {
        let mut g = Game::new(0x5EED_2026);
        assert_eq!(g.recent_skill_casts(0.25), 0, "一次没放就是 0");
        g.clock = 10.0;
        g.note_skill_cast();
        assert_eq!(g.recent_skill_casts(0.25), 1);
        // 0.1 秒后再放一个 → 窗口内 2 次（这也是"连放"的定义）
        g.clock += 0.1;
        g.note_skill_cast();
        assert_eq!(g.recent_skill_casts(0.25), 2);
        // 时间推进 0.5 秒 → 两个都过期
        g.clock += 0.5;
        assert_eq!(g.recent_skill_casts(0.25), 0, "超过窗口就不算");
        // 边界：窗口 <= 0 直接 0（别让调用方写出负窗口时的怪行为）
        assert_eq!(g.recent_skill_casts(0.0), 0);
    }

    /// 连放 20 次：缓冲只保留 8 条，返回上限 8（内存不随对局增长）
    #[test]
    fn cast_ring_buffer_is_bounded() {
        let mut g = Game::new(0x5EED_2026);
        for i in 0..20 {
            g.clock = i as f32 * 0.01; // 全部落在 0.25 秒窗口内
            g.note_skill_cast();
        }
        let n = g.recent_skill_casts(0.25);
        assert!(n <= 8, "环形缓冲只有 8 格，实际返回 {n}");
        assert!(n >= 7, "刚放完应该几乎满窗，实际 {n}");
    }
}
