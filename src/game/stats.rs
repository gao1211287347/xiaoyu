//! 数值与枚举：等级成长曲线、怪物图鉴、全局常量。
//! 所有数值集中在这里，方便平衡调整（改数值不用碰逻辑）。

use macroquad::prelude::*;

// ---- 全局常量 ----
pub const SKILL_COST: f32 = 25.0;
pub const SKILL_CD: f32 = 6.0;
pub const TEXT_CAP: usize = 64;
pub const LOG_CAP: usize = 8;
pub const SWING_DUR: f32 = 0.32;
pub const ATTACK_CD: f32 = 0.31;
pub const PLAYER_SPEED: f32 = 6.4;
/// 同屏怪物**硬上限**（含波次 / 洞穴巢穴 / BOSS / 事件刷新）。
///
/// 为什么从 200 降到 64：波次上线后"最坏组合"（夜晚 + 高等级 + 最高画质档）
/// 的密度公式会算到 105~147 只，软件渲染实测 39 只时最低 fps 已 35；
/// 手机上 64 已经是"满屏怪"，再往上只有负载没有爽快感。所有 spawn 入口都按它卡。
pub const MONSTER_CAP: usize = 64;

/// 技能栏 5 格：0 = 普攻，1..4 = 主动技能
pub const SKILL_COSTS: [f32; 5] = [0.0, 25.0, 15.0, 10.0, 30.0];
/// 技能 CD（爽快向：5 个位全部砍 30~40%；普攻 0.46→0.31、主技能 6.0→3.9、
/// 旋风 3.2→2.1、冲刺 4.0→2.6、治疗 10.0→6.5，手不停）
pub const SKILL_CDS: [f32; 5] = [ATTACK_CD, 3.9, 2.1, 2.6, 6.5];
pub const SKILL_NAMES: [&str; 5] = ["普攻", "震荡", "旋风", "冲刺", "治疗"];

// ---- 成长曲线 ----
pub fn player_hp_max(lv: u32) -> f32 {
    100.0 + (lv.saturating_sub(1) as f32) * 24.0
}
pub fn player_mp_max(lv: u32) -> f32 {
    60.0 + (lv.saturating_sub(1) as f32) * 8.0
}
pub fn player_atk(lv: u32) -> f32 {
    13.0 + (lv.saturating_sub(1) as f32) * 3.6
}
pub fn xp_need(lv: u32) -> f32 {
    // 2026-12-12 用户点头：1.27 → 1.42。原因：实测到 14 级只需约 1585 经验（一关就够），
    // 技能解锁的"等级 3~14"门槛形同虚设。新曲线下 14 级约需 8000+（≈3~4 关）。
    20.0 * 1.42f32.powi(lv.saturating_sub(1) as i32)
}

// ---- 职业（对应 web 角色创建页 localStorage.xsj_char 的 cls 字段）----
// 0 = 战士 / 1 = 法师 / 2 = 弓手 / 3 = 刺客 / 4 = 牧师 / 5 = 狂战士。
// 铁律：职业差异**只**在这里定义倍率，业务代码一律走下面的 *_for 入口函数。

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Class {
    Warrior,
    Mage,
    /// 弓手（远程箭矢）
    Ranger,
    /// 刺客（双匕，高攻速高暴击，背刺）
    Assassin,
    /// 牧师（圣光小 AOE，治疗强化，自带回血）
    Priest,
    /// 狂战士（双斧，超高攻低血，掉血越多越痛）
    Berserker,
}

impl Default for Class {
    fn default() -> Self {
        Class::Warrior
    }
}

pub const CLASS_COUNT: usize = 6;

/// 普攻形态（给 UI / 特效分发用）
pub const ATK_MELEE: u8 = 0;
pub const ATK_ARROW: u8 = 1;
pub const ATK_BOLT: u8 = 2;
pub const ATK_HOLY: u8 = 3;

