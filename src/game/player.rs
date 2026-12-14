//! 玩家控制：相对相机的移动、贴地、挥击、技能、死亡复活。
//! 注意：为避免 `&mut g.player` 与 `&g.world` 的借用冲突，本文件一律直接访问字段。


use super::*;
use crate::world::World;

/// 祭坛复活的无敌帧时长（秒）。
///
/// 不给无敌帧 = 刚站起来就被同一只怪/同一个弹幕再打死，复活额度等于白送；
/// 2.5s 够看清局面、走出怪堆，又不至于让它变成"免死符"。
pub const REVIVE_INVULN_T: f32 = 2.5;

pub fn update(g: &mut Game, dt: f32) {
    // ---- 输入 ----
    let mut ix = 0.0f32;
    let mut iz = 0.0f32;
    if is_key_down(KeyCode::A) || is_key_down(KeyCode::Left) {
        ix -= 1.0;
    }
    if is_key_down(KeyCode::D) || is_key_down(KeyCode::Right) {
        ix += 1.0;
    }
    if is_key_down(KeyCode::W) || is_key_down(KeyCode::Up) {
        iz -= 1.0;
    }
    if is_key_down(KeyCode::S) || is_key_down(KeyCode::Down) {
        iz += 1.0;
    }

    // 触屏/摇杆注入优先（0.25s 内有效）
    g.player.in_age += dt;
    let inj = g.player.in_axis;
    if g.player.in_age < 0.25 && inj.length_squared() > 0.0001 {
        ix = inj.x;
        iz = inj.y;
    }

    // 相对相机方向
    let yaw = g.cam_yaw.get();
    let (sy, cy) = yaw.sin_cos();
    let forward = vec3(-sy, 0.0, -cy);
    // 屏幕右方 = forward × up = (cos yaw, 0, -sin yaw)
    let right = vec3(cy, 0.0, -sy);
    let mut dir = right * ix + forward * (-iz);
    // 取证探针接管输入（native only，`XSJ_COLLIDE_PROBE`）：确定性路线，线上零影响
    #[cfg(not(target_arch = "wasm32"))]
    {
        let s = collide_probe::steer_input(vec2(dir.x, dir.z));
        if s.length_squared() > 0.0001 {
            dir = vec3(s.x, 0.0, s.y);
        }
    }
    if dir.length() > 0.001 {
        dir = dir.normalize();
        let want = dir.z.atan2(dir.x);
        g.player.yaw = lerp_angle(g.player.yaw, want, approach_k(16.0, dt));
    }

    if g.player.dead {
        g.player.respawn_t -= dt;
        g.player.vel.x *= 0.92;
        g.player.vel.z *= 0.92;
        if g.player.respawn_t <= 0.0 {
            respawn(g);
        }
        return;
    }

    // ---- 移动 ----
    // 基础速度走职业倍率（刺客/弓手更快，战士更慢）
    let max_speed = base_speed_for(g.player.class)
        * (1.0 + 0.02 * (g.player.level as f32 - 1.0).min(10.0))
        * (1.0 + g.player.speed_bonus)
        * (1.0 + g.player.gear_affixes().speed); // 词条：移速 +%
    // 冲刺中：方向与速度都锁定在起手时的朝向，忽略摇杆/键盘输入
    let (target, k) = if g.player.dash_t > 0.0 {
        (g.player.dash_dir * DASH_SPEED, approach_k(60.0, dt))
    } else {
        (
            dir * max_speed,
            approach_k(if dir.length() > 0.01 { 18.0 } else { 12.0 }, dt),
        )
    };
    g.player.vel.x += (target.x - g.player.vel.x) * k;
    g.player.vel.z += (target.z - g.player.vel.z) * k;
    g.player.vel.y -= 26.0 * dt;

    g.player.moving = dir.length() > 0.01;
    g.player.anim_t += dt * if g.player.moving { 9.5 } else { 2.0 };

    {
        // 字段分离借用：world 只读、player 可变
        let world: &World = &g.world;
        let step = g.player.vel * dt;
        let nx = g.player.pos.x + step.x;
        let nz = g.player.pos.z + step.z;
        if world.walkable(nx, g.player.pos.z) {
            g.player.pos.x = nx;
        } else {
            // 空气墙取证：这一轴被挡，记一条事件（探针关闭时是空函数）
            #[cfg(not(target_arch = "wasm32"))]
            collide_probe::on_block(world, g.player.pos, nx, g.player.pos.z);
            g.player.vel.x *= -0.12;
        }
        if world.walkable(g.player.pos.x, nz) {
            g.player.pos.z = nz;
        } else {
            #[cfg(not(target_arch = "wasm32"))]
            collide_probe::on_block(world, g.player.pos, g.player.pos.x, nz);
            g.player.vel.z *= -0.12;
        }
        let ground = world.surface_y(g.player.pos.x, g.player.pos.z);
        if g.player.pos.y <= ground + 0.02 {
            g.player.pos.y = ground;
            g.player.vel.y = 0.0;
        } else {
            g.player.pos.y += step.y;
            if g.player.pos.y < ground {
                g.player.pos.y = ground;
                g.player.vel.y = 0.0;
            }
        }
    }

    // 取证探针帧末结算（转身 / 广域跳点 / 定时 dump；关闭时整块编译掉）
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(p) = collide_probe::frame(&g.world, g.player.pos) {
        g.player.pos = p;
        g.player.vel = Vec3::ZERO;
    }

    // 探针：`XSJ_AUTOFACE=1` 让自动战斗（XSJ_FIGHT）自动对准最近的怪，
    // 否则直线走路/固定朝向时"命中数"采样几乎为 0（native only，线上零影响）。
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::sync::OnceLock;
        static ON: OnceLock<bool> = OnceLock::new();
        if *ON.get_or_init(|| std::env::var("XSJ_AUTOFACE").is_ok()) {
            let mut best: Option<(f32, Vec3)> = None;
            for m in g.monsters.iter() {
                if m.state == AiState::Dead {
                    continue;
                }
                let d = flat_dist(m.pos, g.player.pos);
                if d < 14.0 && best.map(|(bd, _)| d < bd).unwrap_or(true) {
                    best = Some((d, m.pos));
                }
            }
            if let Some((_, p)) = best {
                let d = flat(p - g.player.pos);
                if d.length() > 0.01 {
                    g.player.yaw = d.z.atan2(d.x);
                }
            }
        }
    }

    // ---- 攻击 ----
    g.player.atk_cd -= dt;
    if g.player.swing > 0.0 {
        // 挥击动画按职业攻速压缩（swing 仍保持 0..SWING_DUR 的归一化，render2d 不用改）
        let anim_spd = g.player.class.atk_speed_mult().max(0.6);
        g.player.swing -= dt * anim_spd;
        if !g.player.swing_fired && g.player.swing <= SWING_DUR * 0.55 {
            g.player.swing_fired = true;
            do_swing(g);
        }
        if g.player.swing < 0.0 {
            g.player.swing = 0.0;
        }
    }
    // 触摸设备上浏览器会把 tap 合成为 mousedown，若直接吃 is_mouse_button_pressed
    // 就等于"点屏幕任意位置都攻击"。触摸模式只认 UI 攻击按钮 / 键盘。
    let mouse_atk = !g.touch_mode && is_mouse_button_pressed(MouseButton::Left);
    let want_attack = mouse_atk
        || is_key_pressed(KeyCode::J)
        || is_key_pressed(KeyCode::K)
        || g.atk_req;
    if g.atk_req {
        g.atk_req = false;
    }
    if want_attack && g.player.atk_cd <= 0.0 && g.player.swing <= 0.0 {
        // 攻速按职业：刺客/弓手明显更快，狂战士最慢
        g.player.atk_cd = attack_cd_for(g.player.class);
        g.player.swing = SWING_DUR;
        g.player.swing_fired = false;
    }

    // ---- 技能 ----
    g.player.skill_cd = (g.player.skill_cd - dt).max(0.0);
    for i in 0..4 {
        g.player.skill_cds[i] = (g.player.skill_cds[i] - dt).max(0.0);
    }
    // 技能**持续效果**（血刃风暴 / 吸血领域 / 亡骨仆从）与其 CD 分开推进：
    // 它们由 `SkillFx` 里的计时器驱动，跟槽位冷却互不影响。
    tick_skill_fx(g, dt);
    skill_probe::tick();

    let mut cast: Option<u8> = None;
    if is_key_pressed(KeyCode::Space) || is_key_pressed(KeyCode::H) || is_key_pressed(KeyCode::Key1) {
        cast = Some(1);
    }
    if is_key_pressed(KeyCode::Key2) {
        cast = Some(2);
    }
    if is_key_pressed(KeyCode::Key3) {
        cast = Some(3);
    }
    if is_key_pressed(KeyCode::Key4) {
        cast = Some(4);
    }
    if let Some(slot) = g.skill_req.take() {
        cast = Some(slot);
    }
    if let Some(slot) = cast {
        try_cast(g, slot);
    }

    // ---- 冲刺：Shift（键盘）/ 技能 3 格（触屏按钮）同一个入口，CD 3s + 0.30s 无敌帧 ----
    if is_key_pressed(KeyCode::LeftShift) || is_key_pressed(KeyCode::RightShift) {
        g.request_dash();
    }

    // ---- 火把：L 键在身前 1.2 格放一根（90 秒熄灭，最多 24 根）----
    if is_key_pressed(KeyCode::L) {
        let f = g.player.facing();
        let (mut x, mut z) = (g.player.pos.x + f.x * 1.2, g.player.pos.z + f.z * 1.2);
        if !g.world.walkable(x, z) {
            x = g.player.pos.x;
            z = g.player.pos.z;
        }
        g.place_torch(vec2(x, z));
    }

    // ---- 回复 ----
    // E2：上限一律读 `_eff()`（含商店灵泉/坚韧），否则买了强化回不满
    g.player.mp = (g.player.mp + 3.2 * dt).min(g.player.mp_max_eff());
    if g.player.hp > 0.0 {
        // 牧师自带回血（×2.5）
        let regen = 0.9 * g.player.class.regen_mult();
        g.player.hp = (g.player.hp + regen * dt).min(g.player.hp_max_eff());
    }
    // 狂战士「怒」逐帧衰减
    if g.player.rage > 0.0 {
        g.player.rage = (g.player.rage - 0.22 * dt).max(0.0);
    }
    g.player.hurt = (g.player.hurt - dt).max(0.0);
    if g.player.combo_t > 0.0 {
        g.player.combo_t -= dt;
        if g.player.combo_t <= 0.0 {
            g.player.combo = 0;
        }
    }
}

