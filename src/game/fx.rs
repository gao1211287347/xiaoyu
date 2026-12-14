//! 视觉特效：粒子、冲击环、飘字与日志的生命周期管理。
//! 全部带上限（粒子 300 / 飘字 64），靠 `retain` 清理，绝不无限增长。


use super::*;
use super::batch::Batch;

#[derive(Clone, Copy, Debug)]
pub struct Particle {
    pub pos: Vec3,
    pub vel: Vec3,
    pub life: f32,
    pub max: f32,
    pub size: f32,
    pub color: Color,
    pub grav: f32,
}

/// **技能屏闪强度**（0..=1）：取"最近 0.25 秒内放过的技能数 × 0.5，上限 1"，
/// 连放两个技能不会闪成白屏。
///
/// 现状：**只有单测在用，运行时还没接线**（2026-12-14 代码体检发现）。
/// 要么下一批把它并进 gfx 的 `u_glow`，要么连同测试一起删掉 —— 已记在 `docs/AUDIT.md`。
#[cfg_attr(not(test), allow(dead_code))]
pub fn glow_boost_from_shots(recent_shots: u32) -> f32 {
    (recent_shots as f32 * 0.5).clamp(0.0, 1.0)
}

pub fn update(g: &mut Game, dt: f32) {
    for p in g.particles.iter_mut() {
        p.life -= dt;
        p.pos += p.vel * dt;
        p.vel.y -= p.grav * dt;
        // 简单地面吸附，避免粒子沉到地下
        if p.pos.y < -2.0 {
            p.life = 0.0;
        }
    }
    g.particles.retain(|p| p.life > 0.0);

    for t in g.texts.iter_mut() {
        t.life -= dt;
        t.pos.y += dt * 1.6;
    }
    g.texts.retain(|t| t.life > 0.0);

    for (_, life) in g.log.iter_mut() {
        *life -= dt;
    }
    g.log.retain(|(_, l)| *l > 0.0);
}

fn push(g: &mut Game, p: Particle) {
    if g.particles.len() >= 300 {
        g.particles.remove(0);
    }
    g.particles.push(p);
}

/// 受击/击杀爆散
pub fn burst(g: &mut Game, pos: Vec3, color: Color, n: usize, speed: f32) {
    for _ in 0..n {
        let a = rnd(0.0, std::f32::consts::TAU);
        let e = rnd(-0.3, 1.0);
        let s = speed * rnd(0.5, 1.2);
        push(
            g,
            Particle {
                pos: pos + vec3(rnd(-0.2, 0.2), rnd(0.0, 0.6), rnd(-0.2, 0.2)),
                vel: vec3(a.cos() * s, e * s * 0.8, a.sin() * s),
                life: rnd(0.25, 0.6),
                max: 0.6,
                size: rnd(0.06, 0.16),
                color,
                grav: 12.0,
            },
        );
    }
}

/// 水平冲击环（升级 / 技能）
pub fn ring(g: &mut Game, pos: Vec3, color: Color, n: usize, speed: f32) {
    for i in 0..n {
        let a = (i as f32 / n.max(1) as f32) * std::f32::consts::TAU;
        push(
            g,
            Particle {
                pos: pos + vec3(a.cos() * 0.4, 0.1, a.sin() * 0.4),
                vel: vec3(a.cos() * speed, rnd(0.4, 1.6), a.sin() * speed),
                life: rnd(0.3, 0.55),
                max: 0.55,
                size: rnd(0.08, 0.18),
                color,
                grav: 4.0,
            },
        );
    }
}

/// 落地/踩踏的小尘
pub fn dust(g: &mut Game, pos: Vec3, color: Color) {
    for _ in 0..4 {
        let a = rnd(0.0, std::f32::consts::TAU);
        push(
            g,
            Particle {
                pos: pos + vec3(rnd(-0.2, 0.2), 0.05, rnd(-0.2, 0.2)),
                vel: vec3(a.cos() * 1.2, rnd(0.3, 0.9), a.sin() * 1.2),
                life: rnd(0.2, 0.4),
                max: 0.4,
                size: rnd(0.05, 0.1),
                color,
                grav: 6.0,
            },
        );
    }
}