impl Class {
    pub fn from_index(i: u32) -> Class {
        match i {
            1 => Class::Mage,
            2 => Class::Ranger,
            3 => Class::Assassin,
            4 => Class::Priest,
            5 => Class::Berserker,
            _ => Class::Warrior,
        }
    }
    pub fn index(self) -> u32 {
        match self {
            Class::Warrior => 0,
            Class::Mage => 1,
            Class::Ranger => 2,
            Class::Assassin => 3,
            Class::Priest => 4,
            Class::Berserker => 5,
        }
    }
    pub fn all() -> [Class; CLASS_COUNT] {
        [
            Class::Warrior,
            Class::Mage,
            Class::Ranger,
            Class::Assassin,
            Class::Priest,
            Class::Berserker,
        ]
    }
    pub fn name(self) -> &'static str {
        match self {
            Class::Warrior => "战士",
            Class::Mage => "法师",
            Class::Ranger => "弓手",
            Class::Assassin => "刺客",
            Class::Priest => "牧师",
            Class::Berserker => "狂战士",
        }
    }
    /// 武器名（UI 用）
    pub fn weapon_name(self) -> &'static str {
        match self {
            Class::Warrior => "长剑",
            Class::Mage => "法杖",
            Class::Ranger => "猎弓",
            Class::Assassin => "双匕",
            Class::Priest => "圣杖",
            Class::Berserker => "双斧",
        }
    }
    /// 普攻形态：0 近战扇形 / 1 箭矢 / 2 法术弹 / 3 圣光小 AOE
    pub fn attack_kind(self) -> u8 {
        match self {
            Class::Ranger => ATK_ARROW,
            Class::Mage => ATK_BOLT,
            Class::Priest => ATK_HOLY,
            _ => ATK_MELEE,
        }
    }
    pub fn is_melee(self) -> bool {
        self.attack_kind() == ATK_MELEE
    }
    /// 近战挥击范围（半径）——刺客短、狂战士长
    pub fn melee_range(self) -> f32 {
        match self {
            Class::Assassin => 3.05,
            Class::Berserker => 4.55,
            _ => 3.6,
        }
    }
    /// 近战扇形阈值（越大越窄）：dot >= arc 才算命中
    pub fn melee_arc_cos(self) -> f32 {
        match self {
            // 双匕：小范围、快，收得很窄
            Class::Assassin => 0.42,
            // 双斧：大范围横扫，几乎半圆
            Class::Berserker => -0.08,
            _ => 0.25,
        }
    }
    /// 挥击弧颜色（UI / 特效按职业取色）
    pub fn swing_color(self) -> Color {
        match self {
            Class::Warrior => Color::from_rgba(232, 226, 200, 255),
            Class::Mage => Color::from_rgba(150, 200, 255, 255),
            Class::Ranger => Color::from_rgba(170, 226, 170, 255),
            Class::Assassin => Color::from_rgba(198, 158, 246, 255),
            Class::Priest => Color::from_rgba(255, 236, 160, 255),
            Class::Berserker => Color::from_rgba(255, 148, 110, 255),
        }
    }
    /// 投射物颜色（箭 / 法术弹）
    pub fn bolt_color(self) -> Color {
        match self {
            Class::Mage => Color::from_rgba(120, 180, 255, 255),
            Class::Ranger => Color::from_rgba(210, 232, 180, 255),
            Class::Priest => Color::from_rgba(255, 236, 160, 255),
            _ => Color::from_rgba(240, 240, 240, 255),
        }
    }
    pub fn tagline(self) -> &'static str {
        match self {
            Class::Warrior => "格挡减伤 15%，血量厚实",
            Class::Mage => "蓝多、技能 CD 短、技能伤害 ×1.35",
            Class::Ranger => "猎弓远程射击，攻速与暴击都高",
            Class::Assassin => "双匕极速双刺，暴击 ×2.2 且背刺更痛",
            Class::Priest => "圣光小 AOE，治疗 ×1.8 且自带回血",
            Class::Berserker => "双斧超高攻，血越低越狠（最高 +60%）",
        }
    }
    pub fn color(self) -> Color {
        match self {
            Class::Warrior => Color::from_rgba(200, 184, 160, 255),
            Class::Mage => Color::from_rgba(127, 176, 232, 255),
            Class::Ranger => Color::from_rgba(138, 208, 154, 255),
            Class::Assassin => Color::from_rgba(178, 140, 226, 255),
            Class::Priest => Color::from_rgba(240, 214, 130, 255),
            Class::Berserker => Color::from_rgba(226, 118, 92, 255),
        }
    }

    // ---- 倍率表（唯一真源，调平衡只动这里）----
    /// 生命上限
    pub fn hp_mult(self) -> f32 {
        match self {
            Class::Warrior => 1.30,
            Class::Mage => 0.80,
            Class::Ranger => 0.88,
            Class::Assassin => 0.75,
            Class::Priest => 0.95,
            Class::Berserker => 1.15,
        }
    }
    /// 法力上限
    pub fn mp_mult(self) -> f32 {
        match self {
            Class::Warrior => 0.80,
            Class::Mage => 1.60,
            Class::Ranger => 1.00,
            Class::Assassin => 0.90,
            Class::Priest => 1.45,
            Class::Berserker => 0.70,
        }
    }
    /// 攻击力
    pub fn atk_mult(self) -> f32 {
        match self {
            Class::Warrior => 1.15,
            Class::Mage => 0.95,
            Class::Ranger => 1.00,
            Class::Assassin => 1.10,
            Class::Priest => 0.80,
            Class::Berserker => 1.40,
        }
    }
    /// 移动速度
    pub fn speed_mult(self) -> f32 {
        match self {
            Class::Warrior => 0.92,
            Class::Mage => 1.00,
            Class::Ranger => 1.18,
            Class::Assassin => 1.25,
            Class::Priest => 0.98,
            Class::Berserker => 1.05,
        }
    }
    /// 暴击率加成（叠加在基础暴击上）
    pub fn crit_bonus(self) -> f32 {
        match self {
            Class::Warrior => 0.02,
            Class::Mage => 0.03,
            Class::Ranger => 0.08,
            Class::Assassin => 0.18,
            Class::Priest => 0.02,
            Class::Berserker => 0.06,
        }
    }
    /// 暴击伤害倍率
    pub fn crit_dmg_mult(self) -> f32 {
        match self {
            Class::Assassin => 2.2,
            Class::Berserker => 2.15,
            Class::Warrior | Class::Ranger => 2.1,
            Class::Mage | Class::Priest => 2.0,
        }
    }
    /// 普攻攻速（>1 更快，直接缩短普攻冷却）
    pub fn atk_speed_mult(self) -> f32 {
        match self {
            Class::Warrior => 1.00,
            Class::Mage => 0.95,
            Class::Ranger => 1.30,
            Class::Assassin => 1.45,
            Class::Priest => 0.90,
            Class::Berserker => 0.85,
        }
    }
    /// 技能冷却（<1 更短）
    pub fn skill_cd_mult(self) -> f32 {
        match self {
            Class::Warrior => 1.00,
            Class::Mage => 0.75,
            Class::Ranger => 1.05,
            Class::Assassin => 1.10,
            Class::Priest => 0.85,
            Class::Berserker => 1.15,
        }
    }
    /// 技能蓝耗（>1 更高）
    pub fn skill_cost_mult(self) -> f32 {
        match self {
            Class::Warrior => 1.15,
            Class::Mage => 1.00,
            Class::Ranger => 0.90,
            Class::Assassin => 0.95,
            Class::Priest => 0.95,
            Class::Berserker => 1.05,
        }
    }
    /// 技能伤害
    pub fn skill_dmg_mult(self) -> f32 {
        match self {
            Class::Warrior => 1.20,
            Class::Mage => 1.35,
            Class::Ranger => 0.95,
            Class::Assassin => 1.00,
            Class::Priest => 0.90,
            Class::Berserker => 1.15,
        }
    }
    /// 受到伤害倍率（战士格挡 -15%）
    pub fn damage_taken_mult(self) -> f32 {
        match self {
            Class::Warrior => 0.85,
            _ => 1.0,
        }
    }
    /// 治疗量倍率（牧师 ×1.8）
    pub fn heal_mult(self) -> f32 {
        match self {
            Class::Priest => 1.8,
            _ => 1.0,
        }
    }
    /// 自然回血倍率（牧师自带回血）
    pub fn regen_mult(self) -> f32 {
        match self {
            Class::Priest => 2.5,
            _ => 1.0,
        }
    }
    /// 掉血越多攻击越高：返回最大加成（狂战士 +60%）
    pub fn rage_max_bonus(self) -> f32 {
        match self {
            Class::Berserker => 0.60,
            _ => 0.0,
        }
    }
    /// 背刺增伤（刺客 35%）
    pub fn backstab_bonus(self) -> f32 {
        match self {
            Class::Assassin => 0.35,
            _ => 0.0,
        }
    }
}