/// 普攻入口：按职业分派形态（0 近战扇形 / 1 箭矢 / 2 法术弹 / 3 圣光小 AOE）
fn do_swing(g: &mut Game) {
    match g.player.class.attack_kind() {
        ATK_ARROW => swing_arrow(g),
        ATK_BOLT => swing_bolt(g),
        ATK_HOLY => swing_holy(g),
        _ => swing_melee(g),
    }
}

/// 暴击伤害倍率（刺客 ×2.2、狂战士 ×2.15…）
fn roll_crit(g: &Game, base: f32) -> (bool, f32) {
    let crit = fastrand::f32() < g.player.crit_chance(base);
    (crit, if crit { g.player.crit_dmg() } else { 1.0 })
}

/// 命中后给狂战士回怒（其它职业无效果）
fn on_hit_rage(g: &mut Game) {
    if g.player.class.rage_max_bonus() > 0.0 {
        g.player.rage = (g.player.rage + 0.05).min(0.30);
    }
}

/// 近战扇形（战士长剑 / 刺客双匕 / 狂战士双斧）
fn swing_melee(g: &mut Game) {
    let pp = g.player.pos;
    let yaw = g.player.yaw;
    let facing = vec3(yaw.cos(), 0.0, yaw.sin());
    let cls = g.player.class;
    let atk = g.player.atk_power();
    let (range, arc) = melee_shape_for(cls);
    let backstab = cls.backstab_bonus();

    // 暴击参数先取好，循环里只读 monsters（不能再借 g 做可变操作）
    let crit_chance = g.player.crit_chance(0.18);
    let crit_dmg = g.player.crit_dmg();
    let mut hits: Vec<(usize, f32, bool)> = Vec::new();
    let mut backstabs: Vec<Vec3> = Vec::new();
    for (i, m) in g.monsters.iter().enumerate() {
        if m.state == AiState::Dead {
            continue;
        }
        let to = flat(m.pos - pp);
        let d = to.length();
        if d > range + m.size * 0.4 {
            continue;
        }
        let dot = if d > 0.01 { to.normalize().dot(facing) } else { 1.0 };
        if dot < arc {
            continue;
        }
        let crit = fastrand::f32() < crit_chance;
        let mut dmg = atk * fastrand::f32().mul_add(0.5, 0.8) * if crit { crit_dmg } else { 1.0 };
        // 刺客背刺：打在怪物背后额外增伤
        if backstab > 0.0 && d > 0.01 {
            let mf = vec3(m.yaw.cos(), 0.0, m.yaw.sin());
            if to.normalize().dot(mf) < -0.35 {
                dmg *= 1.0 + backstab;
                backstabs.push(m.pos);
            }
        }
        hits.push((i, dmg, crit));
    }
    for pos in backstabs {
        fx::burst(g, pos + vec3(0.0, 0.8, 0.0), Color::from_rgba(198, 158, 246, 255), 6, 3.2);
    }

    let hit_count = hits.len();
    if hit_count == 0 {
        crate::input::sfx(1);
    } else {
        crate::input::sfx(2);
        crate::input::vibrate(8);
    }
    for (i, dmg, crit) in hits {
        combat::damage_monster(g, i, dmg, crit, pp);
        on_hit_rage(g);
    }
    if hit_count > 0 {
        g.player.combo += hit_count as u32;
        g.player.combo_t = 2.6;
    }
    let c = cls.swing_color();
    g.push_ring(
        pp + facing * 0.6,
        0.35,
        range,
        0.16,
        Color::new(c.r, c.g, c.b, 0.55),
        if cls == Class::Berserker { 4.0 } else { 2.5 },
    );
    fx::burst(g, pp + facing * (range * 0.45) + vec3(0.0, 1.0, 0.0), c, 5, 3.0);
}

/// 弓手：射箭（速度 22，伤害 = 攻击力，life 1.2s，命中第一个目标）
fn swing_arrow(g: &mut Game) {
    if g.projectiles.len() >= 60 {
        return;
    }
    let cls = g.player.class;
    let atk = g.player.atk_power();
    let (crit, crit_mul) = roll_crit(g, 0.18);
    let facing = vec3(g.player.yaw.cos(), 0.0, g.player.yaw.sin());
    let from = g.player.pos + facing * 0.7 + vec3(0.0, 0.95, 0.0);
    g.projectiles.push(Projectile {
        pos: from,
        vel: facing * 22.0,
        dmg: atk * crit_mul,
        life: 1.2,
        friendly: true,
        kind: ATK_ARROW,
        pierce: 0,
        crit,
        radius: 0.62,
        homing: 0.0,
        last_hit: 0,
    });
    crate::input::sfx(1);
    fx::burst(g, from, cls.bolt_color(), 3, 2.0);
}

/// 法师：法术弹（慢速、轻微追踪、可穿透 1 个目标）
fn swing_bolt(g: &mut Game) {
    if g.projectiles.len() >= 60 {
        return;
    }
    let cls = g.player.class;
    let atk = g.player.atk_power();
    let (crit, crit_mul) = roll_crit(g, 0.18);
    let facing = vec3(g.player.yaw.cos(), 0.0, g.player.yaw.sin());
    let from = g.player.pos + facing * 0.7 + vec3(0.0, 1.0, 0.0);
    g.projectiles.push(Projectile {
        pos: from,
        vel: facing * 11.5,
        dmg: atk * 0.95 * crit_mul,
        life: 1.8,
        friendly: true,
        kind: ATK_BOLT,
        pierce: 1,
        crit,
        radius: 0.78,
        homing: 3.2,
        last_hit: 0,
    });
    crate::input::sfx(1);
    fx::burst(g, from, cls.bolt_color(), 4, 2.2);
}

/// 牧师：短距圣光（小范围 AOE，并给自己回一点血）
fn swing_holy(g: &mut Game) {
    let cls = g.player.class;
    let facing = vec3(g.player.yaw.cos(), 0.0, g.player.yaw.sin());
    let center = g.player.pos + facing * 1.5;
    let atk = g.player.atk_power();
    let mut hits: Vec<(usize, f32, bool)> = Vec::new();
    for (i, m) in g.monsters.iter().enumerate() {
        if m.state == AiState::Dead {
            continue;
        }
        if flat_dist(m.pos, center) > 2.3 + m.size * 0.4 {
            continue;
        }
        let (crit, crit_mul) = roll_crit(g, 0.15);
        let dmg = atk * 0.85 * fastrand::f32().mul_add(0.3, 0.85) * crit_mul;
        hits.push((i, dmg, crit));
    }
    let hit_count = hits.len();
    for (i, dmg, crit) in hits {
        combat::damage_monster(g, i, dmg, crit, center);
    }
    // 圣光顺手奶自己（治疗倍率 ×1.8）
    let heal = (g.player.hp_max_eff() * 0.02 * cls.heal_mult()).max(0.5);
    g.player.hp = (g.player.hp + heal).min(g.player.hp_max_eff());
    if hit_count == 0 {
        crate::input::sfx(1);
    } else {
        crate::input::sfx(2);
        g.player.combo += hit_count as u32;
        g.player.combo_t = 2.6;
    }
    let c = cls.swing_color();
    g.push_ring(center, 0.2, 2.3, 0.22, Color::new(c.r, c.g, c.b, 0.6), 3.5);
    fx::burst(g, center + vec3(0.0, 0.8, 0.0), c, 7, 3.0);
}

// ================================================================ 技能：按 id 分发
//
// **按技能 id 分发，不是按槽位**：槽位只是"键位"，玩家在技能面板里换装的是
// `g.skills.equipped[槽]`。旧 `try_cast` 是 `match slot { 1 => 震波, .. }`，
// 把「骨刺阵」装到槽 1 也只会放震波 —— 技能树数据层就白做了。
//
// id 表见 `game::skills::SKILLS`：1 震波 / 2 旋风斩 / 3 冲锋 / 4 治疗（老四个）,
// 5 骨刺阵 / 6 回旋影袭 / 7 瞬影闪 / 8 吸血领域 / 9 亡者喷涌 / 10 血刃风暴 /
// 11 处决突刺 / 12 亡骨仆从。