/// 把粒子并入合批器（3D 小方块，整帧一次 draw call）
pub fn add(g: &Game, b: &mut Batch) {
    for p in g.particles.iter() {
        let k = (p.life / p.max).clamp(0.0, 1.0);
        let s = p.size * (0.4 + 0.6 * k);
        let col = Color::new(p.color.r, p.color.g, p.color.b, k);
        b.cube(p.pos, vec3(s, s, s), col);
    }
}

// ---------------------------------------------------------------- 技能特效积木（C 批）
//
// 全部**只推粒子**、不碰渲染：现有的粒子渲染（`render2d` 里那段 square+alpha）
// 已经能表达"残影/冲击波/双层环"，所以这一批**零 `render2d` 改动、零新纹理**。
// 每个积木都有明确的上限（复用 `push` 的 300 上限），不会因为连放技能而爆。

/// **残影**（位移技能）：留 1~2 颗"几乎不动、很快消失"的小方块。
///
/// 为什么用粒子而不是新写一套 trail 缓冲：残影要跟实体位置绑定、寿命极短
/// （0.18s），粒子系统本来就是干这个的；新写一套等于再造一份生命周期管理。
pub fn trail(g: &mut Game, pos: Vec3, color: Color) {
    for i in 0..2 {
        let k = if i == 0 { 1.0 } else { 0.6 };
        push(
            g,
            Particle {
                // 轻微抖动，避免残影完全重叠成一个点
                pos: pos + vec3(rnd(-0.08, 0.08), rnd(0.0, 0.35), rnd(-0.08, 0.08)),
                vel: vec3(0.0, 0.15, 0.0),
                life: rnd(0.12, 0.18),
                max: 0.18,
                size: 0.10 * k,
                color: Color::new(color.r, color.g, color.b, color.a * 0.55 * k),
                grav: 0.0,
            },
        );
    }
}

/// **地面冲击波**：两层 —— 外层快速淡出的大圈 + 内层慢而暗的实心扩散。
///
/// 两层是"像冲击波"和"像一圈粒子"的区别：只有外层时看着像放烟花，
/// 内层那圈慢的暗色把"地面被推开"这件事讲出来。
pub fn shockwave(g: &mut Game, pos: Vec3, color: Color) {
    let n_out = 10;
    for i in 0..n_out {
        let a = (i as f32 / n_out as f32) * std::f32::consts::TAU;
        push(
            g,
            Particle {
                pos: pos + vec3(a.cos() * 0.35, 0.1, a.sin() * 0.35),
                vel: vec3(a.cos() * 5.2, 0.3, a.sin() * 5.2),
                life: rnd(0.22, 0.34),
                max: 0.34,
                size: rnd(0.09, 0.16),
                color,
                grav: 0.0,
            },
        );
    }
    let n_in = 6;
    for i in 0..n_in {
        let a = (i as f32 / n_in as f32) * std::f32::consts::TAU + 0.3;
        push(
            g,
            Particle {
                pos: pos + vec3(a.cos() * 0.2, 0.06, a.sin() * 0.2),
                vel: vec3(a.cos() * 2.1, 0.15, a.sin() * 2.1),
                life: rnd(0.38, 0.5),
                max: 0.5,
                size: rnd(0.14, 0.22),
                // 内层压暗：同色但透明度只有外层的一半，看起来像"被推起的地面"
                color: Color::new(color.r * 0.55, color.g * 0.55, color.b * 0.6, color.a * 0.5),
                grav: 0.0,
            },
        );
    }
}

/// **双层环**（`ring` 的增强版）：内圈紧且亮、外圈散且淡。旧 `ring` 一个字没改。
pub fn ring2(g: &mut Game, pos: Vec3, color: Color) {
    ring(g, pos, color, 12, 3.4);
    for i in 0..14 {
        let a = (i as f32 / 14.0) * std::f32::consts::TAU;
        push(
            g,
            Particle {
                pos: pos + vec3(a.cos() * 0.6, 0.12, a.sin() * 0.6),
                vel: vec3(a.cos() * 6.0, 0.5, a.sin() * 6.0),
                life: rnd(0.3, 0.45),
                max: 0.45,
                size: rnd(0.06, 0.12),
                color: Color::new(color.r, color.g, color.b, color.a * 0.45),
                grav: 1.5,
            },
        );
    }
}

