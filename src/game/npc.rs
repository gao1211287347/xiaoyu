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
    /// 名字只有一个来源：`dialogue::npc_name`（文案批的红线：UI/实体都不许写死名字）。
    pub fn name(&self) -> &'static str {
        super::dialogue::npc_name(self.kind.into())
    }

    /// 头衔（`铁匠` / `行商`），与 `name()` 拼成「铁匠 · 老闫」。
    pub fn title(&self) -> &'static str {
        match self.kind {
            NpcKind::Smith => "铁匠",
            NpcKind::Merchant => "行商",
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
    // 打字机推进与玩家位置无关：先推进，再处理交互（UI 只读，节奏由这里定）
    advance_talk(g, dt);
    if g.player.dead {
        // 死了就别把「对话条」带进下一局（会话内状态，不必存档配合）
        g.talk = None;
    }
    // Esc：**任何时刻**都能关（红线：对话不许卡住输入）
    if g.talk.is_some() && is_key_pressed(KeyCode::Escape) {
        g.talk = None;
    }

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
    // 说话中：交互键只推进对话，不能被"脚下有矿脉"抢走（否则关不掉）
    if g.talk.is_some() {
        interact(g, idx);
        return;
    }
    // 同一个交互键：脚下有矿脉就先采集（矿脉优先于闲聊）
    if g.try_mine_lode() {
        return;
    }
    interact(g, idx);
}

/// 推进当前对话的**打字机**（只动 `g.talk`，不动别的状态），返回本帧新露出的字数。
///
/// 发声在这里而不是 UI 里：`advance()` 返回的字数是"这一帧真的多了几个字"的
/// 唯一依据 —— 每跨过一个「2 字桶」响一声，所以掉帧时不会连放、卡顿时也不会空放。
pub fn advance_talk(g: &mut Game, dt: f32) -> usize {
    let Some(t) = g.talk.as_mut() else { return 0 };
    let before = t.shown;
    let n = t.advance(dt);
    if n == 0 {
        return 0;
    }
    if t.shown / 2 != before / 2 {
        crate::input::sfx(t.sfx_id()); // 20 + voice
    }
    n
}

/// 与指定 NPC 交互（键盘 F / T / 触屏面板共用同一套逻辑）。
///
/// **先对话、后交易**（文案批口径）：没有进行中的 `Talk` 时，这一下只开对话，
/// 不做任何交易；对话看完（`Talk::done`）之后**再点一次**才进 [`trade`]。
/// 打字中再按一次 = 跳过打字（`skip`），`Esc` 直接关（见 [`update`]）——
/// 任何时刻输入都不会被卡住。
pub fn interact(g: &mut Game, idx: usize) {
    if idx >= g.npcs.len() || g.npcs[idx].cd > 0.0 || g.player.dead {
        return;
    }
    g.npcs[idx].cd = 0.35;

    // ① 已经在说话：这一下只推进/关闭对话，绝不触发交易
    if g.talk.is_some() {
        let typing = g.talk.as_ref().map(|t| !t.done).unwrap_or(false);
        if typing {
            if let Some(t) = g.talk.as_mut() {
                t.skip(); // 打字中 → 立刻全显
            }
            return;
        }
        // ② 已看完 → 关对话 + 交易
        g.talk = None;
        trade(g, idx);
        return;
    }

    // ③ 没在说话 → 开这一轮的那句对话（轮换推进，不做交易）
    let kind: super::dialogue::NpcKind = g.npcs[idx].kind.into();
    let line_i = g.talk_line[kind.index() as usize] as usize;
    g.talk_line[kind.index() as usize] = super::dialogue::rotate_line(line_i as u8, kind);
    let t = super::dialogue::Talk::start(kind, line_i);
    // 起始音：一声"啵"，让人知道谁在说话（之后每 2 个字一声，见 `advance_talk`）
    crate::input::sfx(t.sfx_id());
    g.talk = Some(t);
}

/// 真正执行交易（对话看完之后的**第二次**交互才走到这里）。
pub fn trade(g: &mut Game, idx: usize) {
    if idx >= g.npcs.len() {
        return;
    }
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

#[cfg(test)]
mod talk_tests {
    use super::*;

    /// 交互三连：①开对话（**不交易**）→ ②跳过打字 → ③关对话 + 交易。
    /// 这是"先对话后交易"的口径证明，也顺手证明轮换推进真的 +1。
    #[test]
    fn talk_then_trade_on_second_press() {
        let mut g = Game::new(0xC0FF_EE11);
        // `spawn_all` 有兜底：至少会有一位 NPC，所以这条断言永远成立（不会静默跳过）
        assert!(!g.npcs.is_empty(), "spawn_all 必须至少放一位 NPC");
        // 铁匠在 0 号位（`spawn_all` 的第一个放置点）
        let idx = g.npcs.iter().position(|n| n.kind == NpcKind::Smith).unwrap_or(0);
        g.player.shards = 999;
        let lv0 = g.player.weapon_lv;
        let line_before = g.talk_line[0];

        // ① 第一下：只说话，一分魂晶都不扣、武器等级不动
        g.npcs[idx].cd = 0.0;
        interact(&mut g, idx);
        let t = g.talk.as_ref().expect("第一下交互必须开对话");
        assert_eq!(t.shown, 0, "刚开对话不该已经露出字");
        assert!(!t.done);
        assert_eq!(g.player.shards, 999, "对话阶段不许扣魂晶");
        assert_eq!(g.player.weapon_lv, lv0, "对话阶段不许强化");
        assert_eq!(g.talk_line[0], dialogue::rotate_line(line_before, dialogue::NpcKind::Smith));

        // ② 打字中再点一次：立刻全显（done），仍然不交易
        g.npcs[idx].cd = 0.0;
        interact(&mut g, idx);
        assert!(g.talk.as_ref().map(|t| t.done).unwrap_or(false), "第二下应跳过打字");
        assert_eq!(g.player.weapon_lv, lv0, "跳过打字也不许交易");

        // ③ 看完之后再点：关对话 + 真的交易
        g.npcs[idx].cd = 0.0;
        interact(&mut g, idx);
        assert!(g.talk.is_none(), "第三下应关掉对话");
        assert_eq!(g.player.shards, 999 - SMITH_COST, "第三下才扣魂晶");
        assert_eq!(g.player.weapon_lv, lv0 + 1, "第三下才强化");
    }

    /// 对话推进：`advance_talk` 按 dt 吐字，`done` 之后就停（不重复发声的依据）。
    #[test]
    fn advance_talk_ticks_and_stops() {
        let mut g = Game::new(0x5A17_0001);
        assert!(!g.npcs.is_empty(), "spawn_all 必须至少放一位 NPC");
        g.talk = Some(dialogue::Talk::start(dialogue::NpcKind::Gravekeeper, 0));
        let mut shown = 0usize;
        for _ in 0..50 {
            let n = advance_talk(&mut g, 0.05);
            shown += n;
            assert_eq!(shown, g.talk.as_ref().unwrap().shown, "返回值必须等于累计吐字数");
        }
        assert!(g.talk.as_ref().unwrap().done);
        // done 之后不再吐字
        assert_eq!(advance_talk(&mut g, 1.0), 0);
        // 没对话时调用是空操作（不许 panic）
        g.talk = None;
        assert_eq!(advance_talk(&mut g, 1.0), 0);
    }
}