// ---- 统一取数入口（所有角色数值都从这里拿）----

pub fn hp_max_for(lv: u32, cls: Class) -> f32 {
    player_hp_max(lv) * cls.hp_mult()
}
pub fn mp_max_for(lv: u32, cls: Class) -> f32 {
    player_mp_max(lv) * cls.mp_mult()
}
pub fn atk_for(lv: u32, cls: Class) -> f32 {
    player_atk(lv) * cls.atk_mult()
}
pub fn base_speed_for(cls: Class) -> f32 {
    PLAYER_SPEED * cls.speed_mult()
}
/// 普攻冷却（弓手/刺客明显更短）
pub fn attack_cd_for(cls: Class) -> f32 {
    ATTACK_CD / cls.atk_speed_mult()
}
/// 基础暴击率 + 职业加成
pub fn crit_chance_for(base: f32, cls: Class) -> f32 {
    (base + cls.crit_bonus()).clamp(0.0, 0.8)
}
/// 暴击伤害倍率
pub fn crit_dmg_for(cls: Class) -> f32 {
    cls.crit_dmg_mult()
}
/// 受到伤害倍率
pub fn damage_taken_for(cls: Class) -> f32 {
    cls.damage_taken_mult()
}
/// 当她/他治疗自己或拾取药水时的倍率
pub fn heal_mult_for(cls: Class) -> f32 {
    cls.heal_mult()
}
/// 近战挥击形状：(半径, 扇形阈值 cos)
pub fn melee_shape_for(cls: Class) -> (f32, f32) {
    (cls.melee_range(), cls.melee_arc_cos())
}
/// 技能冷却（slot: 1..=4）
pub fn skill_cd_for(slot: usize, cls: Class) -> f32 {
    SKILL_CDS[slot.min(4)] * cls.skill_cd_mult()
}
/// 技能蓝耗（slot: 1..=4，取整避免 HUD 出现 28.75）
pub fn skill_cost_for(slot: usize, cls: Class) -> f32 {
    (SKILL_COSTS[slot.min(4)] * cls.skill_cost_mult()).round()
}

