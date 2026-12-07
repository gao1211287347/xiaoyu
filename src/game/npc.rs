//! NPC：村庄铁匠 / 商人。靠近可交互，把打怪掉的魂晶换成武器强化。
//!
//! 为什么放 NPC 而不是纯菜单：斗罗那类页游的核心节奏就是「打怪 → 回村 → 变强」，
//! 有个站在村里的活人，循环才成立。


use super::batch::Batch;
use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NpcKind {
    /// 铁匠：消耗魂晶强化武器
    Smith,
    /// 商人：消耗金币买药（补满 HP）
    Merchant,
}

pub struct Npc {
    pub pos: Vec3,
    pub kind: NpcKind,
    pub bob: f32,
    pub cd: f32,
}

impl Npc {
    pub fn name(&self) -> &'static str {
        match self.kind {
            NpcKind::Smith => "铁匠·老张",
            NpcKind::Merchant => "行商·阿岚",
        }
    }
}

/// 铁匠强化一次需要的魂晶
pub const SMITH_COST: u32 = 8;
/// 商人补满血的价钱
pub const MERCHANT_COST: u32 = 25;

pub fn spawn_all(g: &mut Game) {
    let sp = g.world.spawn_point();
    let mut placed = 0;
    // 在出生点附近找几个能站的格子
    let offsets = [
        (3.0f32, 2.0f32),
        (-3.5, 2.5),
        (2.5, -3.5),
        (-2.5, -3.0),
        (5.0, 0.5),
    ];
    for (dx, dz) in offsets {
        if placed >= 2 {
            break;
        }
        let x = sp.x + dx;
        let z = sp.z + dz;
        if !g.world.walkable(x, z) {
            continue;
        }
        let y = g.world.surface_y(x, z);
        let kind = if placed == 0 { NpcKind::Smith } else { NpcKind::Merchant };
        g.npcs.push(Npc {
            pos: vec3(x, y, z),
            kind,
            bob: fastrand::f32() * 6.0,
            cd: 0.0,
        });
        placed += 1;
    }
    if placed == 0 {
        // 兜底：直接放在出生点旁边
        let y = g.world.surface_y(sp.x + 1.6, sp.z);
        g.npcs.push(Npc {
            pos: vec3(sp.x + 1.6, y, sp.z),
            kind: NpcKind::Smith,
            bob: 0.0,
            cd: 0.0,
        });
    }
}

/// 玩家离最近 NPC 的距离（UI 用它显示交互提示）
pub fn nearest(g: &Game) -> Option<(usize, f32)> {
    let pp = g.player.pos;
    let mut best: Option<(usize, f32)> = None;
    for (i, n) in g.npcs.iter().enumerate() {
        let d = flat_dist(n.pos, pp);
        if best.map(|(_, bd)| d < bd).unwrap_or(true) {
            best = Some((i, d));
        }
    }
    best
}

pub fn update(g: &mut Game, dt: f32) {
    for n in g.npcs.iter_mut() {
        n.bob += dt;
        n.cd = (n.cd - dt).max(0.0);
    }

    let Some((idx, dist)) = nearest(g) else { return };
    if dist > 2.8 || g.player.dead {
        return;
    }

    let want_talk = is_key_pressed(KeyCode::F) || is_key_pressed(KeyCode::T);
    if !want_talk || g.npcs[idx].cd > 0.0 {
        return;
    }
    // 同一个交互键：脚下有矿脉就先采集（矿脉优先于闲聊）
    if g.try_mine_lode() {
        return;
    }
    interact(g, idx);
}

