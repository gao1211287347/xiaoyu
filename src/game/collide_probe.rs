//! 空气墙取证探针（**native only**，`XSJ_COLLIDE_PROBE=1`）。
//!
//! 用户真机原话：「玩的时候遇见很多空气墙，看着也是平面没障碍物，就是走不动」。
//! 本探针只做取证，不改任何玩法数值；`#[cfg(not(target_arch = "wasm32"))]` 整块编译掉，
//! 线上 wasm 包里连符号都不会出现（今晚已因"探针漏进 wasm 分支"崩过 4 个 error）。
//!
//! 记什么：**移动被挡住的每一帧**一条事件
//!   `玩家位置(x,y,z) | 目标位置 | 挡住方块的坐标(y) 与 kind | 该列地表(y) 与 kind |
//!    该格在渲染里"看起来挡不挡路"`
//! 最后 dump：
//!   · 被挡次数（帧级 + 轴级）与"视觉上无遮挡"占比
//!   · 按**阻挡 kind** 分组的前三名（这一类最能指出真凶）
//!   · 3~5 个具体坐标样本
//!
//! 模式（`XSJ_COLLIDE_PROBE` 的值）：
//!   `1` = 行走取证：从出生点起、按固定节拍转身的确定性路线（1→4 逐帧固定 dt）。
//!   `2` = 行走 + 广域普查：每 240 帧按确定性 LCG 跳到地图另一处再走，覆盖群系。
//!
//! 触发方式（与其它 native 探针一致）：
//! ```text
//! XSJ_COLLIDE_PROBE=1 XSJ_SIM=w XSJ_SEED=12345 XSJ_FIXED_DT=0.0166667 \
//!   XSJ_AUTOSHOT=3600 xvfb-run -a ./target/release/xsj
//! ```

use macroquad::prelude::*;

use crate::world::{rendered_as_obstacle, Block, World};

/// `Block` 的枚举值上限（探针计数器数组长度）
const NKIND: usize = 40;

fn kind_idx(b: Block) -> usize {
    (b as u8 as usize).min(NKIND - 1)
}

fn kind_name(i: usize) -> &'static str {
    [
        "Air", "Grass", "GrassDark", "Dirt", "Mud", "Stone", "Sand", "Water", "Snow", "Wood",
        "Leaf", "Path", "Flower", "FlowerWhite", "FlowerPink", "Plank", "PlankFloor", "Roof",
        "RoofGrey", "RoofBrown", "Fence", "Glow", "Beam", "Pillar", "Rubble", "Grave",
        "StoneBrick", "Crystal", "Moss", "Stump", "MushroomCap", "MushroomStem", "Pumpkin",
    ]
    .get(i)
    .copied()
    .unwrap_or("?")
}

/// 模式：0 关 / 1 行走取证 / 2 行走 + 广域普查
fn mode() -> u8 {
    use std::sync::OnceLock;
    static M: OnceLock<u8> = OnceLock::new();
    *M.get_or_init(|| {
        std::env::var("XSJ_COLLIDE_PROBE")
            .ok()
            .and_then(|v| v.parse::<u8>().ok())
            .unwrap_or(0)
            .min(2)
    })
}

#[inline]
pub fn on() -> bool {
    mode() != 0
}

struct Probe {
    /// 帧计数（探针自己的，和 main 的 fr 无关）
    frames: u64,
    /// 有 ≥1 个轴被挡的帧数
    blocked_frames: u64,
    /// 轴级阻挡事件数（一帧里 x/z 都可能被挡）
    events: u64,
    /// 其中"渲染看不出任何东西"的事件数
    invisible: u64,
    /// 按阻挡 kind 分组
    by_kind: [u64; NKIND],
    /// 按阻挡 kind 分组（只算"看不见"的那部分）
    by_kind_invis: [u64; NKIND],
    /// 按该列地表 kind 分组
    by_top: [u64; NKIND],
    /// 首次出现该 (kind, 层偏移) 组合时的坐标样本
    samples: Vec<String>,
    /// 用在转身逻辑：连续被挡帧数
    stuck: u32,
    /// 探针当前输入的行走方向（世界 XZ，单位向量或零）
    steer: Vec2,
    /// 转身计数（确定性）
    turns: u32,
    /// 广域普查的 LCG 状态
    lcg: u64,
    /// 已经打印过的 dump 次数
    dumps: u32,
    /// 本帧是否有轴被挡（帧末结算成 `blocked_frames`）
    frame_flagged: bool,
}

impl Default for Probe {
    fn default() -> Self {
        Probe {
            frames: 0,
            blocked_frames: 0,
            events: 0,
            invisible: 0,
            by_kind: [0; NKIND],
            by_kind_invis: [0; NKIND],
            by_top: [0; NKIND],
            samples: Vec::new(),
            stuck: 0,
            steer: Vec2::ZERO,
            turns: 0,
            lcg: 0x9E37_79B9_7F4A_7C15,
            dumps: 0,
            frame_flagged: false,
        }
    }
}

thread_local! {
    static P: std::cell::RefCell<Probe> = std::cell::RefCell::new(Probe::default());
}

/// 探针接管输入：返回 `Some(dir)` 时玩家按探针给的方向走（`dir` 是 XZ 平面方向）。
///
/// 只在探针开启时返回 `Some`；关闭时 `None`，调用点原样走键盘/摇杆分支 → 线上零影响。
pub fn steer_input(fallback: Vec2) -> Vec2 {
    if !on() {
        return fallback;
    }
    P.with(|p| {
        let p = p.borrow();
        if p.steer.length_squared() > 0.0001 {
            p.steer
        } else {
            fallback
        }
    })
}

