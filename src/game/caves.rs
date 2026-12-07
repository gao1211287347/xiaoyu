//! 洞穴内容接线（game 侧消费 world 的数据）。
//!
//! `world` 只负责"哪里有洞穴、宝箱该放哪、巢穴在哪"（`CaveInfo` / `caves_in_range`），
//! 实体（宝箱、怪）由这里刷。纪律：
//! - **每个洞穴只刷一次**：`Game.cave_done` 存 `CaveInfo.anchor`（chunk 键）去重；
//! - **不越界**：坐标必须 y 合法、脚下实心、上方是空气，否则跳过（洞会被挖穿地形）；
//! - **不泄漏**：标记集合有上限，远处的按到达顺序淘汰（走远了不再需要记住）；
//! - 怪的数量仍受 `MONSTER_CAP` 与现有脱战/回收规则约束，这里只负责"放出来"。

use super::*;

/// 扫描半径（chunk；1 chunk = 16 格）→ 覆盖玩家周围 ~48 格
const CAVE_SCAN_CHUNKS: i32 = 3;
/// 扫描间隔（秒）：不必每帧问 world
const CAVE_SCAN_DT: f32 = 1.0;
/// 只有洞口在这个距离内才刷（格）
const CAVE_NEAR_D: f32 = 40.0;
/// 去重集合安全上限（正常玩根本到不了：每个 chunk 至多 1 个洞穴，1 万格跑动也就几百条）。
/// 真到了就整表清空并打日志（宁可偶发重刷一次，也不让集合无限长）。
const CAVE_DONE_CAP: usize = 4096;
/// 一个巢穴放几只怪：爽快向改成一波 4~5 只（落在 4..=8 的波次区间内），
/// 洞里的危险感靠"数量"而不是"血厚"
const NEST_SPAWNS: usize = 5;

/// 每帧推进（内部按 `CAVE_SCAN_DT` 限频）
pub fn tick(g: &mut Game, dt: f32) {
    #[cfg(not(target_arch = "wasm32"))]
    dev_teleport_once(g);

    g.cave_t += dt;
    if g.cave_t < CAVE_SCAN_DT {
        return;
    }
    g.cave_t = 0.0;
    scan(g);
}

/// 原生验收工具：`XSJ_CAVE_TP=1` 时把玩家送到最近的"带宝箱洞穴"门口（只做一次）。
/// wasm 构建里整段被 cfg 掉，不影响线上。
#[cfg(not(target_arch = "wasm32"))]
fn dev_teleport_once(g: &mut Game) {
    use std::sync::OnceLock;
    static ON: OnceLock<bool> = OnceLock::new();
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !*ON.get_or_init(|| std::env::var("XSJ_CAVE_TP").is_ok()) {
        return;
    }
    if DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let pcx = (g.player.pos.x.floor() as i32).div_euclid(CHUNK);
    let pcz = (g.player.pos.z.floor() as i32).div_euclid(CHUNK);
    let caves = g.world.caves_in_range(pcx - 16, pcz - 16, pcx + 16, pcz + 16);
    // 优先找"有矿脉"的洞（本轮验矿脉采集），没有就退回有宝箱的洞
    let Some(c) = caves
        .iter()
        .find(|c| !c.lodes.is_empty())
        .or_else(|| caves.iter().find(|c| c.chest.is_some()))
        .cloned()
    else {
        return;
    };
    let (mx, mz) = c.mouth;
    g.world.ensure_loaded(ivec2(c.anchor.0 * CHUNK + 8, c.anchor.1 * CHUNK + 8), 2);
    g.world.tick(2048);
    let y = g.world.surface_y(mx as f32 + 0.5, mz as f32 + 0.5);
    g.player.pos = vec3(mx as f32 + 0.5, y, mz as f32 + 0.5);
    println!(
        "[cave] dev_teleport mouth=({mx},{mz}) anchor=({},{}) lode_coords={}",
        c.anchor.0,
        c.anchor.1,
        c.lodes.len()
    );

    // 先扫一次，让矿脉实体真的生成出来（探针要打印数量并验证去重）
    scan(g);

    // 站到第一处矿脉旁边（不采它）：截图要能看到"洞里有矿"，所以留一簇不采的。
    // 位置只由 gen 给的坐标算，与"实体是否生成"无关 —— 这样 `XSJ_LODE_OFF=1` 的
    // A/B 两帧相机完全一致，像素差才可比。
    if let Some(&(lx, ly, lz)) = c.lodes.first() {
        g.player.pos = vec3(lx as f32 + 1.4, ly as f32 - 1.0, lz as f32 + 1.4);
        println!(
            "[cave] stand_near_lode at=({},{},{}) lode_alive={}",
            lx,
            ly,
            lz,
            g.lodes.len()
        );
    }

    // 用**另一处**矿脉验证"同一矿脉只能采一次"（不会把截图里那簇采掉）
    if let Some((lx, ly, lz)) = g.lodes.get(1).map(|l| l.key) {
        g.player.pos = vec3(lx as f32 + 0.5, ly as f32, lz as f32 + 0.5);
        g.mine_lode((lx, ly, lz));
        // 第二次尝试必须无效（同一矿脉只能采一次）
        let again = g.mine_lode((lx, ly, lz));
        println!(
            "[cave] dedupe_probe at=({},{},{}) second_attempt={} lode_alive={}",
            lx,
            ly,
            lz,
            again,
            g.lodes.len()
        );
        // 回到未采的矿脉旁，方便截图
        if let Some(&(fx, fy, fz)) = c.lodes.first() {
            g.player.pos = vec3(fx as f32 + 1.4, fy as f32 - 1.0, fz as f32 + 1.4);
        }
    }
}

