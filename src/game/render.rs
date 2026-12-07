//! 实体渲染：3D 方块拼装（体素像素角色）+ **单批合批**。
//!
//! 为什么合批：`draw_cube` 每次调用都是一次 GPU draw call，200 只怪 × 8 方块 = 1600 次/帧，
//! 手机上直接躺。这里把所有实体的方块塞进同一个顶点缓冲，每 16k 顶点 flush 一次 Mesh，
//! 整帧只有 1~3 次 draw call。


use super::*;
use super::batch::Batch;
use super::npc;

fn flash(c: Color, hurt: f32) -> Color {
    if hurt > 0.0 {
        let k = (hurt / 0.22).clamp(0.0, 1.0);
        Color::new(
            c.r + (1.0 - c.r) * k,
            c.g + (1.0 - c.g) * k,
            c.b + (1.0 - c.b) * k,
            c.a,
        )
    } else {
        c
    }
}

fn shade(c: Color, k: f32) -> Color {
    Color::new((c.r * k).min(1.0), (c.g * k).min(1.0), (c.b * k).min(1.0), c.a)
}

pub fn draw_entities(g: &Game, cam: &Camera3D) {
    let mut b = Batch::new();
    let c = cam.target;

    // ---- 掉落物 ----
    for d in g.drops.iter() {
        let bob = (d.life * 3.0 + d.pos.x).sin() * 0.12;
        b.cube(d.pos + vec3(0.0, bob, 0.0), vec3(0.34, 0.34, 0.34), d.kind.color());
        b.cube(
            d.pos + vec3(0.0, bob + 0.28, 0.0),
            vec3(0.1, 0.1, 0.1),
            Color::from_rgba(255, 255, 230, 210),
        );
    }

    // ---- 怪物 ----
    for m in g.monsters.iter() {
        let dx = m.pos.x - c.x;
        let dz = m.pos.z - c.z;
        let d2 = dx * dx + dz * dz;
        if d2 > 90.0 * 90.0 {
            continue;
        }
        add_monster(&mut b, m, d2 > 45.0 * 45.0);
    }

    // ---- 玩家 ----
    add_player(&mut b, g);

    // NPC
    npc::add_to_batch(&mut b, g);

    // 敌方投射物：发光火球
    for pr in g.projectiles.iter() {
        let flick = 0.75 + 0.25 * ((pr.life * 9.0).sin().abs());
        b.cube(pr.pos, vec3(0.42, 0.42, 0.42), Color::new(1.0, 0.62, 0.24, flick));
        b.cube(pr.pos, vec3(0.22, 0.22, 0.22), Color::new(1.0, 0.92, 0.70, flick));
    }

    // ---- 火把 / 路灯：真实光源实体（柱 + 火焰，夜间路灯才点着）----
    let night = (1.0 - g.daylight()).clamp(0.0, 1.0);
    for t in g.torches.iter() {
        let dx = t.pos.x - c.x;
        let dz = t.pos.z - c.z;
        if dx * dx + dz * dz > 70.0 * 70.0 {
            continue;
        }
        let fuel = t.fuel();
        let lit = if t.lamp { night > 0.45 } else { true };
        let warm = 1.0 - t.tint_k();
        // 柱：路灯高一些，火把矮
        let pole = if t.lamp { 1.45 } else { 0.8 };
        b.cube(
            t.pos + vec3(0.0, pole * 0.5, 0.0),
            vec3(0.13, pole, 0.13),
            Color::new(0.30, 0.23, 0.17, 1.0),
        );
        if !lit {
            continue;
        }
        let ph = (g.time * 7.0 + t.seed as f32 * 0.37).sin() * 0.5 + 0.5;
        let k = (0.55 + 0.45 * ph) * if t.lamp { (0.35 + 0.65 * night).min(1.0) } else { fuel };
        let head = t.pos + vec3(0.0, pole + 0.12, 0.0);
        // 外焰 / 内焰：纯方块两层，配合 lights 的柔和光晕已经够"像火"
        b.cube(
            head,
            vec3(0.30, 0.30, 0.30),
            Color::new(
                (1.00 * warm + 0.42 * (1.0 - warm)) * k,
                (0.62 * warm + 0.78 * (1.0 - warm)) * k,
                (0.22 * warm + 1.05 * (1.0 - warm)) * k,
                (0.55 + 0.45 * k).min(1.0),
            ),
        );
        b.cube(
            head + vec3(0.0, 0.10, 0.0),
            vec3(0.14, 0.20, 0.14),
            Color::new(1.0 * k, 0.94 * k, 0.72 * k, (0.65 + 0.35 * k).min(1.0)),
        );
    }

    // 粒子并入同一批
    fx::add(g, &mut b);
    b.flush();
}

