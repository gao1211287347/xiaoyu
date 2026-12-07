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
    g.player.mp = (g.player.mp + 3.2 * dt).min(g.player.mp_max);
    if g.player.hp > 0.0 {
        // 牧师自带回血（×2.5）
        let regen = 0.9 * g.player.class.regen_mult();
        g.player.hp = (g.player.hp + regen * dt).min(g.player.hp_max);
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
    let heal = (g.player.hp_max * 0.02 * cls.heal_mult()).max(0.5);
    g.player.hp = (g.player.hp + heal).min(g.player.hp_max);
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

fn try_cast(g: &mut Game, slot: u8) {
    let i = slot.clamp(1, 4) as usize;
    let cls = g.player.class;
    // 蓝耗/冷却都按职业走：战士更耗蓝，法师冷却更短
    let cost = skill_cost_for(i, cls);
    let cd = g.player.skill_cd_len(i);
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
    match slot {
        1 => {
            g.player.skill_cd = cd;
            skill_shock(g);
        }
        2 => {
            g.player.skill_cds[0] = cd;
            skill_whirl(g);
        }
        3 => {
            g.player.skill_cds[1] = cd;
            skill_dash(g);
        }
        _ => {
            g.player.skill_cds[2] = cd;
            skill_heal(g);
        }
    }
}

/// 2 格：旋风斩 —— 近身连续切割 + 强击退
fn skill_whirl(g: &mut Game) {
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
    for (i, dmg, crit) in hits {
        combat::damage_monster(g, i, dmg, crit, pp);
        if let Some(m) = g.monsters.get_mut(i) {
            let dir = flat(m.pos - pp).normalize_or_zero();
            m.vel += dir * 12.0;
        }
    }
    g.push_ring(pp, 0.4, 4.0, 0.30, Color::new(1.0, 0.94, 0.78, 0.9), 3.0);
    fx::ring(g, pp + vec3(0.0, 0.6, 0.0), Color::from_rgba(240, 226, 190, 255), 22, 8.0);
    g.push_text(pp + vec3(0.0, 2.6, 0.0), "WHIRL".to_string(), Color::from_rgba(250, 232, 190, 255));
}

/// 3 格：冲刺 —— 0.24s 高速位移 + 0.30s 无敌帧（CD 3s，见 `DASH_CD`）。
///
/// 改成"持续位移"而不是瞬移：0.24s × 26 格/s ≈ 6 格，途中能吃伤害豁免，
/// 手感上更像"翻滚躲一下再反打"，而不是传送到位。
fn skill_dash(g: &mut Game) {
    if !g.request_dash() {
        // 冷却中：仍然消耗蓝/进 CD 太亏，直接提示并返回（由 try_cast 的 CD 闸门兜住）
        g.push_text(
            g.player.pos + vec3(0.0, 2.4, 0.0),
            "冲刺冷却中".to_string(),
            Color::from_rgba(190, 200, 220, 255),
        );
        return;
    }
    // 技能特效（C 批）：位移留残影 —— 冲刺的"速度感"主要靠这一层
    fx::trail(g, g.player.pos + vec3(0.0, 0.6, 0.0), Color::from_rgba(150, 210, 255, 255));
    g.push_text(
        g.player.pos + vec3(0.0, 2.4, 0.0),
        "DASH".to_string(),
        Color::from_rgba(180, 220, 255, 255),
    );
}

/// 4 格：治疗 —— 回复 40% 最大生命
fn skill_heal(g: &mut Game) {
    // 牧师治疗 ×1.8
    let amount = g.player.hp_max * 0.4 * g.player.class.heal_mult();
    g.player.hp = (g.player.hp + amount).min(g.player.hp_max);
    let pp = g.player.pos;
    g.push_ring(pp, 0.3, 2.6, 0.5, Color::new(0.5, 1.0, 0.6, 0.8), 3.0);
    // 双层环：内圈紧亮 + 外圈散淡（治疗要"从身上散开"的感觉）
    fx::ring2(g, pp + vec3(0.0, 0.3, 0.0), Color::from_rgba(120, 220, 140, 255));
    g.push_text(pp + vec3(0.0, 2.6, 0.0), format!("+{:.0} HP", amount), Color::from_rgba(140, 235, 160, 255));
}

fn skill_shock(g: &mut Game) {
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
    for (i, dmg, crit) in hits {
        combat::damage_monster(g, i, dmg, crit, pp);
        if let Some(m) = g.monsters.get_mut(i) {
            let dir = flat(m.pos - pp).normalize_or_zero();
            m.vel += dir * 9.0;
        }
    }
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
            p.hp = p.hp_max;
            p.mp = p.mp_max;
            p.respawn_t = 0.0;
            p.hurt = 0.0;
            p.combo = 0;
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
    p.hp = p.hp_max;
    p.mp = p.mp_max;
    p.respawn_t = 0.0;
    p.hurt = 0.0;
    p.combo = 0;
    g.log("你在村庄苏醒了");
    // 死了 = 本局结束，回村口重开一局（run 是会话内状态，不进存档）。
    // C8：必须走 `end_run_with(Death)` —— 结算快照留在 `Game::last_run_end` 上，
    // 否则下面同行 `start_run()` 立刻把 `phase` 抹回 `Seg(1)`，UI 永远看不到 `Cleared`，
    // 死亡局的结算面板就不弹（旧行为的病根）。
    g.end_run_with(crate::game::run::RunEndReason::Death);
    g.start_run();
}
