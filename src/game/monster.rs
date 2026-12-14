//! 怪物：生成、生态分布、AI 状态机、攻击判定。
//!
//! 性能纪律：实体上限 200；距玩家 >90 单位不做 AI 更新（LOD）；>130 主动回收。


use super::*;
use crate::world::Block;

const DESPAWN_D: f32 = 130.0;
/// 超出这个距离不做 AI 更新（LOD）；探针的卡态检测要按同一阈值跳过"设计上的静止"
pub(crate) const LOD_D: f32 = 92.0;

/// 巡逻离巢上限：超出就往出生点回（防止怪一路走进虚空）
const PATROL_LEASH: f32 = 13.0;
/// **追击松手距离上限（格）**：与刷怪环硬上限同值。
///
/// 为什么必须这么远：波次怪刷在**可见矩形外** 14~26 格，而 `alert_r` 最大只有 11
/// （普通怪 3.5~11），旧的 `leash = sight().max(alert_r * 1.7)` 在史莱姆上只有 11 格 ——
/// 醒来的那一步就 `d > leash` 立刻退回 Idle，等于"一波怪全在环上巡逻，玩家站着不动一只都不过来"。
/// 放宽的只有 `Chase` 的松手距离：**察觉仍要贴脸（`alert_r` 不动），回巢仍然是 13 格（`PATROL_LEASH` 不动）**。
const CHASE_LEASH_MAX: f32 = SPAWN_RING_HARD_MAX;
/// 撤退速度倍率（只用来逃跑，不参与攻击）
const FLEE_MUL: f32 = 1.08;
/// 撤退冷却（秒）：一次撤退结束后至少隔这么久才会再进，防止 flee↔chase 抖动
const FLEE_COOLDOWN: f32 = 3.0;

/// 每类怪的 AI 参数表（**唯一真相源**：状态机里不再出现魔数）。
///
/// 两个半径要分清：
/// - `alert_r`：**感知/锁定半径**，进入这个距离才"抬头 → 开追"（迟钝的怪要贴脸才醒）；
/// - `MonsterKind::sight()`：**发现半径**（现有 10~22 格），只决定"看得见多远"，
///   追太远要靠它松手回来，所以两个都用，语义不重叠。
#[derive(Clone, Copy, Debug)]
pub struct AiProfile {
    /// 感知半径（格）：进入后进"察觉"
    pub alert_r: f32,
    /// 察觉延迟（秒）：站定抬头，给玩家反应窗口
    pub alert_t: f32,
    /// 巡逻速度倍率
    pub patrol_mul: f32,
    /// 巡逻单段时长（秒），到点换方位
    pub patrol_step: f32,
    /// 追击速度倍率
    pub chase_mul: f32,
    /// 低血是否会撤退
    pub flees: bool,
    /// 撤退血量阈值（0..1）
    pub flee_hp: f32,
    /// 解除撤退的血线
    pub recover_hp: f32,
    /// 撤退保持距离（格）：跑开这么远才回头
    pub flee_break_d: f32,
    /// 是否风筝（远程保持站位、不贴脸）
    pub kites: bool,
    /// 风筝理想站位（格）
    pub keep_r: f32,
    /// 垂直漂移幅度（格），蝙蝠专用
    pub hover: f32,
}

/// 近战默认值（下表只写差异）
const AI_MELEE: AiProfile = AiProfile {
    alert_r: 4.0,
    alert_t: 0.25,
    patrol_mul: 0.32,
    patrol_step: 2.2,
    chase_mul: 1.0,
    flees: false,
    flee_hp: 0.0,
    recover_hp: 0.35,
    flee_break_d: 8.0,
    kites: false,
    keep_r: 0.0,
    hover: 0.0,
};

/// 参数表，索引 = [`kind_index`]，与 [`MonsterKind::all()`] 同序
pub const AI_PROFILES: [AiProfile; 7] = [
    // 史莱姆：迟钝（3.5 格，全场最钝）、慢
    AiProfile { alert_r: 3.5, alert_t: 0.25, patrol_mul: 0.34, patrol_step: 2.4, chase_mul: 0.62, ..AI_MELEE },
    // 疾风狼：10 格（sight 17×0.6）、快、低血会逃
    AiProfile { alert_r: 10.0, alert_t: 0.25, patrol_mul: 0.30, patrol_step: 1.5, chase_mul: 1.15, flees: true, flee_hp: 0.25, ..AI_MELEE },
    // 夜蝠：7.5 格 + 垂直漂移（起伏幅度大，近战难打）
    AiProfile { alert_r: 7.5, alert_t: 0.25, patrol_mul: 0.45, patrol_step: 1.2, chase_mul: 0.95, hover: 1.15, ..AI_MELEE },
    // 岩石傀儡：6 格、慢、高血、察觉最慢（0.35s 抬头 = 重甲笨重）
    AiProfile { alert_r: 6.0, alert_t: 0.35, patrol_mul: 0.26, patrol_step: 3.0, chase_mul: 0.72, ..AI_MELEE },
    // 骷髅法师：10.5 格、风筝保持 4~5 格、低血会退
    AiProfile { alert_r: 10.5, alert_t: 0.30, patrol_mul: 0.28, patrol_step: 2.0, chase_mul: 0.85, flees: true, flee_hp: 0.25, kites: true, keep_r: 4.5, ..AI_MELEE },
    // 爆裂虫：11 格、直线冲刺到 1.6 格自爆
    AiProfile { alert_r: 11.0, alert_t: 0.20, patrol_mul: 0.38, patrol_step: 1.8, chase_mul: 1.25, ..AI_MELEE },
    // 深渊领主：13 格、几乎不给抬头延迟（它一直在追）
    AiProfile { alert_r: 13.0, alert_t: 0.10, patrol_mul: 0.25, patrol_step: 3.0, chase_mul: 1.0, ..AI_MELEE },
];

/// `MonsterKind` → 参数表下标（与 `MonsterKind::all()` 同序）
#[inline]
pub fn kind_index(kind: MonsterKind) -> usize {
    match kind {
        MonsterKind::Slime => 0,
        MonsterKind::Wolf => 1,
        MonsterKind::Bat => 2,
        MonsterKind::Golem => 3,
        MonsterKind::Shaman => 4,
        MonsterKind::Bomber => 5,
        MonsterKind::Boss => 6,
    }
}

/// 取某类怪的 AI 参数（Copy，零分配）
#[inline]
pub fn ai_profile(kind: MonsterKind) -> AiProfile {
    AI_PROFILES[kind_index(kind)]
}

/// 巡逻方位：由 (id, leg) 哈希决定 —— 确定性、不会每帧抖，也不会原地打转
#[inline]
fn patrol_angle(id: u32, leg: u16) -> f32 {
    let h = hash64(((id as u64) << 17) ^ (leg as u64).wrapping_mul(0x9E37_79B9));
    (h % 4096) as f32 / 4096.0 * std::f32::consts::TAU
}

fn pick_kind(g: &Game, x: f32, z: f32) -> MonsterKind {
    let tx = x.floor() as i32;
    let tz = z.floor() as i32;
    let h = g.world.height_at(tx, tz);
    let top = g.world.block(tx, h, tz);
    let night = g.is_night();
    let lv = g.player.level;
    let r = fastrand::f32();
    let rocky = matches!(top, Block::Stone | Block::Snow | Block::Rubble | Block::Pillar);
    let sandy = matches!(top, Block::Sand);

    if rocky {
        if r < 0.45 && lv >= 2 {
            MonsterKind::Golem
        } else if r < 0.72 && lv >= 2 {
            MonsterKind::Shaman
        } else if r < 0.88 {
            MonsterKind::Bat
        } else {
            MonsterKind::Slime
        }
    } else if sandy {
        if r < 0.5 {
            MonsterKind::Slime
        } else {
            MonsterKind::Bat
        }
    } else if night {
        if r < 0.35 {
            MonsterKind::Bat
        } else if r < 0.62 {
            MonsterKind::Wolf
        } else if r < 0.82 && lv >= 2 {
            MonsterKind::Bomber
        } else {
            MonsterKind::Slime
        }
    } else if r < 0.5 {
        MonsterKind::Slime
    } else if r < 0.85 {
        MonsterKind::Wolf
    } else {
        MonsterKind::Bat
    }
}

fn make(kind: MonsterKind, pos: Vec3, id: u32) -> Monster {
    Monster {
        id,
        kind,
        pos,
        hp: kind.hp(),
        hp_max: kind.hp(),
        elite: false,
        treasure: false,
        state: AiState::Idle,
        anim: fastrand::f32() * 6.0,
        atk_cd: fastrand::f32() * 0.6,
        vel: Vec3::ZERO,
        yaw: fastrand::f32() * std::f32::consts::TAU,
        state_t: 0.0,
        wander: fastrand::f32() * std::f32::consts::TAU,
        hurt: 0.0,
        atk_wind: 0.0,
        size: kind.size(),
        dead_t: 0.0,
        bob: fastrand::f32() * 6.0,
        flee_cd: 0.0,
        home: pos,
        enraged: false,
        frenzy: false,
        wave_cd: BOSS_WAVE_PERIOD,
        wave_warn: 0.0,
        flash: 0.0,
        leg: 0,
    }
}

/// 精英怪的数值倍率。血 **1.8×**（原 2.6×，见下）、伤害 1.35×、体型 1.12×、金币 3×。
///
/// 为什么把血降到 1.8×：精英+宝箱怪会把每关**总血池**抬高，而 par 余量只有 25%。
/// 2.6× 时 L6~L8 总血池 +24~27% → **3 星打不到**（和之前那批 par 可达性同一个毛病）。
/// 1.8× 后 L8 约 +13%，余量还剩 12%。改这个数请同时跑一遍 `docs/AUDIT.md` 里的公式。
/// **只影响一只怪**，不动关卡数值表。
pub const ELITE_HP_MUL: f32 = 1.8;
pub const ELITE_DMG_MUL: f32 = 1.35;
pub const ELITE_SIZE_MUL: f32 = 1.12;
pub const ELITE_GOLD_MUL: u32 = 3;

/// 宝箱怪概率（**纯函数**）：每波 4%，与精英互斥（同一只不会既精英又宝箱）。
pub fn treasure_roll(roll: f32) -> bool {
    roll < 0.04
}

/// 把一只怪变成宝箱怪：血 ×2.5、体型 ×1.1、**永远逃跑**（不还手），死了必掉好货。
pub const TREASURE_HP_MUL: f32 = 1.6;

pub fn promote_to_treasure(m: &mut Monster) {
    if m.treasure || m.elite {
        return;
    }
    m.treasure = true;
    m.hp_max *= TREASURE_HP_MUL;
    m.hp = m.hp_max;
    m.size *= 1.1;
}

/// 精英概率（**纯函数**）：基础 6%，每关 +1%，上限 15%。
/// 单测钉住"第 1 关不低于 6%、第 8 关不超过 15%、单调不减"。
pub fn elite_chance(level: u8) -> f32 {
    (0.06 + 0.01 * level.saturating_sub(1) as f32).min(0.15)
}

/// 按概率决定某只怪是否精英（**纯函数**：给定 `roll` 结果确定）。
pub fn elite_roll(level: u8, roll: f32) -> bool {
    roll < elite_chance(level)
}

/// 把一只怪提升成精英（血/体型立刻改；伤害与金币在读的时候按倍率算）
pub fn promote_to_elite(m: &mut Monster) {
    if m.elite {
        return;
    }
    m.elite = true;
    m.hp_max *= ELITE_HP_MUL;
    m.hp = m.hp_max;
    m.size *= ELITE_SIZE_MUL;
}

/// 一波怪只数范围（含端点）：成群出现，不是均匀散点
pub const WAVE_MIN: usize = 6;
pub const WAVE_MAX: usize = 10;
// ---------------------------------------------------------------- 刷怪环（跟着视野走）

/// 刷怪环硬上限（格）：极端宽屏也不许把怪刷到天涯（同时也保证在 LOD/回收半径内）
pub const SPAWN_RING_HARD_MAX: f32 = 26.0;
/// 刷怪环下限地板（格）：任何设备都不许贴脸刷
pub const SPAWN_RING_MIN_FLOOR: f32 = 8.0;
/// `ring_max = max(half_w, half_h) + SPAWN_RING_PAD`
const SPAWN_RING_PAD: f32 = 2.0;
/// `ring_min = ring_max × SPAWN_RING_RATIO`（再抬到 `SPAWN_RING_MIN_FLOOR`）
const SPAWN_RING_RATIO: f32 = 0.6;
/// 出框余量（格）：刷怪点至少比可见矩形边缘再远 1 格
const SPAWN_RING_OUTSIDE_PAD: f32 = 1.0;

/// 与 `main::fit_zoom` **同一公式**（纯函数版）：屏幕越宽显示格数越多，zoom 越接近 1。
///
/// 为什么必须在这里重复一份：`zoom` 是 `main` 的相机状态，`Game::update(dt)` 拿不到；
/// 而刷怪点必须"跟着当前视口"，所以只能由 `src/game/**` 自己从屏幕尺寸推。
/// 公式是纯函数（无随机、无帧状态），两边同步；`fit_zoom` 真改了这里要跟着改。
pub fn fit_zoom_for(w: f32, h: f32) -> f32 {
    let target_cols = if w > h * 1.15 { 24.0 } else { 18.0 };
    let want = w / (crate::art::TILE as f32 * target_cols);
    let z = want.clamp(1.1, 3.0);
    (z * 4.0).round() / 4.0
}

/// 给定屏幕尺寸（逻辑像素）→ **可见矩形半宽/半高（格）**。纯函数，单测直接用。
pub fn view_half_tiles_for(w: f32, h: f32) -> (f32, f32) {
    let zoom = fit_zoom_for(w, h);
    let tile_px = crate::art::TILE as f32 * zoom;
    let hw = (w * 0.5 / tile_px).max(1.0);
    let hh = (h * 0.5 / tile_px).max(1.0);
    (hw, hh)
}

/// 当前视口的可见半宽/半高（格）。渲染器中心 = 玩家，所以"可见矩形"= 以玩家为心的 ±hw/±hh。
///
/// 单测里**没有 macroquad 上下文**（`screen_width()` 会 panic），所以测试构建退回一组固定
/// 默认尺寸 —— 被测主体是纯函数 [`view_half_tiles_for`] / [`spawn_ring`] / [`ring_offset`]，
/// 它们不读任何全局状态，`cargo test` 里照样确定性可复现。
pub fn view_half_tiles() -> (f32, f32) {
    #[cfg(test)]
    let (w, h) = (1024.0_f32, 600.0_f32);
    #[cfg(not(test))]
    let (w, h) = (screen_width(), screen_height());
    view_half_tiles_for(w, h)
}

/// 刷怪环：`[min, max]` 两圈半径（格）。**由视口推导，不写死。**
///
/// - `max = clamp(max(half_w, half_h) + 2, FLOOR, HARD_MAX)` —— 屏幕越大环越大，但 ≤ 26
/// - `min = max(max × 0.6, 8)` —— 保证不贴脸
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpawnRing {
    pub min: f32,
    pub max: f32,
}

impl SpawnRing {
    /// 该点在可见矩形外？（"至少一轴超出" —— 矩形是轴对齐的，超过任一半宽即出框）
    pub fn is_outside(&self, half_w: f32, half_h: f32, dx: f32, dz: f32) -> bool {
        dx.abs() > half_w || dz.abs() > half_h
    }
}

pub fn spawn_ring(half_w: f32, half_h: f32) -> SpawnRing {
    let hw = if half_w.is_finite() { half_w.max(0.0) } else { 0.0 };
    let hh = if half_h.is_finite() { half_h.max(0.0) } else { 0.0 };
    let max = (hw.max(hh) + SPAWN_RING_PAD)
        .min(SPAWN_RING_HARD_MAX)
        .max(SPAWN_RING_MIN_FLOOR);
    let min = (max * SPAWN_RING_RATIO).clamp(SPAWN_RING_MIN_FLOOR, max);
    SpawnRing { min, max }
}

/// 沿角度 `a` 的射线**离开可见矩形**的距离（格）：`r ≥ 这个值` 就一定不在屏幕里。
fn exit_dist(half_w: f32, half_h: f32, a: f32) -> f32 {
    let c = a.cos().abs().max(1e-4);
    let s = a.sin().abs().max(1e-4);
    (half_w.max(1.0) / c).min(half_h.max(1.0) / s)
}

/// 采一个刷怪点相对玩家的偏移（格）。**保证**：距离 ∈ [`SpawnRing::min`, `SpawnRing::max`]
/// 且落在可见矩形外（至少一轴超出）。
///
/// `angle` / `extra` 是全部随机来源（纯函数 → 单测可确定性复现）：
/// - `angle`：方向（弧度）
/// - `extra`：出框余量 0..2（→ 实际出框 1~3 格）
pub fn ring_offset(ring: &SpawnRing, half_w: f32, half_h: f32, angle: f32, extra: f32) -> (f32, f32) {
    let a = if angle.is_finite() { angle } else { 0.0 };
    let pad = SPAWN_RING_OUTSIDE_PAD + extra.clamp(0.0, 2.0);
    let d = exit_dist(half_w, half_h, a);
    // 常态：出框 pad 格，再抬到 ring_min，压到 ring_max
    let mut r = (d + pad).max(ring.min).min(ring.max);
    if r <= d {
        // 硬上限把半径压回了矩形内（极宽屏）：改走**短轴**方向出框。
        // 宁可略微超过上限，也绝不允许怪在可见矩形里凭空出现。
        let short = half_w.min(half_h);
        let along_z = half_h <= half_w;
        r = (short + pad).max(ring.min);
        let (dx, dz) = if along_z {
            let sign = if a.sin() >= 0.0 { 1.0 } else { -1.0 };
            (0.0, sign * r)
        } else {
            let sign = if a.cos() >= 0.0 { 1.0 } else { -1.0 };
            (sign * r, 0.0)
        };
        return (dx, dz);
    }
    (a.cos() * r, a.sin() * r)
}
/// 群体内部的散开半径（格）：同一波看起来是"一坨"
const WAVE_SPREAD: f32 = 2.4;

/// 同屏目标数的群体系数（割草向：比旧版更密 45%）
pub const CROWD_MUL: f32 = 1.45;
/// 夜晚密度加成：**只 +20%**（旧值 1.45 会跟等级加成相乘，直接顶穿上限）
pub const NIGHT_CROWD_MUL: f32 = 1.2;
/// 等级加成封顶：`level*2` 最多算到 20 级（+40）。
/// 20 级之后玩家已经一下一片，再多怪只是负载，不加爽快。
pub const LEVEL_BONUS_CAP: u32 = 20;

/// 当前"同屏目标怪数"（唯一真源，spawner 与单测都读它）：
/// `(画质基础 + min(等级,20)*2) × 群体系数 × (夜晚 ? 1.2 : 1.0)`，最后 `.min(MONSTER_CAP)`。
///
/// 最坏组合（最高档 30 / 夜晚 / 20 级）：`(30+40)×1.45×1.2 = 121.8` → **截断到 64**。
pub fn crowd_target(g: &Game) -> usize {
    let lv = g.player.level.min(LEVEL_BONUS_CAP) as usize;
    let base = g.monster_target + lv * 2;
    let night = if g.is_night() { NIGHT_CROWD_MUL } else { 1.0 };
    ((base as f32 * CROWD_MUL * night).min(MONSTER_CAP as f32)) as usize
}

/// 波次间隔（秒）：随本局进度缩短 —— 前 30s 稀疏（6.0s），之后越来越密（≈2.2s）
pub fn wave_interval(run_t: f32) -> f32 {
    // 2026-12-10 节奏批：**par 时间原本在数学上不可达**（缺口 2.6~3.9 倍）。
    // 实测推导：可持续击杀率 = 波均只数 / 波间隔；旧值 6.0→2.2s × 4~8 只
    // = 1.05~2.73 只/秒，而一关要求 3.0~4.83 只/秒 → 第 3 星（用时 ≤ par）8 关全不可能。
    // 新值 2.4→1.1s × 6~10 只 = 2.5~9 只/秒，按各关 par 积分算下来
    // **最难的 L8 也有 1.25 倍余量**（L1 1.89 倍），3 星"难但可达"。
    let t = run_t.max(0.0);
    if t < 30.0 {
        // 0~30s：2.4 → 2.16s（热手期也保持密度，旧值前 30s 只有 1 只/秒）
        2.4 - t * 0.008
    } else {
        // 30~300s：2.16 → 1.1s（线性收紧），之后保持 1.1s（不再无限加码）
        let k = ((t - 30.0) / 270.0).clamp(0.0, 1.0);
        2.16 - 1.06 * k
    }
}