/// 扫一遍附近洞穴，把没刷过的宝箱/巢穴怪刷出来
fn scan(g: &mut Game) {
    let pp = g.player.pos;
    let pcx = (pp.x.floor() as i32).div_euclid(CHUNK);
    let pcz = (pp.z.floor() as i32).div_euclid(CHUNK);
    let near2 = CAVE_NEAR_D * CAVE_NEAR_D;

    // world 只借一瞬，返回的是 Rc 克隆，之后可以随意改 g
    let caves = g.world.caves_in_range(
        pcx - CAVE_SCAN_CHUNKS,
        pcz - CAVE_SCAN_CHUNKS,
        pcx + CAVE_SCAN_CHUNKS,
        pcz + CAVE_SCAN_CHUNKS,
    );
    if caves.is_empty() {
        return;
    }

    let (mut n_chest, mut n_nest, mut n_lode) = (0u32, 0u32, 0u32);
    for c in caves.iter() {
        let key = c.anchor;
        let (mx, mz) = (c.mouth.0 as f32, c.mouth.1 as f32);
        let (dx, dz) = (mx - pp.x, mz - pp.z);
        if dx * dx + dz * dz > near2 {
            continue; // 还没走近
        }
        // 两套去重各管各的：`cave_done` 管宝箱/巢穴，`lode_caves` 管矿脉。
        // 不能拿 cave_done 整体 `continue` —— 否则"先刷了宝箱、之后 chunk 才加载完矿脉"
        // 的洞永远刷不出矿（这正是"进洞看不到矿"的成因之一）。
        let content_done = g.cave_done.contains(&key);
        let (mut own_chest, mut own_nest) = (0u32, 0u32);

        // ---- 宝箱 ----
        if !content_done {
            if let Some((x, y, z)) = c.chest {
                if let Some(yy) = settle_spot(g, x, y, z) {
                    g.chests.push(Chest {
                        pos: vec3(x as f32 + 0.5, yy as f32, z as f32 + 0.5),
                        opened: false,
                        anim: 0.0,
                    });
                    own_chest += 1;
                }
            }

            // ---- 巢穴怪 ----
            for &(x, y, z) in c.nests.iter() {
                let Some(yy) = settle_spot(g, x, y, z) else {
                    continue;
                };
                let placed = monster::spawn_at(
                    g,
                    vec3(x as f32 + 0.5, yy as f32, z as f32 + 0.5),
                    NEST_SPAWNS,
                );
                own_nest += placed as u32;
            }
        }

        // ---- 矿脉实体（`CaveInfo.lodes`）----
        // 去重按**洞穴锚点**：同一洞反复进出不叠加。只有真生成出实体才标记已刷 ——
        // chunk 还没加载时 `block()` 走 proc 快路径，那格不会是 Crystal/Glow，
        // 校验失败 → 不标记 → 下次扫描补回来（沿用宝箱的"落点校验失败不标记"策略）。
        if !c.lodes.is_empty() && !g.lode_caves.contains(&key) && !lode_off() {
            let mut added = 0u32;
            for &(x, y, z) in c.lodes.iter() {
                if g.lodes_mined.contains(&(x, y, z)) {
                    continue; // 已经采过：读档/再进洞都不复活
                }
                if !lode_spot(g, x, y, z) {
                    continue; // 校验失败（没加载 / 那格不是矿）→ 不刷、也不标记
                }
                if g.lodes.len() >= LODE_CAP {
                    // 极端情况兜底：丢最远的一处，避免无限长（去重集合仍挡住重刷）
                    if let Some((idx, _)) = g.lodes.iter().enumerate().max_by(|a, b| {
                        let da = flat_dist(a.1.pos, pp);
                        let db = flat_dist(b.1.pos, pp);
                        da.total_cmp(&db)
                    }) {
                        g.lodes.remove(idx);
                    }
                }
                g.lodes.push(Lode {
                    pos: vec3(x as f32 + 0.5, y as f32 + 0.5, z as f32 + 0.5),
                    key: (x, y, z),
                    cave: key,
                    phase: lode_phase(x, y, z),
                });
                added += 1;
            }
            if added > 0 {
                g.lode_caves.insert(key);
                g.lode_spawned += added;
                n_lode += added;
            }
        }

        // 只有真刷出东西才标记"已刷"：chunk 还没加载时 `block()` 看不到洞体，
        // 全是实心 → 落点校验失败 → 不能把洞标成已完成，否则永远补不回来
        n_chest += own_chest;
        n_nest += own_nest;
        if own_chest > 0 || own_nest > 0 {
            g.cave_done.insert(key);
            if g.cave_done.len() > CAVE_DONE_CAP {
                // 只在上限溢出时整体重置（并留痕），不逐条淘汰：
                // 逐条淘汰会让玩家跑回老洞时被重刷一遍
                g.log(format!("洞穴缓存超过 {} 条，已重置", CAVE_DONE_CAP));
                g.cave_done.clear();
                g.cave_done.insert(key);
            }
        }
    }

    if n_chest > 0 || n_nest > 0 || n_lode > 0 {
        g.cave_chests_spawned += n_chest;
        g.cave_monsters_spawned += n_nest;
        crate::input::sfx(7);
        #[cfg(not(target_arch = "wasm32"))]
        {
            use std::sync::OnceLock;
            static ON: OnceLock<bool> = OnceLock::new();
            if *ON.get_or_init(|| {
                std::env::var("XSJ_CAVE_PROBE").is_ok()
                    || std::env::var("XSJ_COMBAT_PROBE").is_ok()
                    || std::env::var("XSJ_PROBE").is_ok()
            }) {
                let (mined, left) = g.lode_stats();
                let (spawned, _, alive) = g.lode_entities();
                println!(
                    "[cave] chest={} nest={} lode={} spawned={} total_chest={} total_nest={} caves={} lode_caves={} lode_spawned={} lode_alive={} lodes_left={} lodes_mined={}",
                    n_chest,
                    n_nest,
                    n_lode,
                    n_chest + n_nest + n_lode,
                    g.cave_chests_spawned,
                    g.cave_monsters_spawned,
                    g.cave_done.len(),
                    g.lode_cave_count(),
                    spawned,
                    alive,
                    left,
                    mined
                );
            }
        }
    }
}