/// 技能实现的统一签名：`(命中次数, 本次造成的总伤害)`。
///
/// 返回这两个数是给 `[skill]` 探针和单测用的（"真的打到了几只、打了多少"），
/// 也让"技能只剩特效、伤害根本没结算"这种退化在测试里就能被抓住
/// （治疗/位移类返回 `(0, 0.0)`，它们的收益不是伤害）。
type SkillFn = fn(&mut Game) -> (u32, f32);

/// **id → 实现** 的接线表。
///
/// 表长写成 `skills::SKILLS.len()`：`SKILLS` 里多一个技能而这里少一条 → **编译失败**。
/// 这就是"漏实现"的闸门（比 `match id` 带一个 `_` 兜底更难绕过：`_` 会把漏的
/// 技能静默变成"放了没反应"，表短一格直接过不了编译）。
pub(crate) const SKILL_IMPL: [(u8, SkillFn); skills::SKILLS.len()] = [
    (1, skill_shock),
    (2, skill_whirl),
    (3, skill_dash),
    (4, skill_heal),
    (5, skill_bone_spikes),
    (6, skill_gyre),
    (7, skill_blink),
    (8, skill_leech_field),
    (9, skill_necrotic_gush),
    (10, skill_blood_storm),
    (11, skill_execute),
    (12, skill_bone_servant),
];

/// 每个技能的**冷却基数**（秒，未乘职业/强化/词条折扣）；下标 = id，`[0]` 占位不用。
/// id 1..=4 必须与 `stats::SKILL_CDS` 一致（有单测钉住），老技能手感一个字不变。
pub(crate) const SKILL_CD_BASE: [f32; 13] =
    [3.9, 3.9, 2.1, 2.6, 6.5, 5.0, 4.5, 4.0, 12.0, 7.5, 8.0, 9.0, 20.0];

/// 每个技能的**蓝耗权重**（乘在 `stats::skill_cost_for(槽, 职业)` 上）。
///
/// 分职业的倍率仍然只有 `stats::skill_cost_for` 一份（不许另写一套），
/// 这里只叠"这个技能本身比同槽贵/便宜多少"。
pub(crate) const SKILL_COST_K: [f32; 13] =
    [1.0, 1.0, 1.0, 1.0, 1.0, 1.15, 1.05, 0.90, 1.25, 1.35, 1.30, 1.25, 1.05];

/// 某技能 id 的冷却基数（秒，未打折）。id 越界按 1 号处理（绝不 panic）。
pub fn skill_cd_base(id: u8) -> f32 {
    SKILL_CD_BASE[(id as usize).min(12)]
}

/// 某技能 id 在 `slot` 槽下的实际蓝耗（分职业逻辑复用 `stats::skill_cost_for`）。
pub fn skill_cost_for_id(id: u8, slot: usize, cls: Class) -> f32 {
    (stats::skill_cost_for(slot, cls) * SKILL_COST_K[(id as usize).min(12)]).round()
}

// ---- 技能的持续效果状态（血刃风暴 / 吸血领域 / 亡骨仆从共用）----
//
// 这三个技能都是"以玩家为原点的定时伤害"，用**一份计时器**表达最省：
// 不给它们新造 aura / summon 实体 —— 那等于再造一套生成、寻路、生命周期、
// 存档兼容，本批硬红线禁止。计时器三组（剩余秒数 / 下一跳倒计时 / 每一跳的基准伤害）。
#[derive(Clone, Copy, Debug, Default)]
pub struct SkillFx {
    /// 血刃风暴：剩余秒数
    pub storm_t: f32,
    /// 血刃风暴：下一跳倒计时
    pub storm_tick: f32,
    /// 血刃风暴：每一跳的基准伤害
    pub storm_dmg: f32,
    /// 吸血领域：剩余秒数
    pub leech_t: f32,
    /// 吸血领域：下一跳倒计时
    pub leech_tick: f32,
    /// 吸血领域：每一跳的基准伤害
    pub leech_dmg: f32,
    /// 亡骨仆从：剩余秒数
    pub servant_t: f32,
    /// 亡骨仆从：下一次出手倒计时
    pub servant_tick: f32,
    /// 亡骨仆从：每一击的基准伤害
    pub servant_dmg: f32,
}

fn try_cast(g: &mut Game, slot: u8) {
    let i = slot.clamp(1, 4) as usize;
    // 槽位 → 该槽**当前装备**的技能 id（structures 保证 1..=12 且属于这个槽）
    let Some(sk) = skills::SkillSlot::from_index(i - 1) else {
        return;
    };
    let id = g.skills.equipped_id(sk);
    let cls = g.player.class;
    // 蓝耗/冷却都按职业走：战士更耗蓝，法师冷却更短（分职业逻辑只有 `skill_cost_for` 一份）
    let cost = skill_cost_for_id(id, i, cls);
    let cd = g.skill_cd_len_for_id(id);
    let cur = match slot {
        1 => g.player.skill_cd,
        2 => g.player.skill_cds[0],
        3 => g.player.skill_cds[1],
        _ => g.player.skill_cds[2],
    };
    let head = g.player.pos + vec3(0.0, 2.7, 0.0);
    if g.player.dead {
        return;
    }
    if cur > 0.0 {
        return;
    }
    if g.player.mp < cost {
        g.push_text(head, "MP 不足".to_string(), Color::from_rgba(120, 150, 220, 255));
        return;
    }
    g.player.mp -= cost;
    // 冷却**先写**：技能体里可能提前 return（例如冲刺被 dash_cd 挡住），
    // 那也不能免单，否则"放不出来还能再点一次"会变成无限重试。
    match slot {
        1 => g.player.skill_cd = cd,
        2 => g.player.skill_cds[0] = cd,
        3 => g.player.skill_cds[1] = cd,
        _ => g.player.skill_cds[2] = cd,
    }
    let f = SKILL_IMPL.iter().find(|(sid, _)| *sid == id).map(|(_, f)| *f);
    let (hits, dmg) = match f {
        Some(f) => f(g),
        None => {
            // 结构上不可达：`Skills::equipped_id` 只会给 1..=12（`equip`/`decode_skills` 都校验过）
            debug_assert!(false, "技能 id={} 没有实现（SKILL_IMPL 漏了）", id);
            (0, 0.0)
        }
    };
    skill_probe::note(id, hits, dmg, cd, g.player.mp);
    // 真正放出来了才记（冷却/蓝不够的早退不会走到这里）→ 连放闪屏靠它
    g.note_skill_cast();
}

// ---------------------------------------------------------------- 结算小工具

/// 技能的"基准"单次伤害（职业技能倍率只在这里乘一次）。
fn base_dmg(g: &Game, k: f32) -> f32 {
    g.player.atk_power() * k * g.player.class.skill_dmg_mult()
}

/// 收集 `center` 周围 `r` 内的活怪，按 `base`（±30% 抖动 + 暴击）算好伤害。
/// `falloff` = 边缘相对中心衰减的比例（0.0 = 均匀）。
fn roll_hits(g: &Game, center: Vec3, r: f32, base: f32, falloff: f32) -> Vec<(usize, f32, bool)> {
    let crit_base = g.player.crit_chance(0.2);
    let mut out: Vec<(usize, f32, bool)> = Vec::new();
    for (i, m) in g.monsters.iter().enumerate() {
        if m.state == AiState::Dead {
            continue;
        }
        let d = flat_dist(m.pos, center);
        if d > r + m.size * 0.4 {
            continue;
        }
        let f = if falloff > 0.0 {
            1.0 - (d / r.max(0.01)).min(1.0) * falloff
        } else {
            1.0
        };
        let crit = fastrand::f32() < crit_base;
        let dmg = base * f * fastrand::f32().mul_add(0.3, 0.85) * if crit { 1.8 } else { 1.0 };
        out.push((i, dmg, crit));
    }
    out
}

/// 一次性结算一批命中（可选击退），返回 `(命中数, 总伤害)`。
fn apply_hits(g: &mut Game, hits: Vec<(usize, f32, bool)>, from: Vec3, knock: f32) -> (u32, f32) {
    let n = hits.len() as u32;
    let mut total = 0.0f32;
    for (i, dmg, crit) in hits {
        total += dmg;
        combat::damage_monster(g, i, dmg, crit, from);
        if knock != 0.0 {
            if let Some(m) = g.monsters.get_mut(i) {
                let dir = flat(m.pos - from).normalize_or_zero();
                m.vel += dir * knock;
            }
        }
    }
    (n, total)
}

/// 以玩家为圆心的整圈命中（大部分 AOE 技能就是这一句）。
fn sweep(g: &mut Game, r: f32, k: f32, falloff: f32, knock: f32) -> (u32, f32) {
    let pp = g.player.pos;
    let base = base_dmg(g, k);
    let hits = roll_hits(g, pp, r, base, falloff);
    apply_hits(g, hits, pp, knock)
}

// ---------------------------------------------------------------- 老四个技能