/// 本波只数：**6~10**（2026-12-10 节奏批：4~8 → 6~10，配合波间隔收紧；
/// 测试直接用 `WAVE_MIN..=WAVE_MAX` 断言）
fn wave_size() -> usize {
    WAVE_MIN + fastrand::usize(0..=(WAVE_MAX - WAVE_MIN))
}

/// BOSS 目标击杀时间（秒）：一局 10 分钟里高潮占 3~5%
pub const BOSS_TTK_TARGET: f32 = 25.0;
/// 割草期连杀加成的期望值（**只用来估 DPS**，不参与真实伤害结算）
pub const COMBO_EXPECT: f32 = 0.25;

/// BOSS 血量**地板**（纯等级线性）：任何情况下都不低于旧值 480+24/级。
pub fn boss_hp_for(level: u32) -> f32 {
    MonsterKind::Boss.hp() + 24.0 * level.saturating_sub(1) as f32
}

/// 玩家当前 DPS 估算（全部复用现成面板/常量，不新造成长公式）：
/// `面板 atk ÷ 实际挥击周期 × 暴击期望 × 连杀期望`
///
/// - 挥击周期 = max(普攻 CD, 挥击动画 / 职业攻速)；两者谁长谁说了算
/// - 暴击期望 = 1 + 暴击率 ×(暴击倍率−1)
/// - 连杀期望：割草时平均按 +25%（`COMBO_EXPECT`）估，别把 BOSS 血量算成"全程 100 连"
pub fn player_dps_est(g: &Game) -> f32 {
    let p = &g.player;
    let cls = p.class;
    let swing = crate::game::SWING_DUR / cls.atk_speed_mult().max(0.6);
    let period = attack_cd_for(cls).max(swing).max(0.05);
    let crit = 1.0 + p.crit_chance(0.18) * (p.crit_dmg() - 1.0);
    p.atk_power() / period * crit * (1.0 + COMBO_EXPECT)
}

/// BOSS 血量：`max(等级地板, 目标秒数 × 当前 DPS)`。
///
/// 为什么按 DPS 反推：纯等级线性追不上玩家的伤害曲线（攻 13→108 是 8.3×，
/// 等级地板只涨 1.45×），实测关底 BOSS 2.2 秒就死。按 DPS 反推能把
/// **击杀时间**钉在 [`BOSS_TTK_TARGET`] 附近，装备飞跃也不会把高潮打没。
pub fn boss_hp_for_game(g: &Game) -> f32 {
    (BOSS_TTK_TARGET * player_dps_est(g)).max(boss_hp_for(g.player.level))
}

/// BOSS 狂乱阶段全屏冲击波：半径（格）与周期（秒）
pub const BOSS_WAVE_R: f32 = 11.0;
const BOSS_WAVE_PERIOD: f32 = 8.0;
const BOSS_WAVE_WARN: f32 = 0.8;

/// 单测用：造一只指定种类/位置的怪（`make` 是私有实现细节，测试走这个薄封装）
#[cfg(test)]
pub fn make_for_test(kind: MonsterKind, pos: Vec3, id: u32) -> Monster {
    make(kind, pos, id)
}

pub fn spawn_initial(g: &mut Game, n: usize) {
    let c = g.player.pos;
    // 开局这批也要"看得见"：旧版 5~34 格，最远那圈 10 秒都进不了屏幕
    // （割草的第一波不该是"走路模拟器"）。现在贴着波次环：出框 7~16 格。
    for _ in 0..n {
        spawn_near(g, c, SPAWN_RING_MIN_FLOOR, SPAWN_RING_HARD_MAX.min(16.0));
    }
}

pub fn spawn_near(g: &mut Game, center: Vec3, rmin: f32, rmax: f32) {
    if g.monsters.len() >= MONSTER_CAP {
        return;
    }
    for _ in 0..24 {
        let a = fastrand::f32() * std::f32::consts::TAU;
        let r = rmin + fastrand::f32() * (rmax - rmin);
        let x = center.x + a.cos() * r;
        let z = center.z + a.sin() * r;
        if !g.world.walkable(x, z) {
            continue;
        }
        let y = g.world.surface_y(x, z);
        if y <= crate::world::SEA_LEVEL as f32 + 1.0 {
            continue;
        }
        let kind = pick_kind(g, x, z);
        let id = g.next_id;
        g.next_id += 1;
        let mut m = make(kind, vec3(x, y, z), id);
        if kind.flying() {
            m.pos.y += 1.6;
        }
        g.monsters.push(m);
        return;
    }
}

/// 守村模式（`siege.rs`）的**单测**用：在指定点刷一只指定种类的怪，并直接进入追击。
///
/// `#[cfg(test)]`：正常游玩里守村的刷怪走 `spawn_near`（村外一圈），这个只给确定性摆位用。
///
/// 为什么不走 `spawn_near`：守村要按种类摆位取证（傀儡 30 血才看得出"掉血"而不是"一箭死"），
/// 而 `spawn_near` 的种类由 `pick_kind` 当场随地形/昼夜决定。
#[cfg(test)]
pub(crate) fn spawn_siege_mob(g: &mut Game, kind: MonsterKind, pos: Vec3) -> bool {
    if g.monsters.len() >= MONSTER_CAP {
        return false;
    }
    let id = g.next_id;
    g.next_id += 1;
    let mut m = make(kind, pos, id);
    m.state = AiState::Chase;
    if kind.flying() {
        m.pos.y += 1.6;
    }
    g.monsters.push(m);
    true
}

/// 在**指定坐标**刷 n 只怪（洞穴巢穴用：world 给的是洞里地板上一格的落点，
/// 不能用 `surface_y` 反推，那是地表高度）。
/// 返回实际刷出的只数（受 `MONSTER_CAP` 与落脚合法性限制）。
pub fn spawn_at(g: &mut Game, pos: Vec3, n: usize) -> usize {
    let mut placed = 0usize;
    for i in 0..n {
        if g.monsters.len() >= MONSTER_CAP {
            break;
        }
        // 小范围抖动，避免同一格叠成一坨；落在洞里就原地
        let a = i as f32 * 2.1 + fastrand::f32() * 0.8;
        let (x, z) = (pos.x + a.cos() * 0.7, pos.z + a.sin() * 0.7);
        let (x, z) = if g.world.walkable(x, z) { (x, z) } else { (pos.x, pos.z) };
        let kind = pick_kind(g, x, z);
        let id = g.next_id;
        g.next_id += 1;
        let mut m = make(kind, vec3(x, pos.y, z), id);
        if kind != MonsterKind::Boss && elite_roll(g.current_level().id, fastrand::f32()) {
            promote_to_elite(&mut m);
        }
        if kind.flying() {
            m.pos.y += 1.6;
        }
        // 巢穴怪：出生点就是巢，脱战后会回来
        m.home = vec3(x, pos.y, z);
        g.monsters.push(m);
        placed += 1;
    }
    placed
}

/// 维持生态密度：目标数量随等级增长，远处怪回收，偶尔刷 Boss
pub fn spawner(g: &mut Game, dt: f32) {
    g.spawn_t += dt;
    g.boss_t += dt;

    // 回收（0.5s 一次即可）：走远的 / 尸体到时的
    if g.spawn_t >= 0.5 {
        g.spawn_t = 0.0;
        let pp = g.player.pos;
        g.monsters.retain(|m| {
            if m.state == AiState::Dead {
                return m.dead_t > 0.0;
            }
            flat_dist(m.pos, pp) < DESPAWN_D
        });
    }

    // ---- 波次：4~8 只成群出现，间隔随本局进度收紧 ----
    g.wave_t += dt;
    let target = crowd_target(g);
    if g.wave_t >= wave_interval(g.run_t) && g.monster_count() < target {
        g.wave_t = 0.0;
        spawn_wave(g);
    }

    // Boss：每 90 秒在 40~60 格处刷一只（血量按等级缩放，别把它打成 5 分钟马拉松）
    if g.boss_t > 90.0 && g.player.level >= 3 {
        g.boss_t = 0.0;
        let _ = spawn_boss_near(g, 40.0, 48.0);
    }
}

/// 某 XZ 上"能站人"的脚底高度。
///
/// - 玩家在洞穴里（头顶被实心压住）：**不许用 `surface_y`**（那是地表高度，会把 BOSS
///   放到洞顶/地表去，玩家在洞里永远打不到），沿玩家当前高度往下找第一层实心地板，
///   并检查上方两格净空；
/// - 地表：走 `surface_y` 并要求高于海平面（不许刷进水里）。
fn stance_y(g: &Game, x: f32, z: f32, in_cave: bool) -> Option<f32> {
    if !g.world.walkable(x, z) {
        return None;
    }
    let tx = x.floor() as i32;
    let tz = z.floor() as i32;
    if in_cave {
        let py = g.player.pos.y;
        let from = (py + 2.0) as i32;
        let to = (py - 6.0) as i32;
        for y in (to..=from).rev() {
            if g.world.block(tx, y, tz).solid() {
                let clear = !g.world.block(tx, y + 1, tz).solid() && !g.world.block(tx, y + 2, tz).solid();
                return if clear { Some(y as f32 + 1.0) } else { None };
            }
        }
        return None;
    }
    let y = g.world.surface_y(x, z);
    if y <= crate::world::SEA_LEVEL as f32 + 1.0 {
        return None;
    }
    Some(y)
}

/// 关底 BOSS 落点（纯搜索，不刷怪）。搜索顺序：
///
/// 1. 玩家 `min..max` 环上 8 方向 × 3 个半径（`min` / 中点 / `max`）；
/// 2. **退化路径**：8 方向 × 半径 8/12/16/20，按半径由近到远取第一个"能站"的格
///    （旧版是无条件 `(c.x + max + 4, c.z)` —— 可能直接落进水里/墙里 = BOSS 永不可达）；
/// 3. 玩家脚下（玩家站得住的地方 BOSS 一定站得住）。
fn boss_spot(g: &Game, min: f32, max: f32) -> Option<Vec3> {
    let c = g.player.pos;
    // "头顶被实心方块压住 ≈ 洞穴/室内"（与 `lights.rs` 的洞穴补光同一判据）
    let in_cave = g
        .world
        .block(c.x.floor() as i32, (c.y + 2.2) as i32, c.z.floor() as i32)
        .solid();
    let base = fastrand::f32() * std::f32::consts::TAU;
    let dirs = |r: f32| {
        (0..8).map(move |k| {
            let a = base + k as f32 * std::f32::consts::TAU / 8.0;
            (c.x + a.cos() * r, c.z + a.sin() * r)
        })
    };
    for r in [min, (min + max) * 0.5, max] {
        for (x, z) in dirs(r) {
            if let Some(y) = stance_y(g, x, z, in_cave) {
                return Some(vec3(x, y, z));
            }
        }
    }
    for r in [8.0_f32, 12.0, 16.0, 20.0] {
        for (x, z) in dirs(r) {
            if let Some(y) = stance_y(g, x, z, in_cave) {
                return Some(vec3(x, y, z));
            }
        }
    }
    stance_y(g, c.x, c.z, in_cave).map(|y| vec3(c.x, y, c.z))
}

/// 刷一只关底 BOSS：在玩家 `min..max` 格环上找一个**可站立**点放下，8 个方向都站不了就
/// 走 [`boss_spot`] 的退化路径（最近可站格 → 玩家脚下），**绝不返回"刷在水里/墙里"的落点**。
/// 返回 BOSS 的实体 id（`run` 结构要记住它，用来判定"关底已死 → 通关"）。
/// 血按 `boss_hp_for(level)` 缩放（线性，不追着玩家涨）。
pub fn spawn_boss_near(g: &mut Game, min: f32, max: f32) -> Option<u32> {
    let id = spawn_boss_near_quiet(g, min, max)?;
    g.log("远处传来咆哮……深渊领主出现了");
    g.show_banner("深渊领主 出现", "关底 BOSS 已苏醒");
    crate::input::sfx(8);
    Some(id)
}

/// 静默版：只刷实体，**不弹横幅、不打日志、不放音效**。
/// 关底 BOSS 被"跑出视野回收"后每 3 秒重刷一次，用会播报的版本就是每 3 秒刷屏一次。
pub fn spawn_boss_near_quiet(g: &mut Game, min: f32, max: f32) -> Option<u32> {
    let spot = boss_spot(g, min, max)?;
    let id = g.next_id;
    g.next_id += 1;
    let mut m = make(MonsterKind::Boss, spot, id);
    let hp = boss_hp_for_game(g);
    m.hp = hp;
    m.hp_max = hp;
    m.state = AiState::Chase;
    g.monsters.push(m);
    Some(id)
}

/// 放一波怪（4~8 只）。**成群**：先抽一个群体中心（玩家 `ring.min..ring.max` 格、
/// 且**在可见矩形之外**、可站立），再在中心 2.4 格内散开（散开点若落回屏幕内则退回中心）；
/// 一波最多 1 只精英，其余全是"1 下死"的小怪。
/// 返回实际放出的只数（受 `MONSTER_CAP` 限制）。
pub fn spawn_wave(g: &mut Game) -> usize {
    let cap_left = MONSTER_CAP.saturating_sub(g.monsters.len());
    if cap_left == 0 {
        return 0;
    }
    let want = wave_size().min(cap_left);
    let c = g.player.pos;
    // 刷怪环跟着当前视口（可见半宽/半高）：手机竖屏 ~8~14 格，桌面宽屏最多顶到 26
    let (half_w, half_h) = view_half_tiles();
    let ring = spawn_ring(half_w, half_h);

    // 群体中心
    let mut center: Option<Vec3> = None;
    for _ in 0..24 {
        let a = fastrand::f32() * std::f32::consts::TAU;
        let extra = fastrand::f32() * 2.0;
        let (dx, dz) = ring_offset(&ring, half_w, half_h, a, extra);
        // 双保险：偏移必须真的在可见矩形外（`ring_offset` 已保证，这里防回归）
        if !ring.is_outside(half_w, half_h, dx, dz) {
            continue;
        }
        let x = c.x + dx;
        let z = c.z + dz;
        if !g.world.walkable(x, z) {
            continue;
        }
        let y = g.world.surface_y(x, z);
        if y <= crate::world::SEA_LEVEL as f32 + 1.0 {
            continue;
        }
        center = Some(vec3(x, y, z));
        break;
    }
    let Some(center) = center else {
        return 0;
    };

    let mut placed = 0usize;
    let mut elite_used = false;
    for _ in 0..want {
        if g.monsters.len() >= MONSTER_CAP {
            break;
        }
        // 中心附近散开（找得到可行走点，找不到就退化到中心）。
        // 散开点也必须仍在可见矩形外：否则中心在框外、散开的某只却被推进屏幕里"凭空出现"。
        let mut spot = center;
        for _ in 0..6 {
            let a = fastrand::f32() * std::f32::consts::TAU;
            let r = fastrand::f32() * WAVE_SPREAD;
            let (x, z) = (center.x + a.cos() * r, center.z + a.sin() * r);
            if !ring.is_outside(half_w, half_h, x - c.x, z - c.z) {
                continue;
            }
            // 也不许散到"贴脸半径"以内：视口很扁时"出矩形"可能只有 6~7 格
            if (x - c.x).hypot(z - c.z) < SPAWN_RING_MIN_FLOOR {
                continue;
            }
            if g.world.walkable(x, z) {
                spot = vec3(x, g.world.surface_y(x, z), z);
                break;
            }
        }
        let mut kind = pick_kind(g, spot.x, spot.z);
        // 一波最多 1 只精英（其余降级成小怪，保证"手不停"）
        if kind.elite() {
            if elite_used {
                kind = MonsterKind::Slime;
            } else {
                elite_used = true;
            }
        }
        let id = g.next_id;
        g.next_id += 1;
        let mut m = make(kind, spot, id);
        // 精英 / 宝箱怪二选一（BOSS 两者都不当，它本身就是重点）
        if kind != MonsterKind::Boss {
            let r = fastrand::f32();
            if treasure_roll(r) {
                promote_to_treasure(&mut m);
            } else if elite_roll(g.current_level().id, r) {
                promote_to_elite(&mut m);
            }
        }
        // **波次怪入场即"已发现玩家"**：它们是"冲你来的"，不是来环上巡逻的。
        // 出生点在可见矩形外 14~26 格，不可能自然进任何 `alert_r` → 不给 Chase 就是零击杀。
        // `CHASE_LEASH_MAX`（= 环硬上限）保证它们不会走两步又因为"太远"退回 Idle 巡逻。
        m.state = AiState::Chase;
        if kind.flying() {
            m.pos.y += 1.6;
        }
        g.monsters.push(m);
        placed += 1;
    }
    if placed > 0 {
        g.wave_n += 1;
        g.wave_mobs += placed as u32;
        g.wave_max = g.wave_max.max(placed as u32);
    }
    placed
}

/// 卡态观测：每帧对"参与 AI 更新"的怪记一次 XZ 位移（**只写 `Game::mob_still` 侧表**）。
///
/// 硬约束：本函数**不碰任何 AI 字段** —— 不改 `state` / `pos` / 阈值 / 寻路，
/// 只读 `pos` 与 `state`。行为不变，可观测性上去。
///
/// 判据：**在窗口内累计净位移** < [`AI_STUCK_MOVE`]（0.15 格）算"没动"，连续累计 `stuck_t`；
/// `Attack`（站桩抬手/读条）与 `Dead`（尸体）原地不动是**设计行为**，直接清零。
///
/// 为什么是"相对锚点的净位移"而不是"单帧位移"：巡逻速度 0.5~2 格/秒 ÷ 60fps ≈ 0.008~0.03
/// 格/帧，拿单帧位移当门禁会把**所有正常巡逻的怪**都算成卡住（首测 `stuck=16/17` 全是假阳性）。
/// 净位移才对应"它到底有没有挪窝"。
#[inline]
pub(crate) fn note_still(tab: &mut Vec<MobStill>, id: u32, pos: Vec3, state: AiState, dt: f32) {
    let idx = match tab.iter().position(|r| r.id == id) {
        Some(i) => i,
        None => {
            tab.push(MobStill {
                id,
                last_pos: pos,
                anchor: pos,
                stuck_t: 0.0,
                step: 0.0,
                slide_side: 1,
                wp: pos,
                wp_ok: false,
                wp_t: 0.0,
                unstuck_used: 0,
            });
            tab.len() - 1
        }
    };
    let r = &mut tab[idx];
    let dx = pos.x - r.last_pos.x;
    let dz = pos.z - r.last_pos.z;
    let step = (dx * dx + dz * dz).sqrt();
    r.last_pos = pos;
    r.step = step;
    let ax = pos.x - r.anchor.x;
    let az = pos.z - r.anchor.z;
    let net = (ax * ax + az * az).sqrt();
    if matches!(state, AiState::Attack | AiState::Dead) || net >= AI_STUCK_MOVE {
        // 攻击/尸体/真的挪窝了 → 重新起窗口
        r.anchor = pos;
        r.stuck_t = 0.0;
    } else {
        r.stuck_t += dt;
    }
}