/// 像素级 A/B 取证开关：`XSJ_LODE_OFF=1` 时**不生成**矿脉实体（只有 native 探针用，
/// 用来量"有矿/无矿"两帧的青色像素差，证明确实画出来了，而不是只有数值）。
fn lode_off() -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::sync::OnceLock;
        static OFF: OnceLock<bool> = OnceLock::new();
        return *OFF.get_or_init(|| std::env::var("XSJ_LODE_OFF").is_ok());
    }
    #[cfg(target_arch = "wasm32")]
    {
        false
    }
}

/// 矿脉落点校验：world 把矿脉画在洞壁里，所以校验的是"**那格方块真的是矿**"
/// （`Crystal`/`Glow`），而不是"那格能站人"。
///
/// 没加载的 chunk 会走 `world.block` 的 proc 快路径（不给洞体与矿脉），
/// 于是这里恒为 false → 不刷、也不标记已刷 → 等 chunk 加载后的下一次扫描补回来。
fn lode_spot(g: &Game, x: i32, y: i32, z: i32) -> bool {
    use crate::world::Block;
    if x.abs() > 1_000_000 || z.abs() > 1_000_000 {
        return false;
    }
    if y <= 1 || y >= crate::world::WORLD_H - 2 {
        return false;
    }
    matches!(g.world.block(x, y, z), Block::Crystal | Block::Glow)
}