fn skill_whirl(g: &mut Game) -> (u32, f32) {
    let pp = g.player.pos;
    // 技能伤害按职业：战士 1.2× / 法师 1.35× / 弓手 0.95× / 狂战士 1.15×…
    let atk = g.player.atk_power() * 1.15 * g.player.class.skill_dmg_mult();
    let crit_base = g.player.crit_chance(0.25);
    let mut hits: Vec<(usize, f32, bool)> = Vec::new();
    for (i, m) in g.monsters.iter().enumerate() {
        if m.state == AiState::Dead {
            continue;
        }
        if flat_dist(m.pos, pp) > 4.0 {
            continue;
        }
        let crit = fastrand::f32() < crit_base;
        let dmg = atk * fastrand::f32().mul_add(0.4, 0.8) * if crit { 1.8 } else { 1.0 };
        hits.push((i, dmg, crit));
    }
    let (n, dmg) = apply_hits(g, hits, pp, 12.0);
    g.push_ring(pp, 0.4, 4.0, 0.30, Color::new(1.0, 0.94, 0.78, 0.9), 3.0);
    fx::ring(g, pp + vec3(0.0, 0.6, 0.0), Color::from_rgba(240, 226, 190, 255), 22, 8.0);
    g.push_text(pp + vec3(0.0, 2.6, 0.0), "WHIRL".to_string(), Color::from_rgba(250, 232, 190, 255));
    (n, dmg)
}

/// 3 格：冲刺 —— 0.24s 高速位移 + 0.30s 无敌帧（CD 3s，见 `DASH_CD`）。
///
/// 改成"持续位移"而不是瞬移：0.24s × 26 格/s ≈ 6 格，途中能吃伤害豁免，
/// 手感上更像"翻滚躲一下再反打"，而不是传送到位。
fn skill_dash(g: &mut Game) -> (u32, f32) {
    if !g.request_dash() {
        // 冲刺自带 CD 还在转：仍然消耗蓝/进 CD 太亏，提示后返回（CD 闸门由 try_cast 兜住）
        g.push_text(
            g.player.pos + vec3(0.0, 2.4, 0.0),
            "冲刺冷却中".to_string(),
            Color::from_rgba(190, 200, 220, 255),
        );
        return (0, 0.0);
    }
    // 技能特效（C 批）：位移留残影 —— 冲刺的"速度感"主要靠这一层
    fx::trail(g, g.player.pos + vec3(0.0, 0.6, 0.0), Color::from_rgba(150, 210, 255, 255));
    g.push_text(
        g.player.pos + vec3(0.0, 2.4, 0.0),
        "DASH".to_string(),
        Color::from_rgba(180, 220, 255, 255),
    );
    (0, 0.0)
}

/// 4 格：治疗 —— 回复 40% 最大生命
fn skill_heal(g: &mut Game) -> (u32, f32) {
    // 牧师治疗 ×1.8
    let amount = g.player.hp_max_eff() * 0.4 * g.player.class.heal_mult();
    g.player.hp = (g.player.hp + amount).min(g.player.hp_max_eff());
    let pp = g.player.pos;
    g.push_ring(pp, 0.3, 2.6, 0.5, Color::new(0.5, 1.0, 0.6, 0.8), 3.0);
    // 双层环：内圈紧亮 + 外圈散淡（治疗要"从身上散开"的感觉）
    fx::ring2(g, pp + vec3(0.0, 0.3, 0.0), Color::from_rgba(120, 220, 140, 255));
    g.push_text(pp + vec3(0.0, 2.6, 0.0), format!("+{:.0} HP", amount), Color::from_rgba(140, 235, 160, 255));
    (0, 0.0)
}

fn skill_shock(g: &mut Game) -> (u32, f32) {
    let pp = g.player.pos;
    let atk = g.player.atk_power() * 1.9 * g.player.class.skill_dmg_mult();
    let mut hits: Vec<(usize, f32, bool)> = Vec::new();
    for (i, m) in g.monsters.iter().enumerate() {
        if m.state == AiState::Dead {
            continue;
        }
        let d = flat_dist(m.pos, pp);
        if d > 6.2 {
            continue;
        }
        let falloff = 1.0 - (d / 6.2) * 0.45;
        let dmg = atk * falloff * fastrand::f32().mul_add(0.3, 0.85);
        hits.push((i, dmg, true));
    }
    let (n, dmg) = apply_hits(g, hits, pp, 9.0);
    g.push_ring(pp, 0.6, 6.2, 0.42, Color::new(0.45, 0.80, 1.0, 0.85), 4.0);
    // 地面冲击波两层（外亮散 + 内暗慢）——「震波」的关键观感
    fx::shockwave(g, pp + vec3(0.0, 0.05, 0.0), Color::from_rgba(120, 200, 255, 255));
    // 冲击把碎屑向上抛（负重力 = 向上飘），与地面波形成"十字"方向
    fx::burst_g(
        g,
        pp + vec3(0.0, 1.0, 0.0),
        Color::from_rgba(190, 230, 255, 255),
        12,
        5.0,
        -4.0,
    );
    g.push_text(pp + vec3(0.0, 2.6, 0.0), "SHOCK".to_string(), Color::from_rgba(150, 210, 255, 255));
    (n, dmg)
}

// ---------------------------------------------------------------- 新技能 5..=12

/// id=5「骨刺阵」：3 波地刺，范围 5 格，**多段小伤害**（合计 1.35×）。
///
/// 为什么是"一次施放打三遍"而不是"持续 1 秒每 0.3 秒跳"：后者要再养一份计时器，
/// 而"多段"的玩法价值（连续三次结算、每次都能触发暴击/连击）用三波即时结算就能给到，
/// 且**先内后外**收缩的三层，让玩家看出"地刺是一圈圈扎上来的"。
const BONE_SPIKE_K: f32 = 1.35;
const BONE_SPIKE_R: f32 = 5.0;

fn skill_bone_spikes(g: &mut Game) -> (u32, f32) {
    let pp = g.player.pos;
    let bone = Color::from_rgba(226, 220, 198, 255);
    let mut hits = 0u32;
    let mut dmg = 0.0f32;
    for w in 0..3 {
        // 三波半径收缩：5.0 → 4.2 → 3.4（视觉上"刺从外往内收"）
        let r = BONE_SPIKE_R * (1.0 - w as f32 * 0.16);
        // 地面被骨刺顶起的冲击波 + 向上爆散（负重力 = 骨刺朝上扎）
        fx::shockwave(g, pp + vec3(0.0, 0.05, 0.0), bone);
        fx::burst_g(g, pp + vec3(0.0, 0.35, 0.0), bone, 7, 4.4, -6.0 - w as f32);
        let base = base_dmg(g, BONE_SPIKE_K / 3.0);
        let v = roll_hits(g, pp, r, base, 0.15);
        let (h, d) = apply_hits(g, v, pp, 3.0);
        hits += h;
        dmg += d;
    }
    g.push_ring(pp, 0.3, BONE_SPIKE_R, 0.34, Color::new(0.88, 0.86, 0.78, 0.85), 3.2);
    g.push_text(pp + vec3(0.0, 2.5, 0.0), "BONE SPIKE".to_string(), bone);
    crate::input::sfx(2);
    (hits, dmg)
}

/// id=9「亡者喷涌」：范围 6.5 格的大范围喷发（1.7×），双层环 + 负重力喷柱。
const GUSH_K: f32 = 1.7;
const GUSH_R: f32 = 6.5;

fn skill_necrotic_gush(g: &mut Game) -> (u32, f32) {
    let pp = g.player.pos;
    let rot = Color::from_rgba(168, 96, 226, 255);
    let (hits, dmg) = sweep(g, GUSH_R, GUSH_K, 0.4, 10.0);
    g.push_ring(pp, 0.7, GUSH_R, 0.46, Color::new(0.66, 0.40, 0.92, 0.85), 4.2);
    // 双层环：内紧亮 + 外散淡，配合"从地下涌上来"的一圈
    fx::ring2(g, pp + vec3(0.0, 0.18, 0.0), rot);
    // 负重力：亡者与骨屑往上喷（与地面环形成垂直方向）
    fx::burst_g(g, pp + vec3(0.0, 0.3, 0.0), rot, 20, 6.0, -5.5);
    g.push_text(pp + vec3(0.0, 2.7, 0.0), "NECROTIC GUSH".to_string(), rot);
    crate::input::sfx(2);
    (hits, dmg)
}

/// id=6「回旋影袭」：以玩家为轴 360° **两段命中**（合计 1.5×）+ 双层环。
///
/// 两段的划分：段 1 打整圈 4.2 格（起手扫），段 2 只打内圈 2.4 格（回旋收尾）——
/// 这样"两段"不是把同一份伤害拆成两份读两遍数字，而是真的有"外圈扫开、内圈收口"的层次。
const GYRE_K: f32 = 1.5;
const GYRE_R: f32 = 4.2;
const GYRE_R2: f32 = GYRE_R * 0.57;

fn skill_gyre(g: &mut Game) -> (u32, f32) {
    let pp = g.player.pos;
    let shade = Color::from_rgba(150, 190, 255, 255);
    let base = base_dmg(g, GYRE_K * 0.5);
    // 段 1：整圈（带边缘衰减）
    let v1 = roll_hits(g, pp, GYRE_R, base, 0.2);
    // 段 2：回旋收尾，只吃近身
    let v2 = roll_hits(g, pp, GYRE_R2, base, 0.0);
    let (h1, d1) = apply_hits(g, v1, pp, 8.0);
    let (h2, d2) = apply_hits(g, v2, pp, 6.0);
    g.push_ring(pp, 0.3, GYRE_R, 0.28, Color::new(0.62, 0.78, 1.0, 0.9), 3.4);
    g.push_ring(pp, 0.2, GYRE_R2, 0.20, Color::new(0.80, 0.90, 1.0, 0.85), 2.6);
    fx::ring2(g, pp + vec3(0.0, 0.7, 0.0), shade);
    // 旋转的"刀光"：环绕玩家撒一圈残影
    for k in 0..8 {
        let a = k as f32 / 8.0 * std::f32::consts::TAU;
        fx::trail(g, pp + vec3(a.cos() * 2.2, 0.9, a.sin() * 2.2), shade);
    }
    g.push_text(pp + vec3(0.0, 2.6, 0.0), "GYRE".to_string(), shade);
    crate::input::sfx(2);
    (h1 + h2, d1 + d2)
}