pub fn update(g: &mut Game, dt: f32) {
    // BOSS 二阶段：血量 <50% 触发狂暴（只触发一次）
    {
        let mut rage_now = false;
        for m in g.monsters.iter_mut() {
            // 二阶段：血量 < 50% 狂暴。`enraged` 是真实状态字段（曾用 size >= 3.0 推断，
            // 含义被混淆：体型只是视觉表现，任何给 size 赋值的改动都会误触发/漏触发）
            if m.kind == MonsterKind::Boss && m.state != AiState::Dead && m.hp / m.hp_max < 0.5 && !m.enraged {
                m.enraged = true;
                m.size = 3.0;      // 体型变大（纯视觉，跟随 enraged）
                m.atk_cd = 0.0;    // 立刻能出手
                rage_now = true;
            }
        }
        // 三阶段：血量 <20% 进入狂乱（一次性），并开启冲击波循环
        let mut frenzy_now = false;
        for m in g.monsters.iter_mut() {
            if m.kind == MonsterKind::Boss
                && m.state != AiState::Dead
                && m.hp / m.hp_max < 0.2
                && !m.frenzy
            {
                m.frenzy = true;
                m.size = 3.4;
                m.atk_cd = 0.0;
                m.wave_cd = BOSS_WAVE_WARN;
                frenzy_now = true;
            }
        }
        if frenzy_now {
            g.show_banner("深渊领主 · 狂乱", "它开始不计后果地砸地");
            g.log("BOSS 进入狂乱状态！");
            crate::input::sfx(8);
            g.push_ring(g.player.pos, 0.5, 9.0, 0.7, Color::new(1.0, 0.75, 0.25, 0.95), 6.0);
            g.boss_shake();
        }

        // 冲击波：预警 0.8s → 落地（半径 BOSS_WAVE_R 内造成伤害）→ 8s 冷却
        let mut wave_hit: Option<(Vec3, f32)> = None;
        for m in g.monsters.iter_mut() {
            if m.kind != MonsterKind::Boss || m.state == AiState::Dead || !m.frenzy {
                continue;
            }
            if m.wave_warn > 0.0 {
                m.wave_warn -= dt;
                if m.wave_warn <= 0.0 {
                    m.wave_warn = 0.0;
                    m.wave_cd = BOSS_WAVE_PERIOD;
                    wave_hit = Some((m.pos, BOSS_WAVE_R));
                }
            } else {
                m.wave_cd -= dt;
                if m.wave_cd <= 0.0 {
                    m.wave_warn = BOSS_WAVE_WARN;
                }
            }
        }
        if let Some((pos, r)) = wave_hit {
            g.push_ring(pos, 0.6, r, 0.55, Color::new(1.0, 0.35, 0.2, 0.95), 7.0);
            g.log("冲击波落地！");
            crate::input::sfx(9);
            g.boss_shake();
            if flat_dist(pos, g.player.pos) <= r && !g.player.dead {
                crate::game::combat::monster_hit_player(g, 28.0, pos);
            }
        }

        if rage_now {
            g.show_banner("深渊领主 · 狂暴", "血量过半，速度与攻击大幅提升");
            g.log("BOSS 进入狂暴状态！");
            crate::input::sfx(8);
            g.push_ring(g.player.pos, 0.5, 7.0, 0.6, Color::new(1.0, 0.35, 0.3, 0.9), 5.0);
            g.boss_shake(); // 阶段转换：最大屏抖（0.25s）
        }
    }
    let pp = g.player.pos;
    let player_dead = g.player.dead;
    let player_lv = g.player.level;
    // ---- 守村模式：把 AI 的"猎物点"从玩家换成村中心 ----
    //
    // 不给 `Monster` 加 `target` 字段，是因为 `Monster { .. }` 的字面量还出现在
    // `src/main.rs` 与 `src/game/lights.rs`（两个文件都不归本改动碰，加字段会编译崩）。
    // 这里一次 `Copy` 读出 `Option<Vec3>`，四段状态机一个结构都不改：
    //   Idle/Alert 的"察觉到谁"、Chase 的"往哪走"、Attack 的"站在谁的攻击范围里"
    //   全部跟着 `prey` / `reach` 两个局部变量走。
    let siege_prey: Option<Vec3> = if g.mode == GameMode::Siege && g.siege.active() {
        Some(g.siege.center_pos())
    } else {
        None
    };

    let mut attacks: Vec<(f32, Vec3)> = Vec::new();
    let mut fireballs: Vec<(Vec3, f32)> = Vec::new();
    let mut boom: Vec<Vec3> = Vec::new();
    // 夜间攻击力 +30%（在借用 world 之前算好）
    let night_k = if g.is_night() { 1.3 } else { 1.0 };
    let world = &g.world;
    // 累计计数（循环内不能借用 g，先记局部）
    let mut n_alert: u32 = 0;
    let mut n_flee: u32 = 0;
    let mut n_kite: u32 = 0;
    // 本帧剩余"脱困瞬移"额度（层 4 的全局闸：一帧最多 1 只怪脱困，防雪崩/防瞬移穿场）
    let mut unstuck_budget: u32 = 1;

    for m in g.monsters.iter_mut() {
        m.anim += dt;
        m.bob += dt;
        m.hurt = (m.hurt - dt).max(0.0);
        m.atk_cd -= dt;

        if m.state == AiState::Dead {
            m.dead_t -= dt;
            m.pos.y += dt * 0.4; // 尸体上浮一点，随后消失
            continue;
        }

        // 守村模式里每一只怪都是"冲村来的"：猎物点 = 村中心，且没有"跑掉"这一说
        let siege = siege_prey.is_some();
        let prey = siege_prey.unwrap_or(pp);
        let prey_dead = if siege { false } else { player_dead };
        let d = flat_dist(m.pos, prey);
        if d > LOD_D {
            // LOD 外不做 AI 更新（下面直接 `continue`），卡态计时同步清零：
            // 否则"设计上的静止"会被记成卡住，`max_stuck_s` 全是 92 格外的噪声
            if let Some(r) = g.mob_still.iter_mut().find(|r| r.id == m.id) {
                r.stuck_t = 0.0;
                r.step = 0.0;
                r.anchor = m.pos;
                // 同步 `last_pos`：否则重新进入 LOD 的那一帧会拿几十帧前的旧位置算
                // 位移，`avg_speed` 上出现一次假尖峰（首测 frame=60 上见过 13.5/格秒）
                r.last_pos = m.pos;
            }
            continue;
        }

        let ai = ai_profile(m.kind);
        // 贴身/攻击半径：守村时怪停在"村口 2 格"，不是停在"玩家身边"
        let reach = if siege {
            crate::game::siege::VILLAGE_REACH
        } else {
            m.kind.reach() + 0.35
        };
        let hp_frac = if m.hp_max > 0.0 { m.hp / m.hp_max } else { 0.0 };
        m.state_t += dt;

        // 爆裂虫：贴身即爆（无视攻击冷却，直接给一次大伤害并死亡）
        if m.kind.suicide() && !prey_dead && !siege && d < 1.6 {
            let dmg = m.kind.atk() * (1.0 + 0.06 * player_lv as f32) * night_k
                * if m.elite { ELITE_DMG_MUL } else { 1.0 };
            attacks.push((dmg, m.pos));
            boom.push(m.pos);
            m.state = AiState::Dead;
            m.dead_t = 0.05;
            continue;
        }

        // ---- 低血撤退（只有参数表里 flees 的怪会触发）----
        // 进逃条件必须带"还在威胁范围内 + 冷却好了"：否则逃到 8 格外 → 退回 Chase
        // → 下一帧又满足 hp<25% → 再逃，每帧来回切（实测 12s 里重复进逃 900+ 次）。
        m.flee_cd = (m.flee_cd - dt).max(0.0);
        // 宝箱怪：**只要玩家在 14 格内就进逃跑**（不看血量），这是它的全部行为
        if m.treasure && !prey_dead && !siege && d <= 14.0 && !matches!(m.state, AiState::Flee) {
            m.state = AiState::Flee;
            m.state_t = 0.0;
            m.atk_wind = 0.0;
        }
        if ai.flees
            && !prey_dead
            && !siege
            && hp_frac < ai.flee_hp
            && d <= ai.flee_break_d
            && m.flee_cd <= 0.0
            && !matches!(m.state, AiState::Flee)
        {
            m.flee_cd = FLEE_COOLDOWN;
            m.state = AiState::Flee;
            m.state_t = 0.0;
            m.atk_wind = 0.0;
            n_flee += 1;
        }

        // ---- 四段状态机：巡逻(Idle) → 察觉(Alert) → 追击(Chase/Attack) → 撤退(Flee) ----
        match m.state {
            AiState::Idle => {
                // 进入锁定半径：站定抬头（这一帧不动，把反应窗口留给玩家）
                if !prey_dead && d < ai.alert_r {
                    m.state = AiState::Alert;
                    n_alert += 1;
                    // 察觉到的那一帧也算进反应时间（否则 0.25s 会变成 0.25s + 1 帧）
                    m.state_t = dt;
                    m.atk_wind = 0.0;
                } else {
                    // 巡逻：方位由 (id, leg) 哈希决定，到点换一段；离巢太远就往回走
                    if m.state_t >= ai.patrol_step {
                        m.state_t = 0.0;
                        m.leg = m.leg.wrapping_add(1);
                    }
                    let ang = if flat_dist(m.pos, m.home) > PATROL_LEASH {
                        (m.home.z - m.pos.z).atan2(m.home.x - m.pos.x)
                    } else {
                        patrol_angle(m.id, m.leg)
                    };
                    let dir = vec3(ang.cos(), 0.0, ang.sin());
                    let sp = m.kind.speed() * ai.patrol_mul;
                    // 撞墙就立刻换一段方位（别原地打转）
                    if !step_monster(world, m, dir * sp, dt) {
                        m.leg = m.leg.wrapping_add(1);
                        m.state_t = 0.0;
                    }
                }
            }
            AiState::Alert => {
                // 抬头：不移动，只转身面向玩家
                m.yaw = (prey.z - m.pos.z).atan2(prey.x - m.pos.x);
                if m.state_t >= ai.alert_t {
                    // 反应完：够近就开追，否则继续巡逻（迟钝怪醒一下就睡回去）
                    if !prey_dead && d <= ai.alert_r {
                        m.state = AiState::Chase;
                    } else {
                        m.state = AiState::Idle;
                    }
                    m.state_t = 0.0;
                }
            }
            AiState::Chase => {
                // 守村怪一旦上路就死死盯住村子（无限松手距离）；正常模式沿用旧值
                let leash = if siege {
                    f32::MAX
                } else {
                    CHASE_LEASH_MAX.max(m.kind.sight()).max(ai.alert_r * 1.7)
                };
                if prey_dead || d > leash {
                    m.state = AiState::Idle;
                    m.state_t = 0.0;
                } else if ai.kites && !siege {
                    // 远程：保持 keep_r ± 1 的站位，不贴脸（察觉后不再靠近）
                    if d < ai.keep_r - 1.0 {
                        let back = flat(m.pos - prey).normalize_or_zero();
                        step_monster(world, m, back * (m.kind.speed() * 0.85), dt);
                        n_kite += 1;
                    } else if d > ai.keep_r + 1.5 {
                        let dir = flat(prey - m.pos).normalize_or_zero();
                        step_monster(world, m, dir * (m.kind.speed() * ai.chase_mul), dt);
                    } else {
                        m.state = AiState::Attack;
                        m.state_t = 0.0;
                    }
                } else if d <= reach {
                    m.state = AiState::Attack;
                    m.state_t = 0.0;
                } else {
                    let rage = if m.frenzy {
                        1.4 * 1.2
                    } else if m.enraged {
                        1.4
                    } else {
                        1.0
                    };
                    let sp = m.kind.speed() * ai.chase_mul * rage;
                    // 层 1→2→3：直冲 / 对角 / 侧滑 / 局部绕行（见 `chase_step`）
                    chase_step(world, m, prey, sp, dt, &mut g.mob_still);
                }
            }
            AiState::Attack => {
                let far = if ai.kites && !siege {
                    d > reach + 1.45 || d < ai.keep_r - 1.5
                } else {
                    d > reach + 1.45
                };
                if prey_dead || far {
                    m.state = AiState::Chase;
                    m.atk_wind = 0.0;
                } else if m.kind.ranged() {
                    // 法师站桩读条，不贴脸
                    if m.atk_wind <= 0.0 && m.atk_cd <= 0.0 {
                        m.atk_wind = 0.55;
                        m.atk_cd = (1.7 + fastrand::f32() * 0.6) * if m.frenzy { 0.75 } else { 1.0 };
                    }
                    if m.atk_wind > 0.0 {
                        m.atk_wind -= dt;
                        // 守村模式：法师也只在村口站着啃村血，不朝玩家喷火球
                        if !siege && m.atk_wind <= 0.0 && m.atk_cd > 0.0 {
                            fireballs.push((m.pos + vec3(0.0, 1.1, 0.0), m.kind.atk() * (1.0 + 0.06 * player_lv as f32) * night_k));
                        }
                    }
                } else {
                    // 抬手 → 命中
                    if m.atk_wind <= 0.0 && m.atk_cd <= 0.0 {
                        m.atk_wind = 0.32;
                        m.atk_cd = (1.15 + fastrand::f32() * 0.5) * if m.frenzy { 0.75 } else { 1.0 };
                    }
                    if m.atk_wind > 0.0 {
                        m.atk_wind -= dt;
                        // 守村模式：怪啃的是村血（`siege::tick` 结算），这里不许打玩家
                        if !siege && m.atk_wind <= 0.0 && m.atk_cd > 0.0 && d < m.kind.reach() + 0.7 {
                            let dmg = m.kind.atk() * (1.0 + 0.06 * player_lv as f32) * night_k
                                * if m.elite { ELITE_DMG_MUL } else { 1.0 };
                            attacks.push((dmg, m.pos));
                        }
                    }
                }
            }
            AiState::Flee => {
                // 背对玩家跑；跑开 8 格 或 血量回到 35% 以上就回来。
                // **宝箱怪**：不看血量（永远不还手），但**玩家走远就停下** ——
                // 否则它会一路逃下去、这一段的击杀数永远凑不满（2026-12-14 自查发现）。
                let flee_done = if m.treasure {
                    prey_dead || d > ai.flee_break_d * 1.6
                } else {
                    prey_dead || d > ai.flee_break_d || hp_frac >= ai.recover_hp
                };
                if flee_done {
                    m.state = if prey_dead { AiState::Idle } else { AiState::Chase };
                    m.state_t = 0.0;
                } else {
                    let back = flat(m.pos - pp).normalize_or_zero();
                    step_monster(world, m, back * (m.kind.speed() * FLEE_MUL), dt);
                }
            }
            AiState::Dead => {}
        }

        // ---- 层 4：脱困兜底（只在"真卡住"时，且必须过 L 形走廊校验）----
        // 三层都兜不住的死局（例如凹角 + 目标在墙后 + 局部窗口里根本没有更近的可达格）
        // 才允许挪一格。额度两道：单只怪 `UNSTUCK_PER_MOB` 次 / 全场景每帧 1 次。
        if m.state == AiState::Chase && unstuck_budget > 0 {
            if let Some(i) = g.mob_still.iter().position(|r| r.id == m.id) {
                if g.mob_still[i].stuck_t >= UNSTUCK_AFTER_S
                    && g.mob_still[i].unstuck_used < UNSTUCK_PER_MOB
                {
                    if let Some((nx, nz)) = unstuck_target(world, m.pos, prey) {
                        m.pos.x = nx;
                        m.pos.z = nz;
                        unstuck_budget -= 1;
                        let r = &mut g.mob_still[i];
                        r.unstuck_used = r.unstuck_used.saturating_add(1);
                        // 挪完立刻重起窗口：这一帧的位移不算"卡"，也不算"逃课成功"
                        r.stuck_t = 0.0;
                        r.anchor = m.pos;
                        r.last_pos = m.pos;
                        r.wp_ok = false;
                        r.wp_t = 0.0;
                    }
                }
            }
        }

        // 贴地 / 漂浮（蝙蝠的垂直漂移幅度读参数表）
        if m.kind.flying() {
            let amp = if ai.hover > 0.0 { ai.hover } else { 0.35 };
            let base = world.surface_y(m.pos.x, m.pos.z) + 1.7 + (m.bob * 2.2).sin() * amp;
            m.pos.y += (base - m.pos.y) * (1.0 - (-6.0 * dt).exp());
        } else {
            let g_y = world.surface_y(m.pos.x, m.pos.z);
            m.pos.y += (g_y - m.pos.y) * (1.0 - (-14.0 * dt).exp());
        }

        // 卡态观测（只写侧表；XZ 判定，贴地/浮空的 y 抖不参与）：`ai_stuck_report()` 的数据源。
        // 放在地面吸附之后，量的是"这一帧真实走了多少格"。
        note_still(&mut g.mob_still, m.id, m.pos, m.state, dt);
    }

    g.alert_count += n_alert;
    g.flee_count += n_flee;
    g.kite_frames += n_kite;

    for b in boom {
        fx::burst(g, b, Color::from_rgba(255, 130, 60, 255), 26, 9.0);
        g.push_ring(b, 0.3, 3.4, 0.4, Color::new(1.0, 0.45, 0.2, 0.95), 5.0);
        crate::input::sfx(3);
    }
    let ptarget = g.player.pos + vec3(0.0, 0.9, 0.0);
    for (from, dmg) in fireballs {
        combat::spawn_bolt(g, from, ptarget, dmg);
    }
    for (dmg, from) in attacks {
        combat::monster_hit_player(g, dmg, from);
    }

    // 清理尸体
    g.monsters.retain(|m| !(m.state == AiState::Dead && m.dead_t <= 0.0));
    // 卡态侧表回收：只在明显多于存活怪时才重建（避免每帧一次分配）
    if g.mob_still.len() > g.monsters.len() + 8 {
        let alive: Vec<u32> = g.monsters.iter().map(|m| m.id).collect();
        g.mob_still.retain(|r| alive.contains(&r.id));
    }
}

fn step_monster(world: &crate::world::World, m: &mut Monster, vel: Vec3, dt: f32) -> bool {
    let nx = m.pos.x + vel.x * dt;
    let nz = m.pos.z + vel.z * dt;
    let mut moved = false;
    if world.walkable(nx, m.pos.z) {
        m.pos.x = nx;
        moved = true;
    }
    if world.walkable(m.pos.x, nz) {
        m.pos.z = nz;
        moved = true;
    }
    // ---- 层 1：对角兜底（卡怪修复）----
    // 轴分离移动的先天盲区：两轴各自被挡时它一格都不走，哪怕**对角那格是空的**。
    // 地形里这种"斜着能过、直走不行"的缝到处都是（两棵树/两根栅栏对角摆、水岸斜角、
    // 台阶斜缝），于是怪会永久贴死在缝口（探针实测 8.5s 不动）。
    // 只在两轴都没走成时才试，且只认"落点本身可走"，不比旧逻辑更宽松。
    if !moved && world.walkable(nx, nz) {
        m.pos.x = nx;
        m.pos.z = nz;
        moved = true;
    }
    if vel.length() > 0.05 {
        m.yaw = vel.z.atan2(vel.x);
    }
    // 撞墙的处置交给调用方（巡逻换向 / 追击侧滑），这里只报告结果
    let _ = m.state_t;
    moved
}

// ------------------------------------------------------------------ 卡怪修复（追击专用）
//
// 问题（探针实测 `[ai] stuck_where ... state=chase walk_x=false walk_z=false stuck_s=8.5`）：
// 追击用的是"贪心直冲"，一旦目标方向的两轴+对角都被挡住，它就**一格都不走**，
// 而守村模式里猎物点是固定的村中心 —— 没有"绕一下"的机制，就永远贴死在那里，
// 那一波永远清不完。
//
// 四层递进（便宜 → 贵），能停在哪层就停在哪层：
//  1. 对角（在 `step_monster` 里，所有状态共用，0 额外开销）；
//  2. 侧滑：把方向旋 ±90° 贴墙走，**记住侧边**才叫墙跟随（否则每帧重选 = 原地抖）；
//  3. 局部绕行：连续卡 `STUCK_PATH_ON_S` 才启用，拿一张以自己为中心的小距离场
//     （`PATH_WINDOW` 格）找"真能走过去"的第一格 —— 圈在栅栏里、目标在墙后时，
//     只有它能把怪从豁口带出来；
//  4. 脱困兜底：连续卡 `UNSTUCK_AFTER_S` 还在追 → 1~3 格内挪到"可站且更近"的一格。
//     单只怪上限 `UNSTUCK_PER_MOB` 次，全场景每帧最多 1 次（防雪崩），且必须过
//     `reachable_l` 的 L 形走廊校验 —— **不许穿墙、不许从栅栏外瞬移进村**。
//
// 不改的东西：追击速度、攻击距离、猎物点（`prey`）、巡逻/刷怪一概不动。