/// 脉冲相位（0..TAU，确定性：同一世界永远同相位，不依赖时间/随机）
fn lode_phase(x: i32, y: i32, z: i32) -> f32 {
    let h = hash64(
        (x as u64).wrapping_mul(0x9E37_79B9)
            ^ (y as u64).wrapping_mul(0x85EB_CA6B)
            ^ (z as u64).wrapping_mul(0xC2B2_AE35),
    );
    (h % 1024) as f32 / 1024.0 * std::f32::consts::TAU
}

/// 落点解算：world 给的是"地板上一格"的标记位，但洞壁/装饰块可能正占着那格，
/// 这里最多上抬 3 格找到第一个"脚下实心 + 本体非实心"的位置；找不到返回 None。
///
/// 只做合法性判断与最小上抬，不做任何地形修改（不能把别人的世界挖出洞）。
fn settle_spot(g: &Game, x: i32, y: i32, z: i32) -> Option<i32> {
    if x.abs() > 1_000_000 || z.abs() > 1_000_000 {
        return None;
    }
    for dy in 0..=3 {
        let yy = y + dy;
        if yy <= 1 || yy >= crate::world::WORLD_H - 2 {
            return None;
        }
        if !g.world.block(x, yy - 1, z).solid() {
            continue; // 脚下悬空，整体抬也没用
        }
        if !g.world.block(x, yy, z).solid() {
            return Some(yy); // 本体那格能站
        }
    }
    None
}

// ------------------------------------------------------------------ 测试

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::{settle_spot, tick, CAVE_SCAN_DT};
    use macroquad::prelude::{ivec2, vec3};

    /// 找一处同时有宝箱和巢穴的洞穴（确定性：同 seed 同结果）
    fn find_cave(g: &Game) -> Option<std::rc::Rc<crate::world::gen::CaveInfo>> {
        for cz in -8..8 {
            for cx in -8..8 {
                for c in g.world.caves_in_range(cx, cz, cx, cz) {
                    if c.chest.is_some() && !c.nests.is_empty() {
                        return Some(c);
                    }
                }
            }
        }
        None
    }

    /// 洞穴宝箱 + 巢穴怪：按坐标刷出、脚下实心才刷、同一洞只刷一次
    #[test]
    fn cave_content_spawned_once() {
        let mut g = Game::new(0x5EED_2026);
        let cave = find_cave(&g).expect("该种子附近应该有带宝箱的洞穴");
        let anchor = cave.anchor;

        // 传送到洞口（并确保 chunk 已加载，否则 block() 查不到方块）
        // 注意：`ensure_loaded` 收的是**格坐标**（不是 chunk 坐标）
        g.world.ensure_loaded(ivec2(anchor.0 * CHUNK + 8, anchor.1 * CHUNK + 8), 2);
        for _ in 0..40 {
            g.world.tick(256);
        }
        g.player.pos = vec3(cave.mouth.0 as f32 + 0.5, cave.surface as f32, cave.mouth.1 as f32 + 0.5);

        let chests0 = g.chests.len();
        let mobs0 = g.monsters.len();

        // 第一次扫：应该刷出 1 个宝箱 + 每巢穴 NEST_SPAWNS 只怪
        tick(&mut g, CAVE_SCAN_DT + 0.01);
        let (c1, m1) = g.cave_spawned();
        assert_eq!(c1, 1, "带宝箱的洞应该刷 1 个宝箱，实得 {c1}");
        assert!(m1 >= 1, "巢穴应该刷出至少 1 只怪，实得 {m1}");
        assert_eq!(g.chests.len(), chests0 + 1, "宝箱实体应真的进 g.chests");
        assert!(g.monsters.len() > mobs0, "巢穴怪应真的进 g.monsters");
        assert!(g.cave_done.contains(&anchor), "该洞应被标记为已刷");

        // 第二次扫：同一洞不重复刷
        tick(&mut g, CAVE_SCAN_DT + 0.01);
        let (c2, m2) = g.cave_spawned();
        assert_eq!((c2, m2), (c1, m1), "同一洞穴不许重复刷（{c1},{m1} → {c2},{m2}）");
        assert_eq!(g.chests.len(), chests0 + 1, "重复扫描不该多出宝箱");
    }

    /// 落点校验：脚下悬空/本体被实心块占据的位置一律不刷
    #[test]
    fn rejects_invalid_spots() {
        let g = Game::new(0x5EED_2026);
        assert!(settle_spot(&g, 0, 0, 0).is_none(), "y<=1 非法");
        assert!(settle_spot(&g, 0, crate::world::WORLD_H - 1, 0).is_none(), "越界 y 非法");
        // 高空（脚下是空气）必须拒绝
        assert!(settle_spot(&g, 0, 200, 0).is_none(), "脚下悬空必须拒绝");
    }
}