/// 每次移动被挡时调用：记一条事件（探针关闭时是空函数，成本只有一次 env 缓存查表）。
pub fn on_block(world: &World, from: Vec3, tx: f32, tz: f32) {
    if !on() {
        return;
    }
    let bx = tx.floor() as i32;
    let bz = tz.floor() as i32;
    let (h, top) = world.top_at(bx, bz);
    let blocker = world.blocker_at(tx, tz);
    P.with(|p| {
        let mut p = p.borrow_mut();
        p.events += 1;
        p.frame_flagged = true;
        p.stuck = p.stuck.saturating_add(1);
        p.by_top[kind_idx(top)] += 1;
        let (kind, y, vis) = match blocker {
            Some((y, b)) => {
                let vis = rendered_as_obstacle(h, y, b);
                (b, y, vis)
            }
            // 走到这里说明 walkable 与 blocker_at 不一致（不可能，但别让探针炸）
            None => (Block::Air, h, false),
        };
        p.by_kind[kind_idx(kind)] += 1;
        if !vis {
            p.invisible += 1;
            p.by_kind_invis[kind_idx(kind)] += 1;
        }
        // 样本：每个 (kind, 相对层高) 组合留一个，最多 8 条
        if p.samples.len() < 8 {
            let dy = y - h;
            let tag = format!("{}@h{:+}", kind_name(kind_idx(kind)), dy);
            if !p.samples.iter().any(|s| s.contains(&tag)) {
                p.samples.push(format!(
                    "{} pos=({:.2},{:.2},{:.2}) -> ({:.2},{:.2}) block=({},{},{}) \
                     top=({}, {}) vis={}",
                    tag,
                    from.x,
                    from.y,
                    from.z,
                    tx,
                    tz,
                    bx,
                    y,
                    bz,
                    h,
                    kind_name(kind_idx(top)),
                    vis as u8
                ));
            }
        }
    });
}

/// 每帧调用一次（在玩家移动之后）：帧计数、转身、广域跳点、定时 dump。
///
/// `pos` 是玩家当前位置；返回 `Some(p)` 时探针要求把玩家挪到 `p`（广域普查跳点）。
pub fn frame(world: &World, pos: Vec3) -> Option<Vec3> {
    if !on() {
        return None;
    }
    let mut jump = None;
    P.with(|p| {
        let mut p = p.borrow_mut();
        p.frames += 1;
        if p.frame_flagged {
            p.blocked_frames += 1;
            p.frame_flagged = false;
        }
        // 起步方向：朝 -z（与 XSJ_SIM=w 一致）
        if p.steer.length_squared() < 0.0001 {
            p.steer = vec2(0.0, -1.0);
        }
        // 连续被挡 20 帧（≈0.33s）→ 左转 90°，确定性推进路线（沿地形边缘绕行类比真人操作）
        if p.stuck >= 20 {
            p.stuck = 0;
            p.turns = p.turns.wrapping_add(1);
            let s = p.steer;
            p.steer = vec2(s.y, -s.x);
            if p.steer.length_squared() < 0.25 {
                p.steer = vec2(0.0, -1.0);
            }
        }
        // 广域普查：每 240 帧跳到一处确定性新坐标（覆盖沼泽/荒野/森林/雪山）
        if mode() >= 2 && p.frames % 240 == 0 {
            p.lcg = p
                .lcg
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let a = ((p.lcg >> 33) % 1201) as i32 - 600;
            p.lcg = p
                .lcg
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let b = ((p.lcg >> 33) % 1201) as i32 - 600;
            let y = world.surface_y(a as f32 + 0.5, b as f32 + 0.5);
            jump = Some(vec3(a as f32 + 0.5, y, b as f32 + 0.5));
            // 跳点后方向重来，避免一直顶着同一面墙
            p.steer = vec2(0.0, -1.0);
            p.stuck = 0;
        }
        // dump：每 600 帧（60fps 下 10s）一段
        if p.frames % 600 == 0 {
            p.dumps += 1;
            dump(&p, pos);
        }
    });
    jump
}

fn dump(p: &Probe, pos: Vec3) {
    let pct = if p.events > 0 {
        p.invisible as f32 * 100.0 / p.events as f32
    } else {
        0.0
    };
    // 按 kind 排序取前三
    let mut order: Vec<usize> = (0..NKIND).filter(|&i| p.by_kind[i] > 0).collect();
    order.sort_by(|&a, &b| p.by_kind[b].cmp(&p.by_kind[a]).then(a.cmp(&b)));
    let top3: Vec<String> = order
        .iter()
        .take(3)
        .map(|&i| {
            format!(
                "{}:{} (invis {})",
                kind_name(i),
                p.by_kind[i],
                p.by_kind_invis[i]
            )
        })
        .collect();
    let mut to: Vec<usize> = (0..NKIND).filter(|&i| p.by_top[i] > 0).collect();
    to.sort_by(|&a, &b| p.by_top[b].cmp(&p.by_top[a]).then(a.cmp(&b)));
    let topk: Vec<String> = to
        .iter()
        .take(3)
        .map(|&i| format!("{}:{}", kind_name(i), p.by_top[i]))
        .collect();
    println!(
        "[collide] dump=#{} frames={} blocked_frames={} events={} invisible={} inv_pct={:.1} \
         kinds=[{}] tops=[{}] turns={} pos=({:.1},{:.1},{:.1})",
        p.dumps,
        p.frames,
        p.blocked_frames,
        p.events,
        p.invisible,
        pct,
        top3.join(" "),
        topk.join(" "),
        p.turns,
        pos.x,
        pos.y,
        pos.z
    );
    for s in p.samples.iter() {
        println!("[collide] sample {} {}", p.dumps, s);
    }
}