/// **带重力的爆散**（骨刺朝上、亡者朝下）：`burst` 的重力是写死 12 的，这里可传。
pub fn burst_g(g: &mut Game, pos: Vec3, color: Color, n: usize, speed: f32, grav: f32) {
    for _ in 0..n {
        let a = rnd(0.0, std::f32::consts::TAU);
        let e = rnd(-0.3, 1.0);
        let s = speed * rnd(0.5, 1.2);
        push(
            g,
            Particle {
                pos: pos + vec3(rnd(-0.2, 0.2), rnd(0.0, 0.6), rnd(-0.2, 0.2)),
                vel: vec3(a.cos() * s, e * s * 0.8, a.sin() * s),
                life: rnd(0.25, 0.6),
                max: 0.6,
                size: rnd(0.06, 0.16),
                color,
                grav,
            },
        );
    }
}


#[cfg(test)]
mod fx_vfx_tests {
    use super::*;

    fn game() -> Game {
        Game::new(0x5EED_F00D)
    }

    #[test]
    fn trail_is_short_lived_and_slow() {
        let mut g = game();
        g.particles.clear();
        trail(&mut g, vec3(0.0, 0.0, 0.0), Color::new(1.0, 1.0, 1.0, 1.0));
        assert_eq!(g.particles.len(), 2, "一次残影 = 2 颗");
        for p in g.particles.iter() {
            assert!(p.max <= 0.2, "残影必须极短命（≤0.2s），实得 {}", p.max);
            assert!(flat(p.vel).length() < 1.0, "残影几乎不动");
        }
    }

    #[test]
    fn shockwave_has_two_layers_with_darker_inner() {
        let mut g = game();
        g.particles.clear();
        shockwave(&mut g, vec3(0.0, 0.0, 0.0), Color::new(1.0, 0.9, 0.6, 1.0));
        assert_eq!(g.particles.len(), 16, "10 外层 + 6 内层");
        // 内层（后 6 颗）必须比外层暗
        let out_r = g.particles[0].color.r;
        let in_r = g.particles[10].color.r;
        assert!(in_r < out_r, "内层必须压暗：外层 {} 内层 {}", out_r, in_r);
        // 内层更慢
        assert!(
            flat(g.particles[10].vel).length() < flat(g.particles[0].vel).length(),
            "内层必须比外层慢"
        );
    }

    #[test]
    fn ring2_is_two_layers_and_keeps_old_behavior() {
        let mut g = game();
        g.particles.clear();
        ring2(&mut g, vec3(0.0, 0.0, 0.0), Color::new(0.6, 0.8, 1.0, 1.0));
        assert_eq!(g.particles.len(), 26, "内 12 + 外 14");
        // 旧 ring 单独用还是 12 颗（没被改坏）
        let mut g2 = game();
        g2.particles.clear();
        ring(&mut g2, vec3(0.0, 0.0, 0.0), Color::new(0.6, 0.8, 1.0, 1.0), 12, 3.4);
        assert_eq!(g2.particles.len(), 12, "旧 ring 行为不变");
    }

    #[test]
    fn burst_g_uses_given_gravity() {
        let mut g = game();
        g.particles.clear();
        burst_g(&mut g, vec3(0.0, 0.0, 0.0), Color::new(1.0, 1.0, 1.0, 1.0), 8, 4.0, -6.0);
        assert_eq!(g.particles.len(), 8);
        for p in g.particles.iter() {
            assert_eq!(p.grav, -6.0, "骨刺要向上飘 → 重力必须取传入值（负数）");
        }
    }

    #[test]
    fn glow_boost_has_ceiling() {
        assert_eq!(glow_boost_from_shots(0), 0.0);
        assert_eq!(glow_boost_from_shots(1), 0.5);
        assert_eq!(glow_boost_from_shots(2), 1.0);
        assert_eq!(glow_boost_from_shots(99), 1.0, "连放技能不许超过 1.0（防白屏）");
    }
}