// ------------------------------------------------------------------ 矿脉采集测试

#[cfg(test)]
mod lode_tests {
    use super::super::*;
    use super::{tick, CAVE_SCAN_DT, LODE_REACH};
    use macroquad::prelude::{ivec2, vec3};

    /// 同一矿脉第二次采集必须无效（魂晶不涨、计数不涨、去重集合不变）
    #[test]
    fn lode_only_once() {
        let mut g = Game::new(0x5EED_2026);
        // 找一处有矿脉的洞
        let mut found = None;
        for cz in -8..8 {
            for cx in -8..8 {
                if let Some(c) = g.world.caves_in_range(cx, cz, cx, cz).into_iter().find(|c| !c.lodes.is_empty()) {
                    found = Some(c.clone());
                    break;
                }
            }
            if found.is_some() {
                break;
            }
        }
        let cave = found.expect("该种子附近应该有带矿脉的洞穴");
        let key = cave.lodes[0];
        g.world.ensure_loaded(ivec2(cave.anchor.0 * CHUNK + 8, cave.anchor.1 * CHUNK + 8), 2);
        for _ in 0..20 {
            g.world.tick(256);
        }
        // 站到矿脉上（交互判定 1.6 格内）
        g.player.pos = vec3(key.0 as f32 + 0.5, key.1 as f32, key.2 as f32 + 0.5);

        let (m0, left0) = g.lode_stats();
        let shards0 = g.player.shards;

        assert!(g.try_mine_lode(), "走到矿脉 1.6 格内按交互键应该能采");
        let got = g.player.shards - shards0;
        assert!((1..=3).contains(&got), "一次采集应给 1~3 块魂晶，实得 {got}");
        let (m1, left1) = g.lode_stats();
        assert_eq!(m1, m0 + 1, "采集次数应 +1");
        assert!(left1 < left0, "附近未采矿脉应减少（采过的不再计入）");

        // 同一个坐标再采：必须无效（魂晶/计数/去重集合都不动）
        let shards_after_first = g.player.shards;
        assert!(!g.mine_lode(key), "同一坐标直接调 mine_lode 必须返回 false");
        assert!(!g.mine_lode(key), "第三次同样必须无效");
        let (m2, left2) = g.lode_stats();
        assert_eq!(m2, m1, "采集次数不该再涨");
        assert_eq!(g.player.shards, shards_after_first, "魂晶不该再涨");
        assert_eq!(left2, left1, "未采数不该再变");

        // 同一洞的矿脉可能挨着（相隔 1 格），交互键会采到"最近的未采那处"：
        // 这里把 1.6 格内的全部采空，然后必须再也采不到（不留可重复采集的点）
        let mut guard = 0;
        while g.try_mine_lode() {
            guard += 1;
            assert!(guard <= 8, "同一位置最多只能采到有限几处矿脉，实得 {guard}");
        }
        let (m3, _) = g.lode_stats();
        assert_eq!(m3, m0 + 1 + guard, "采集次数应等于 1 + 附近采空的数量");
        assert_eq!(
            g.lodes_mined.len() as u32,
            m3,
            "去重集合大小必须等于采集次数（没有任何一处被采两次）"
        );

        // 距离校验：站到交互半径之外就采不到
        g.player.pos = vec3(key.0 as f32 + 4.0, key.1 as f32, key.2 as f32 + 4.0);
        assert!(!g.try_mine_lode(), "超过 {} 格不该能采", LODE_REACH);
    }