// ---- 怪物图鉴 ----
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MonsterKind {
    Slime,
    Wolf,
    Bat,
    Golem,
    /// 骷髅法师：远程火球，站桩输出
    Shaman,
    /// 爆裂虫：冲到身边自爆，高伤害但脆
    Bomber,
    Boss,
}

impl MonsterKind {
    pub fn name(self) -> &'static str {
        match self {
            MonsterKind::Slime => "史莱姆",
            MonsterKind::Wolf => "疾风狼",
            MonsterKind::Bat => "夜蝠",
            MonsterKind::Golem => "岩石傀儡",
            MonsterKind::Bomber => "爆裂虫",
            MonsterKind::Shaman => "骷髅法师",
            MonsterKind::Boss => "深渊领主",
        }
    }
    /// 血量：**爽快割草向**——普通小怪 1 下死（≤8，最弱职业牧师最低 roll 8.3 也能带走），
    /// 精英（傀儡/法师）2~3 下，BOSS 单独按等级缩放（见 `boss_hp_for`）。
    pub fn hp(self) -> f32 {
        match self {
            MonsterKind::Slime => 8.0,
            MonsterKind::Wolf => 8.0,
            MonsterKind::Bat => 6.0,
            MonsterKind::Golem => 30.0,   // 精英：2~3 下
            MonsterKind::Bomber => 7.0,   // 自爆虫：一下死（威胁在爆炸而不是血）
            MonsterKind::Shaman => 22.0,  // 精英：2 下
            MonsterKind::Boss => 480.0,   // 基础值；刷出时按玩家等级再缩放
        }
    }
    /// 精英怪（血量 2~3 下才死的"块头"，一波里最多 1 只）
    pub fn elite(self) -> bool {
        matches!(self, MonsterKind::Golem | MonsterKind::Shaman)
    }
    pub fn atk(self) -> f32 {
        match self {
            MonsterKind::Slime => 6.0,
            MonsterKind::Wolf => 9.0,
            MonsterKind::Bat => 5.0,
            MonsterKind::Golem => 17.0,
            MonsterKind::Bomber => 42.0,
            MonsterKind::Shaman => 13.0,
            MonsterKind::Boss => 34.0,
        }
    }
    pub fn speed(self) -> f32 {
        match self {
            MonsterKind::Slime => 2.1,
            MonsterKind::Wolf => 4.7,
            MonsterKind::Bat => 3.9,
            MonsterKind::Golem => 1.6,
            MonsterKind::Bomber => 5.4,
            MonsterKind::Shaman => 1.9,
            MonsterKind::Boss => 2.2,
        }
    }
    pub fn size(self) -> f32 {
        match self {
            MonsterKind::Slime => 0.85,
            MonsterKind::Wolf => 1.0,
            MonsterKind::Bat => 0.7,
            MonsterKind::Golem => 1.45,
            MonsterKind::Bomber => 0.75,
            MonsterKind::Shaman => 1.05,
            MonsterKind::Boss => 2.1,
        }
    }
    pub fn xp(self) -> f32 {
        match self {
            MonsterKind::Slime => 9.0,
            MonsterKind::Wolf => 15.0,
            MonsterKind::Bat => 8.0,
            MonsterKind::Golem => 36.0,
            MonsterKind::Bomber => 22.0,
            MonsterKind::Shaman => 28.0,
            MonsterKind::Boss => 220.0,
        }
    }
    pub fn gold(self) -> u32 {
        match self {
            MonsterKind::Slime => 3,
            MonsterKind::Wolf => 6,
            MonsterKind::Bat => 4,
            MonsterKind::Golem => 14,
            MonsterKind::Bomber => 9,
            MonsterKind::Shaman => 11,
            MonsterKind::Boss => 90,
        }
    }
    pub fn sight(self) -> f32 {
        match self {
            MonsterKind::Slime => 11.0,
            MonsterKind::Wolf => 17.0,
            MonsterKind::Bat => 13.0,
            MonsterKind::Golem => 10.0,
            MonsterKind::Bomber => 19.0,
            MonsterKind::Shaman => 18.0,
            MonsterKind::Boss => 22.0,
        }
    }
    pub fn reach(self) -> f32 {
        match self {
            MonsterKind::Slime => 1.5,
            MonsterKind::Wolf => 1.9,
            MonsterKind::Bat => 1.7,
            MonsterKind::Golem => 2.3,
            MonsterKind::Bomber => 1.9,
            MonsterKind::Shaman => 11.0,
            MonsterKind::Boss => 3.4,
        }
    }
    pub fn color(self) -> Color {
        match self {
            MonsterKind::Slime => Color::from_rgba(92, 176, 128, 255),
            MonsterKind::Wolf => Color::from_rgba(120, 124, 148, 255),
            MonsterKind::Bat => Color::from_rgba(96, 78, 132, 255),
            MonsterKind::Golem => Color::from_rgba(116, 112, 100, 255),
            MonsterKind::Bomber => Color::from_rgba(212, 92, 52, 255),
            MonsterKind::Shaman => Color::from_rgba(172, 176, 196, 255),
            MonsterKind::Boss => Color::from_rgba(148, 44, 52, 255),
        }
    }
    pub fn flying(self) -> bool {
        matches!(self, MonsterKind::Bat)
    }
    /// 是否夜间更活跃
    pub fn nocturnal(self) -> bool {
        matches!(self, MonsterKind::Bat | MonsterKind::Golem)
    }
    pub fn all() -> [MonsterKind; 7] {
        [
            MonsterKind::Slime,
            MonsterKind::Wolf,
            MonsterKind::Bat,
            MonsterKind::Golem,
            MonsterKind::Shaman,
            MonsterKind::Bomber,
            MonsterKind::Boss,
        ]
    }

    /// 远程怪：不贴身，站桩投射
    pub fn ranged(self) -> bool {
        matches!(self, MonsterKind::Shaman)
    }

    /// 自爆怪：贴身即爆
    pub fn suicide(self) -> bool {
        matches!(self, MonsterKind::Bomber)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AiState {
    /// 无目标，慢速巡逻
    Idle,
    /// 已察觉但还在"抬头"反应窗口内（0.25s 左右）
    Alert,
    Chase,
    Attack,
    /// 低血撤退
    Flee,
    Dead,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DropKind {
    Gold,
    Potion,
    Shard,
    /// 装备：拾取后提升护甲/武器等级
    Gear,
}

impl DropKind {
    pub fn color(self) -> Color {
        match self {
            DropKind::Gold => Color::from_rgba(230, 180, 34, 255),
            DropKind::Potion => Color::from_rgba(192, 57, 43, 255),
            DropKind::Shard => Color::from_rgba(110, 200, 216, 255),
            DropKind::Gear => Color::from_rgba(200, 160, 90, 255),
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            DropKind::Gold => "金币",
            DropKind::Potion => "药水",
            DropKind::Shard => "魂晶",
            DropKind::Gear => "装备",
        }
    }
}