/// 卡这么久（秒）才启用局部绕行（层 3）。低于它一律走原来的直线追击，正常 AI 零开销。
pub const STUCK_PATH_ON_S: f32 = 1.0;
/// 局部绕行的航点重算间隔（秒）。由 0.35 提到 0.5：窗口从 17x17 扩到 41x41 后
/// 单次 BFS 最多贵 1.7 倍，重算频率必须同步降下来，**每怪每秒最多 2 次**。
const PATH_RECALC_S: f32 = 0.5;
/// **兜底搜索**（`fwd_step_in`）的窗口半径（格）。8 → 20：`Fence` 一道横贯 8 格，
/// 站在墙中点时豁口在 ±(8~24) 格外，17x17 的窗口**根本看不见**豁口。
///
/// 本轮起这层退居兜底：主力的搜索中心搬到了**猎物**身上（`rev_step_in`），
/// "窗口看不见豁口"这一类问题从此不可能再出现 —— 窗口边缘离怪远还是近，与豁口在哪无关。
const PATH_WINDOW: i32 = 20;
/// 绕行必须"省下"这么多（直线距离）才值得走，否则宁可侧滑。
/// **只管条件 C（最近的兜底格）**：条件 A/B 是"能到/能看见"，不以更近为前提。
const PATH_MIN_GAIN: f32 = 0.2;
/// **主力搜索**（`rev_step_in`，从猎物倒推）的节点上限。它是这一轮唯一的帧预算护栏：
/// 曼哈顿环半径 23 格铺满 = 2*23*24+1 = 1105 格，1200 正好卡在半径 23~24 之间
/// → 等价于"以猎物为中心 23 格半径内的**精确最短路**"，比旧的"以怪为中心 ±20 窗口
/// + 32 次整段直线判定"省 4~5 倍（见 `local_step_in` 的说明）。
const PATH_MAX_NODES: usize = 1200;
/// **兜底搜索**（`fwd_step_in`，旧算法）的节点上限。**故意与改动前逐字相同（1200）**：
/// 倒推够不到时（见 `PATH_REV_MAX_DIST`）走到的就是这条老路，预算不能比老路少 ——
/// 否则"远怪"会比改前更差，而这一轮的任务只是把"绕不过去"补上。
const PATH_FALLBACK_NODES: usize = 1200;
/// 倒推搜索的**启用半径**（格）。倒推的覆盖范围 = 从猎物铺 1200 节点的曼哈顿环
/// ≈ 直径 47 格，即"绕行路长 ≤ 23 步"。而路长 ≥ 直线距离，所以直线距离 > 24 格的怪
/// **一定**搜不到 —— 先用一次 `flat_dist` 挡掉，省下 4800 次 `walkable` 的白跑。
/// 实测（`tmp` 数据在报告里）：9 格栅栏 + 猎物 16 格外仍解得出来（1085 节点）。
const PATH_REV_MAX_DIST: f32 = 24.0;
/// 倒推搜索的包围盒半径（格）。节点上限先咬住，这个盒子只是"数组别开太大"的护栏：
/// 半径 24 → 49x49 = 2401 格 > 1200，上限一定先生效。
const PATH_REV_WINDOW: i32 = 24;
/// 倒推搜索里的直线判定次数上限。命中格**必然**落在怪的 8 邻里（最多 9 次），
/// 每次最多 ~6 个采样点（距离 ≤ 2 格）→ 最坏 54 次 `walkable`，可以忽略。
const REV_LOS_TRIES: u32 = 12;
/// 到猎物的直线采样上限（点）。`PATH_LOS_STEP` 格一个点，40 格 → 80 点封顶。
const PATH_LOS_SAMPLES: i32 = 80;
/// 直线通畅判定的采样步长（格）。必须 <= 1 格，否则厚度 1 格的栅栏会被"跨过去"漏判。
const PATH_LOS_STEP: f32 = 0.5;
/// 兜底 BFS 里最多做几次直线通畅判定。`los_clear` 是唯一 O(距离) 的判据（最多
/// `PATH_LOS_SAMPLES` 次 `walkable`），必须限量，否则帧预算算不出来：
/// 最坏 32 次 x 80 点 = 2560 次，加上 BFS 本体 600 x 4 = 2400 次。
/// **主力（倒推）路径上这个数是 0** —— 命中格就在怪的 8 邻里，不需要整段直线判定。
const PATH_LOS_TRIES: u32 = 32;
/// 贴墙蹭的观测窗口（秒）
const HUG_WINDOW_S: f32 = 2.0;
/// 窗口内净位移小于这个（格）= 没挪窝
const HUG_NET_MAX: f32 = 1.5;
/// 窗口内累计路程大于这个（格）= 一直在动 → 两个条件同时成立才算"来回蹭"
const HUG_PATH_MIN: f32 = 3.0;
/// 判据 B（爬行）：窗口内走的路不到"按自己的速度本该走的"这个比例 → 顶着墙挤
const HUG_CREEP_FRAC: f32 = 0.25;
/// 侧表行数上限（正常一屏 ≤ 40 只怪，撞不到；撞到就整表丢弃重来）
const HUG_TRACE_MAX: usize = 128;
/// 单帧位移超过这个（格）视为瞬移/重刷，历史作废
const HUG_JUMP_RESET: f32 = 8.0;
/// 连续这么多次"判成蹭墙 → 重算"之后，**换一侧绕**（`hug_side` 取反）。
///
/// 为什么需要它：最短路在"墙中点"这种对称地形上**左右两条一样长**，BFS 只能按
/// 邻居展开顺序打破平局。怪如果一直在同一侧蹭（那一侧可能被第二道墙/水/岩石封死），
/// 光"重算"救不了它 —— 它每次都算出同一条走不通的一侧。换侧才换得了答案。
const HUG_FLIP_AFTER: u32 = 2;
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
/// `hug=N` 探针的"当前"口径：距上一次判成蹭墙不超过这么多次 `wall_hugging` 调用。
/// 追击怪每帧一次调用（一屏 30 只 → 64 次 ≈ 2 帧），死怪/停怪的旧行会立刻过期。
const HUG_ACTIVE_CALLS: u32 = 64;
/// 连续卡这么久（秒）且仍在 Chase → 允许一次脱困瞬移（层 4）
pub const UNSTUCK_AFTER_S: f32 = 3.0;
/// 单只怪一生最多脱困次数
pub const UNSTUCK_PER_MOB: u8 = 2;
/// 脱困搜索半径（格，切比雪夫）
const UNSTUCK_RADIUS: i32 = 3;
/// 脱困落点必须比现在近这么多（格），否则宁可不动（防"挪一格白拿一次额度"）
const UNSTUCK_GAIN: f32 = 0.15;

/// 该格（整格）能不能站：中心点可走即可 —— 与引擎其它移动判定同一条语义
/// （`step_monster` 也只测落点本身）。位置永远取格心，所以不会有"半只在墙里"。
#[inline]
fn cell_free(world: &crate::world::World, tx: i32, tz: i32) -> bool {
    world.walkable(tx as f32 + 0.5, tz as f32 + 0.5)
}

/// L 形走廊校验：`(sx,sz) → (cx,cz)` 允许一次性挪动，前提是**存在一条两段直线的
/// 可走路径**（先横后竖 或 先竖后横）。两段都是整格步，所以厚度 >= 1 格的栅栏/水带
/// 一律过不去 —— 这就是"脱困不会让怪穿墙、瞬移进村"的硬保证。
fn reachable_l(world: &crate::world::World, sx: i32, sz: i32, cx: i32, cz: i32) -> bool {
    let mut a = true;
    let mut x = sx;
    while x != cx {
        x += (cx - sx).signum();
        a = a && cell_free(world, x, sz);
    }
    let mut z = sz;
    while z != cz && a {
        z += (cz - sz).signum();
        a = a && cell_free(world, cx, z);
    }
    if a {
        return true;
    }
    let mut b = true;
    let mut z = sz;
    while z != cz {
        z += (cz - sz).signum();
        b = b && cell_free(world, sx, z);
    }
    let mut x = sx;
    while x != cx && b {
        x += (cx - sx).signum();
        b = b && cell_free(world, x, cz);
    }
    b
}

/// 前方 3.2 格是否一路通畅（0.8/1.6/2.4/3.2 四点采样）——"绕行可以收工了"的判据。
///
/// 只采四个点（不是逐帧采样整段）是为了帧预算：四只怪同帧判也就是 16 次 `walkable`。
fn clear_ahead(world: &crate::world::World, pos: Vec3, dir: Vec3) -> bool {
    clear_ahead_f(&|x, z| world.walkable(x, z), pos, dir)
}

/// 同 [`clear_ahead`]，但地形谓词注入（供 `local_step_in` 与单测复用同一套判据）。
fn clear_ahead_f(free: &dyn Fn(f32, f32) -> bool, pos: Vec3, dir: Vec3) -> bool {
    if dir.length_squared() < 0.5 {
        return true;
    }
    for d in [0.8f32, 1.6, 2.4, 3.2] {
        if !free(pos.x + dir.x * d, pos.z + dir.z * d) {
            return false;
        }
    }
    true
}

/// 从 `from` 到 `to` 的**直线**是否一路可走（每 0.5 格采一个点，最多 `PATH_LOS_SAMPLES` 点）。
///
/// 为什么不能用 `clear_ahead` 判"绕行可以收工了"（本轮实测踩到的坑）：
/// `clear_ahead` 只看前方 **3.2 格**，它回答的是"我眼前有没有东西"，不是"我能不能一路
/// 冲到猎物"。于是**离墙 3.2 格以外的每一个格子都"通畅"** —— 站在栅栏西侧 4 格时，
/// 朝猎物（正东）的 3.2 格前方全是空地，判定为真，BFS 第 1 格就收工，回来的航点是
/// **朝西退一格**。实测怪原地倒退到 (-4.04,0.50)、30 秒一步没进去。
/// 真正要问的是"这条直线整段通不通"，所以第一步就得采样到猎物跟前。
fn los_clear(free: &dyn Fn(f32, f32) -> bool, from: Vec3, to: Vec3) -> bool {
    let d = flat_dist(from, to);
    if d < 0.6 {
        return true;
    }
    let n = flat(to - from) / d;
    let want = (d / PATH_LOS_STEP).ceil() as i32;
    let steps = want.min(PATH_LOS_SAMPLES);
    for i in 1..=steps {
        let t = d * i as f32 / steps as f32;
        if !free(from.x + n.x * t, from.z + n.z * t) {
            return false;
        }
    }
    true
}

/// 4 邻的**展开顺序**（只影响平局，不影响可达性）。
///
/// `side = +1` 先东后北、`side = -1` 先西后南 —— 两个方向都反，所以"沿 x 轴的长墙"
/// 和"沿 z 轴的长墙"都能被翻到另一侧（绕一段横墙要选 ±x，绕一段竖墙要选 ±z）。
/// 最短路在对称地形上左右等长，BFS 只能靠展开顺序打破平局：**这就是 `hug_side` 的
/// 作用点** —— 没有它，"换一侧绕"在代码里无处落脚。
#[inline]
fn neighbor_order(side: i8) -> [(i32, i32); 4] {
    if side >= 0 {
        [(1, 0), (0, 1), (-1, 0), (0, -1)]
    } else {
        [(-1, 0), (0, -1), (1, 0), (0, 1)]
    }
}

/// 层 3 主力（本轮新增）：**从猎物倒推**的距离场，返回**(怪朝猎物走的第一格格心,
/// 本次访问的节点数)**。
///
/// 为什么把搜索中心从"怪"搬到"猎物"（这是本轮唯一的结构性改动）：
/// * 旧算法问的是"以怪为中心 ±20 里，哪一格**能一路直线看到猎物**"。它有两笔固定开销：
///   41x41 的数组分配 + 最多 `PATH_LOS_TRIES`(32) 次整段直线判定（每次最多 80 采样点）——
///   单次最坏 ~7.4k 次 `walkable`。而且窗口边界就是答案的天花板：豁口/村口在窗口外，
///   BFS 再怎么算也只能给出"贴着墙、离猎物最近的那一格"，怪就沿墙来回蹭。
///   `PATH_WINDOW` 已经为此从 ±8 打到 ±20（打了两次补丁），说明**这个参数化本身是错的方向**。
/// * 新算法问的是"从猎物出发，走到这只怪要几步" —— **答案是精确最短路**，不是近似。
///   命中条件只需要"落在怪的 8 邻里 + 直线看得到怪"（距离 ≤ 2 格 → ≤ 6 个采样点），
///   整段直线判定从 32 次降到 ≤ 12 次、且没有一次是 O(整段距离) 的。
/// * 代价：节点数 ~ 曼哈顿环面积 ≈ 2d²（d = 怪到猎物的格距）。d=12 → ~300 节点，
///   d=23 → ~1105 节点。上限 `PATH_MAX_NODES`=1200 就卡在 d≈23，**够绕任何一段守村
///   栅栏（8 格拉直 + 60 度绕行）**。d>23 的怪不可能"绕着栅栏蹭" —— 那些交给兜底层。
/// * 附带好处：搜索中心在目标上，"豁口在窗口外"这一类几何坑**从此不可能再现**。
///
/// 返回的航点有两个来源，都是**最短路的下一跳**（不是"贪心朝目标挪一格"）：
///  * 命中格就是怪的 8 邻（它的格心可直接走到）→ 航点 = 那一格；
///  * 命中格就是怪自己的格 → 航点 = 它在 BFS 树上的**父格**（比它更靠近猎物的那一格）。
fn rev_step_in(
    from: Vec3,
    prey: Vec3,
    free: &dyn Fn(f32, f32) -> bool,
    side: i8,
) -> (Option<Vec3>, usize) {
    use std::collections::VecDeque;
    let ok = |tx: i32, tz: i32| -> bool { free(tx as f32 + 0.5, tz as f32 + 0.5) };
    let (sx, sz) = (from.x.floor() as i32, from.z.floor() as i32);
    let (px, pz) = (prey.x.floor() as i32, prey.z.floor() as i32);
    let n = PATH_REV_WINDOW * 2 + 1;
    let (x0, z0) = (px - PATH_REV_WINDOW, pz - PATH_REV_WINDOW);
    let idx = |x: i32, z: i32| -> Option<usize> {
        let (ix, iz) = (x - x0, z - z0);
        if ix < 0 || iz < 0 || ix >= n || iz >= n {
            None
        } else {
            Some((iz * n + ix) as usize)
        }
    };
    let start = match idx(px, pz) {
        Some(i) => i,
        None => return (None, 0),
    };
    // 只为回溯留父格指针：不需要 `steps`（BFS 出队序自带步数非降）
    let mut prev = vec![-2i32; (n * n) as usize];
    prev[start] = -1;
    let mut q: VecDeque<(i32, i32)> = VecDeque::new();
    q.push_back((px, pz));
    let mut nodes = 0usize;
    let mut los_tries = 0u32;
    let mut hit: Option<usize> = None;
    'bfs: while let Some((x, z)) = q.pop_front() {
        let ci = match idx(x, z) {
            Some(i) => i,
            None => continue,
        };
        for (dx, dz) in neighbor_order(side) {
            let (nx, nz) = (x + dx, z + dz);
            let ni = match idx(nx, nz) {
                Some(i) => i,
                None => continue,
            };
            if prev[ni] != -2 || !ok(nx, nz) {
                continue;
            }
            prev[ni] = ci as i32;
            nodes += 1;
            // 命中：怪自己的格，或它 8 邻里能直线看到它的一格。两者都只在 ≤2 格内判定，
            // 所以这是**唯一**的直线判定，且贵不到哪去（最坏 12 次 x 6 采样点）。
            if (nx - sx).abs() <= 1 && (nz - sz).abs() <= 1 && los_tries < REV_LOS_TRIES {
                los_tries += 1;
                let c = vec3(nx as f32 + 0.5, from.y, nz as f32 + 0.5);
                if los_clear(free, c, from) {
                    hit = Some(ni);
                    q.clear();
                    break 'bfs;
                }
            }
            if nodes >= PATH_MAX_NODES {
                q.clear();
                break;
            }
            q.push_back((nx, nz));
        }
    }
    let i = match hit {
        Some(i) => i,
        None => return (None, nodes),
    };
    // 命中格是怪自己的格 → 换成它的父格（更靠近猎物的一格）；父格是起点(猎物本格)就用猎物格
    let cell_of = |i: usize| -> (i32, i32) {
        let ix = (i as i32) % n;
        let iz = (i as i32) / n;
        (x0 + ix, z0 + iz)
    };
    let (mut wx, mut wz) = cell_of(i);
    if (wx, wz) == (sx, sz) {
        let p = prev[i];
        if p >= 0 {
            let (a, b) = cell_of(p as usize);
            wx = a;
            wz = b;
        } else {
            (wx, wz) = (px, pz);
        }
    }
    (
        Some(vec3(wx as f32 + 0.5, from.y, wz as f32 + 0.5)),
        nodes,
    )
}