fn add_monster(b: &mut Batch, m: &Monster, far: bool) {
    let base = flash(m.kind.color(), m.hurt);
    let s = m.size;
    let p = m.pos;
    // shadow：脚下暗斑，让实体看起来"站在地上"而不是浮空
    b.cube(
        vec3(p.x, p.y + 0.045, p.z),
        vec3(s * 1.15, 0.03, s * 1.15),
        Color::new(0.05, 0.05, 0.08, 0.38),
    );
    let walk = (m.anim * 6.0).sin() * 0.12;

    if far {
        b.cube(p + vec3(0.0, s * 0.55, 0.0), vec3(s, s * 1.1, s), base);
        return;
    }

    match m.kind {
        MonsterKind::Slime => {
            let sq = 1.0 + (m.anim * 3.0).sin() * 0.08;
            b.cube(p + vec3(0.0, 0.26 * sq, 0.0), vec3(0.95 * s, 0.5 * sq * s, 0.95 * s), base);
            b.cube(p + vec3(0.0, 0.62 * s, 0.0), vec3(0.62 * s, 0.34 * s, 0.62 * s), shade(base, 1.12));
            let eye = Color::from_rgba(28, 24, 34, 255);
            b.cube(p + vec3(-0.16 * s, 0.64 * s, 0.34 * s), vec3(0.12, 0.12, 0.06), eye);
            b.cube(p + vec3(0.16 * s, 0.64 * s, 0.34 * s), vec3(0.12, 0.12, 0.06), eye);
        }
        MonsterKind::Wolf => {
            b.cube(p + vec3(0.0, 0.72 * s, 0.0), vec3(0.78 * s, 0.5 * s, 1.5 * s), base);
            b.cube(p + vec3(0.0, 0.95 * s, 0.72 * s), vec3(0.52 * s, 0.44 * s, 0.5 * s), shade(base, 1.1));
            for (i, sx) in [-1.0f32, 1.0].iter().enumerate() {
                for (j, sz) in [-0.55f32, 0.55].iter().enumerate() {
                    let ph = ((m.anim * 8.0) + i as f32 + j as f32).sin() * walk;
                    b.cube(
                        p + vec3(sx * 0.28 * s, 0.36 * s, sz * s + ph),
                        vec3(0.2 * s, 0.72 * s, 0.2 * s),
                        shade(base, 0.85),
                    );
                }
            }
            b.cube(p + vec3(-0.18 * s, 1.2 * s, 0.72 * s), vec3(0.1, 0.18, 0.1), base);
            b.cube(p + vec3(0.18 * s, 1.2 * s, 0.72 * s), vec3(0.1, 0.18, 0.1), base);
            b.cube(p + vec3(0.0, 0.9 * s, -0.85 * s), vec3(0.16, 0.16, 0.6 * s), shade(base, 0.9));
            let eye = Color::from_rgba(255, 190, 70, 255);
            b.cube(p + vec3(-0.14 * s, 1.0 * s, 0.95 * s), vec3(0.09, 0.09, 0.05), eye);
            b.cube(p + vec3(0.14 * s, 1.0 * s, 0.95 * s), vec3(0.09, 0.09, 0.05), eye);
        }
        MonsterKind::Bat => {
            let flap = (m.anim * 9.0).sin() * 0.35;
            b.cube(p, vec3(0.42 * s, 0.42 * s, 0.42 * s), base);
            b.cube(p + vec3(-0.44 * s, flap * 0.3, 0.0), vec3(0.5 * s, 0.08, 0.5 * s), shade(base, 0.8));
            b.cube(p + vec3(0.44 * s, -flap * 0.3, 0.0), vec3(0.5 * s, 0.08, 0.5 * s), shade(base, 0.8));
            let eye = Color::from_rgba(255, 90, 90, 255);
            b.cube(p + vec3(-0.1, 0.06, 0.22 * s), vec3(0.07, 0.07, 0.04), eye);
            b.cube(p + vec3(0.1, 0.06, 0.22 * s), vec3(0.07, 0.07, 0.04), eye);
        }
        MonsterKind::Golem => {
            b.cube(p + vec3(0.0, 0.95 * s, 0.0), vec3(1.0 * s, 1.0 * s, 0.8 * s), base);
            b.cube(p + vec3(0.0, 1.72 * s, 0.0), vec3(0.6 * s, 0.55 * s, 0.55 * s), shade(base, 1.15));
            for sx in [-1.0f32, 1.0] {
                let sw = ((m.anim * 4.0) + sx).sin() * 0.16;
                b.cube(p + vec3(sx * 0.66 * s, 0.95 * s + sw, 0.0), vec3(0.34 * s, 1.0 * s, 0.34 * s), shade(base, 0.9));
            }
            for sx in [-1.0f32, 1.0] {
                b.cube(p + vec3(sx * 0.26 * s, 0.3 * s, 0.0), vec3(0.36 * s, 0.6 * s, 0.36 * s), shade(base, 0.75));
            }
            b.cube(p + vec3(0.3 * s, 1.9 * s, 0.24 * s), vec3(0.18, 0.12, 0.06), Color::from_rgba(110, 200, 130, 255));
            b.cube(p + vec3(-0.14 * s, 1.78 * s, 0.3 * s), vec3(0.1, 0.1, 0.05), Color::from_rgba(255, 120, 60, 255));
            b.cube(p + vec3(0.14 * s, 1.78 * s, 0.3 * s), vec3(0.1, 0.1, 0.05), Color::from_rgba(255, 120, 60, 255));
        }
        MonsterKind::Bomber => {
            // 红色球体 + 闪烁引信
            let pulse = 0.5 + 0.5 * (m.anim * 9.0).sin().abs();
            b.cube(p + vec3(0.0, 0.35 * s, 0.0), vec3(0.8 * s, 0.7 * s, 0.8 * s), base);
            b.cube(
                p + vec3(0.0, 0.72 * s, 0.0),
                vec3(0.36 * s, 0.18 * s, 0.36 * s),
                Color::new(1.0, 0.55, 0.2, pulse),
            );
            let eye = Color::new(1.0, 0.9, 0.4, pulse);
            b.cube(p + vec3(-0.13 * s, 0.42 * s, 0.3 * s), vec3(0.1, 0.1, 0.05), eye);
            b.cube(p + vec3(0.13 * s, 0.42 * s, 0.3 * s), vec3(0.1, 0.1, 0.05), eye);
        }
        MonsterKind::Shaman => {
            let float = (m.anim * 2.2).sin() * 0.06;
            // 法袍
            b.cube(p + vec3(0.0, 0.5 * s + float, 0.0), vec3(0.72 * s, 1.0 * s, 0.6 * s), Color::from_rgba(86, 74, 122, 255));
            // 骨白上身
            b.cube(p + vec3(0.0, 1.12 * s + float, 0.0), vec3(0.5 * s, 0.42 * s, 0.4 * s), base);
            // 兜帽 + 头
            b.cube(p + vec3(0.0, 1.5 * s + float, 0.0), vec3(0.44 * s, 0.36 * s, 0.42 * s), Color::from_rgba(64, 56, 92, 255));
            b.cube(p + vec3(0.0, 1.42 * s + float, 0.02 * s), vec3(0.3 * s, 0.26 * s, 0.3 * s), base);
            // 眼（幽蓝）
            let eye = Color::from_rgba(120, 220, 255, 255);
            b.cube(p + vec3(-0.08 * s, 1.44 * s + float, 0.17 * s), vec3(0.08, 0.08, 0.05), eye);
            b.cube(p + vec3(0.08 * s, 1.44 * s + float, 0.17 * s), vec3(0.08, 0.08, 0.05), eye);
            // 法杖 + 顶端宝珠
            b.cube(p + vec3(0.5 * s, 0.9 * s + float, 0.0), vec3(0.08, 1.5 * s, 0.08), Color::from_rgba(92, 64, 40, 255));
            let glow = 0.6 + 0.4 * (m.anim * 5.0).sin().abs();
            b.cube(
                p + vec3(0.5 * s, 1.75 * s + float, 0.0),
                vec3(0.22, 0.22, 0.22),
                Color::new(0.55, 0.85, 1.0, glow),
            );
        }
        MonsterKind::Boss => {
            b.cube(p + vec3(0.0, 1.5 * s, 0.0), vec3(1.3 * s, 1.7 * s, 1.1 * s), base);
            b.cube(p + vec3(0.0, 2.7 * s, 0.0), vec3(0.8 * s, 0.75 * s, 0.7 * s), shade(base, 1.1));
            for sx in [-1.0f32, 1.0] {
                b.cube(p + vec3(sx * 0.34 * s, 3.2 * s, 0.0), vec3(0.14, 0.5, 0.14), Color::from_rgba(240, 226, 200, 255));
                b.cube(p + vec3(sx * 0.82 * s, 1.5 * s, 0.0), vec3(0.4 * s, 1.5 * s, 0.4 * s), shade(base, 0.85));
                b.cube(p + vec3(sx * 0.34 * s, 0.4 * s, 0.0), vec3(0.44 * s, 0.8 * s, 0.44 * s), shade(base, 0.7));
            }
            let eye = Color::from_rgba(255, 220, 80, 255);
            b.cube(p + vec3(-0.2 * s, 2.75 * s, 0.36 * s), vec3(0.16, 0.12, 0.06), eye);
            b.cube(p + vec3(0.2 * s, 2.75 * s, 0.36 * s), vec3(0.16, 0.12, 0.06), eye);
        }
    }

    // 头顶血条
    let hp_frac = (m.hp / m.hp_max).clamp(0.0, 1.0);
    if hp_frac < 0.999 && m.state != AiState::Dead {
        let top = p.y + m.size * (if m.kind == MonsterKind::Boss { 3.7 } else { 2.2 }) + 0.35;
        let w = 1.3 * m.size.max(0.8);
        let h = 0.12;
        b.cube(vec3(p.x, top, p.z), vec3(w, h, h), Color::from_rgba(28, 22, 28, 215));
        b.cube(
            vec3(p.x - w * 0.5 + w * hp_frac * 0.5, top, p.z + 0.02),
            vec3(w * hp_frac, h * 0.7, h * 0.7),
            if hp_frac > 0.4 {
                Color::from_rgba(200, 60, 50, 255)
            } else {
                Color::from_rgba(232, 132, 60, 255)
            },
        );
    }
}