/// 与指定 NPC 交互（键盘 F 和触屏面板共用同一套逻辑）
pub fn interact(g: &mut Game, idx: usize) {
    if idx >= g.npcs.len() || g.npcs[idx].cd > 0.0 || g.player.dead {
        return;
    }
    g.npcs[idx].cd = 0.35;

    match g.npcs[idx].kind {
        NpcKind::Smith => {
            if g.player.shards < SMITH_COST {
                g.log(format!("铁匠：还差 {} 块魂晶", SMITH_COST - g.player.shards));
                return;
            }
            g.player.shards -= SMITH_COST;
            g.player.weapon_lv += 1;
            let lv = g.player.weapon_lv;
            let pos = g.npcs[idx].pos + vec3(0.0, 1.8, 0.0);
            fx::ring(g, g.player.pos + vec3(0.0, 0.3, 0.0), Color::from_rgba(255, 210, 120, 255), 18, 6.0);
            g.push_text(pos, format!("武器 +{}", lv), Color::from_rgba(255, 220, 120, 255));
            g.log(format!("武器强化到 +{}，攻击力提升", lv));
        }
        NpcKind::Merchant => {
            // E2：满血判定要按**含商店加成**的真实上限，否则 40% 上限永远补不满
            if g.player.hp >= g.player.hp_max_eff() {
                g.log("行商：你的气血还满着呢");
                return;
            }
            if g.player.gold < MERCHANT_COST {
                g.log(format!("行商：需要 {} 金币", MERCHANT_COST));
                return;
            }
            g.player.gold -= MERCHANT_COST;
            g.player.hp = g.player.hp_max_eff();
            g.player.mp = g.player.mp_max_eff();
            let pos = g.npcs[idx].pos + vec3(0.0, 1.8, 0.0);
            fx::ring(g, g.player.pos + vec3(0.0, 0.3, 0.0), Color::from_rgba(130, 230, 150, 255), 16, 5.0);
            g.push_text(pos, "气血已补满".to_string(), Color::from_rgba(150, 235, 165, 255));
            g.log("在行商处补满了状态");
        }
    }
}

/// 顶上的交互气泡文字用 3D 方块拼出来太糊，这里只画一个小图标方块。
pub fn add_to_batch(b: &mut Batch, g: &Game) {
    for n in g.npcs.iter() {
        let p = n.pos;
        let bob = (n.bob * 2.0).sin() * 0.06;
        let (robe, trim) = match n.kind {
            NpcKind::Smith => (Color::from_rgba(96, 68, 52, 255), Color::from_rgba(180, 130, 70, 255)),
            NpcKind::Merchant => (Color::from_rgba(64, 92, 96, 255), Color::from_rgba(120, 190, 170, 255)),
        };
        b.cube(
            vec3(p.x, p.y + 0.045, p.z),
            vec3(0.95, 0.03, 0.95),
            Color::new(0.05, 0.05, 0.08, 0.38),
        );
        // 腿
        for sx in [-1.0f32, 1.0] {
            b.cube(p + vec3(0.0, 0.34, 0.0) + vec3(sx * 0.16, 0.0, 0.0), vec3(0.2, 0.5, 0.22), Color::from_rgba(48, 40, 34, 255));
        }
        // 身体
        b.cube(p + vec3(0.0, 0.92, 0.0), vec3(0.58, 0.64, 0.36), robe);
        // 围裙/披挂
        b.cube(p + vec3(0.0, 0.88, 0.0) + vec3(0.0, 0.0, 0.2), vec3(0.4, 0.5, 0.06), trim);
        // 头
        b.cube(p + vec3(0.0, 1.44 + bob, 0.0), vec3(0.42, 0.4, 0.42), Color::from_rgba(222, 184, 148, 255));
        // 帽子（铁匠斗笠 / 商人软帽）
        match n.kind {
            NpcKind::Smith => {
                b.cube(p + vec3(0.0, 1.66 + bob, 0.0), vec3(0.66, 0.1, 0.66), Color::from_rgba(90, 70, 48, 255));
            }
            NpcKind::Merchant => {
                b.cube(p + vec3(0.0, 1.68 + bob, 0.0), vec3(0.4, 0.16, 0.4), trim);
            }
        }
        // 眼
        let eye = Color::from_rgba(32, 30, 36, 255);
        b.cube(p + vec3(0.0, 1.46 + bob, 0.0) + vec3(-0.1, 0.0, 0.22), vec3(0.07, 0.07, 0.05), eye);
        b.cube(p + vec3(0.0, 1.46 + bob, 0.0) + vec3(0.1, 0.0, 0.22), vec3(0.07, 0.07, 0.05), eye);

        // 头顶提示块：靠近时闪金光
        let near = g.npcs.iter().any(|_| false);
        let _ = near;
        let d = flat_dist(p, g.player.pos);
        if d < 8.0 {
            let k = if d < 2.8 { 0.9 } else { 0.35 };
            let pulse = 0.6 + 0.4 * (n.bob * 3.0).sin().abs();
            b.cube(
                p + vec3(0.0, 1.95 + bob, 0.0),
                vec3(0.16, 0.16, 0.16),
                Color::new(0.95, 0.75, 0.2, k * pulse),
            );
        }
    }
}