/// 层 3 兜底（旧算法，语义逐字保留）：以怪为中心铺一张距离场（BFS，4 连通），返回
/// **(朝猎物走的第一格格心, 本次真的访问了几个节点)**。
///
/// 地形谓词是**注入**的（`free(x,z)`），不是为了花活：单测要在"只有一堵 8 格长栅栏"
/// 的真空地形里验证绕行（真实 `World` 没有写方块的 API，`World::block` 只读）。
/// 生产路径从 `local_step` 进来，谓词就是 `world.walkable`，语义与改动前逐字相同。
///
/// 只在 [`rev_step_in`] 够不到这只怪（怪离猎物 > 23 格）时才被调用，预算 `PATH_FALLBACK_NODES`。
///
/// 终止条件按优先级：
///  A. **走到猎物本格**（窗口里恰好包住猎物时）；
///  B. **从某格 `clear_ahead` 望向猎物一路通畅** —— 这才是"绕过这堵墙"的正解：
///     站上那一格，层 1 的直冲就重新成立，绕行当场收工；
///  C. 都没有才退化成"窗口里离猎物最近的可达格"（旧行为，兜底）。
///
/// 为什么必须加 B：只有 C 的时候，怪的终点是"贴着墙、离猎物最近的那一格"，它走到了、
/// 0.5s 后重算、算出来还是同一格 —— 于是整波怪贴着栅栏来回蹭到天荒地老，
/// 村口一个都到不了（守村探针 `mobs_near_village` 常年 0、`hp` 一格不掉）。
fn fwd_step_in(
    from: Vec3,
    prey: Vec3,
    free: &dyn Fn(f32, f32) -> bool,
    want_clear: bool,
    side: i8,
) -> (Option<Vec3>, usize) {
    use std::collections::VecDeque;
    // 格 (tx,tz) 能不能站：按格心采样（与 `cell_free` 同一条语义）
    let ok = |tx: i32, tz: i32| -> bool { free(tx as f32 + 0.5, tz as f32 + 0.5) };
    // 从格心到猎物：**整段直线**是否通畅（= 站这儿就能一路冲到猎物，绕行收工）
    let sees = |tx: i32, tz: i32| -> bool {
        let c = vec3(tx as f32 + 0.5, from.y, tz as f32 + 0.5);
        los_clear(free, c, vec3(prey.x, from.y, prey.z))
    };
    let sx = from.x.floor() as i32;
    let sz = from.z.floor() as i32;
    let n = PATH_WINDOW * 2 + 1;
    let (x0, z0) = (sx - PATH_WINDOW, sz - PATH_WINDOW);
    let total = (n * n) as usize;
    let idx = |x: i32, z: i32| -> Option<usize> {
        let (ix, iz) = (x - x0, z - z0);
        if ix < 0 || iz < 0 || ix >= n || iz >= n {
            None
        } else {
            Some((iz * n + ix) as usize)
        }
    };
    let start = match idx(sx, sz) {
        Some(i) => i,
        None => return (None, 0),
    };
    // prev: -2 = 没访问, -1 = 起点, 其余 = 父格下标；steps = 从起点走到这格的步数
    let mut prev = vec![-2i32; total];
    let mut steps = vec![0u16; total];
    prev[start] = -1;
    let mut q: VecDeque<(i32, i32)> = VecDeque::new();
    q.push_back((sx, sz));
    // 评价 = 到猎物的直线距离。只认"绕路真的划算"的格子：
    // 单纯"离猎物更近"的贪心在窗口边缘会被误选（实测把怪长期带向北边远路）。
    let cost = |x: i32, z: i32, _k: u16| -> f32 {
        let p = vec3(x as f32 + 0.5, 0.0, z as f32 + 0.5);
        flat_dist(p, vec3(prey.x, 0.0, prey.z))
    };
    let start_cost = cost(sx, sz, 0);
    let mut best_i = start;
    let mut best_cost = start_cost;
    let mut goal_i: Option<usize> = None;   // A：猎物本格
    let mut clear_i: Option<usize> = None;  // B：望得见猎物的格子
    let mut nodes = 0usize;
    let mut los_tries = 0u32;
    'bfs: while let Some((x, z)) = q.pop_front() {
        let ci = match idx(x, z) {
            Some(i) => i,
            None => continue,
        };
        let cd = steps[ci];
        for (dx, dz) in neighbor_order(side) {
            let (nx, nz) = (x + dx, z + dz);
            let ni = match idx(nx, nz) {
                Some(i) => i,
                None => continue,
            };
            if prev[ni] != -2 {
                continue;
            }
            if !ok(nx, nz) {
                continue;
            }
            prev[ni] = ci as i32;
            steps[ni] = cd + 1;
            nodes += 1;
            let c = cost(nx, nz, steps[ni]);
            if c < best_cost {
                best_cost = c;
                best_i = ni;
            }
            if nx == prey.x.floor() as i32 && nz == prey.z.floor() as i32 {
                goal_i = Some(ni);
            }
            // B 的判据：**必须先比起点更靠近猎物**才有资格当收工格 —— 这条前置过滤不是
            // 优化，是正确性：绕过墙头之后确实会更近，而"朝后退一格"永远不会更近，
            // 没有它就等于又回到"哪格都通畅"的老坑里。过了这道过滤才付 `los_clear`
            // 的钱（它是唯一 O(距离) 的判据，所以必须被过滤挡在后面）。
            // BFS 按步数非降序出队 → **第一次命中就是步数最少的收工格** → 立刻收手。
            let closer = c < start_cost - PATH_MIN_GAIN;
            if want_clear && clear_i.is_none() && closer && los_tries < PATH_LOS_TRIES {
                los_tries += 1;
                if sees(nx, nz) {
                    clear_i = Some(ni);
                    q.clear();
                    break 'bfs;
                }
            }
            if nodes >= PATH_FALLBACK_NODES {
                q.clear();
                break;
            }
            q.push_back((nx, nz));
        }
    }
    // 决策：A > B > C
    let i = match (goal_i, clear_i) {
        (Some(a), Some(b)) => {
            if steps[a] <= steps[b] {
                a
            } else {
                b
            }
        }
        (Some(a), None) => a,
        (None, Some(b)) => b,
        (None, None) => {
            // 绕路必须划算（至少省 1 格），否则宁可不动：交给层 2 的侧滑去贴墙走
            if best_i == start || start_cost - best_cost < PATH_MIN_GAIN {
                return (None, nodes);
            }
            best_i
        }
    };
    // 回溯到"起点之后的第一格"
    let mut i = i;
    loop {
        let p = prev[i];
        if p < 0 {
            return (None, nodes); // 已经回到起点：没有可走的第一步
        }
        let pi = p as usize;
        if prev[pi] == -1 {
            break;
        }
        i = pi;
    }
    let ix = (i as i32) % n;
    let iz = (i as i32) / n;
    (
        Some(vec3((x0 + ix) as f32 + 0.5, from.y, (z0 + iz) as f32 + 0.5)),
        nodes,
    )
}

/// 层 3 的总入口：**先倒推（主力），够不到才退回旧的正向窗口（兜底）**。
///
/// 顺序不能反：倒推给的是精确最短路，正向给的是"能看见猎物的最近一格"（近似），
/// 而且正向单次贵 4~5 倍（见 [`rev_step_in`] 的说明）。返回的节点数是两段之和，
/// 就是"这一次重算花了多少"——性能预算直接拿它乘，不估算。
fn local_step_in(
    from: Vec3,
    prey: Vec3,
    free: &dyn Fn(f32, f32) -> bool,
    want_clear: bool,
    side: i8,
) -> (Option<Vec3>, usize) {
    // 一次距离判定挡掉"一定搜不到"的远怪：直线距离就是路长的下界
    if flat_dist(from, prey) <= PATH_REV_MAX_DIST {
        let (a, n1) = rev_step_in(from, prey, free, side);
        if a.is_some() {
            return (a, n1);
        }
        let (b, n2) = fwd_step_in(from, prey, free, want_clear, side);
        return (b, n1 + n2);
    }
    fwd_step_in(from, prey, free, want_clear, side)
}

/// 生产入口：地形谓词 = `World::walkable`。`side`（±1）来自 [`hug_side`]：
/// 连续两次判成蹭墙后取反 —— "同一侧绕不过去就换一侧"。
fn local_step(world: &crate::world::World, from: Vec3, prey: Vec3, side: i8) -> Option<Vec3> {
    let free = |x: f32, z: f32| world.walkable(x, z);
    local_step_in(from, prey, &free, true, side).0
}

/// 探针专用（只读）：把"这只怪的两段搜索各自算出什么"打成一行文本。
///
/// 存在的理由：`[ai] hug=N detour=0` 有两种完全不同的病因 ——
/// ①距离门把它挡在倒推之外（`d>PATH_REV_MAX_DIST`）；②两段都没解（地形真的封死）。
/// 没有这一行，验收时只能猜。**只在 `XSJ_AI_PROBE` 且确有怪在蹭墙时才被调用**，
/// 不参与任何决策（`#[allow(dead_code)]` 见 wasm）。
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(crate) fn route_probe_line(world: &crate::world::World, pos: Vec3, prey: Vec3) -> String {
    let free = |x: f32, z: f32| world.walkable(x, z);
    let d = flat_dist(pos, prey);
    let (rw, rn) = if d <= PATH_REV_MAX_DIST {
        rev_step_in(pos, prey, &free, hug_side(0))
    } else {
        (None, 0)
    };
    let (fw, fn_) = fwd_step_in(pos, prey, &free, true, 1);
    format!(
        "d={:.1} rev={} revn={} fwd={} fwdn={}",
        d,
        if rw.is_some() { "ok" } else { "none" },
        rn,
        if fw.is_some() { "ok" } else { "none" },
        fn_
    )
}

/// 贴墙蹭检测（层 3 的重算触发器）。
///
/// 判据（窗口 `HUG_WINDOW_S`）：**净位移 < `HUG_NET_MAX`** 但 **累计路程 > `HUG_PATH_MIN`**
/// —— 既不是"站住不动"（那是层 4 的 `stuck_t` 管的事），也不是"在赶路"，
/// 而是**沿墙来回蹭**：两个数一起看，才是这一态的唯一特征。
///
/// 命中一次的处置 = 删掉航点 + 把距离场结论作废（`wp_t = 0`），下一帧重算。
/// 状态挂在 `thread_local` 侧表里，**不动 `MobStill` 的结构**（`game/mod.rs` 不在本次可改范围）。
#[derive(Clone, Copy)]
struct HugTrace {
    id: u32,
    last: Vec3,
    anchor: Vec3,
    path: f32,
    t: f32,
    /// 绕哪一侧（±1）。只影响 BFS 的平局打破（[`neighbor_order`]），不影响可达性
    side: i8,
    /// 连续命中次数。到 `HUG_FLIP_AFTER` 就取反 `side` 并清零（"同一侧走不通 → 换一侧"）
    streak: u8,
    /// 上一次判成蹭墙时的全局调用序号（`hug=N` 探针靠它算"当前"）
    hit_seq: u32,
}