fn add_player(b: &mut Batch, g: &Game) {
    let p = &g.player;
    let pos = p.pos;
    let yaw = p.yaw;
    let f = vec3(yaw.cos(), 0.0, yaw.sin());
    let r = vec3(-yaw.sin(), 0.0, yaw.cos());
    let hurt = p.hurt;


    let cloak = flash(Color::from_rgba(96, 140, 220, 255), hurt);
    let skin = flash(Color::from_rgba(224, 186, 148, 255), hurt);
    let boot = flash(Color::from_rgba(58, 44, 36, 255), hurt);

    if p.dead {
        b.cube(pos + vec3(0.0, 0.16, 0.0), vec3(0.9, 0.3, 0.9), cloak);
        return;
    }

    b.cube(
        pos + vec3(0.0, 0.05, 0.0),
        vec3(1.15, 0.03, 1.15),
        Color::new(0.05, 0.05, 0.08, 0.42),
    );
    // foot ring：脚下光圈，任何角度都能一眼找到自己
    let ring_c = Color::new(0.95, 0.80, 0.25, 0.85);
    for i in 0..8 {
        let a = i as f32 / 8.0 * std::f32::consts::TAU + p.anim_t * 0.6;
        let d = vec3(a.cos(), 0.0, a.sin());
        b.cube(pos + d * 0.85 + vec3(0.0, 0.04, 0.0), vec3(0.3, 0.06, 0.3), ring_c);
    }
    // 头顶箭头（金），俯视时也能定位
    let head = pos + vec3(0.0, 1.98, 0.0);
    b.cube(head + vec3(0.0, 0.14, 0.0), vec3(0.22, 0.1, 0.22), Color::new(1.0, 0.86, 0.28, 0.95));
    b.cube(head + vec3(0.0, 0.26, 0.0), vec3(0.12, 0.1, 0.12), Color::new(1.0, 0.9, 0.4, 0.9));

    let run = if p.moving { p.anim_t.sin() } else { 0.0 };
    for (i, s) in [1.0f32, -1.0].iter().enumerate() {
        let ph = if i == 0 { run } else { -run };
        let off = f * (ph * 0.22);
        b.cube(pos + vec3(0.0, 0.34, 0.0) + off + r * (s * 0.16), vec3(0.2, 0.5, 0.22), boot);
    }
    b.cube(pos + vec3(0.0, 0.92, 0.0), vec3(0.56, 0.62, 0.34), cloak);
    for s in [1.0f32, -1.0] {
        b.cube(pos + vec3(0.0, 1.12, 0.0) + r * (s * 0.36), vec3(0.2, 0.24, 0.3), shade(cloak, 0.8));
    }
    b.cube(pos + vec3(0.0, 1.44, 0.0), vec3(0.42, 0.4, 0.42), skin);
    // 头发（深色描边感）+ 额带（金）
    b.cube(pos + vec3(0.0, 1.66, 0.0), vec3(0.48, 0.16, 0.48), flash(Color::from_rgba(40, 32, 38, 255), hurt));
    b.cube(pos + vec3(0.0, 1.57, 0.0), vec3(0.5, 0.08, 0.5), flash(Color::from_rgba(230, 180, 34, 255), hurt));
    let eye = flash(Color::from_rgba(30, 30, 40, 255), hurt);
    b.cube(pos + vec3(0.0, 1.46, 0.0) + f * 0.22 + r * 0.1, vec3(0.07, 0.07, 0.07), eye);
    b.cube(pos + vec3(0.0, 1.46, 0.0) + f * 0.22 - r * 0.1, vec3(0.07, 0.07, 0.07), eye);

    // 武器与挥击残影
    let swing_t = if p.swing > 0.0 {
        1.0 - (p.swing / SWING_DUR).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let angle = yaw + (swing_t - 0.5) * 2.2;
    let wdir = vec3(angle.cos(), 0.0, angle.sin());
    let hand = pos + vec3(0.0, 1.0, 0.0) + wdir * 0.5;
    b.cube(hand, vec3(0.1, 0.1, 0.36), Color::from_rgba(120, 84, 48, 255));
    b.cube(
        hand + wdir * 0.55,
        vec3(0.09, 0.09, 0.95),
        Color::from_rgba(226, 232, 240, 255),
    );
    if p.swing > 0.0 {
        let k = (p.swing / SWING_DUR).clamp(0.0, 1.0);
        let cc = Color::new(1.0, 1.0, 1.0, 0.35 * k);
        for i in 0..3 {
            let a = yaw + (i as f32 - 1.0) * 0.5;
            let d = vec3(a.cos(), 0.0, a.sin());
            b.cube(pos + vec3(0.0, 1.1, 0.0) + d * 1.5, vec3(0.12, 0.5, 0.12), cc);
        }
    }
}