/// id=7「瞬影闪」：沿朝向位移 + 残影，路径上的怪吃 0.9×（每只只吃一次）。
///
/// 位移优先复用 `request_dash`（0.24s × 26 格/s、自带 0.30s 无敌帧）；
/// `request_dash` 被它自己的 CD 挡住时，退化成一次直接挪位（最多 3.5 格，
/// 落点不合法就原地），保证"点了技能一定动"。
const BLINK_K: f32 = 0.9;
const BLINK_RANGE: f32 = 5.2;
const BLINK_W: f32 = 1.3;

fn skill_blink(g: &mut Game) -> (u32, f32) {
    let pp = g.player.pos;
    let facing = vec3(g.player.yaw.cos(), 0.0, g.player.yaw.sin());
    let ghost = Color::from_rgba(160, 200, 255, 255);
    // 残影：沿预测路径撒 6 组 trail（粒子），观感是"拉出一条影子"
    for k in 0..6 {
        let t = k as f32 / 5.0;
        fx::trail(g, pp + facing * (BLINK_RANGE * t) + vec3(0.0, 0.5, 0.0), ghost);
    }
    // 路径伤害：把怪投影到起手那条线段上，横向 1.3 格内算命中
    let mut hits: Vec<(usize, f32, bool)> = Vec::new();
    let base = base_dmg(g, BLINK_K);
    let crit_base = g.player.crit_chance(0.18);
    for (i, m) in g.monsters.iter().enumerate() {
        if m.state == AiState::Dead {
            continue;
        }
        let rel = flat(m.pos - pp);
        let t = rel.dot(facing).clamp(0.0, BLINK_RANGE);
        let closest = pp + facing * t;
        if flat_dist(m.pos, closest) > BLINK_W + m.size * 0.4 {
            continue;
        }
        let crit = fastrand::f32() < crit_base;
        let dmg = base * fastrand::f32().mul_add(0.3, 0.85) * if crit { 1.8 } else { 1.0 };
        hits.push((i, dmg, crit));
    }
    let (n, dmg) = apply_hits(g, hits, pp, 4.0);
    // 真位移：先试冲刺（带无敌帧），被 CD 挡住就直挪 3.5 格
    if !g.request_dash() {
        let (dx, dz) = (pp.x + facing.x * 3.5, pp.z + facing.z * 3.5);
        if g.world.walkable(dx, dz) {
            let y = g.world.surface_y(dx, dz);
            g.player.pos = vec3(dx, y, dz);
            g.player.invuln_t = g.player.invuln_t.max(0.18);
        }
    }
    // 落点再来一圈（"人已经在对岸了"的读图提示）
    let np = g.player.pos;
    g.push_ring(pp, 0.25, 1.8, 0.22, Color::new(0.6, 0.8, 1.0, 0.7), 2.4);
    g.push_ring(np, 0.25, 2.2, 0.26, Color::new(0.75, 0.9, 1.0, 0.8), 2.8);
    g.push_text(np + vec3(0.0, 2.5, 0.0), "BLINK".to_string(), ghost);
    crate::input::sfx(4);
    (n, dmg)
}

/// id=11「处决突刺」：对**3 格内血量最低**的怪重击（2.2×）；
/// 目标血量已低于 30%（斩杀线）→ 直接斩杀（伤害按"必死"结算）。+ 环 + 屏抖。
const EXEC_K: f32 = 2.2;
const EXEC_R: f32 = 3.0;
/// 斩杀线：目标当前血量 / 最大血量 低于这个比例就必杀
const EXEC_LINE: f32 = 0.30;

fn skill_execute(g: &mut Game) -> (u32, f32) {
    let pp = g.player.pos;
    let red = Color::from_rgba(255, 96, 88, 255);
    // 挑"血量最低"的活怪（不是最近、不是最脆：低血 = 值得处决）
    let mut best: Option<(usize, f32, f32, Vec3)> = None; // (idx, hp, hp_max, pos)
    for (i, m) in g.monsters.iter().enumerate() {
        if m.state == AiState::Dead {
            continue;
        }
        if flat_dist(m.pos, pp) > EXEC_R + m.size * 0.4 {
            continue;
        }
        if best.map(|(_, hp, _, _)| m.hp < hp).unwrap_or(true) {
            best = Some((i, m.hp, m.hp_max, m.pos));
        }
    }
    let Some((i, hp, hp_max, mpos)) = best else {
        g.push_text(pp + vec3(0.0, 2.5, 0.0), "无可处决目标".to_string(), Color::from_rgba(190, 200, 220, 255));
        return (0, 0.0);
    };
    let lethal = hp <= hp_max * EXEC_LINE;
    let dmg = if lethal {
        // 必死：给一个远超剩余血量的值，让 `damage_monster` 走正常死亡流程
        hp + hp_max
    } else {
        base_dmg(g, EXEC_K) * fastrand::f32().mul_add(0.2, 0.9)
    };
    let base = dmg;
    let (n, d) = apply_hits(g, vec![(i, dmg, lethal)], mpos, 6.0);
    debug_assert!(n <= 1);
    // 斩杀的"这一下"要更狠：环 + 白光 + 屏抖
    g.push_ring(mpos, 0.15, EXEC_R, 0.24, Color::new(1.0, 0.4, 0.35, 0.9), 4.5);
    g.push_ring(pp, 0.3, 1.6, 0.18, Color::new(1.0, 0.75, 0.5, 0.7), 3.0);
    fx::ring(g, mpos + vec3(0.0, 0.8, 0.0), red, 18, 7.0);
    fx::trail(g, pp + vec3(0.0, 0.9, 0.0), red);
    g.flash_hit(mpos + vec3(0.0, 0.8, 0.0), red, true);
    g.hit_feel(true);
    crate::input::sfx(2);
    crate::input::vibrate(18);
    let label = if lethal { "EXECUTE!" } else { "THRUST" };
    g.push_text(mpos + vec3(0.0, 2.4, 0.0), format!("{} {:.0}", label, base), red);
    (n, d)
}

/// id=10「血刃风暴」：1.5 秒环绕伤害，每 0.25 秒一跳（6 跳，合计 2.1×）。
///
/// 跳数由 `tick_skill_fx` 推进（见该函数），每跳 `trail` 一次，让"刀在转"看得见。
const STORM_K: f32 = 2.1;
const STORM_R: f32 = 3.6;
const STORM_DUR: f32 = 1.5;
const STORM_TICK: f32 = 0.25;

fn skill_blood_storm(g: &mut Game) -> (u32, f32) {
    let pp = g.player.pos;
    let blood = Color::from_rgba(236, 72, 96, 255);
    // 每跳一份伤害（6 跳刚好 2.1×）
    g.player.skill_fx.storm_dmg = base_dmg(g, STORM_K / 6.0);
    g.player.skill_fx.storm_t = STORM_DUR;
    // 起手那一跳由本函数当场结算（下面的 `apply_hits`），所以下一次是 0.25s 后
    g.player.skill_fx.storm_tick = STORM_TICK;
    g.push_ring(pp, 0.3, STORM_R, STORM_DUR, Color::new(0.92, 0.28, 0.38, 0.75), 3.6);
    fx::ring2(g, pp + vec3(0.0, 0.6, 0.0), blood);
    g.push_text(pp + vec3(0.0, 2.6, 0.0), "BLOOD STORM".to_string(), blood);
    crate::input::sfx(2);
    // 起手当场就给第一跳（不等下一帧，手感更直接）
    let base = g.player.skill_fx.storm_dmg;
    let v = roll_hits(g, pp, STORM_R, base, 0.15);
    apply_hits(g, v, pp, 2.0)
}

/// id=8「吸血领域」：玩家为中心 4 格持续 3 秒，每秒对范围内怪造成伤害并**回血**。
///
/// 回血走"造成伤害的 35%"（并且至少有 1% 最大生命的保底），所以它对付一堆杂鱼时
/// 是奶量、对 BOSS（只有一只）时是稳定的 3% 生命 —— 不会出现"贴脸站 3 秒直接满血"。
const LEECH_K: f32 = 2.0;
const LEECH_R: f32 = 4.0;
const LEECH_DUR: f32 = 3.0;
const LEECH_TICK: f32 = 1.0;
const LEECH_HEAL: f32 = 0.35;

fn skill_leech_field(g: &mut Game) -> (u32, f32) {
    let pp = g.player.pos;
    let violet = Color::from_rgba(190, 96, 220, 255);
    // 3 跳合计 2.0×
    g.player.skill_fx.leech_dmg = base_dmg(g, LEECH_K / 3.0);
    g.player.skill_fx.leech_t = LEECH_DUR;
    // 起手那一跳当场结算，下一次 1s 后
    g.player.skill_fx.leech_tick = LEECH_TICK;
    g.push_ring(pp, 0.4, LEECH_R, LEECH_DUR, Color::new(0.72, 0.40, 0.88, 0.7), 3.4);
    fx::ring2(g, pp + vec3(0.0, 0.25, 0.0), violet);
    g.push_text(pp + vec3(0.0, 2.6, 0.0), "LEECH".to_string(), violet);
    // 起手第一跳
    let base = g.player.skill_fx.leech_dmg;
    let v = roll_hits(g, pp, LEECH_R, base, 0.0);
    let (n, d) = apply_hits(g, v, pp, 0.0);
    leech_heal(g, d);
    (n, d)
}