thread_local! {
    static HUG: std::cell::RefCell<Vec<HugTrace>> = const { std::cell::RefCell::new(Vec::new()) };
    /// 全局调用序号：`wall_hugging` / `hug_side` 每次进来都 +1。
    /// 为什么不用"帧号"：这两个函数都在 `chase_step` 里被调，一帧里被调 N 次（N = 追击怪数），
    /// 而蹭墙判据本身是"2 秒窗口"—— 探针只需要"最近 64 次调用内命中过"这种**近实时**口径。
    static HUG_SEQ: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

#[inline]
fn hug_tick() -> u32 {
    HUG_SEQ.with(|c| {
        let v = c.get().wrapping_add(1);
        c.set(v);
        v
    })
}

/// 这只怪当前该往哪一侧绕（±1）。没记录就给 +1（= 旧行为，第一次一定不变）。
fn hug_side(id: u32) -> i8 {
    HUG.with(|h| {
        h.borrow()
            .iter()
            .find(|r| r.id == id)
            .map(|r| r.side)
            .unwrap_or(1)
    })
}

/// `[ai] hug=N` 的取值：**最近 `HUG_ACTIVE_CALLS` 次调用内**判成过蹭墙的怪数。
///
/// 为什么要"最近"而不是"命中过就算"：侧表按 id 存、怪死了行不会自己消失，
/// 只看 `hit_seq` 是否存在过就会把几十秒前的旧命中一直算进来 → 探针数字只涨不落，
/// 验收时根本没法用它判断"现在还在蹭墙吗"。
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(crate) fn hug_active_count() -> u32 {
    hug_ids().len() as u32
}

/// 同上，但给出 id 列表（探针要按 id 找"到底哪只在蹭"）。
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(crate) fn hug_ids() -> Vec<u32> {
    let now = HUG_SEQ.with(|c| c.get());
    HUG.with(|h| {
        h.borrow()
            .iter()
            .filter(|r| r.hit_seq != u32::MAX && now.wrapping_sub(r.hit_seq) <= HUG_ACTIVE_CALLS)
            .map(|r| r.id)
            .collect()
    })
}

fn wall_hugging(id: u32, pos: Vec3, sp: f32, dt: f32) -> bool {
    HUG.with(|h| {
        let mut v = h.borrow_mut();
        let i = match v.iter().position(|r| r.id == id) {
            Some(i) => i,
            None => {
                if v.len() >= HUG_TRACE_MAX {
                    // 侧表是"每只怪一行"的缓存，超限就整表丢弃：最多丢一批历史，不影响正确性
                    v.clear();
                }
                v.push(HugTrace {
                    id,
                    last: pos,
                    anchor: pos,
                    path: 0.0,
                    t: 0.0,
                    side: 1,
                    streak: 0,
                    hit_seq: u32::MAX,
                });
                return false;
            }
        };
        let jump = flat_dist(pos, v[i].last);
        // 瞬移/重刷/换地图：历史作废，别拿上一段路冤枉它
        if jump > HUG_JUMP_RESET {
            // 瞬移只作废"这段路"，不重置 `side`：换侧是一次有意的决策，不该被一次瞬移抹掉
            v[i] = HugTrace {
                id,
                last: pos,
                anchor: pos,
                path: 0.0,
                t: 0.0,
                side: v[i].side,
                streak: 0,
                hit_seq: v[i].hit_seq,
            };
            return false;
        }
        v[i].t += dt;
        v[i].path += jump;
        v[i].last = pos;
        if v[i].t < HUG_WINDOW_S {
            return false;
        }
        let net = flat_dist(pos, v[i].anchor);
        // 判据 A（来回蹭，任务书那条）：走得不少（> 3 格）却一步没挪窝（净位移 < 1.5）
        let spiral = v[i].path > HUG_PATH_MIN;
        // 判据 B（爬行）：只挪了不到它本来该走的 `HUG_CREEP_FRAC` —— 顶着墙一点点挤。
        // 为什么需要 B：现场实测蹭墙的怪 2 秒里净位移 0.31 格、路程 0.31 格（≈0.15 格/秒，
        // 追击速度的十分之一）。它不是"没动"（`stuck_t` 那 0.15 格的门槛轻松跨过 → 永远清零），
        // 也不是 A（路程压根没到 3 格）。只有"按自己的速度算，走得太少"才抓得住它。
        let creep = v[i].path < sp * HUG_WINDOW_S * HUG_CREEP_FRAC;
        let hit = net < HUG_NET_MAX && (spiral || creep);

        // 命中数"连击"：连续 `HUG_FLIP_AFTER` 次命中 → 换一侧绕（`side` 取反）并清零。
        // 为什么需要它：只重算不改方向，在对称地形上每次都算出同一条路径 ——
        // 如果那一侧被第二道墙/水/岩石封死，怪就一直蹭到波次结束（`moves but never arrives`）。
        // 一个干净窗口（没命中）= 这侧走通了，连击清零（`side` 保留：它是"记住的那一侧"）。
        if hit {
            v[i].streak = v[i].streak.saturating_add(1);
            v[i].hit_seq = hug_tick();
            if v[i].streak >= HUG_FLIP_AFTER as u8 {
                v[i].streak = 0;
                v[i].side = -v[i].side;
            }
        } else {
            v[i].streak = 0;
        }

        // 无论命中不命中，窗口一律重起（否则一次命中后会每帧命中，把重算变成满帧跑）
        v[i].anchor = pos;
        v[i].path = 0.0;
        v[i].t = 0.0;
        hit
    })
}


/// 该格是不是"笼子"：自己的格可走，但 8 邻全挡。
///
/// 这一态只可能来自"刷/被推进了几何体内部"（岩石簇里、栅栏缝里）。它不是"墙"，
/// 所以层 4 对它免掉 L 形校验 —— 否则这种怪永远出不来。
fn enclosed(world: &crate::world::World, tx: i32, tz: i32) -> bool {
    for dz in -1..=1 {
        for dx in -1..=1 {
            if dx == 0 && dz == 0 {
                continue;
            }
            if cell_free(world, tx + dx, tz + dz) {
                return false;
            }
        }
    }
    true
}

/// 层 4：脱困落点。`1..=UNSTUCK_RADIUS` 格内找"可站 + 明显更近 + L 形可达"的格心。
fn unstuck_target(world: &crate::world::World, pos: Vec3, prey: Vec3) -> Option<(f32, f32)> {
    let sx = pos.x.floor() as i32;
    let sz = pos.z.floor() as i32;
    let cur = flat_dist(pos, prey);
    // 笼中怪（8 邻全挡）：本来就嵌在几何体里，免掉 L 形校验，否则永远出不来
    let cage = enclosed(world, sx, sz);
    let mut best: Option<(f32, f32, f32)> = None;
    for dz in -UNSTUCK_RADIUS..=UNSTUCK_RADIUS {
        for dx in -UNSTUCK_RADIUS..=UNSTUCK_RADIUS {
            if dx == 0 && dz == 0 {
                continue;
            }
            let (cx, cz) = (sx + dx, sz + dz);
            if !cell_free(world, cx, cz) {
                continue;
            }
            let p = vec3(cx as f32 + 0.5, pos.y, cz as f32 + 0.5);
            let d = flat_dist(p, prey);
            if d > cur - UNSTUCK_GAIN {
                continue;
            }
            if !cage && !reachable_l(world, sx, sz, cx, cz) {
                continue;
            }
            if best.map_or(true, |(bd, _, _)| d < bd) {
                best = Some((d, p.x, p.z));
            }
        }
    }
    best.map(|(_, x, z)| (x, z))
}

/// 追击的一步（层 1→2→3）。返回本帧是否真的挪了（层 4 在 `update` 里另算额度）。
///
/// 只在 `AiState::Chase` 的"朝猎物走"分支调用；Flee / 巡逻 / 风筝的移动一个字没改。
fn chase_step(
    world: &crate::world::World,
    m: &mut Monster,
    prey: Vec3,
    sp: f32,
    dt: f32,
    tab: &mut [MobStill],
) -> bool {
    let dir = flat(prey - m.pos).normalize_or_zero();
    let idx = match tab.iter().position(|r| r.id == m.id) {
        Some(i) => i,
        // 侧表还没有这只怪（刚刷出来）：走原路径，不引入任何新状态
        None => return step_monster(world, m, dir * sp, dt),
    };
    let mut st = tab[idx];
    st.wp_t = (st.wp_t - dt).max(0.0);
    let mut moved = false;

    // "直冲真的通了"的判据：**往前 0.6/1.2/1.8 格都能走**（前瞻 1.8 格 ≈ 两格地）。
    // 为什么不能用单步落点：单步只看 0.06 格，站在墙皮上时它也是"通"的 ——
    // 一帧就退绕行、下一帧又撞回来，实测在原地抖 3 分钟。为什么不能用
    // `step_monster` 的返回值：它只要有一个轴动了就报 true，那正是抖动的另一半原因。
    let clear = clear_ahead(world, m.pos, dir);

    // ---- 层 3：局部绕行 ----
    // 启用条件：连续卡 `STUCK_PATH_ON_S`；**粘性**：一旦启用就一直走到"直冲真的通了"，
    // 否则每帧被单轴抖动清掉 stuck_t → 绕行只跑两三帧就被掐断 = 永远在原地打转。
    if st.wp_ok && clear {
        st.wp_ok = false;
    }
    // ---- 层 3 的**第二个入口**：沿墙来回蹭 ----
    // `stuck_t` 抓不到这一态，这是本轮的关键发现：蹭墙的怪**一直在动**，只是在一个
    // 0.4 格里来回（探针实测某只怪 8 秒内 (dx,dz) 在 (+10.5,+5.5)~(+10.7,+5.9) 之间抖）。
    // 净位移早就超过 `AI_STUCK_MOVE`(0.15) → `stuck_t` 永远是 0 → `stuck=0`、
    // 层 3 从来不会被启用、层 4 也从来不会被启用。它就这么蹭到波次结束。
    // 两个数一起看才认得出：窗口内净位移 < 1.5 格（没挪窝）+ 累计路程 > 3 格（一直在动）。
    // 命中即**强制进绕行**（等价于"卡了"），并且把距离场结论作废（`wp_t = 0`）当场重算。
    let hugging = wall_hugging(m.id, m.pos, sp, dt);
    if hugging {
        st.wp_ok = false;
        st.wp_t = 0.0;
    }
    let path_mode = st.wp_ok || st.stuck_t >= STUCK_PATH_ON_S || hugging;
    if path_mode {
        st.wp_ok = true;
        let stale = st.wp_t <= 0.0 || flat_dist(m.pos, st.wp) < 0.35;
        if stale {
            // 绕哪一侧：`wall_hugging` 会在连续两次命中后把这一侧取反（见 `HUG_FLIP_AFTER`）
            match local_step(world, m.pos, prey, hug_side(m.id)) {
                Some(wp) => {
                    st.wp = wp;
                    st.wp_t = PATH_RECALC_S;
                }
                None => {
                    // 局部窗口里没有更近的可达格：这层救不了，交给层 4
                    st.wp_ok = false;
                    st.wp_t = PATH_RECALC_S;
                }
            }
        }
        if st.wp_ok {
            let wd = flat(st.wp - m.pos).normalize_or_zero();
            if wd.length_squared() > 0.0 && step_monster(world, m, wd * sp, dt) {
                moved = true;
            }
        }
    } else if clear {
        // ---- 层 1/直冲（正常路径：走一步，轴分离自带贴墙滑行）----
        moved = step_monster(world, m, dir * sp, dt);
    }

    // 直冲不通、也没走绕行航点 → 还是按原逻辑先试轴分离直冲（浅角度贴墙时这是最省的滑行）
    if !moved && !path_mode {
        moved = step_monster(world, m, dir * sp, dt);
    }

    // ---- 层 2：侧滑（沿用记下的那一侧；两侧都不行就换侧给下一帧）----
    if !moved {
        let mut ok = false;
        for k in 0..2 {
            let s = if k == 0 { st.slide_side } else { -st.slide_side };
            let perp = vec3(-dir.z * s as f32, 0.0, dir.x * s as f32);
            if step_monster(world, m, perp * sp, dt) {
                ok = true;
                break;
            }
        }
        if !ok {
            st.slide_side = -st.slide_side;
        }
        moved = ok;
    }

    tab[idx] = st;
    moved
}

// ------------------------------------------------------------------ AI 分层测试

#[cfg(test)]
mod ai_tests {
    use super::*;

    /// 造一只测试怪（清空现有怪，只留这一只），返回 Game
    fn one(kind: MonsterKind, dist: f32, hp_frac: f32) -> Game {
        let mut g = Game::new(0x5EED_2026);
        g.monsters.clear();
        let pp = g.player.pos;
        let mut m = make(kind, vec3(pp.x + dist, pp.y, pp.z), 1);
        m.hp = m.hp_max * hp_frac;
        m.home = m.pos;
        m.state = AiState::Idle;
        m.state_t = 0.0;
        g.monsters.push(m);
        g
    }

    /// 同 `one`，但按角度找一个**可站**的落点（出生点旁边有池塘，+x 方向可能是水）
    fn one_at(kind: MonsterKind, dist: f32, hp_frac: f32) -> Game {
        let mut g = Game::new(0x5EED_2026);
        g.monsters.clear();
        let pp = g.player.pos;
        let mut chosen = None;
        for i in 0..16 {
            let a = i as f32 * std::f32::consts::TAU / 16.0;
            let (x, z) = (pp.x + a.cos() * dist, pp.z + a.sin() * dist);
            if g.world.walkable(x, z) {
                chosen = Some(vec3(x, pp.y, z));
                break;
            }
        }
        let pos = chosen.unwrap_or(vec3(pp.x + dist, pp.y, pp.z));
        let mut m = make(kind, pos, 1);
        m.hp = m.hp_max * hp_frac;
        m.home = m.pos;
        m.state = AiState::Idle;
        m.state_t = 0.0;
        g.monsters.push(m);
        g
    }

    fn step(g: &mut Game, n: usize) {
        for _ in 0..n {
            update(g, 0.016);
        }
    }

    // ---------------------------------------------------- 层 3：绕长墙（本轮）

    /// 一道**长 19 格**的竖墙（x = 0，z ∈ [-9, 9]）+ 两侧空场，完全没有别的障碍。
    ///
    /// 为什么是 19 格而不是 8 格：`PATH_WINDOW` 是 ±8 时，站在 z = 0.5 的怪**看不见**
    /// z = ±9.5 的墙头（窗口边界就是 ±8.5 格）——这正是"长栅栏前永远绕不过去"的几何本质。
    /// 19 格才能把新旧窗口分开：±8 必失败，±20 必成功。
    fn long_wall_free(x: f32, z: f32) -> bool {
        let in_wall = x.floor() as i32 == 0 && (-9..=9).contains(&(z.floor() as i32));
        !in_wall
    }

    /// 按 `step_monster` 的同一条规则（轴分离 + 对角兜底）走一步，地形谓词注入。
    fn slide_with(
        free: &dyn Fn(f32, f32) -> bool,
        pos: &mut Vec3,
        target: Vec3,
        sp: f32,
        dt: f32,
    ) -> bool {
        let d = flat(target - *pos).normalize_or_zero();
        let nx = pos.x + d.x * sp * dt;
        let nz = pos.z + d.z * sp * dt;
        let mut moved = false;
        if free(nx, pos.z) {
            pos.x = nx;
            moved = true;
        }
        if free(pos.x, nz) {
            pos.z = nz;
            moved = true;
        }
        if !moved && free(nx, nz) {
            pos.x = nx;
            pos.z = nz;
            moved = true;
        }
        moved
    }

    /// 同 [`slide_with`]，地形固定为 19 格长墙那块场地（老测试用）。
    fn slide_free(pos: &mut Vec3, target: Vec3, sp: f32, dt: f32) -> bool {
        slide_with(&|x, z| long_wall_free(x, z), pos, target, sp, dt)
    }

    /// 长墙专项：怪在墙西 4 格、猎物在墙东 8 格，**30 秒内必须绕过墙头**。
    ///
    /// 这条是"守村那一波清不完"的最小复现：墙把直线挡死，且墙头在 ±8 窗口外。
    #[test]
    fn detour_around_long_wall() {
        let mut pos = vec3(-3.5, 0.0, 0.5);
        let prey = vec3(8.5, 0.0, 0.5);
        assert!(long_wall_free(pos.x, pos.z), "起点必须在空地");
        assert!(long_wall_free(prey.x, prey.z), "猎物必须在空地");
        assert!(
            !long_wall_free(0.5, 0.5),
            "墙必须真的挡在两点之间（否则这条测试什么都没测）"
        );

        let free = |x: f32, z: f32| long_wall_free(x, z);
        let (sp, dt) = (1.4f32, 1.0 / 60.0);
        let mut wp = prey;
        let mut wp_t = 0.0f32;
        let mut t = 0.0f32;
        let mut crossed = false;

        while t < 30.0 {
            // 航点失效/到达 → 重算（与 `chase_step` 同一条：0.5s 或 0.35 格）
            if wp_t <= 0.0 || flat_dist(pos, wp) < 0.35 {
                match local_step_in(pos, prey, &free, true, 1).0 {
                    Some(w) => {
                        wp = w;
                        wp_t = PATH_RECALC_S;
                    }
                    None => wp = prey, // 窗口内没有解：退回直冲（层 1/2 的滑行）
                }
            }
            slide_free(&mut pos, wp, sp, dt);
            wp_t = (wp_t - dt).max(0.0);
            t += dt;
            assert!(
                long_wall_free(pos.x, pos.z),
                "绕行不许穿墙：t={t:.2} 落在 ({:.2},{:.2})",
                pos.x,
                pos.z
            );
            if flat_dist(pos, prey) < 1.2 {
                crossed = true;
                break;
            }
        }
        assert!(
            crossed,
            "30 秒内必须绕过 19 格长墙到猎物身边，实际停在 ({:.2},{:.2})（距离 {:.2}）",
            pos.x,
            pos.z,
            flat_dist(pos, prey)
        );
    }

    /// 节点上限必须真的咬住（**两段预算都要**）：全空场里两段搜索都铺不满包围盒，
    /// 只能停在上限 —— 这就是帧预算的护栏，行数必须精确等于常量。
    #[test]
    fn bfs_node_cap_respected() {
        let free = |_x: f32, _z: f32| true;
        // ① 主力（倒推）：猎物在 200 格外 → 1200 节点铺到半径 23 也够不到怪 → 必须空手而归
        let (wp, nodes) = rev_step_in(vec3(0.5, 0.0, 0.5), vec3(200.5, 0.0, 0.5), &free, 1);
        assert!(wp.is_none(), "200 格外的猎物不该在 1200 节点内摸到怪");
        assert_eq!(
            nodes, PATH_MAX_NODES,
            "倒推搜索必须正好停在上限（说明护栏生效），实得 {nodes}"
        );
        // ② 兜底（正向）：关掉"看得见猎物"的提前收工 → 同样必须正好停在它自己的上限
        let (wp2, nodes2) = fwd_step_in(
            vec3(0.5, 0.0, 0.5),
            vec3(200.5, 0.0, 0.5),
            &free,
            false, // 关掉条件 B：否则第 1~2 格就能"看见猎物"直接收工，测不到上限
            true as i8 as i8,
        );
        let _ = wp2;
        assert_eq!(
            nodes2, PATH_FALLBACK_NODES,
            "兜底搜索必须正好停在自己的上限 {PATH_FALLBACK_NODES}，实得 {nodes2}"
        );
        // ③ 合成入口：200 格远超 `PATH_REV_MAX_DIST` → **倒推段必须被距离门挡掉**，
        //    只剩兜底段的 1200（否则远怪要白跑 4800 次 walkable）
        let (_, total) = local_step_in(vec3(0.5, 0.0, 0.5), vec3(200.5, 0.0, 0.5), &free, false, 1);
        assert_eq!(
            total, PATH_FALLBACK_NODES,
            "24 格外必须直接走兜底（不许多付倒推的钱），实得 {total}"
        );
        // ③b 真正的**单次最坏**：距离在 24 格内、但地形让倒推摸不到怪（用 9 格栅栏 +
        //     20 格外当例子）→ 两段都要跑满，这就是报告里那个"最坏节点数"
        let fence = |x: f32, z: f32| fence_free(x, z);
        let (near, far) = (vec3(0.5, 0.0, 0.5), vec3(0.5, 0.0, 20.5));
        assert!(
            rev_step_in(near, far, &fence, 1).0.is_none(),
            "20 格 + 9 格栅栏：倒推必须认输（否则测不到两段都跑）"
        );
        // 生产路径（`want_clear=true`）：兜底会尽早收工，实测总节点 ≈ 1246 —— 这就是常态最坏
        let (wp_prod, total_prod) = local_step_in(near, far, &fence, true, 1);
        assert!(wp_prod.is_some(), "两段一起必须给出航点");
        assert!(
            total_prod <= PATH_MAX_NODES + PATH_FALLBACK_NODES,
            "生产路径最坏不许超过两段之和，实得 {total_prod}"
        );
        // 绝对天花板：兜底也被关掉提前收工时，两段都跑满 = 报告里的"最坏节点数"
        let (_, ceiling) = local_step_in(near, far, &fence, false, 1);
        assert_eq!(
            ceiling,
            PATH_MAX_NODES + PATH_FALLBACK_NODES,
            "两段跑满必须正好等于上限之和，实得 {ceiling}"
        );
        // ④ 两个上限都必须小于各自包围盒的格数，否则护栏永远不触发
        let rev_cap = (PATH_REV_WINDOW * 2 + 1).pow(2) as usize;
        let fwd_cap = (PATH_WINDOW * 2 + 1).pow(2) as usize;
        assert!(
            PATH_MAX_NODES < rev_cap,
            "上限 {PATH_MAX_NODES} 必须小于倒推包围盒 {rev_cap}"
        );
        assert!(
            PATH_FALLBACK_NODES < fwd_cap,
            "上限 {PATH_FALLBACK_NODES} 必须小于窗口格数 {fwd_cap}"
        );
        // ⑤ 反向对照：猎物就在 10 格外时，倒推只要几百节点就能收工（上限不是"常态开销"）
        let near = vec3(10.5, 0.0, 0.5);
        let (wp3, n3) = rev_step_in(vec3(0.5, 0.0, 0.5), near, &free, 1);
        assert!(wp3.is_some(), "10 格外必须能找到最短路");
        assert!(
            n3 < PATH_MAX_NODES / 3,
            "10 格外的正常情况应该只用掉上限的一小半，实得 {n3}"
        );
    }

    // ------------------------------------------ 8 格栅栏（本轮验收的主场地）

    /// 一道**横贯 9 格**的栅栏（z = 2，x ∈ [-4, 4]），怪物在南、猎物在北。
    /// 两侧对称（豁口在 x = ±5），所以"选哪一侧绕"只能由 `hug_side` 决定 —— 这正是
    /// 新测试要用的性质：平局必须可翻转。
    fn fence_free(x: f32, z: f32) -> bool {
        let (tx, tz) = (x.floor() as i32, z.floor() as i32);
        !(tz == 2 && (-4..=4).contains(&tx))
    }

    /// 8 格栅栏专项：**花多少节点**绕过它、且走的是真绕行（先横向离开，再进村）。
    ///
    /// 与老测试 `detour_around_long_wall` 的分工：那条只问"能不能到"，这条问
    /// "在节点上限之内能不能到 + 第一步是不是绕行（而不是继续顶着栅栏磨）"。
    #[test]
    fn detour_around_long_wall_under_node_cap() {
        let mut pos = vec3(0.5, 0.0, 0.5);
        let prey = vec3(0.5, 0.0, 8.5);
        assert!(fence_free(pos.x, pos.z), "起点必须在空地");
        assert!(fence_free(prey.x, prey.z), "猎物必须在空地");
        assert!(!fence_free(0.5, 2.5), "栅栏必须真的挡在两点之间");

        let free = |x: f32, z: f32| fence_free(x, z);
        // ① 第一步必须是**横向**（绕行），而不是朝猎物方向顶格
        let (wp, nodes) = rev_step_in(pos, prey, &free, 1);
        let wp = wp.expect("8 格栅栏在 1200 节点内必须解得出来");
        assert!(
            nodes <= PATH_MAX_NODES,
            "单次重算不许超上限：{nodes} > {PATH_MAX_NODES}"
        );
        assert!(
            fence_free(wp.x, wp.z),
            "航点必须落在空地（({:.2},{:.2}) 是墙里）",
            wp.x,
            wp.z
        );
        // 航点是**最短路下一跳**，不是"朝猎物硬顶一格"：它离怪 ≤1.4 格（相邻格心），
        // 而"顶格"在栅栏前会立刻失败。真正证明"在绕"的是下面 ② 里的横向位移。
        assert!(
            flat_dist(wp, pos) < 1.5,
            "航点必须是下一跳（≤1.4 格），实得 {:.2} 格",
            flat_dist(wp, pos)
        );

        // ② 端到端：15 秒内必须从栅栏南侧走到北侧（≈16 格最短路，1.4 格/秒 → 11.4 秒）
        let (sp, dt) = (1.4f32, 1.0 / 60.0);
        let mut w = prey;
        let mut wp_t = 0.0f32;
        let mut t = 0.0f32;
        let mut crossed = false;
        let mut worst = 0usize;
        // 观测"真的在绕"而不是顶着栅栏磨：3 秒内 |x| 必须离开栅栏中点
        let mut lateral = 0.0f32;
        while t < 15.0 {
            if wp_t <= 0.0 || flat_dist(pos, w) < 0.35 {
                let (nx, used) = local_step_in(pos, prey, &free, true, 1);
                worst = worst.max(used);
                w = nx.unwrap_or(prey);
                wp_t = PATH_RECALC_S;
            }
            slide_with(&free, &mut pos, w, sp, dt);
            wp_t = (wp_t - dt).max(0.0);
            t += dt;
            assert!(
                fence_free(pos.x, pos.z),
                "绕行不许穿墙：t={t:.2} 落在 ({:.2},{:.2})",
                pos.x,
                pos.z
            );
            if t < 3.0 {
                lateral = lateral.max((pos.x - 0.5).abs());
            }
            if pos.z > 2.5 && flat_dist(pos, prey) < 1.2 {
                crossed = true;
                break;
            }
        }
        assert!(
            lateral > 2.0,
            "3 秒内必须横向离开栅栏中点 >2 格（否则又是在原地蹭墙），实得 {lateral:.2}"
        );
        assert!(
            crossed,
            "15 秒内必须绕过 8 格栅栏到猎物身边，实际停在 ({:.2},{:.2})",
            pos.x, pos.z
        );
        assert!(
            worst <= PATH_MAX_NODES + PATH_FALLBACK_NODES,
            "任何一次重算都不许超过两段上限之和：{worst}"
        );
    }

    /// `hug_side` 的完整语义：**连续两次判成蹭墙 → 换一侧**，而且换侧真的换航点。
    #[test]
    fn hug_side_flips_after_two_recalcs() {
        // 对称栅栏：side=+1 绕 +x，side=-1 绕 -x —— 这就是"换一侧"在几何上的样子
        let free = |x: f32, z: f32| fence_free(x, z);
        let (pos, prey) = (vec3(0.5, 0.0, 0.5), vec3(0.5, 0.0, 8.5));
        let a = rev_step_in(pos, prey, &free, 1).0.expect("side=+1 必须有解");
        let b = rev_step_in(pos, prey, &free, -1).0.expect("side=-1 必须有解");
        assert!(a.x > 1.0, "side=+1 应往 +x：实得 {:.2}", a.x);
        assert!(b.x < 0.0, "side=-1 应往 -x：实得 {:.2}", b.x);
        assert!(
            (a.z - b.z).abs() < 0.6,
            "两侧都必须是横向绕行（z 相同），实得 {:.2} / {:.2}",
            a.z,
            b.z
        );

        // 侧表：新怪默认 +1；第一次命中不翻；第二次命中翻到 -1
        let id = 7_701;
        assert_eq!(hug_side(id), 1, "新怪默认走 +1 侧（= 旧行为）");
        let wobble = |i: usize| vec3(0.5 + if (i / 6) % 2 == 0 { 0.2 } else { -0.2 }, 0.0, 0.5);
        let mut hits = 0;
        for i in 0..600 {
            if wall_hugging(id, wobble(i), 1.4, 1.0 / 60.0) {
                hits += 1;
                if hits == 1 {
                    assert_eq!(hug_side(id), 1, "第一次判成蹭墙不许换侧（先给同一侧一次机会）");
                } else if hits == 2 {
                    assert_eq!(hug_side(id), -1, "连续第二次蹭墙必须换侧");
                }
            }
        }
        assert!(hits >= 2, "10 秒原地磨必须至少命中两次，实得 {hits}");
        assert_eq!(hug_side(id), 1, "第三次命中再翻回来（-1 → +1）");
    }

    /// 直冲的怪**不许**被蹭墙判据碰到，也不许被 `hug_side` 的换侧影响到航点。
    ///
    /// 这是"层 3 只在真卡住时才付钱"的另一半护栏：蹭墙判据一旦对直冲的怪误命中，
    /// 每只怪都会每 2 秒被强制重算 + 换侧，整场的速度会立刻塌下来。
    #[test]
    fn wall_hugging_still_ignores_straight_runners() {
        let free = |_x: f32, _z: f32| true;
        let id = 7_702;
        // ① 5 秒匀速 1.4 格/秒（净位移 7 格，路程 7 格）→ 一次都不许命中
        let mut p = vec3(0.5, 0.0, 0.5);
        let mut hits = 0;
        for _ in 0..300 {
            p.z += 1.4 / 60.0;
            if wall_hugging(id, p, 1.4, 1.0 / 60.0) {
                hits += 1;
            }
        }
        assert_eq!(hits, 0, "直冲的怪被误判成蹭墙了（{hits} 次）");
        assert_eq!(hug_side(id), 1, "没蹭墙就不许换侧");
        assert_eq!(
            hug_active_count(),
            0,
            "没有怪在蹭墙时 hug=N 探针必须报 0（否则验收数字只涨不落）"
        );

        // ② 开阔地里，两侧偏好给出**同一个**下一步（侧偏好只打破平局，不改变结论）
        let prey = vec3(0.5, 0.0, 30.5);
        let a = rev_step_in(p, prey, &free, 1).0.expect("直冲必须有解");
        let b = rev_step_in(p, prey, &free, -1).0.expect("直冲必须有解");
        assert!(
            (a.x - b.x).abs() < 0.01 && (a.z - b.z).abs() < 0.01,
            "开阔地里侧偏好不该改变航点：{:?} vs {:?}",
            a,
            b
        );
        assert!(a.z > p.z, "航点必须在猎物那一侧（z 增大）");
    }

    /// 贴墙蹭 → 强制重算：**净位移小、路程大**必须被认出来；匀速赶路必须不被误判。
    ///
    /// 观测点是 `wp_t`：它只会在三种情况被写成 `PATH_RECALC_S`——
    /// ①航点到达 ②`wp_t` 归零 ③**贴墙蹭强制重算**。测试把 ②③之外的路全堵死
    /// （`wp` 设在远处、`wp_t` 初值给 5.0），所以看到 0.5 就只能是被判成蹭墙了。
    #[test]
    fn wall_hugging_forces_recalc() {
        /// 跑 `n` 帧，每帧把怪的 XZ 拉到 `at(t)`；返回期间出现过的最小 `wp_t`
        fn run(id: u32, n: usize, start: Vec3, at: &dyn Fn(usize) -> Vec3, steady: bool) -> f32 {
            let mut g = one_at(MonsterKind::Wolf, 6.0, 1.0);
            let prey = g.player.pos;
            // `chase_step` 靠 `tab` 里 `id` 找行；侧表 id 必须与怪一致，且各子测互不相同
            // （`wall_hugging` 的窗口是 thread_local，按 id 存，串了就会互相污染）
            g.monsters[0].id = id;
            g.monsters[0].pos = start;
            let mut tab = vec![MobStill {
                id,
                last_pos: start,
                anchor: start,
                stuck_t: 0.0,
                step: 0.0,
                slide_side: 1,
                wp: start + vec3(30.0, 0.0, 0.0), // 远处：永远不会"到达航点"
                wp_ok: false,
                wp_t: 5.0,
                unstuck_used: 0,
            }];
            let mut best = f32::MAX;
            for i in 0..n {
                let p = at(i);
                if let Some(mm) = g.monsters.first_mut() {
                    mm.pos = p;
                }
                let sp = 1.4;
                chase_step(&g.world, &mut g.monsters[0], prey, sp, 1.0 / 60.0, &mut tab);
                best = best.min(tab[0].wp_t);
                // 稳态组每帧都要真的往前走（净位移随之变大 → 不该被判成蹭墙）
                let _ = steady;
            }
            best
        }

        // ① 来回蹭：0.4 格内左右横跳 300 帧（5 秒）→ 净位移 ≈ 0，路程 ≈ 6 格
        let start = vec3(-3.5, 0.0, 0.5);
        let wob = |i: usize| {
            let s = if (i / 6) % 2 == 0 { 0.2f32 } else { -0.2 };
            vec3(start.x + s, start.y, start.z)
        };
        // 直接验判据本身（不经过 chase_step）：必须命中，且命中的是"路程大 + 净位移小"
        let mut hits = 0;
        for i in 0..300 {
            if wall_hugging(9_001, wob(i), 1.4, 1.0 / 60.0) {
                hits += 1;
            }
        }
        assert!(hits > 0, "0.4 格内横跳 5 秒必须被判成贴墙蹭（净位移≈0、路程≈6 格）");

        // ② 匀速赶路：同样 5 秒，每帧前进 0.024 格（1.4 格/秒）→ 净位移 ≈ 7 格，绝不能命中
        let mut false_hits = 0;
        let mut p = start;
        for _ in 0..300 {
            p.x += 1.4 / 60.0;
            if wall_hugging(9_002, p, 1.4, 1.0 / 60.0) {
                false_hits += 1;
            }
        }
        assert_eq!(false_hits, 0, "匀速赶路被误判成蹭墙了（{false_hits} 次）");

        // ③ 端到端：`chase_step` 里一旦判成蹭墙，`wp_t` 必须被拉回 `PATH_RECALC_S`
        let min_wp_t = run(9_003, 300, start, &wob, false);
        assert!(
            min_wp_t <= PATH_RECALC_S + 1e-3,
            "蹭墙必须触发一次重算（wp_t 应掉到 {PATH_RECALC_S}），实测最小 {min_wp_t}"
        );

        // ④ 反向对照：匀速赶路时 wp_t 只按每帧 dt 递减，绝不能被清零
        let straight = |i: usize| vec3(start.x + i as f32 * 1.4 / 60.0, start.y, start.z + i as f32 * 1.4 / 60.0);
        let min_wp_t2 = run(9_004, 120, start, &straight, true);
        assert!(
            min_wp_t2 > PATH_RECALC_S + 1.0,
            "匀速赶路不许重算（wp_t 应从 5.0 单调减到 ~3.0，绝不等于重算值 {PATH_RECALC_S}），实测最小 {min_wp_t2}"
        );
    }

    /// ① 察觉延迟：进感知半径先停 0.25s（15 帧内仍是 Alert 且原地不动），之后才 Chase
    #[test]
    fn alert_delay_holds_before_chase() {
        // 狼：感知 5 格；站在 3 格（< 5）
        let mut g = one(MonsterKind::Wolf, 3.0, 1.0);
        let p0 = g.monsters[0].pos;

        step(&mut g, 1);
        assert_eq!(g.monsters[0].state, AiState::Alert, "进感知半径首帧必须进 Alert");
        assert!((g.monsters[0].pos - p0).length() < 1e-6, "抬头期间不许移动");

        // 再跑 14 帧 = 0.24s：仍在 Alert（反应窗口没被吃掉）
        step(&mut g, 14);
        assert_eq!(g.monsters[0].state, AiState::Alert, "0.24s 时还没反应完，实得 {:?}", g.monsters[0].state);
        assert!((g.monsters[0].pos - p0).length() < 1e-6, "抬头期间不许移动");

        // 第 16 帧累计 0.256s ≥ 0.25s → Chase
        step(&mut g, 1);
        assert_eq!(g.monsters[0].state, AiState::Chase, "满 0.25s 后应转 Chase");
    }

    /// ③ 风筝：法师（kites=true, keep_r=4.5）贴脸会后撤、太远会靠近，稳定在 4~5 格
    #[test]
    fn shaman_keeps_distance() {
        // 贴脸 1.5 格：必须往后拉开
        let mut g = one(MonsterKind::Shaman, 1.5, 1.0);
        g.monsters[0].state = AiState::Chase;
        let d0 = flat_dist(g.monsters[0].pos, g.player.pos);
        step(&mut g, 30); // 0.48s
        let d1 = flat_dist(g.monsters[0].pos, g.player.pos);
        assert!(d1 > d0 + 0.5, "法师贴脸必须后撤（{d0:.2} → {d1:.2}）");

        // 远到 9 格：必须靠近到 keep_r 附近
        let mut g = one_at(MonsterKind::Shaman, 9.0, 1.0);
        g.monsters[0].state = AiState::Chase;
        step(&mut g, 60);
        let d2 = flat_dist(g.monsters[0].pos, g.player.pos);
        assert!(d2 < 9.0, "法师太远必须靠近（9.00 → {d2:.2}）");
        assert!(d2 > 2.0, "但不能贴脸（实得 {d2:.2}）");

        // 稳定站位：站在 4.5 附近（keep_r ± 1）时进入攻击而不是继续走
        let mut g = one(MonsterKind::Shaman, 4.5, 1.0);
        g.monsters[0].state = AiState::Chase;
        step(&mut g, 1);
        assert_eq!(g.monsters[0].state, AiState::Attack, "在理想站位应转 Attack 输出");
    }

    /// ② 撤退阈值：血量跌破 25% 进 Flee，回到 35% 以上回来
    #[test]
    fn flee_threshold_and_recover() {
        // 狼：flee_hp 0.25 / recover_hp 0.35
        let mut g = one(MonsterKind::Wolf, 2.0, 0.20);
        g.monsters[0].state = AiState::Chase;
        step(&mut g, 1);
        assert_eq!(g.monsters[0].state, AiState::Flee, "血量 20% < 25% 必须撤退");

        // 撤退中：背向玩家跑（距离变大）
        let d0 = flat_dist(g.monsters[0].pos, g.player.pos);
        step(&mut g, 10);
        let d1 = flat_dist(g.monsters[0].pos, g.player.pos);
        assert!(d1 > d0, "撤退必须拉开距离（{d0:.2} → {d1:.2}）");

        // 血量回到 40% ≥ 35% → 不再撤
        g.monsters[0].hp = g.monsters[0].hp_max * 0.40;
        step(&mut g, 1);
        assert_ne!(g.monsters[0].state, AiState::Flee, "血量回到 35% 以上应结束撤退");

        // 史莱姆不在 flees 表里：同样 20% 血也不撤
        let mut g2 = one(MonsterKind::Slime, 2.0, 0.20);
        g2.monsters[0].state = AiState::Chase;
        step(&mut g2, 1);
        assert_ne!(g2.monsters[0].state, AiState::Flee, "史莱姆不该撤退");
    }

    // ------------------------------------------------ 刷怪环（跟着视野，不写死 26 格）

    /// A① 刷怪点必须"在视野外一点点"：距离 ≥ ring_min，且至少一轴超出可见矩形。
    ///
    /// 两组视口参数 = 手机竖屏 9×20 格与桌面宽屏 56×26 格（用**半宽/半高**喂进纯函数，
    /// 不依赖真实窗口；渲染分辨率改动不会让这条单测失效）。
    #[test]
    fn spawn_ring_is_outside_view_but_near() {
        // (名字, 可见格数 wxh) → 半宽/半高
        let viewports = [("手机竖屏 9x20", 9.0_f32, 20.0_f32), ("桌面宽屏 56x26", 56.0_f32, 26.0_f32)];
        for (name, vw, vh) in viewports {
            let (half_w, half_h) = (vw * 0.5, vh * 0.5);
            let ring = spawn_ring(half_w, half_h);
            assert!(
                ring.min >= SPAWN_RING_MIN_FLOOR,
                "{name}: ring_min={:.2} 必须 ≥ {SPAWN_RING_MIN_FLOOR}（不贴脸）",
                ring.min
            );
            assert!(ring.min <= ring.max, "{name}: ring_min > ring_max");

            // 72 个方向 × 3 档余量，全都要落在"框外一点点"
            for i in 0..72 {
                let a = i as f32 * std::f32::consts::TAU / 72.0;
                for extra in [0.0_f32, 1.0, 2.0] {
                    let (dx, dz) = ring_offset(&ring, half_w, half_h, a, extra);
                    let d = (dx * dx + dz * dz).sqrt();
                    assert!(
                        d >= ring.min - 1e-3,
                        "{name} a={a:.3} extra={extra}: 到玩家距离 {d:.3} < ring_min {:.3}",
                        ring.min
                    );
                    assert!(
                        ring.is_outside(half_w, half_h, dx, dz),
                        "{name} a={a:.3} extra={extra}: 点 ({dx:.2},{dz:.2}) 还在可见矩形 ±({half_w},{half_h}) 内"
                    );
                    // "一点点"：最远也不该超过硬上限 + 1 格（出框余量）
                    assert!(
                        d <= SPAWN_RING_HARD_MAX + SPAWN_RING_OUTSIDE_PAD + 2.0,
                        "{name} a={a:.3}: 距离 {d:.2} 太远（不许刷到天涯）"
                    );
                }
            }
        }
    }

    /// A② 极宽视口下硬上限仍然生效：`ring_max ≤ 26`
    #[test]
    fn spawn_ring_has_hard_cap() {
        for (vw, vh) in [(56.0_f32, 26.0_f32), (200.0, 60.0), (3000.0, 900.0)] {
            let (half_w, half_h) = (vw * 0.5, vh * 0.5);
            let ring = spawn_ring(half_w, half_h);
            assert!(
                ring.max <= SPAWN_RING_HARD_MAX + 1e-3,
                "{vw}x{vh}: ring_max={:.2} 必须 ≤ {SPAWN_RING_HARD_MAX}",
                ring.max
            );
            assert!(ring.min >= SPAWN_RING_MIN_FLOOR, "{vw}x{vh}: ring_min 低于地板");
        }
        // 视口越大环越大（确信它不是常数），极端宽屏才顶到上限
        let small = spawn_ring(4.5, 10.0);
        let desk = spawn_ring(28.0, 13.0);
        assert!(desk.max > small.max, "宽屏的环必须比竖屏大（{:.2} vs {:.2}）", desk.max, small.max);
        assert!((desk.max - SPAWN_RING_HARD_MAX).abs() < 1e-3, "56x26 桌面应正好顶到硬上限");
    }

    // ------------------------------------------------ 卡态观测（`ai=` 状态分布探针）

    /// 探针的六态计数必须**穷尽** `AiState`：每个变体各一只 → 各 1；和 == n。
    ///
    /// 这条测试是"新增变体不许漏统计"的运行时保险；编译期保险是
    /// `Game::ai_state_counts` 里那个不带 `_` 的 match。
    #[test]
    fn ai_state_counts_are_exhaustive() {
        let mut g = Game::new(0x5EED_2026);
        g.monsters.clear();
        assert_eq!(g.ai_state_counts(), [0; 6], "空场六态必须全 0");

        let all = [
            AiState::Idle,
            AiState::Alert,
            AiState::Chase,
            AiState::Attack,
            AiState::Flee,
            AiState::Dead,
        ];
        let pp = g.player.pos;
        for (i, st) in all.iter().enumerate() {
            let mut m = make(MonsterKind::Slime, vec3(pp.x + 3.0, pp.y, pp.z), 100 + i as u32);
            m.state = *st;
            g.monsters.push(m);
        }
        let c = g.ai_state_counts();
        assert_eq!(c, [1, 1, 1, 1, 1, 1], "每个变体各一只：顺序必须与 ai_state_index 一致");
        let n: u32 = c.iter().sum();
        assert_eq!(n as usize, g.monsters.len(), "六态之和必须等于 n={}", g.monsters.len());
        assert_eq!(n as usize, all.len(), "变体数变了要同步数组长度");
    }

    /// 连续 2 秒原地不动 → `stuck_t >= 2.0`，且 `ai_stuck_report()` 计入 1 只。
    #[test]
    fn stuck_detects_no_progress() {
        let mut g = one_at(MonsterKind::Slime, 3.0, 1.0);
        let id = g.monsters[0].id;
        let p = g.monsters[0].pos;
        let dt = 1.0 / 60.0;
        for _ in 0..125 {
            note_still(&mut g.mob_still, id, p, AiState::Idle, dt);
        }
        let t = g.mob_still.iter().find(|r| r.id == id).expect("必须建了记录").stuck_t;
        assert!(t >= AI_STUCK_CHECK_S, "连续站着 2.08s，stuck_t 应 ≥ 2.0，实得 {t}");
        let (n, max_s) = g.ai_stuck_report();
        assert_eq!(n, 1, "这只怪必须被报告为 stuck");
        assert!(max_s >= AI_STUCK_CHECK_S, "max_stuck_s 应 ≥ 2.0，实得 {max_s}");
    }

    /// `Attack` 状态原地不动 **不算** stuck（站桩抬手/读条是正确表现）。
    #[test]
    fn stuck_ignores_attacking() {
        let mut g = one_at(MonsterKind::Slime, 2.0, 1.0);
        let id = g.monsters[0].id;
        let p = g.monsters[0].pos;
        g.monsters[0].state = AiState::Attack;
        let dt = 1.0 / 60.0;
        for _ in 0..125 {
            note_still(&mut g.mob_still, id, p, AiState::Attack, dt);
        }
        let t = g.mob_still.iter().find(|r| r.id == id).expect("必须建了记录").stuck_t;
        assert_eq!(t, 0.0, "attack 站桩不许累计 stuck_t（实得 {t}）");
        let (n, max_s) = g.ai_stuck_report();
        assert_eq!(n, 0, "attack 的怪不计入 stuck");
        assert!(max_s < 1e-6, "max_stuck_s 也不该被 attack 顶起来，实得 {max_s}");
    }

    /// 卡了一阵之后移动了 > 0.15 格 → `stuck_t` 立刻归零（不是"抖一下就清"，是真位移）。
    #[test]
    fn moving_monster_resets_stuck() {
        let mut g = one_at(MonsterKind::Wolf, 3.0, 1.0);
        let id = g.monsters[0].id;
        let p = g.monsters[0].pos;
        let dt = 1.0 / 60.0;
        for _ in 0..72 {
            note_still(&mut g.mob_still, id, p, AiState::Idle, dt);
        }
        let t = g.mob_still.iter().find(|r| r.id == id).unwrap().stuck_t;
        assert!(t > 1.0 && t < AI_STUCK_CHECK_S, "1.2s 不该已经算 stuck，实得 {t}");
        // 走 0.2 格 > 0.15 阈值 → 归零
        note_still(&mut g.mob_still, id, p + vec3(0.2, 0.0, 0.0), AiState::Idle, dt);
        let t2 = g.mob_still.iter().find(|r| r.id == id).unwrap().stuck_t;
        assert_eq!(t2, 0.0, "位移超过 0.15 格必须清零，实得 {t2}");
        let (n, max_s) = g.ai_stuck_report();
        assert_eq!(n, 0, "已恢复移动的怪不许再报 stuck");
        assert!(max_s < 1e-6, "max_stuck_s 应归零，实得 {max_s}");
    }
}

// ---------------------------------------------------------------- 卡怪修复的四条单测
//
// 动机：`[ai] stuck_where ... state=chase walk_x=false walk_z=false stuck_s=8.5`
// （守村模式一只狼贴在两轴全挡的缝里 8.5 秒不动，那一波永远清不完）。
// 下面四条分别锁住四层防线，任何一层被删掉都会红。
#[cfg(test)]
mod stuck_fix_tests {
    use super::*;

    /// 沿一条直线采样，所有落点都可走？只为下面挑真实地形用。
    fn open_field(world: &crate::world::World, pos: Vec3, dir: (f32, f32), cells: i32) -> bool {
        for k in 1..=cells {
            let x = pos.x + dir.0 * k as f32;
            let z = pos.z + dir.1 * k as f32;
            if !world.walkable(x, z) {
                return false;
            }
        }
        true
    }

    /// 层 1：两轴都挡、**对角可走**时，`step_monster` 必须走对角（不再是"一格不动"）。
    ///
    /// 地形取自真实世界（不 mock）：栅栏/水岸的斜缝就是这种"斜着能过、直走不行"的格子，
    /// 旧逻辑在这里会永久停住 —— 这正是探针抓到的那种卡位。
    #[test]
    fn diagonal_step_when_both_axes_blocked() {
        let g = Game::new(0x5EED_2026);
        // 四个对角方向都找一遍：命中任意一个即可复现旧 bug。
        // 判据按"格"来：本格可走、东/西邻格挡、南/北邻格挡、但**对角那格可走**。
        let signs = [(1.0f32, 1.0f32), (-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)];
        let mut spot: Option<(Vec3, f32, f32)> = None;
        'outer: for z in -60..60 {
            for x in -60..60 {
                if !cell_free(&g.world, x, z) {
                    continue;
                }
                for (sx, sz) in signs {
                    if cell_free(&g.world, x + sx as i32, z)
                        || cell_free(&g.world, x, z + sz as i32)
                        || !cell_free(&g.world, x + sx as i32, z + sz as i32)
                    {
                        continue;
                    }
                    // 站在本格的"贴角点"上（真实卡怪就是这样贴死在格边界上）
                    let cx = if sx > 0.0 { x as f32 + 0.98 } else { x as f32 + 0.02 };
                    let cz = if sz > 0.0 { z as f32 + 0.98 } else { z as f32 + 0.02 };
                    spot = Some((vec3(cx, 0.0, cz), sx, sz));
                    break 'outer;
                }
            }
        }
        let (pos, sx, sz) = spot.expect("真实地形里必须存在'两轴全挡、对角可走'的斜缝");
        let mut m = make(MonsterKind::Slime, pos, 7);
        let before = m.pos;
        // 步长 0.03 格：与探针 `stuck_where` 判 `walk_x/walk_z` 的步长同量级
        let moved = step_monster(&g.world, &mut m, vec3(sx * 3.0, 0.0, sz * 3.0), 0.01);
        assert!(moved, "两轴都挡但对角可走时必须迈出对角这一步");
        assert!(
            (m.pos.x - before.x) * sx > 0.0 && (m.pos.z - before.z) * sz > 0.0,
            "对角一步必须两轴同时推进，实得 ({}, {})",
            m.pos.x,
            m.pos.z
        );
    }

    /// 层 4 的落点选择：**必须比现在更靠近猎物**，且落在可站格里。
    #[test]
    fn unstuck_prefers_toward_target() {
        let g = Game::new(0x5EED_2026);
        let pp = g.player.pos;
        // 在玩家周围找一格可站、且 3 格内存在"更近且可站"的点
        let mut checked = 0;
        for r in 2..12 {
            for (dx, dz) in [(r, 0), (0, r), (-r, 0), (0, -r), (r, r), (-r, -r)] {
                let pos = vec3(pp.x + dx as f32 + 0.5, pp.y, pp.z + dz as f32 + 0.5);
                if !g.world.walkable(pos.x, pos.z) {
                    continue;
                }
                let Some((nx, nz)) = unstuck_target(&g.world, pos, pp) else {
                    continue;
                };
                let d0 = flat_dist(pos, pp);
                let d1 = flat_dist(vec3(nx, pos.y, nz), pp);
                assert!(d1 < d0, "脱困落点必须更靠近猎物：{d0} → {d1}");
                assert!(
                    g.world.walkable(nx, nz),
                    "脱困落点必须可站，实得 ({nx}, {nz})"
                );
                checked += 1;
            }
        }
        assert!(checked > 0, "玩家周围的空地上必须能挑出脱困落点（checked={checked}）");
    }

    /// 层 4 的额度：单只怪一生最多 `UNSTUCK_PER_MOB` 次；用完之后再"卡"也不许再挪。
    ///
    /// 用真实地形里的"1 格牢笼"（自己可走、8 邻全挡）当死局 —— 层 1~3 在那里全部失效，
    /// 只有层 4 能把它捞出来，正好拿来测额度。
    #[test]
    fn unstuck_teleports_at_most_twice() {
        let mut g = Game::new(0x5EED_2026);
        // 找一格真实存在的笼子
        let mut cage = None;
        'find: for z in -60..60 {
            for x in -60..60 {
                if cell_free(&g.world, x, z) && enclosed(&g.world, x, z) {
                    cage = Some(vec3(x as f32 + 0.5, g.player.pos.y, z as f32 + 0.5));
                    break 'find;
                }
            }
        }
        let hole = cage.expect("真实地形里必须存在'8 邻全挡'的牢笼格");
        let id = 4242u32;
        // 猎物点必须在追击半径内，否则这段状态机第一步就退回 Idle（脱困只在 Chase 里谈）
        g.player.pos = vec3(hole.x - 6.0, g.player.pos.y, hole.z - 6.0);
        g.monsters.clear();
        let mut m = make(MonsterKind::Slime, hole, id);
        m.state = AiState::Chase;
        m.state_t = 0.0;
        m.home = hole;
        g.monsters.push(m);

        let mut moved_by_unstuck = 0;
        for round in 1..=4 {
            // 每轮把它按回牢里，并把"已经卡了 3.2s"直接写进侧表（不必真等 3s）
            g.monsters[0].pos = hole;
            g.monsters[0].state = AiState::Chase;
            match g.mob_still.iter_mut().find(|r| r.id == id) {
                Some(r) => {
                    r.stuck_t = UNSTUCK_AFTER_S + 0.2;
                    r.anchor = hole;
                    r.last_pos = hole;
                }
                None => g.mob_still.push(MobStill {
                    id,
                    last_pos: hole,
                    anchor: hole,
                    stuck_t: UNSTUCK_AFTER_S + 0.2,
                    step: 0.0,
                    slide_side: 1,
                    wp: hole,
                    wp_ok: false,
                    wp_t: 0.0,
                    unstuck_used: 0,
                }),
            }
            update(&mut g, 0.016);
            let used = g
                .mob_still
                .iter()
                .find(|r| r.id == id)
                .map(|r| r.unstuck_used)
                .unwrap_or(0);
            let out = flat_dist(g.monsters[0].pos, hole) > 0.1;
            if out {
                moved_by_unstuck += 1;
            }
            assert!(
                used <= UNSTUCK_PER_MOB,
                "第 {round} 轮：脱困次数 {used} 超过上限 {UNSTUCK_PER_MOB}"
            );
            assert_eq!(
                out,
                round as u32 <= UNSTUCK_PER_MOB as u32,
                "第 {round} 轮：额度内必须救出、额度外必须留在牢里（pos={:?}）",
                g.monsters[0].pos
            );
        }
        assert_eq!(
            moved_by_unstuck, UNSTUCK_PER_MOB as i32,
            "整段只有 {UNSTUCK_PER_MOB} 次脱困真正生效，实得 {moved_by_unstuck}"
        );
    }

    /// 没卡住（正常追击在走）的怪**一次脱困都不许用**：不能靠瞬移刷位移。
    #[test]
    fn no_unstuck_when_moving() {
        let mut g = crash_free_chaser();
        let id = g.monsters[0].id;
        let before = g.monsters[0].pos;
        for f in 0..180 {
            update(&mut g, 0.016);
            if f < 8 || f % 40 == 0 {
                let r = g.mob_still.iter().find(|r| r.id == id);
                println!("f={} state={:?} pos=({:.3},{:.3}) rec={:?}", f, g.monsters[0].state, g.monsters[0].pos.x, g.monsters[0].pos.z, r.map(|r| (r.stuck_t, r.slide_side, r.wp_ok)));
            }
        }
        let used = g
            .mob_still
            .iter()
            .find(|r| r.id == id)
            .map(|r| r.unstuck_used)
            .unwrap_or(0);
        assert_eq!(used, 0, "正常追击不许触发脱困瞬移");
        assert!(
            flat_dist(g.monsters[0].pos, before) > 1.0,
            "这段路上怪必须真的走了 >1 格（实得 {}）",
            flat_dist(g.monsters[0].pos, before)
        );
        let (n, max_s) = g.ai_stuck_report();
        assert_eq!(n, 0, "空地上追击不该报 stuck");
        assert!(max_s < AI_STUCK_CHECK_S, "空地上追击的 max_stuck_s 不该到 {max_s}");
    }

    /// 造一只"站在空地、正在追玩家、前方一路通畅"的怪。
    fn crash_free_chaser() -> Game {
        let mut g = Game::new(0x5EED_2026);
        let pp = g.player.pos;
        let mut chosen = None;
        for r in 4..14 {
            for (dx, dz) in [(r, 0), (0, r), (-r, 0), (0, -r)] {
                let pos = vec3(pp.x + dx as f32, pp.y, pp.z + dz as f32);
                if g.world.walkable(pos.x, pos.z)
                    && open_field(&g.world, pos, (-(dx as f32).signum(), -(dz as f32).signum()), 8)
                {
                    chosen = Some(pos);
                }
            }
            if chosen.is_some() {
                break;
            }
        }
        let pos = chosen.expect("玩家周围要有可站且朝向玩家通畅的落点");
        g.monsters.clear();
        let mut m = make(MonsterKind::Wolf, pos, 99);
        m.state = AiState::Chase;
        m.state_t = 0.0;
        m.home = pos;
        g.monsters.push(m);
        g
    }
}

