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