/// 吸血结算：把造成伤害的一部分转成生命（牧师的治疗倍率也算进来）。
fn leech_heal(g: &mut Game, dealt: f32) {
    let heal = (dealt * LEECH_HEAL * g.player.class.heal_mult()).max(g.player.hp_max_eff() * 0.01);
    let before = g.player.hp;
    g.player.hp = (g.player.hp + heal).min(g.player.hp_max_eff());
    let gained = g.player.hp - before;
    if gained > 0.5 {
        g.push_text(
            g.player.pos + vec3(0.0, 2.2, 0.0),
            format!("+{:.0} HP", gained),
            Color::from_rgba(170, 235, 160, 255),
        );
    }
}

/// id=12「亡骨仆从」：召唤 1 个**短时仆从**（8 秒）。
///
/// **实现选择：环绕玩家的自动攻击 + 计时器**，不用 `projectile`。
/// 理由：`combat::update_projectiles` 里 friendly 弹是"命中即消失 / 穿透次数用尽即消失"，
/// 想让它活 8 秒得改投射物系统本身（那是别人的文件+契约）；而"每 0.7 秒自动打最近的怪"
/// 只需要一份计时器 + 现有 `monsters`/`particles`（`fx::trail` 画环绕轨迹、`fx::burst` 画命中），
/// 完全满足"不许新增实体系统"的前提。
const SERVANT_K: f32 = 0.8;
const SERVANT_DUR: f32 = 8.0;
const SERVANT_TICK: f32 = 0.7;
const SERVANT_R: f32 = 6.0;

fn skill_bone_servant(g: &mut Game) -> (u32, f32) {
    let pp = g.player.pos;
    let bone = Color::from_rgba(222, 226, 200, 255);
    // 每击 0.8×（系数取的是**每击**，8 秒约 11 击；持续输出类不按单次施放总量算）
    g.player.skill_fx.servant_dmg = base_dmg(g, SERVANT_K);
    g.player.skill_fx.servant_t = SERVANT_DUR;
    g.player.skill_fx.servant_tick = SERVANT_TICK;
    g.push_ring(pp, 0.3, 2.4, 0.45, Color::new(0.86, 0.88, 0.78, 0.8), 3.0);
    fx::ring2(g, pp + vec3(0.0, 0.4, 0.0), bone);
    // 召唤：骨屑从脚下往上堆（负重力 = 往上长）
    fx::burst_g(g, pp + vec3(0.0, 0.2, 0.0), bone, 14, 3.6, -5.0);
    g.push_text(pp + vec3(0.0, 2.7, 0.0), "BONE SERVANT 8s".to_string(), bone);
    crate::input::sfx(5);
    // 施放当场就有一次出手（不然"召唤完 0.7 秒才动"会像没生效）
    let base = g.player.skill_fx.servant_dmg;
    servant_strike(g, base)
}

/// 仆从的一次出手：打 6 格内**最近**的活怪（没有目标就只是绕圈空转）。
fn servant_strike(g: &mut Game, base: f32) -> (u32, f32) {
    let pp = g.player.pos;
    // 视觉：环绕轨迹（不建实体，只撒粒子）——角度按游戏时间轮转，看起来在绕圈
    let a = g.time * 3.1;
    fx::trail(g, pp + vec3(a.cos() * 1.5, 1.1 + (a * 1.7).sin() * 0.2, a.sin() * 1.5),
        Color::from_rgba(215, 225, 200, 255));
    let mut best: Option<(usize, f32, Vec3)> = None;
    for (i, m) in g.monsters.iter().enumerate() {
        if m.state == AiState::Dead {
            continue;
        }
        let d = flat_dist(m.pos, pp);
        if d > SERVANT_R {
            continue;
        }
        if best.map(|(_, bd, _)| d < bd).unwrap_or(true) {
            best = Some((i, d, m.pos));
        }
    }
    let Some((i, _, mpos)) = best else {
        return (0, 0.0);
    };
    let crit = fastrand::f32() < g.player.crit_chance(0.2);
    let dmg = base * fastrand::f32().mul_add(0.3, 0.85) * if crit { 1.8 } else { 1.0 };
    let (n, d) = apply_hits(g, vec![(i, dmg, crit)], pp, 3.0);
    fx::burst(g, mpos + vec3(0.0, 0.7, 0.0), Color::from_rgba(228, 232, 210, 255), 5, 3.0);
    (n, d)
}

// ------------------------------------------------- 持续效果：每个 tick 推一次

/// 技能持续效果推进（由 `player::update` 每帧调用，**顿帧期间不推进**）。
///
/// 三份计时器各自独立：血刃风暴 1.5s/0.25s、吸血领域 3s/1s、亡骨仆从 8s/0.7s。
/// 跳数用 `while` 补（掉帧时不会少结算，但每次调用最多补 8 跳，避免一次卡顿打出成百伤害）。
pub(crate) fn tick_skill_fx(g: &mut Game, dt: f32) {
    if g.player.dead {
        g.player.skill_fx = SkillFx::default();
        return;
    }
    let pp = g.player.pos;
    let blood = Color::from_rgba(236, 72, 96, 255);
    let violet = Color::from_rgba(190, 96, 220, 255);

    // ---- 血刃风暴 ----
    let mut storm_hit = 0u32;
    if g.player.skill_fx.storm_t > 0.0 {
        let sf = &mut g.player.skill_fx;
        sf.storm_t = (sf.storm_t - dt).max(0.0);
        sf.storm_tick -= dt;
        // 持续时间归零的最后一帧不再补跳：总跳数才等于设计值（6 跳 = 2.1×）
        while sf.storm_t > 0.0 && sf.storm_tick <= 0.0 && storm_hit < 8 {
            sf.storm_tick += STORM_TICK;
            storm_hit += 1;
        }
    }
    for _ in 0..storm_hit {
        let base = g.player.skill_fx.storm_dmg;
        let v = roll_hits(g, pp, STORM_R, base, 0.15);
        apply_hits(g, v, pp, 2.0);
        // 每一跳都留一层刀光残影（"刀在转"全靠这个）
        let a = g.time * 9.0;
        fx::trail(g, pp + vec3(a.cos() * 2.4, g.player.skill_fx.storm_t * 0.8 + 0.5, a.sin() * 2.4), blood);
        fx::trail(g, pp + vec3((-a).cos() * 2.4, 0.6, (-a).sin() * 2.4), blood);
    }

    // ---- 吸血领域 ----
    let mut leech_hit = 0u32;
    if g.player.skill_fx.leech_t > 0.0 {
        let sf = &mut g.player.skill_fx;
        sf.leech_t = (sf.leech_t - dt).max(0.0);
        sf.leech_tick -= dt;
        while sf.leech_t > 0.0 && sf.leech_tick <= 0.0 && leech_hit < 4 {
            sf.leech_tick += LEECH_TICK;
            leech_hit += 1;
        }
    }
    for _ in 0..leech_hit {
        let base = g.player.skill_fx.leech_dmg;
        let v = roll_hits(g, pp, LEECH_R, base, 0.0);
        let (_, dealt) = apply_hits(g, v, pp, 0.0);
        leech_heal(g, dealt);
        fx::ring2(g, pp + vec3(0.0, 0.2, 0.0), violet);
    }

    // ---- 亡骨仆从 ----
    let mut servant_hit = 0u32;
    if g.player.skill_fx.servant_t > 0.0 {
        let sf = &mut g.player.skill_fx;
        sf.servant_t = (sf.servant_t - dt).max(0.0);
        sf.servant_tick -= dt;
        while sf.servant_t > 0.0 && sf.servant_tick <= 0.0 && servant_hit < 4 {
            sf.servant_tick += SERVANT_TICK;
            servant_hit += 1;
        }
    }
    for _ in 0..servant_hit {
        let base = g.player.skill_fx.servant_dmg;
        servant_strike(g, base);
    }
}

/// 技能冷却（**按技能 id**，不是按槽位）：基数按 id 取，折扣与老逻辑一致。
pub(crate) fn cd_len_for_id(id: u8, p: &Player) -> f32 {
    skill_cd_base(id)
        * (1.0 - p.cd_bonus).max(0.35)
        * (1.0 - p.gear_affixes().cd).max(0.55)
}

// ---------------------------------------------------------- `XSJ_SKILL_TEST` 探针

/// `XSJ_SKILL_TEST=1`：每 60 帧一行，报告最近一次施放
/// `[skill] id=5 name=骨刺阵 hits=3 dmg=42 cd=0.0 mp=88`
#[cfg(not(target_arch = "wasm32"))]
mod skill_probe {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::OnceLock;

    fn on() -> bool {
        static ON: OnceLock<bool> = OnceLock::new();
        *ON.get_or_init(|| std::env::var("XSJ_SKILL_TEST").is_ok())
    }