// ------------------------------------------------------------------ 探针复现用例
#[cfg(test)]
mod stuck_repro_tests {
    use super::*;

    /// **探针原案复现**：`[ai] stuck_where pos=(-3.97,7.07) dir=(-0.33,-0.94)
    /// block_z=Some(Fence) top=Sand stuck_s=8.5`（同一处，id/kind 随波次变）。
    ///
    /// 地形：`z=6` 那道栅栏横贯 `x=-5..3`，两端各立一根栅栏柱。追村方向 (-0.33,-0.94)
    /// 让**两轴的单步都正好跨进被挡的格** → 轴分离移动一格都迈不出去。
    ///
    /// 本条锁的是这个 bug 本身：**不许再"贴着墙角一动不动"**。
    /// （不断言"必须绕到村口"——那是寻路器的职责，本节四层只负责"别再冻住"。）
    #[test]
    fn fence_corner_no_longer_freezes() {
        let mut g = Game::new(0x5EED_2026);
        let id = 28u32;
        let start = vec3(-3.97, g.player.pos.y, 7.07);
        g.monsters.clear();
        let mut m = make(MonsterKind::Bat, start, id);
        m.state = AiState::Chase;
        m.state_t = 0.0;
        m.home = start;
        g.monsters.push(m);

        let mut path = 0.0f32; // 累计走过的路程（格）——"冻住"会让它停在 0
        let mut prev = start;
        let mut worst_still = 0.0f32;
        for _ in 0..240 {
            update(&mut g, 0.016);
            let p = g.monsters[0].pos;
            path += flat_dist(p, prev);
            prev = p;
            let t = g
                .mob_still
                .iter()
                .find(|r| r.id == id)
                .map(|r| r.stuck_t)
                .unwrap_or(0.0);
            worst_still = worst_still.max(t);
        }
        let pos = g.monsters[0].pos;
        println!("卡位复现：起点 {start:?} → 终点 {pos:?}；路程 {path:.2} 格；最长静止 {worst_still:.2}s");
        assert!(
            path > 2.0,
            "这个凹角必须真的动起来（4s 内路程应 >2 格，实得 {path:.2}；旧代码是 0.00）"
        );
        assert!(
            worst_still < UNSTUCK_AFTER_S,
            "不许再出现'连续 {UNSTUCK_AFTER_S}s 不动'（实得 {worst_still:.2}s）"
        );
        let (n, max_s) = g.ai_stuck_report();
        assert_eq!(n, 0, "修好之后这个位置不许再报 stuck（见证 {pos:?}）");
        assert!(max_s < AI_STUCK_CHECK_S, "max_stuck_s 必须低于判据（实得 {max_s}）");
    }
}