    /// 找一处有矿脉的洞穴（确定性：同 seed 同结果）
    fn find_lode_cave(g: &Game) -> std::rc::Rc<crate::world::gen::CaveInfo> {
        for cz in -8..8 {
            for cx in -8..8 {
                if let Some(c) = g
                    .world
                    .caves_in_range(cx, cz, cx, cz)
                    .into_iter()
                    .find(|c| !c.lodes.is_empty())
                {
                    return c;
                }
            }
        }
        panic!("该种子附近应该有带矿脉的洞穴");
    }

    /// 准备好"已经站在洞里"的状态：chunk 加载完 + 玩家站洞口
    fn enter_cave(g: &mut Game, cave: &crate::world::gen::CaveInfo) {
        g.world
            .ensure_loaded(ivec2(cave.anchor.0 * CHUNK + 8, cave.anchor.1 * CHUNK + 8), 2);
        for _ in 0..40 {
            g.world.tick(256);
        }
        g.player.pos = vec3(
            cave.mouth.0 as f32 + 0.5,
            cave.surface as f32,
            cave.mouth.1 as f32 + 0.5,
        );
    }

    /// 进洞生成矿脉实体：**同一洞反复进出不叠加**；采集后实体消失；读档不复活
    #[test]
    fn lode_entities_no_stacking_and_persist() {
        let mut g = Game::new(0x5EED_2026);
        let cave = find_lode_cave(&g);
        enter_cave(&mut g, &cave);

        // 第一遍扫描：按 CaveInfo.lodes 生成实体
        tick(&mut g, CAVE_SCAN_DT + 0.01);
        let (spawned1, mined1, alive1) = g.lode_entities();
        assert!(alive1 > 0, "进洞应该看得到矿（实体数 {}）", alive1);
        assert_eq!(spawned1 as usize, alive1, "首刷：生成数必须等于存活数");
        assert_eq!(mined1, 0);
        assert_eq!(g.lode_cave_count(), 1, "只标记了这一个洞");
        assert!(
            alive1 <= cave.lodes.len(),
            "实体数不能超过 gen 侧给的矿脉坐标数（{} > {}）",
            alive1,
            cave.lodes.len()
        );

        // 反复进出同一个洞：不许叠加
        for _ in 0..6 {
            tick(&mut g, CAVE_SCAN_DT + 0.01);
        }
        assert_eq!(g.lode_entities().0, spawned1, "同一洞穴反复扫描不许重新生成");
        assert_eq!(g.lodes.len(), alive1, "实体数不许增长");
        assert_eq!(g.lode_cave_count(), 1);

        // 采一簇：实体立刻消失 + 记账
        let key = g.lode_entities_near(1)[0];
        g.player.pos = vec3(key.0 as f32 + 0.5, key.1 as f32, key.2 as f32 + 0.5);
        assert!(g.mine_lode(key));
        assert_eq!(g.lodes.len(), alive1 - 1, "采完该矿脉实体必须消失");
        assert!(!g.lodes.iter().any(|l| l.key == key));

        // 存档 → 新实例读档：已采矿脉不许复活
        let d = g.save_snapshot();
        assert!(d.lodes_mined.contains(&key), "存档要带上已采矿脉");
        let mut g2 = Game::new(0x5EED_2026);
        g2.apply_save(&d);
        enter_cave(&mut g2, &cave);
        tick(&mut g2, CAVE_SCAN_DT + 0.01);
        assert!(
            !g2.lodes.iter().any(|l| l.key == key),
            "读档后已采矿脉不许复活"
        );
        assert!(!g2.mine_lode(key), "读档后再采同一处也必须无效");
        assert!(
            g2.lodes.len() + 1 == alive1,
            "读档后实体的数量应等于首刷 -1，实得 {} vs {}",
            g2.lodes.len(),
            alive1
        );
    }

    /// 落点校验：矿脉方块不存在（那格不是 Crystal/Glow）就不刷，也不标记已刷
    #[test]
    fn lode_rejects_non_ore_blocks() {
        let g = Game::new(0x5EED_2026);
        // 高空 = Air，肯定不是矿
        assert!(!super::lode_spot(&g, 0, 200, 0), "空气格不能当矿脉");
        assert!(!super::lode_spot(&g, 0, 0, 0), "y 越界不能当矿脉");
        // 同一世界同坐标的相位必须稳定（脉冲不依赖时间/随机）
        let a = super::lode_phase(3, 40, -7);
        let b = super::lode_phase(3, 40, -7);
        assert_eq!(a, b);
        assert!((0.0..=std::f32::consts::TAU).contains(&a));
    }
}