    static FRAMES: AtomicU32 = AtomicU32::new(0);
    static ID: AtomicU32 = AtomicU32::new(0);
    static HITS: AtomicU32 = AtomicU32::new(0);
    static DMG: AtomicU32 = AtomicU32::new(0); // f32 bits
    static CD: AtomicU32 = AtomicU32::new(0); // f32 bits
    static MP: AtomicU32 = AtomicU32::new(0); // f32 bits

    /// 记录一次施放（`try_cast` 成功扣蓝后调用）。
    pub fn note(id: u8, hits: u32, dmg: f32, cd: f32, mp: f32) {
        if !on() {
            return;
        }
        ID.store(id as u32, Ordering::Relaxed);
        HITS.store(hits, Ordering::Relaxed);
        DMG.store(dmg.to_bits(), Ordering::Relaxed);
        CD.store(cd.to_bits(), Ordering::Relaxed);
        MP.store(mp.to_bits(), Ordering::Relaxed);
    }

    /// 帧计数 → 每 60 帧打一行（由 `player::update` 调）。
    pub fn tick() {
        if !on() {
            return;
        }
        let n = FRAMES.fetch_add(1, Ordering::Relaxed) + 1;
        if n % 60 != 0 {
            return;
        }
        let id = ID.load(Ordering::Relaxed) as u8;
        let name = skills::def(id).map(|d| d.name).unwrap_or("?");
        println!(
            "[skill] id={} name={} hits={} dmg={:.0} cd={:.1} mp={:.0}",
            id,
            name,
            HITS.load(Ordering::Relaxed),
            f32::from_bits(DMG.load(Ordering::Relaxed)),
            f32::from_bits(CD.load(Ordering::Relaxed)),
            f32::from_bits(MP.load(Ordering::Relaxed)),
        );
    }
}

/// wasm 侧没有探针（`XSJ_*` 开关只许 native 存在，`probe_gate` 会红）。
#[cfg(target_arch = "wasm32")]
mod skill_probe {
    pub fn note(_id: u8, _hits: u32, _dmg: f32, _cd: f32, _mp: f32) {}
    pub fn tick() {}
}

pub fn respawn(g: &mut Game) {
    // ---- 祭坛（Shrine）：先问村里有没有"复活额度" ----
    // 有额度 → **本局继续**：不结束这一局、不重置段进度/用时/BOSS 状态，原地满血起来，
    // 给 2.5s 无敌帧（否则刚起来就被同一只怪再打死，额度等于白送）。
    // 没额度 → 走原来的「回村口 + 本局结束 + 重开一局」。
    if g.consume_revive() {
        let left = g.revives_left();
        {
            let p = &mut g.player;
            p.vel = Vec3::ZERO;
            p.dead = false;
            p.hp = p.hp_max_eff();
            p.mp = p.mp_max_eff();
            p.respawn_t = 0.0;
            p.hurt = 0.0;
            p.combo = 0;
            // 持续性技能效果在死亡时已经清过，这里再保险一次（复活不该带回半个领域）
            p.skill_fx = SkillFx::default();
            p.invuln_t = p.invuln_t.max(REVIVE_INVULN_T);
        }
        g.log(format!("祭坛之力：原地复活（本局还剩 {} 次）", left));
        g.show_banner("祭坛之力", format!("原地复活 · 本局还剩 {} 次", left));
        return;
    }
    let sp = g.world.spawn_point();
    let y = g.world.surface_y(sp.x, sp.z);
    let p = &mut g.player;
    p.pos = vec3(sp.x, y, sp.z);
    p.vel = Vec3::ZERO;
    p.dead = false;
    p.hp = p.hp_max_eff();
    p.mp = p.mp_max_eff();
    p.respawn_t = 0.0;
    p.hurt = 0.0;
    p.combo = 0;
    p.skill_fx = SkillFx::default();
    g.log("你在村庄苏醒了");
    // 死了 = 本局结束，回村口重开一局（run 是会话内状态，不进存档）。
    // C8：必须走 `end_run_with(Death)` —— 结算快照留在 `Game::last_run_end` 上，
    // 否则下面同行 `start_run()` 立刻把 `phase` 抹回 `Seg(1)`，UI 永远看不到 `Cleared`，
    // 死亡局的结算面板就不弹（旧行为的病根）。
    g.end_run_with(crate::game::run::RunEndReason::Death);
    g.start_run();
}

// ------------------------------------------------------------------ 技能单测（D 批）
//
// 本批**不动 UI**（换装面板是 F 批），所以"8 个新技能真的能放"这件事完全靠这里钉住：
// 每条测试都走真实入口 `try_cast(槽位)`（先 `equipped` 换成新技能），而不是直接调
// 实现函数 —— 否则"装上了放不出来"这种错就测不到。
#[cfg(test)]
mod skill_tests {
    use super::*;

    /// 解锁 + 把某技能装到它自己的槽，返回键位（1..=4）。
    fn equip_id(g: &mut Game, id: u8) -> u8 {
        let d = skills::def(id).expect("技能必须存在于 SKILLS 表");
        let slot = d.slot;
        g.skills.unlocked_mask |= 1u16 << (id - 1);
        assert!(g.skills.equip(slot, id), "id={id} 必须能装进它自己的槽");
        (slot.index() + 1) as u8
    }

    /// 上装备 + 蓝/冷却清满，然后**走真实入口**放一次。
    fn cast(g: &mut Game, id: u8) {
        let slot = equip_id(g, id);
        g.player.mp = 999.0;
        g.player.hp = g.player.hp_max;
        g.player.skill_cd = 0.0;
        g.player.skill_cds = [0.0; 4];
        g.player.dash_cd = 0.0;
        g.player.dash_t = 0.0;
        try_cast(g, slot);
    }

    /// 在玩家周围放一只指定血量的怪（用 `make_for_test`，不吃世界生成的随机）。
    fn mob_at(g: &mut Game, off: Vec3, kind: MonsterKind, hp: Option<f32>) -> usize {
        let id = g.next_id;
        g.next_id += 1;
        let mut m = monster::make_for_test(kind, g.player.pos + off, id);
        if let Some(hp) = hp {
            m.hp = hp;
        }
        g.monsters.push(m);
        g.monsters.len() - 1
    }

    fn hurt(g: &Game, i: usize) -> bool {
        let m = &g.monsters[i];
        m.state == AiState::Dead || m.hp < m.hp_max
    }

    fn fresh() -> Game {
        Game::new(0x5EED_D00D)
    }

    /// 12 个 id 全部能分发：每个都"扣了蓝 + 进了 CD"。
    /// `SKILL_IMPL` 的长度绑在 `skills::SKILLS.len()` 上，所以"新增技能漏实现"是编译错误；
    /// 这里再补一道**行为**闸门：真的装备上放出去，蓝和 CD 都动了。
    #[test]
    fn skill_dispatch_is_exhaustive() {
        // 表里必须 1..=12 各一条，且与 `SKILLS` 的 id 集合完全一致
        let mut ids: Vec<u8> = SKILL_IMPL.iter().map(|(id, _)| *id).collect();
        ids.sort_unstable();
        assert_eq!(ids, (1..=12).collect::<Vec<u8>>(), "SKILL_IMPL 必须覆盖 1..=12");
        assert_eq!(
            SKILL_IMPL.len(),
            skills::SKILLS.len(),
            "接线表条数必须等于技能总数（漏实现 = 编译期就红）"
        );

        for id in 1..=12u8 {
            let mut g = fresh();
            let slot = equip_id(&mut g, id);
            g.player.mp = 999.0;
            g.player.skill_cd = 0.0;
            g.player.skill_cds = [0.0; 4];
            let mp0 = g.player.mp;
            // 走 UI/按键的同一条入口（`skill_req` 也最终落到这个函数）
            try_cast(&mut g, slot);
            assert!(g.player.mp < mp0, "id={id} 必须扣蓝（MP {} → {}）", mp0, g.player.mp);
            let cd = match slot {
                1 => g.player.skill_cd,
                2 => g.player.skill_cds[0],
                3 => g.player.skill_cds[1],
                _ => g.player.skill_cds[2],
            };
            assert!(cd > 0.0, "id={id} 必须写入冷却");
            assert!(
                (cd - g.skill_cd_len_for_id(id)).abs() < 1e-4,
                "id={id} 的冷却必须按 id 取（期望 {}，实际 {cd}）",
                g.skill_cd_len_for_id(id)
            );
        }
    }

    /// 老四个技能的冷却基数必须与 `stats::SKILL_CDS` 一致（手感不能因为按 id 取就漂）
    #[test]
    fn legacy_cooldowns_match_stats_table() {
        let mut g = fresh();
        let cls = g.player.class;
        for (slot, id) in [(1usize, 1u8), (2, 2), (3, 3), (4, 4)] {
            assert!(
                (skill_cd_base(id) - stats::skill_cd_for(slot, cls)).abs() < 1e-4,
                "id={id} 的冷却基数必须等于 stats::skill_cd_for({slot})"
            );
        }
        // 新技能各不相同的 CD（按 id 而不是按槽）
        assert!((skill_cd_base(8) - skill_cd_base(4)).abs() > 1.0, "吸血领域必须比治疗长");
        assert!(skill_cd_base(12) > skill_cd_base(11), "亡骨仆从的 CD 应最长");
        g.player.skill_cds = [0.0; 4];
        assert_eq!(g.equipped_id_at(1), 1, "默认槽 1 = 震波");
        assert_eq!(g.equipped_id_at(4), 4, "默认槽 4 = 治疗");
    }