// ------------------------------------------------------------------ 寻路基准尺子
//
// 守村模式的 `avg_speed` 在 900 帧下方差极大（同一份代码实测 1.0 与 2.84），
// 没法当判据。这里换成一把**确定性尺子**：固定地形（同一个 seed）、固定 dt、
// 数"怪走到目标用了多少帧"，跑两次结果逐帧相同。
//
// 地形为什么是**自然地形**而不是手搭：`World` 没有任何写方块接口（`block` /
// `walkable` / `blocker_at` 全是 `&self`，`gen` / `chunks` / `cols` 都是**私有字段**），
// 也就是说本仓库**无法**在测试里造"横墙 z=-6 缺口 x=+5"这种几何。这里走的是
// 备选路：`Game::new(seed)` 造世界 → 用只读 `walkable` 扫描，挑出形状对得上的
// 落点 → 每条用例**先在断言里把地形形状钉住**（形状不成立就红，绝不静默换了个场景）。
#[cfg(test)]
mod path_bench_tests {
    use super::*;

    /// 固定 dt：60 Hz。尺子的"帧"就是这么定义的。
    const DT: f32 = 1.0 / 60.0;
    /// 场景上限：超过就算"没走到"
    const CAP: u32 = 600;
    /// 跑尺子的世界（与其它 AI 用例同 seed，世界逐格可复现）
    const SEED: u64 = 0x5EED_2026;
    /// 尺子用的怪：疾风狼（4.7 格/s，reach 1.9）。选它是因为快——
    /// 慢怪（史莱姆 2.1）12 格独走就要 460+ 帧，绕行场景会顶到 CAP。
    const KIND: MonsterKind = MonsterKind::Wolf;

    #[inline]
    fn free(w: &crate::world::World, x: i32, z: i32) -> bool {
        w.walkable(x as f32 + 0.5, z as f32 + 0.5)
    }

    /// 沿起点→目标逐格采样（只用于水平/垂直直线）
    fn line(w: &crate::world::World, s: (i32, i32), t: (i32, i32)) -> Vec<bool> {
        let (dx, dz) = ((t.0 - s.0).signum(), (t.1 - s.1).signum());
        let (mut x, mut z) = s;
        let mut v = Vec::new();
        loop {
            v.push(free(w, x, z));
            if (x, z) == t {
                break;
            }
            x += dx;
            z += dz;
        }
        v
    }

    /// 在固定地形上跑一次追击：返回 (用了多少帧, 终点距离)。
    ///
    /// 判据说明（**与任务书里的 `< 1.5` 有出入，这里按引擎真实行为定**）：
    /// `update` 里追击的目标点是**玩家**，而贴身就切 `AiState::Attack`、停在
    /// `kind.reach() + 0.35`（狼 = 2.25 格）。任何地面怪的 `reach()` 都 ≥ 1.5，
    /// 所以"距离恒 < 1.5"这条判据在引擎里**永远不成立**（会白跑到 CAP）。
    /// 这里的"到达"= **进入攻击距离**：`flat_dist <= reach + 0.5`。
    fn run(s: (i32, i32), t: (i32, i32)) -> (Option<u32>, f32) {
        let mut g = Game::new(SEED);
        g.monsters.clear();
        let sy = g.world.surface_y(s.0 as f32 + 0.5, s.1 as f32 + 0.5);
        let ty = g.world.surface_y(t.0 as f32 + 0.5, t.1 as f32 + 0.5);
        let start = vec3(s.0 as f32 + 0.5, sy, s.1 as f32 + 0.5);
        let target = vec3(t.0 as f32 + 0.5, ty, t.1 as f32 + 0.5);
        // 目标 = 玩家（`update` 的 prey 就是玩家位置）
        g.player.pos = target;
        g.player.dead = false;
        let mut m = make(KIND, start, 7);
        m.state = AiState::Chase;
        m.state_t = 0.0;
        m.home = start;
        m.atk_cd = 0.0; // 与 fastrand 的初始化解耦：位置推进不该受随机攻击 CD 影响
        g.monsters.push(m);
        let arrive_r = KIND.reach() + 0.5;
        let mut frames = None;
        for f in 1..=CAP {
            update(&mut g, DT);
            let p = g.monsters[0].pos;
            if flat_dist(p, target) <= arrive_r {
                frames = Some(f);
                break;
            }
        }
        let d = flat_dist(g.monsters[0].pos, target);
        (frames, d)
    }

    /// A 无障碍：(−90,89) → (−90,77)，12 格全空直线。
    #[test]
    fn path_a_open_field() {
        let g = Game::new(SEED);
        let (s, t) = ((-90i32, 89i32), (-90i32, 77i32));
        let l = line(&g.world, s, t);
        assert!(l.iter().all(|&f| f), "A 地形前提变了：这条直线本该全程可走（{l:?}）");
        assert_eq!(l.len(), 13);
        let (frames, d) = run(s, t);
        let f = frames.expect("A 无障碍直线必须走到");
        println!("[path] A={f}");
        // 物理下界：9.6 格 ÷ 追击速度 ~5.4 格/s ≈ 107 帧（实测值）。留 20% 余量。
        assert!(f <= 130, "A 无障碍直线慢得离谱（{f} 帧，实测基线 107）");
        assert!(d <= KIND.reach() + 0.5, "A 终点距离 {d:.2} 超出攻击距离");
    }

    /// B 线上一格阻挡（自然地形里的独立石头/树桩）：绕一格即可。
    #[test]
    fn path_b_single_block() {
        let g = Game::new(SEED);
        let (s, t) = ((72i32, 68i32), (72i32, 56i32));
        let l = line(&g.world, s, t);
        let blocked: Vec<usize> = (0..l.len()).filter(|&i| !l[i]).collect();
        assert_eq!(blocked.len(), 1, "B 地形前提变了：本该恰好 1 格阻挡（{blocked:?}）");
        assert!((3..=9).contains(&blocked[0]), "B 阻挡点必须在中段（{:?}）", blocked[0]);
        let (frames, _) = run(s, t);
        let f = frames.expect("B 单格阻挡必须走到");
        println!("[path] B={f}");
    }

    /// C 宽墙 + 侧向缺口：直线被一道连续阻挡截断，缺口在线侧 3 格。
    #[test]
    fn path_c_wall_with_gap() {
        let g = Game::new(SEED);
        let (s, t) = ((74i32, -83i32), (74i32, -95i32));
        let l = line(&g.world, s, t);
        let blocked = l.iter().filter(|&&f| !f).count();
        assert!(blocked >= 1, "C 地形前提变了：直线上本该有阻挡");
        // 缺口：线侧 3 格那一列在墙行上是可走的，两侧被挡
        let (gx, gz) = (77i32, -89i32);
        assert!(free(&g.world, gx, gz), "C 缺口 ({gx},{gz}) 本该可走");
        assert!(
            !free(&g.world, gx - 1, gz) && !free(&g.world, gx + 1, gz),
            "C 缺口两侧本该被挡（那才叫缺口）"
        );
        assert!(free(&g.world, 74, -84) && free(&g.world, 74, -88), "C 墙前后本该可走");
        let (frames, _) = run(s, t);
        let f = frames.expect("C 墙+缺口必须走到");
        println!("[path] C={f}");
    }

    /// D L 形转角：两条直角路线都通、斜线被挡，怪必须先走一段再拐弯。
    #[test]
    fn path_d_l_corner() {
        let g = Game::new(SEED);
        let ((x, z), t) = ((-85i32, -90i32), (-79i32, -96i32));
        let vert_first =
            (1..=6).all(|k| free(&g.world, x, z - k)) && (1..=6).all(|k| free(&g.world, x + k, z - 6));
        let horz_first =
            (1..=6).all(|k| free(&g.world, x + k, z)) && (1..=5).all(|k| free(&g.world, x + 6, z - k));
        let diag_blocked = (1..=5).any(|k| !free(&g.world, x + k, z - k));
        assert!(vert_first && horz_first, "D 地形前提变了：两条 L 路线本该都可走");
        assert!(diag_blocked, "D 地形前提变了：斜线本该被挡（不然就不是 L 形）");
        let (frames, _) = run((x, z), t);
        let f = frames.expect("D L 形必须走到");
        println!("[path] D={f}");
    }

    /// E 长障碍板：直线被 ≥8 格连续阻挡（自然地形里的宽墙/房屋排），只能长绕行。
    ///
    /// 任务书里 E 是"死胡同口袋"，自然地形里扫不到这种三面封闭的口袋
    /// （`World` 又不能写方块），这里用"必须长绕行"的等价压力替代。
    #[test]
    fn path_e_wide_wall_detour() {
        let g = Game::new(SEED);
        let (s, t) = ((14i32, 37i32), (14i32, 25i32));
        let l = line(&g.world, s, t);
        let blocked = l.iter().filter(|&&f| !f).count();
        assert!(blocked >= 8, "E 地形前提变了：直线上本该有 ≥8 格连续阻挡（实得 {blocked}）");
        let (frames, _) = run(s, t);
        let f = frames.expect("E 长绕行必须走到");
        println!("[path] E={f}");
    }

    /// 汇总行（一条，`--nocapture` 可见）：改动寻路前后直接对比这一行。
    #[test]
    fn path_bench_summary() {
        let cases = [
            ("A", ((-90i32, 89i32), (-90i32, 77i32))),
            ("B", ((72, 68), (72, 56))),
            ("C", ((74, -83), (74, -95))),
            ("D", ((-85, -90), (-79, -96))),
            ("E", ((14, 37), (14, 25))),
        ];
        let mut out = String::new();
        for (name, (s, t)) in cases {
            let (frames, _) = run(s, t);
            out.push_str(&format!(" {name}={}", frames.map(|f| f.to_string()).unwrap_or_else(|| "x".into())));
        }
        println!("[path]{out} (cap={CAP})");
    }
}

#[cfg(test)]
mod elite_tests {
    use super::*;

    /// 概率曲线：第 1 关 6%，逐关 +1%，第 8 关封顶 15%，且单调不减
    #[test]
    fn elite_chance_ramps_and_caps() {
        assert!((elite_chance(1) - 0.06).abs() < 1e-6, "第 1 关应为 6%");
        assert!((elite_chance(8) - 0.13).abs() < 1e-6, "第 8 关应为 13%");
        assert!((0.06..=0.15).contains(&elite_chance(200)), "越界关卡要夹在 6~15%");
        let mut prev = 0.0;
        for lv in 1..=8u8 {
            let c = elite_chance(lv);
            assert!(c >= prev, "第 {lv} 关概率比上一关还低");
            prev = c;
        }
        // 闸门：`elite_roll` 用同一个阈值（roll 小=选中）
        assert!(elite_roll(1, 0.0), "roll=0 必中");
        assert!(!elite_roll(1, 0.99), "roll=0.99 不中");
    }

    /// 提升成精英：血 2.6×、体型 1.12×、满血入场；重复调用不再翻倍
    #[test]
    fn promote_scales_once() {
        let mut m = make_for_test(MonsterKind::Slime, Vec3::ZERO, 1);
        let (hp0, size0) = (m.hp_max, m.size);
        promote_to_elite(&mut m);
        assert!(m.elite);
        assert!((m.hp_max - hp0 * ELITE_HP_MUL).abs() < 0.01, "血量没按倍率涨");
        assert!((m.size - size0 * ELITE_SIZE_MUL).abs() < 0.01, "体型没按倍率涨");
        assert!((m.hp - m.hp_max).abs() < 0.01, "精英要满血入场");
        // 再调一次不许再涨
        let hp1 = m.hp_max;
        promote_to_elite(&mut m);
        assert!((m.hp_max - hp1).abs() < 0.01, "重复提升不许叠加");
    }
}

#[cfg(test)]
mod treasure_tests {
    use super::*;

    /// 宝箱怪：4% 概率、与精英互斥、血 ×2.5、永不还手（只逃）
    #[test]
    fn treasure_roll_and_promote() {
        assert!(treasure_roll(0.0), "roll=0 必中");
        assert!(!treasure_roll(0.04), "4% 以上不中");
        assert!(!treasure_roll(0.9));

        let mut m = make_for_test(MonsterKind::Slime, Vec3::ZERO, 7);
        let hp0 = m.hp_max;
        promote_to_treasure(&mut m);
        assert!(m.treasure && !m.elite, "宝箱怪不该同时是精英");
        assert!((m.hp_max - hp0 * TREASURE_HP_MUL).abs() < 0.01, "血量没按倍率涨");
        // 已经是精英的怪不会被改成宝箱怪
        let mut e = make_for_test(MonsterKind::Wolf, Vec3::ZERO, 8);
        super::promote_to_elite(&mut e);
        let hp_e = e.hp_max;
        promote_to_treasure(&mut e);
        assert!(!e.treasure, "精英不应被改成宝箱怪");
        assert!((e.hp_max - hp_e).abs() < 0.01, "血量不该再变");
    }
}