    /// 骨刺阵：范围 5 格内多段掉血，范围外一滴都不掉。
    #[test]
    fn bone_spike_hits_within_range() {
        let mut g = fresh();
        let near = mob_at(&mut g, vec3(2.0, 0.0, 0.0), MonsterKind::Golem, None);
        let far = mob_at(&mut g, vec3(11.0, 0.0, 0.0), MonsterKind::Golem, None);
        let (hp_near, hp_far) = (g.monsters[near].hp, g.monsters[far].hp);
        cast(&mut g, 5);
        assert!(hurt(&g, near), "骨刺阵必须打到 2 格内的怪");
        assert!(
            g.monsters[near].hp < hp_near - 5.0,
            "必须是多段小伤害（掉了 {} 点）",
            hp_near - g.monsters[near].hp
        );
        assert_eq!(g.monsters[far].hp, hp_far, "5 格外的怪不该被骨刺阵打到");
    }

    /// 亡者喷涌：6.5 格范围 + 真的用了 `shockwave`/`ring2`/`burst_g` 积木（看粒子数）。
    #[test]
    fn necrotic_gush_uses_effect_blocks() {
        let mut g = fresh();
        let near = mob_at(&mut g, vec3(0.0, 0.0, 5.5), MonsterKind::Golem, None);
        let p0 = g.particles.len();
        cast(&mut g, 9);
        assert!(hurt(&g, near), "6.5 格内的怪必须吃到亡者喷涌");
        // ring2 = 12 + 14 粒子，burst_g = 20，至少 40
        assert!(
            g.particles.len() >= p0 + 40,
            "亡者喷涌必须用上 ring2 + burst_g（粒子 {} → {}）",
            p0,
            g.particles.len()
        );
        // 负重力：至少有一颗粒子在往上飞（vel.y > 0）
        assert!(
            g.particles.iter().any(|p| p.vel.y > 0.5),
            "负重力的喷柱必须把粒子往上抛"
        );
    }

    /// 回旋影袭：360° —— 正面和背后的怪**都**要吃到，且是两段（各自掉 2 次血）。
    #[test]
    fn gyre_hits_all_around() {
        let mut g = fresh();
        let front = mob_at(&mut g, vec3(1.6, 0.0, 0.0), MonsterKind::Golem, None);
        let back = mob_at(&mut g, vec3(-1.6, 0.0, 0.0), MonsterKind::Golem, None);
        cast(&mut g, 6);
        assert!(hurt(&g, front), "回旋影袭是 360°，正面的怪必须被打到");
        assert!(hurt(&g, back), "回旋影袭是 360°，背后的怪必须被打到");
        // 合计 1.5×（两段各 0.75×）：一只 30 血的傀儡应该掉了 10 点以上
        let lost = 30.0 - g.monsters[front].hp;
        assert!(lost > 8.0, "两段命中的总伤害太低（只掉了 {lost}）");
    }

    /// 血刃风暴：持续 1.5 秒、每 0.25 秒一跳 —— 时间推移必须连续掉血。
    #[test]
    fn blood_storm_ticks_over_time() {
        let mut g = fresh();
        // BOSS 血厚（480），保证 6 跳之内不会被打死，能数出跳数
        let i = mob_at(&mut g, vec3(1.5, 0.0, 0.0), MonsterKind::Boss, None);
        cast(&mut g, 10);
        assert!(g.player.skill_fx.storm_t > 0.0, "血刃风暴必须挂上持续计时");
        let mut ticks = 0;
        let mut last = g.monsters[i].hp;
        for _ in 0..30 {
            tick_skill_fx(&mut g, 0.08); // 2.4s 足够覆盖 1.5s
            let hp = g.monsters[i].hp;
            if hp < last {
                ticks += 1;
                last = hp;
            }
        }
        assert!(ticks >= 4, "1.5s / 0.25s 应该打出多跳，实际只有 {ticks} 跳");
        assert_eq!(g.player.skill_fx.storm_t, 0.0, "1.5s 后领域必须收掉");
        assert!(hurt(&g, i), "血刃风暴必须造成伤害");
    }

    /// 瞬影闪：真的位移（冲刺） + 留下残影 + 路径上的怪吃伤害。
    #[test]
    fn blink_teleports_and_leaves_trail() {
        let mut g = fresh();
        g.player.yaw = 0.0; // 朝向 +X
        let i = mob_at(&mut g, vec3(2.5, 0.0, 0.0), MonsterKind::Golem, None);
        let p0 = g.particles.len();
        cast(&mut g, 7);
        assert!(
            g.player.dash_t > 0.0 || g.player.invuln_t > 0.0,
            "瞬影闪必须真的把人挪出去（冲刺/直挪二选一）"
        );
        assert!(g.particles.len() >= p0 + 10, "瞬影闪必须留残影（trail）");
        assert!(hurt(&g, i), "路径上的怪必须被穿过时打中");
    }

    /// 处决突刺：血量最低且在 3 格内的目标 —— 血量低于斩杀线时**直接秒**。
    #[test]
    fn execute_kills_low_hp_target() {
        let mut g = fresh();
        // 3 格内：低血（10% 血）的傀儡 → 必杀
        let weak = mob_at(&mut g, vec3(2.0, 0.0, 0.0), MonsterKind::Golem, Some(3.0));
        // 3 格内但满血的：不该被选中（它血量更高），因此不掉血
        let full = mob_at(&mut g, vec3(0.0, 0.0, 2.5), MonsterKind::Golem, Some(30.0));
        // 范围外的低血怪：不能被处决
        let far = mob_at(&mut g, vec3(9.0, 0.0, 0.0), MonsterKind::Golem, Some(3.0));
        cast(&mut g, 11);
        assert_eq!(g.monsters[weak].state, AiState::Dead, "斩杀线以下必须直接秒");
        assert_eq!(g.monsters[full].hp, 30.0, "满血目标不该被顺手带走");
        assert_eq!(g.monsters[far].hp, 3.0, "3 格外的怪不能被处决");
        assert!(g.shake_k() > 0.0, "处决必须有屏抖");
    }

    /// 吸血领域：4 格内持续伤害 + 玩家回血。
    #[test]
    fn leech_heals_player() {
        let mut g = fresh();
        let i = mob_at(&mut g, vec3(2.0, 0.0, 0.0), MonsterKind::Boss, None);
        g.player.hp = g.player.hp_max * 0.4;
        let hp0 = g.player.hp;
        cast(&mut g, 8);
        assert!(hurt(&g, i), "吸血领域必须对范围内的怪造成伤害");
        assert!(g.player.hp > hp0, "吸血领域必须回血（{} → {}）", hp0, g.player.hp);
        assert!(g.player.skill_fx.leech_t > 0.0, "领域要挂 3 秒");
        // 领域 3 秒后收掉
        for _ in 0..40 {
            tick_skill_fx(&mut g, 0.1);
        }
        assert_eq!(g.player.skill_fx.leech_t, 0.0, "3 秒后领域必须收掉");
        assert!(g.player.hp <= g.player.hp_max, "回血不能超过上限");
    }

    /// 亡骨仆从：**用现有机制**（计时器 + 现有 monsters/particles），不新增实体、不靠投射物。
    #[test]
    fn bone_servant_uses_existing_mechanism() {
        let mut g = fresh();
        let i = mob_at(&mut g, vec3(2.0, 0.0, 0.0), MonsterKind::Boss, None);
        let (mobs0, proj0) = (g.monsters.len(), g.projectiles.len());
        cast(&mut g, 12);
        assert_eq!(g.monsters.len(), mobs0, "不许新增怪物/实体（仆从不是实体）");
        assert_eq!(g.projectiles.len(), proj0, "仆从不走投射物（那套是命中即消失）");
        assert!(g.player.skill_fx.servant_t > 8.0 - 0.1, "仆从要活 8 秒");
        assert!(hurt(&g, i), "召唤当场就应该出手一次");
        // 0.7 秒后再打一次
        let hp1 = g.monsters[i].hp;
        for _ in 0..12 {
            tick_skill_fx(&mut g, 0.06);
        }
        assert!(g.monsters[i].hp < hp1, "仆从每 0.7 秒必须自动出手");
        // 8 秒后收掉
        for _ in 0..140 {
            tick_skill_fx(&mut g, 0.06);
        }
        assert_eq!(g.player.skill_fx.servant_t, 0.0, "8 秒后仆从必须消失");
    }

    /// 换装后 HUD 的读数（冷却分母 / 蓝耗）必须跟着槽里那个**技能**走。
    #[test]
    fn hud_reads_follow_equipped_id() {
        let mut g = fresh();
        let cost_before = g.skill_cost_at(4);
        equip_id(&mut g, 8); // 槽 4 换成吸血领域
        assert_eq!(g.equipped_id_at(4), 8);
        assert!(
            g.skill_cost_at(4) > cost_before,
            "吸血领域比治疗贵（{} vs {}）",
            g.skill_cost_at(4),
            cost_before
        );
        assert!(
            (g.skill_cd_frac_at(4) - 0.0).abs() < 1e-6,
            "没在 CD 时比例必须是 0"
        );
        g.player.skill_cds[2] = g.skill_cd_len_for_id(8) * 0.5;
        assert!(
            (g.skill_cd_frac_at(4) - 0.5).abs() < 0.02,
            "CD 比例要用**该技能**的冷却做分母，实际 {}",
            g.skill_cd_frac_at(4)
        );
    }
}
