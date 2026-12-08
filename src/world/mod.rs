//! 世界模块：体素数据、chunk 流式加载、可见面网格化、通行性查询。
//!
//! 数据流：`gen::Gen`（确定性噪声 + 装饰/建筑特征）→ `Chunk.pad`（18×18 含一圈 halo）
//! → 可见面网格 → `Mesh` 缓存。halo 让相邻 chunk 的接缝面剔除正确，无需跨 chunk 借用。
//!
//! 内存上限：chunk 半径默认 6（13×13=169）→ pad 约 3.5MB + 网格；超出即卸载并 `gen.prune`。

pub mod gen;

use macroquad::prelude::*;
use std::collections::HashMap;
use std::rc::Rc;

use gen::Gen;

pub const CHUNK: i32 = 16;
pub const WORLD_H: i32 = 64;
pub const SEA_LEVEL: i32 = 26;

/// 目标地图边长（tile）。世界数据本身是无界流式（HashMap<(cx,cz), Chunk>，坐标不设限），
/// 这个常量只界定「设计地图窗口」：4096×4096 = 16.7M tile = 256×256 = 65536 个 chunk
/// （CHUNK=16；若按 32 格 chunk 算则是 16384 个）。内存只与**已加载** chunk 数有关。
pub const WORLD_TILES: i32 = 4096;
/// 地图窗口半径（以世界原点为中心 → 覆盖 [-2048, 2048)）
pub const WORLD_HALF: i32 = WORLD_TILES / 2;

/// 该世界格是否落在 4096×4096 设计窗口内
#[inline]
pub fn in_world(x: i32, z: i32) -> bool {
    x >= -WORLD_HALF && x < WORLD_HALF && z >= -WORLD_HALF && z < WORLD_HALF
}

/// 过程式列缓存单代容量（列 = 64B；两代合计约 0.7MB 封顶）
const COL_CACHE_MAX: usize = 4096;

/// 设计窗口内的 chunk 总数（65536 @ CHUNK=16）
#[inline]
pub fn world_chunk_count() -> usize {
    let n = (WORLD_TILES / CHUNK) as usize;
    n * n
}

/// `unload_far` 的中心参数：既接受 `(i32, i32)` 世界格坐标，也接受旧的 `IVec2` 调用点。
pub trait ChunkCenter {
    fn center_tile(self) -> (i32, i32);
}

impl ChunkCenter for (i32, i32) {
    #[inline]
    fn center_tile(self) -> (i32, i32) {
        self
    }
}

impl ChunkCenter for IVec2 {
    #[inline]
    fn center_tile(self) -> (i32, i32) {
        (self.x, self.y)
    }
}

const PAD: i32 = CHUNK + 2;
const MAX_VERTS: usize = 6_000; // 单片 Mesh 顶点上限（u16 索引）

// ---------------------------------------------------------------- 方块

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Block {
    Air,
    Grass,
    GrassDark,
    Dirt,
    Mud,
    Stone,
    Sand,
    Water,
    Snow,
    Wood,
    Leaf,
    Path,
    Flower,
    FlowerWhite,
    FlowerPink,
    Plank,
    PlankFloor,
    Roof,
    RoofGrey,
    RoofBrown,
    Fence,
    Glow,
    Beam,
    Pillar,
    Rubble,
    Grave,
    StoneBrick,
    Crystal,
    Moss,
    Stump,
    MushroomCap,
    MushroomStem,
    Pumpkin,
}

impl Block {
    #[inline]
    pub fn is_air(self) -> bool {
        matches!(self, Block::Air)
    }

    /// 实心：阻挡通行，且产生可见面
    #[inline]
    pub fn solid(self) -> bool {
        !matches!(self, Block::Air | Block::Water)
    }

    /// 自发光（不参与光照压暗）
    #[inline]
    pub fn glowing(self) -> bool {
        matches!(self, Block::Glow | Block::Crystal)
    }

    /// `as u8` 的逆运算（LOD 缓存 / 存档的紧凑表示用）。未知值退化为 Air。
    pub fn from_u8(v: u8) -> Self {
        match v {
            0 => Block::Air,
            1 => Block::Grass,
            2 => Block::GrassDark,
            3 => Block::Dirt,
            4 => Block::Mud,
            5 => Block::Stone,
            6 => Block::Sand,
            7 => Block::Water,
            8 => Block::Snow,
            9 => Block::Wood,
            10 => Block::Leaf,
            11 => Block::Path,
            12 => Block::Flower,
            13 => Block::FlowerWhite,
            14 => Block::FlowerPink,
            15 => Block::Plank,
            16 => Block::PlankFloor,
            17 => Block::Roof,
            18 => Block::RoofGrey,
            19 => Block::RoofBrown,
            20 => Block::Fence,
            21 => Block::Glow,
            22 => Block::Beam,
            23 => Block::Pillar,
            24 => Block::Rubble,
            25 => Block::Grave,
            26 => Block::StoneBrick,
            27 => Block::Crystal,
            28 => Block::Moss,
            29 => Block::Stump,
            30 => Block::MushroomCap,
            31 => Block::MushroomStem,
            32 => Block::Pumpkin,
            _ => Block::Air,
        }
    }

    fn base(self) -> (f32, f32, f32) {
        match self {
            Block::Air => (0.0, 0.0, 0.0),
            Block::Grass => (0.318, 0.478, 0.239),
            Block::GrassDark => (0.240, 0.420, 0.180),
            Block::Mud => (0.350, 0.300, 0.200),
            Block::Dirt => (0.412, 0.310, 0.208),
            Block::Stone => (0.427, 0.435, 0.463),
            Block::Sand => (0.784, 0.694, 0.443),
            Block::Water => (0.196, 0.396, 0.639),
            Block::Snow => (0.878, 0.902, 0.937),
            Block::Wood => (0.396, 0.278, 0.176),
            Block::Leaf => (0.196, 0.443, 0.243),
            Block::Path => (0.545, 0.478, 0.353),
            Block::Flower => (0.94, 0.82, 0.28),
            Block::FlowerWhite => (0.92, 0.92, 0.86),
            Block::FlowerPink => (0.88, 0.55, 0.70),
            Block::Plank => (0.612, 0.455, 0.259),
            Block::PlankFloor => (0.541, 0.396, 0.216),
            Block::Roof => (0.604, 0.243, 0.196),
            Block::RoofGrey => (0.365, 0.380, 0.420),
            Block::RoofBrown => (0.420, 0.300, 0.210),
            Block::Fence => (0.541, 0.416, 0.267),
            Block::Glow => (0.902, 0.714, 0.133),
            Block::Beam => (0.353, 0.247, 0.157),
            Block::Pillar => (0.561, 0.541, 0.502),
            Block::Rubble => (0.478, 0.459, 0.420),
            Block::Grave => (0.416, 0.451, 0.478),
            Block::StoneBrick => (0.482, 0.475, 0.443),
            Block::Crystal => (0.431, 0.784, 0.847),
            Block::Moss => (0.290, 0.478, 0.267),
            Block::Stump => (0.420, 0.306, 0.196),
            Block::MushroomCap => (0.722, 0.267, 0.235),
            Block::MushroomStem => (0.878, 0.839, 0.753),
            Block::Pumpkin => (0.851, 0.510, 0.153),
        }
    }
}

/// 碰撞口径：这一格方块**是否允许挡住玩家**（脚/头两层的判据）。
///
/// 与渲染对齐的唯一来源。`render2d` 的画法决定了玩家眼里"有东西"的只有三类：
///   ① 该列地表那一格的 tile（`height_at` 层，每种 kind 都画成一块地砖）；
///   ② 立在地表之上、有立绘的 few 个 kind：树 `Wood`、房屋 `Roof*`（房子整块贴图）、
///      篱笆 `Fence`、路灯 `Glow`；
///   ③ 房子/塔的墙体 `Plank/Beam/Pillar/StoneBrick`（由 `draw_houses` 的整栋贴图盖住）。
/// 其余 kind 出现在脚/头层时玩家**看不见任何东西**，若还挡路就是空气墙（历史 bug 复发点）。
/// 当前基线：把 12 种"h+1/h+2 无立绘"的 kind 全部放开（见下面逐 kind 的规则表）。
#[inline]
pub fn visibly_blocks(b: Block) -> bool {
    b.solid()
        && !matches!(
            b,
            Block::Path
                | Block::PlankFloor
                | Block::Flower
                | Block::FlowerWhite
                | Block::FlowerPink
                | Block::GrassDark
                | Block::Mud
                // ---- 2026-12-05 空气墙修复：以下都是"贴地装饰" ----
                // 渲染每列只画**顶层一格**，这些方块放在 `h+1` 时只会被画成一格贴地
                // 像素（蘑菇/南瓜/碎石/苔藓在画面上就是"地上一块斑点"），玩家看起来
                // 是平地，`solid()` 却返回 true → 走过去被挡住 = 用户报的"空气墙"。
                // 群系微结构有 425 处、洞穴里还有成片碎石，所以用户会"遇见很多"。
                // 规则（写进文档，防复发）：**在只画顶层格的渲染下，h+1 的方块要么别挡路，
                // 要么必须被画成有明显高度感的物件**（有立绘的见 `rendered_as_obstacle`）。
                | Block::MushroomCap
                | Block::MushroomStem
                | Block::Pumpkin
                | Block::Rubble
                | Block::Moss
                // ---- 2026-12-05 空气墙收尾：五个"h+1/h+2 没有立绘"的 kind ----
                // 判据（与 `render2d::draw_world` 的立绘 pass 一致）：立绘 pass ③ 只对
                // `above ∈ {Wood, Roof, RoofGrey, RoofBrown, Fence, Glow}` 画精灵；地表 tile
                // 只取 `height_at` 那一格（`let b = if top == Air { Grass } else { top }`）。
                // 所以下面这些 kind 放在脚/头层时画面上**一格像素都不多出来** → 一律不挡路。
                //
                // 逐 kind 规则（一行一条，改之前先回来看这里）：
                //   · Leaf    = 树冠：悬在相邻格 h+1/h+2，无立绘 → **永不挡**。
                //               树干 `Wood` 仍挡路，所以"树依然挡人"，少掉的只是树冠边缘的空气墙。
                //   · Stone   = 野外石柱/石林（`stone_forest`、Badlands 石柱）、石阵立石顶、
                //               坑口石圈顶、洞穴顶盖：h+1 无立绘 → **永不挡**。
                //               洞壁（腔体/支洞）整体在地表以下（`roof_y+1 ≤ surface-3`，
                //               玩家 Y 由 `surface_y` 绑在地表），放开本 kind 不会打开洞穴侧壁；
                //               洞口地框是 `StoneBrick/Pillar`（有立绘）→ 门框仍挡。
                //   · Grave   = 墓碑/石碑（村庄 2 格高 + 塔基 1 格）：h+1/h+2 无立绘 → **永不挡**；
                //               底座 `StoneBrick` 在地表层（y == h），不受本函数影响。
                //   · Crystal = 水晶矿簇 / 石阵祭坛柱：无立绘 → **永不挡**；
                //               祭坛四周 `StoneBrick` 平台在 h+1 仍挡 → 祭坛本体依旧进不去。
                //   · Dirt    = 野外土堆：无立绘 → **永不挡**（房子地基在 footprint 内，另有整栋贴图）。
                | Block::Leaf
                | Block::Stone
                | Block::Grave
                | Block::Crystal
                | Block::Dirt
        )
}

/// 渲染口径（只给探针/单测当"真值"，不参与运行期判定）：
/// 这一格在画面上**看起来**是不是挡路的东西。用于量化"视觉上无遮挡却被挡"。
#[inline]
pub fn rendered_as_obstacle(h: i32, y: i32, b: Block) -> bool {
    if !b.solid() {
        return false; // Air 会被渲染成草地 tile，水会画水面 —— 都不"立"东西
    }
    if y == h {
        // 地表那一格：渲染画的是它的 tile。水画成水面（明显不是走道），其余都是一块平地砖。
        return b == Block::Water;
    }
    // 地表之上：只有这些 kind 有立绘
    matches!(
        b,
        Block::Wood
            | Block::Roof
            | Block::RoofGrey
            | Block::RoofBrown
            | Block::Fence
            | Block::Glow
            | Block::Plank
            | Block::Beam
            | Block::Pillar
            | Block::StoneBrick
    )
}

#[inline]
fn hash3(x: i32, y: i32, z: i32) -> u32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B9)
        ^ (y as u32).wrapping_mul(0x85EB_CA6B)
        ^ (z as u32).wrapping_mul(0xC2B2_AE35);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2545_F491);
    h ^= h >> 13;
    h
}

// 6 个面：法线、4 个顶点偏移（按逆时针）、面亮度
const FACES: [([i32; 3], [[f32; 3]; 4], f32); 6] = [
    ([0, 1, 0], [[0.0, 1.0, 0.0], [0.0, 1.0, 1.0], [1.0, 1.0, 1.0], [1.0, 1.0, 0.0]], 1.00),
    ([0, -1, 0], [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 0.0, 1.0], [0.0, 0.0, 1.0]], 0.46),
    ([1, 0, 0], [[1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [1.0, 1.0, 1.0], [1.0, 0.0, 1.0]], 0.80),
    ([-1, 0, 0], [[0.0, 0.0, 1.0], [0.0, 1.0, 1.0], [0.0, 1.0, 0.0], [0.0, 0.0, 0.0]], 0.68),
    ([0, 0, 1], [[0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [1.0, 1.0, 1.0], [0.0, 1.0, 1.0]], 0.90),
    ([0, 0, -1], [[1.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.0]], 0.74),
];

// ---------------------------------------------------------------- chunk

struct Chunk {
    cx: i32,
    cz: i32,
    /// PAD × PAD × WORLD_H，索引 ((y*PAD + z+1) * PAD + (x+1))
    pad: Vec<Block>,
    meshes: Vec<Mesh>,
    tris: usize,
    /// 水面顶层格（局部坐标），用于画波动高光
    water_top: Vec<(i32, i32, i32)>,
}

impl Chunk {
    #[inline]
    fn get(&self, x: i32, y: i32, z: i32) -> Block {
        if y < 0 || y >= WORLD_H {
            return Block::Air;
        }
        let px = x + 1;
        let pz = z + 1;
        if px < 0 || pz < 0 || px >= PAD || pz >= PAD {
            return Block::Air;
        }
        self.pad[((y * PAD) + pz) as usize * PAD as usize + px as usize]
    }

    fn build(&mut self) {
        let ox = self.cx * CHUNK;
        let oz = self.cz * CHUNK;
        let mut meshes: Vec<Mesh> = Vec::new();
        let mut verts: Vec<Vertex> = Vec::with_capacity(MAX_VERTS.min(16_384));
        let mut idx: Vec<u16> = Vec::with_capacity(verts.capacity() * 3 / 2);
        let mut tris = 0usize;
        let mut water_top: Vec<(i32, i32, i32)> = Vec::new();

        for y in 0..WORLD_H {
            for z in 0..CHUNK {
                for x in 0..CHUNK {
                    let b = self.get(x, y, z);
                    if b == Block::Water && self.get(x, y + 1, z) == Block::Air {
                        water_top.push((x, y, z));
                    }
                    if !b.solid() {
                        continue;
                    }
                    let (br, bg, bb) = b.base();
                    // 逐方块轻微色差，避免大片纯色（像素风的关键手感）
                    let n = hash3(ox + x, y, oz + z);
                    let jitter = 0.90 + ((n & 0xFF) as f32 / 255.0) * 0.20;
                    let glow = b.glowing();

                    for (d, verts_off, shade) in FACES.iter() {
                        let nb = self.get(x + d[0], y + d[1], z + d[2]);
                        if nb.solid() {
                            continue;
                        }
                        // 相邻半透明水面：只画一次（水侧不画）
                        if b == Block::Water && nb == Block::Water {
                            continue;
                        }
                        let mut shade = *shade;
                        if glow {
                            shade = 1.0;
                        } else {
                            // 简易 AO：面外侧上方有实心则压暗
                            let above = self.get(x + d[0], y + d[1] + 1, z + d[2]);
                            if above.solid() {
                                shade *= 0.86;
                            }
                        }
                        let s = shade * jitter;
                        let col = [
                            (br * s * 255.0).clamp(0.0, 255.0) as u8,
                            (bg * s * 255.0).clamp(0.0, 255.0) as u8,
                            (bb * s * 255.0).clamp(0.0, 255.0) as u8,
                            255,
                        ];
                        let base_v = verts.len() as u16;
                        for off in verts_off.iter() {
                            verts.push(Vertex {
                                position: vec3(
                                    (ox + x) as f32 + off[0],
                                    y as f32 + off[1],
                                    (oz + z) as f32 + off[2],
                                ),
                                uv: Vec2::ZERO,
                                color: col,
                                normal: Vec4::ZERO,
                            });
                        }
                        idx.extend_from_slice(&[
                            base_v,
                            base_v + 1,
                            base_v + 2,
                            base_v,
                            base_v + 2,
                            base_v + 3,
                        ]);
                        tris += 2;

                        if verts.len() >= MAX_VERTS {
                            meshes.push(Mesh {
                                vertices: std::mem::take(&mut verts),
                                indices: std::mem::take(&mut idx),
                                texture: None,
                            });
                            verts.reserve(16_384);
                            idx.reserve(24_576);
                        }
                    }
                }
            }
        }
        if !verts.is_empty() {
            meshes.push(Mesh { vertices: verts, indices: idx, texture: None });
        }
        self.meshes = meshes;
        self.tris = tris;
        self.water_top = water_top;
    }
}

// ---------------------------------------------------------------- 列缓存
//
// 为什么需要：未加载 chunk 的 `block()` 会退化成 `gen.sample_block`，而它内部要重建
// **整列**地形（`Gen::column`：7 次 f64 Perlin + 43 次锚点 HashMap 探测 + 特征叠加，
// 冷列 p90 ~16µs、温列 ~0.9µs）。渲染层每帧要对可见区每个格问 2~8 次方块（断崖阴影、
// 树/房/灯、地表装饰、库房摆件、房子扫描、水面）—— 一屏约 1500 格 → 3~6k 次询问/帧。
// 静态时视野恰好压在那 9 块已生成 chunk 上，便宜；一旦走动，视野滑出已加载区，
// 每帧多出约 2.7k 次「整列重建」→ 帧时间 +2.5ms（实测 414×896：16.5ms → 25.2ms），
// 这就是"一移动就掉到 30fps"的根因。
//
// 做法：给过程式采样加一层**有界**的 (x,z) → (地表高度, 整列) 缓存。
//   · 两代哈希表：`cur` 装满后整体降级成 `prev`，再过一代直接丢弃 —— 淘汰 O(1)，
//     不需要扫表找 LRU，也不会在走动时突然清空（最多丢最老一代）。
//   · 容量 4096 列（单列 64B），一代 ≈ 0.3MB，两代 ≈ 0.7MB 封顶，与探索距离无关。
//   · `height()` 与 `column()` 都是 (seed, forced 村庄/池塘) 的纯函数、运行期不再被改写，
//     所以缓存值与现算值逐位相同（`column()` 内部还会走 `last_col` 单槽缓存）。
struct ColCache {
    cur: HashMap<u64, (i16, Option<Rc<gen::Column>>)>,
    prev: HashMap<u64, (i16, Option<Rc<gen::Column>>)>,
}

impl ColCache {
    #[inline]
    fn key(x: i32, z: i32) -> u64 {
        ((x as u32 as u64) << 32) | (z as u32 as u64)
    }

    #[inline]
    fn get(&self, k: u64) -> Option<(i32, Option<Rc<gen::Column>>)> {
        if let Some(v) = self.cur.get(&k) {
            return Some((v.0 as i32, v.1.clone()));
        }
        if let Some(v) = self.prev.get(&k) {
            return Some((v.0 as i32, v.1.clone()));
        }
        None
    }

    fn grow(&mut self) {
        if self.cur.len() >= COL_CACHE_MAX {
            self.prev = std::mem::take(&mut self.cur);
        }
    }

    /// 只登记地表高度（高度查询远比列查询频繁，先占位）
    fn put_h(&mut self, k: u64, h: i32) {
        self.grow();
        self.cur.insert(k, (h as i16, None));
    }

    /// 补齐/更新整列
    fn put_col(&mut self, k: u64, h: i32, c: Rc<gen::Column>) {
        self.grow();
        self.cur.insert(k, (h as i16, Some(c)));
    }
}

// ---------------------------------------------------------------- world

pub struct World {
    pub seed: u64,
    gen: Gen,
    chunks: HashMap<(i32, i32), Chunk>,
    /// 待生成队列（按到中心的曼哈顿距离**降序**，`pop()` 取最近的一个）
    queue: Vec<(i32, i32)>,
    /// 队列成员表，O(1) 去重（原来每次 ensure_loaded 都线性扫队列，半径大时是 O(n²)）
    queued: std::collections::HashSet<(i32, i32)>,
    tris: usize,
    spawn: Vec3,
    /// 过程式采样的列缓存（未加载 chunk 的 `block`/`height_at` 走它）
    cols: std::cell::RefCell<ColCache>,
}

impl World {
    pub fn new(seed: u64) -> Self {
        let mut gen = Gen::new(seed);
        // 出生点周围强制一个村庄，玩家一睁眼就能看到建筑
        gen.force_village(0, 0);
        gen.force_village(1, 1);
        // 池塘在出生点确定后再挖（否则会被村庄建筑覆盖）

        let mut w = World {
            seed,
            gen,
            chunks: HashMap::new(),
            queue: Vec::new(),
            queued: std::collections::HashSet::new(),
            tris: 0,
            spawn: vec3(8.5, 40.0, 8.5),
            cols: std::cell::RefCell::new(ColCache {
                cur: HashMap::new(),
                prev: HashMap::new(),
            }),
        };
        // 出生点：从原点向外螺旋找一块能站的陆地
        let mut found = None;
        'out: for r in 12..44i32 {
            for dz in -r..=r {
                for dx in -r..=r {
                    if dx.abs() != r && dz.abs() != r {
                        continue;
                    }
                    let x = dx;
                    let z = dz;
                    if w.surface_ok(x, z) {
                        found = Some(vec3(x as f32 + 0.5, w.ground_y(x, z), z as f32 + 0.5));
                        break 'out;
                    }
                }
            }
        }
        if let Some(p) = found {
            w.spawn = p;
        }
        // 出生点旁边挖一个池塘（可见水面 / 浅滩 / 岸边）
        {
            let px = w.spawn.x as i32 + 5;
            let pz = w.spawn.z as i32 + 3;
            w.gen.force_pond(px, pz, 5, 4);
        }

        // 进场前同步铺好出生点附近的 3×3 chunk，避免开局几帧"虚空"
        w.ensure_loaded(IVec2::new(0, 0), 1);
        for _ in 0..9 {
            w.tick(1);
        }
        w
    }

    // ---- 流式加载 ----

    /// 排队生成以 center 为中心的 chunk；每帧由 `tick` 消费少量，避免卡顿
    /// `center_tile` 接受 `IVec2` 或 `(i32, i32)` 世界格坐标（`ChunkCenter`）。
    pub fn ensure_loaded<C: ChunkCenter>(&mut self, center_tile: C, radius: i32) {
        let (ctx, ctz) = center_tile.center_tile();
        let ccx = ctx.div_euclid(CHUNK);
        let ccz = ctz.div_euclid(CHUNK);
        for dz in -radius..=radius {
            for dx in -radius..=radius {
                let k = (ccx + dx, ccz + dz);
                if self.chunks.contains_key(&k) {
                    continue;
                }
                if self.queued.insert(k) {
                    self.queue.push(k);
                }
            }
        }
        // 近的优先：按距离**降序**排，`tick` 用 pop() 从尾部取，拿到的就是最近的一格。
        // （原来是升序 + pop，实际先生成最远的一圈 —— 预算不够时生成的全是马上要被
        //   卸载的远处 chunk，白白浪费帧时间；改成降序后生成量直接跟着视野走。）
        self.queue.sort_by_key(|(x, z)| -((x - ccx).abs() + (z - ccz).abs()));
    }

    /// 每帧调用：最多生成 budget 个 chunk
    pub fn tick(&mut self, budget: usize) {
        for _ in 0..budget {
            let Some((cx, cz)) = self.queue.pop() else { return };
            self.queued.remove(&(cx, cz));
            if self.chunks.contains_key(&(cx, cz)) {
                continue;
            }
            let mut pad = vec![Block::Air; (PAD * PAD * WORLD_H) as usize];
            for pz in -1..=CHUNK {
                for px in -1..=CHUNK {
                    let wx = cx * CHUNK + px;
                    let wz = cz * CHUNK + pz;
                    let col = self.gen.column(wx, wz);
                    let pi = pz + 1;
                    let pj = px + 1;
                    for y in 0..WORLD_H {
                        pad[((y * PAD) + pi) as usize * PAD as usize + pj as usize] = col[y as usize];
                    }
                }
            }
            let mut chunk = Chunk {
                cx,
                cz,
                pad,
                meshes: Vec::new(),
                tris: 0,
                water_top: Vec::new(),
            };
            chunk.build();
            self.tris += chunk.tris;
            self.chunks.insert((cx, cz), chunk);
        }
    }

    /// 卸载远处 chunk：tile 数据（`Chunk.pad`）、网格、水面表整块释放，返回释放的 chunk 数。
    ///
    /// 地形是**确定性可重算**的（`gen::Gen` 只依赖 seed 派生的哈希 + Perlin，无全局 RNG，
    /// 脚手架 `forced` 村庄 / `ponds` 池塘存在 Gen 上且不随卸载丢失），因此卸载后再走进来
    /// 得到的方块与第一次完全一致 —— `self_determinism` 自测覆盖了这一点。
    ///
    /// 保留半径 = `keep_radius + 1`（比加载半径多一圈，避免在边界上反复生成/卸载）。
    /// `center` 接受 `(i32, i32)` 世界格坐标，也接受 `IVec2`（旧调用点）。
    pub fn unload_far<C: ChunkCenter>(&mut self, center: C, keep_radius: i32) -> usize {
        let (ctx, ctz) = center.center_tile();
        let ccx = ctx.div_euclid(CHUNK);
        let ccz = ctz.div_euclid(CHUNK);
        let keep = keep_radius + 1;
        let mut drop: Vec<(i32, i32)> = Vec::new();
        let mut tris_lost = 0usize;
        for (k, c) in self.chunks.iter() {
            if (k.0 - ccx).abs() > keep || (k.1 - ccz).abs() > keep {
                tris_lost += c.tris;
                drop.push(*k);
            }
        }
        let freed = drop.len();
        if freed > 0 {
            for k in drop {
                self.chunks.remove(&k);
            }
            self.tris = self.tris.saturating_sub(tris_lost);
            self.gen.prune((ccx, ccz), keep);
        }
        self.queue
            .retain(|(x, z)| (x - ccx).abs() <= keep_radius && (z - ccz).abs() <= keep_radius);
        self.queued = self.queue.iter().copied().collect();
        freed
    }

    /// 当前驻留内存的 chunk 数（= `stats().0`，提供给流式/存档层单独用）
    pub fn loaded_chunk_count(&self) -> usize {
        self.chunks.len()
    }

    /// 驻留 chunk 数据的内存估算（tile pad + 网格顶点/索引 + 水面表）
    pub fn memory_bytes(&self) -> usize {
        let mut n = 0usize;
        for c in self.chunks.values() {
            n += c.pad.len() * std::mem::size_of::<Block>();
            for m in c.meshes.iter() {
                n += m.vertices.len() * std::mem::size_of::<Vertex>();
                n += m.indices.len() * std::mem::size_of::<u16>();
            }
            n += c.water_top.len() * std::mem::size_of::<(i32, i32, i32)>();
        }
        n
    }

    pub fn stats(&self) -> (usize, usize) {
        (self.chunks.len(), self.tris)
    }

    // ---- 查询 ----

    #[inline]
    pub fn block(&self, x: i32, y: i32, z: i32) -> Block {
        if y < 0 || y >= WORLD_H {
            return Block::Air;
        }
        let cx = x.div_euclid(CHUNK);
        let cz = z.div_euclid(CHUNK);
        match self.chunks.get(&(cx, cz)) {
            Some(c) => c.get(x - cx * CHUNK, y, z - cz * CHUNK),
            None => self.proc_block(x, y, z),
        }
    }

    /// 远距离 LOD 数据接口（只出数据，渲染由调用方决定）。
    ///
    /// `(cx, cz)` 是 `step×step` 格补丁的**左上角世界格坐标**，`step` 是降采样步长
    /// （1 / 2 / 4 …；1 = 单格地表）。返回该补丁的代表方块（中心 + 两对角多数票），
    /// 语义与 `sample_block` 的「地表那一格」一致，但**不套特征层**（不含树/房/地标），
    /// 也不会因 chunk 是否加载而改变 —— 纯地形，稳定性由 seed 保证。
    ///
    /// 返回 `None`：`step < 1`，或补丁锚点在 4096×4096 设计窗口（`in_world`）之外。
    /// 成本：`lod_cache` 命中 ≈ 0.05µs，未命中 ≈ 3 次地表快路径（实测 < 2µs）。
    #[inline]
    pub fn lod_sample(&self, cx: i32, cz: i32, step: i32) -> Option<Block> {
        if step < 1 || !in_world(cx, cz) {
            return None;
        }
        Some(self.gen.lod_block(cx, cz, step))
    }

    /// 纯地表方块（不含树/房/地标等特征层），`gen` 的表列快路径。
    /// 远景 LOD、大地图缩略用它比 `sample_block` 便宜一个量级。
    #[inline]
    pub fn surface_sample(&self, x: i32, z: i32) -> Block {
        self.gen.surface_block(x, z)
    }

    /// 地形高度（不含建筑/装饰）
    #[inline]
    pub fn height_at(&self, x: i32, z: i32) -> i32 {
        let k = ColCache::key(x, z);
        if let Some((h, _)) = self.cols.borrow().get(k) {
            return h;
        }
        let h = self.gen.height(x, z);
        // 高度单独命中时先只放高度（列等真要用到时再建）—— 用空列占位代价太高，
        // 所以这里只登记高度：`proc_block` 需要列时会发现列缺省再补建。
        self.cols.borrow_mut().put_h(k, h);
        h
    }

    /// 未加载 chunk 的方块查询：走有界列缓存，语义与 `Gen::sample_block` 完全一致。
    #[inline]
    fn proc_block(&self, x: i32, y: i32, z: i32) -> Block {
        if y < 0 || y >= WORLD_H {
            return Block::Air;
        }
        let k = ColCache::key(x, z);
        let hit = self.cols.borrow().get(k);
        let (h, col) = match hit {
            Some((h, Some(c))) => (h, c),
            Some((h, None)) => {
                let c = Rc::new(self.gen.column(x, z));
                self.cols.borrow_mut().put_col(k, h, c.clone());
                (h, c)
            }
            None => {
                let h = self.gen.height(x, z);
                let c = Rc::new(self.gen.column(x, z));
                self.cols.borrow_mut().put_col(k, h, c.clone());
                (h, c)
            }
        };
        // 与 sample_block 的三条快路径逐条对齐（深部石层 / 高处空气 / 列内取值）
        if y <= h - 6 {
            return Block::Stone;
        }
        if y > h + 12 {
            return Block::Air;
        }
        col.get(y as usize).copied().unwrap_or(Block::Air)
    }

    fn terrain_top(&self, x: i32, z: i32) -> (i32, Block) {
        let h = self.gen.height(x, z);
        let b = self.gen.sample_block(x, h, z);
        (h, b)
    }

    /// 出生点判定：陆地 + 上方 3 格净空（不在房子/树里）
    fn surface_ok(&self, x: i32, z: i32) -> bool {
        let (h, b) = self.terrain_top(x, z);
        if h <= SEA_LEVEL + 1 || !b.solid() || b == Block::Water {
            return false;
        }
        for y in (h + 1)..=(h + 3) {
            let bb = self.gen.sample_block(x, y, z);
            if bb.solid() {
                return false;
            }
        }
        true
    }

    fn ground_y(&self, x: i32, z: i32) -> f32 {
        self.gen.height(x, z) as f32 + 1.0
    }

    /// 世界 XZ 处的地面高度（角色脚底 Y）
    pub fn surface_y(&self, x: f32, z: f32) -> f32 {
        let tx = x.floor() as i32;
        let tz = z.floor() as i32;
        let h = self.height_at(tx, tz);
        // 若地表被建筑/树占据，站到其顶部（允许走屋顶窄道会是 bug，所以只在低层实心时抬高）
        let mut top = h;
        for y in (h + 1)..(h + 4).min(WORLD_H) {
            let b = self.block(tx, y, tz);
            if b.solid() && matches!(b, Block::PlankFloor | Block::Plank | Block::Path | Block::StoneBrick | Block::Pillar) {
                top = y;
            } else {
                break;
            }
        }
        top as f32 + 1.0
    }

    /// 该 XZ 是否可通行（水、墙、树干、屋顶不可）
    ///
    /// 语义单一来源：`walkable == blocker_at().is_none()`，探针与单测都走同一条判定，
    /// 不再出现「复用一份近似实现」导致的两张表漂移。
    pub fn walkable(&self, x: f32, z: f32) -> bool {
        // 探针挂点（native only、纯打印）：`walkable` 玩家/怪每帧都要问一次，
        // 120 次 ≈ 120 帧，是这个世界里唯一"每帧必到"的只读入口
        // （真·帧回调在 main / render2d / game，全是本轮禁改文件）。
        #[cfg(not(target_arch = "wasm32"))]
        self.cave_probe_tick(x.floor() as i32, z.floor() as i32);
        self.blocker_at(x, z).is_none()
    }

    /// 通行性诊断：`None` = 可走；`Some((y, kind))` = 被这一格挡住（y 是阻挡方块的层号）。
    ///
    /// 判据 = **渲染看得见的东西**才许挡路（见 `visibly_blocks`）：
    ///   · 地面（`height_at` 那一层）必须实心且不是水；
    ///   · 脚/头两层只认同一份"视觉上真的立着一块东西"的集合。
    /// 渲染层只画「地表那一格的 tile + Wood/Roof/Fence/Glow 立绘 + 房子」，所以
    /// 任何不在那个集合里的方块放在脚/头层 = 玩家看不见却走不过去（空气墙）。
    pub fn blocker_at(&self, x: f32, z: f32) -> Option<(i32, Block)> {
        let tx = x.floor() as i32;
        let tz = z.floor() as i32;
        let h = self.height_at(tx, tz);
        let ground = self.block(tx, h, tz);
        // ---- 2026-12-05 空气墙修复（探针实测：41/41 次被挡都是这一条）----
        // 渲染侧对 `h` 层的取块是 `let b = if top == Air { Grass } else { top }`
        // （render2d.rs:1334 / 1599）→ **Air 地表会被画成草地**，玩家看起来就是平地。
        // 而旧判定 `!ground.solid()` 把 Air 当"不可通行" → 画着草地却走不过去 = 空气墙。
        // 语义修正：**挡路要跟画面一致** —— 只有水（画成水面、显然不是走道）挡；
        // 地表是 Air 的列一律按"草地"处理，可通行。
        if ground == Block::Water {
            return Some((h, ground));
        }
        // 脚部与头部空间：只认"视觉上真的挡路"的方块
        for y in [h + 1, h + 2] {
            let b = self.block(tx, y, tz);
            if visibly_blocks(b) {
                return Some((y, b));
            }
        }
        None
    }

    /// 该列地表（`height_at` 那一层）的方块与层号 —— 探针/单测用，与渲染取 tile 的口径一致
    #[inline]
    pub fn top_at(&self, x: i32, z: i32) -> (i32, Block) {
        let h = self.height_at(x, z);
        (h, self.block(x, h, z))
    }

    /// 小地图采样：0 水 / 1 沙 / 2 草 / 3 石雪山 / 4 结构 / 5 地标遗迹
    /// 该 XZ 列最高的实心方块 y（含建筑/树），用于相机避让
    pub fn top_solid_y(&self, x: f32, z: f32) -> i32 {
        let tx = x.floor() as i32;
        let tz = z.floor() as i32;
        let h = self.height_at(tx, tz);
        let mut top = h;
        for y in (h + 1)..WORLD_H {
            if self.block(tx, y, tz).solid() {
                top = y;
            }
        }
        top
    }

    pub fn minimap_sample(&self, x: i32, z: i32) -> u8 {
        // 地标（石阵/塔基/枯树林）中心 5 格内标成 5
        if let Some((_, cx, cz)) = self.gen.landmark_at(x, z) {
            if (x - cx).abs() <= 5 && (z - cz).abs() <= 5 {
                return 5;
            }
        }
        let (h, b) = self.terrain_top(x, z);
        let above = self.block(x, h + 1, z);
        if above.solid() && !matches!(above, Block::Leaf) {
            return 4;
        }
        match b {
            Block::Water => 0,
            Block::Sand => 1,
            Block::Grass | Block::Moss | Block::Path => 2,
            // 沼泽泥坑 / 群系地表：仍算「地面」色（不要落进兜底）
            Block::Mud => 2,
            // 矿洞入口/采坑：地表被挖穿（Air）+ 石框石砖 + 碎石，统一算「岩石」色
            Block::Snow
            | Block::Stone
            | Block::Rubble
            | Block::StoneBrick
            | Block::Pillar
            | Block::Grave
            | Block::Air => 3,
            // 洞底微光（Crystal/Glow）当兴趣点/结构色，不落进兜底
            Block::Crystal | Block::Glow => 4,
            // 微结构（倒木/蘑菇/碎石堆在 h+1，走上面的 `above.solid()` 结构色；
            // 这里补地表级别的 Wood/Leaf 兜底，避免新增方块落到 `_ => 2` 的未映射感）
            Block::Wood | Block::Leaf | Block::MushroomCap | Block::MushroomStem => 4,
            _ => 2,
        }
    }

    // ---- 洞穴内容（只出数据，实体由 game 侧刷）----

    /// 附近的洞穴入口（扫 3×3 锚点，取离 (x,z) 最近的一个洞口）
    pub fn cave_near(&self, x: f32, z: f32) -> Option<Rc<gen::CaveInfo>> {
        let (px, pz) = (x.floor() as i32, z.floor() as i32);
        let (acx, acz) = (px.div_euclid(CHUNK), pz.div_euclid(CHUNK));
        let mut best: Option<(Rc<gen::CaveInfo>, i32)> = None;
        for dz in -1..=1 {
            for dx in -1..=1 {
                if let Some(c) = self.gen.cave(acx + dx, acz + dz) {
                    let d = (c.mouth.0 - px).abs().max((c.mouth.1 - pz).abs());
                    if best.as_ref().map_or(true, |b| d < b.1) {
                        best = Some((c, d));
                    }
                }
            }
        }
        best.map(|b| b.0)
    }

    /// 枚举锚点范围 [cx0..=cx1] × [cz0..=cz1] 内的全部洞穴（流式加载时可用来补刷实体）
    pub fn caves_in_range(&self, cx0: i32, cz0: i32, cx1: i32, cz1: i32) -> Vec<Rc<gen::CaveInfo>> {
        let mut out = Vec::new();
        for cz in cz0..=cz1 {
            for cx in cx0..=cx1 {
                if let Some(c) = self.gen.cave(cx, cz) {
                    out.push(c);
                }
            }
        }
        out
    }

    /// 只读访问器：拿生成器本身（洞内微结构的 A/B 单测要 `set_cave_decor(false)`）。
    /// **只读**：不改 World 的任何状态，也不参与任何判定。
    pub fn gen(&self) -> &gen::Gen {
        &self.gen
    }

    /// 探针：`XSJ_CAVE_PROBE=1`（native only）每 120 次洞穴查询打一行
    /// `[cave] stalactites=N puddles=N rubble=N in_region=Y/N`。
    ///
    /// 挂在这里的原因：真·帧回调在 `main.rs` / `render2d.rs` / `game/**`（本轮全线禁改），
    /// 而 `caves_in_range` 是 HUD/采矿走的**只读**查询 —— 每档 120 次 ≈ 120 帧。
    /// 另外**状态一变立刻补一行**（进/出洞穴区域时计数会跳），这样一次跑动就能看到
    /// "洞外 0/0/0 N" 与 "洞内真计数 Y" 两行，便于验收对账。
    /// 只打印，不改任何世界状态；`in_region` = "查询范围中心（≈玩家所在格）落在腔体 ±2 内"。
    #[cfg(not(target_arch = "wasm32"))]
    fn cave_probe_tick(&self, fx: i32, fz: i32) {
        use std::sync::atomic::{AtomicU32, Ordering};
        use std::sync::{Mutex, OnceLock};
        static ON: OnceLock<bool> = OnceLock::new();
        static N: AtomicU32 = AtomicU32::new(0);
        static AT: AtomicU32 = AtomicU32::new(0);
        static LAST: Mutex<u64> = Mutex::new(0);
        if !*ON.get_or_init(|| std::env::var("XSJ_CAVE_PROBE").is_ok()) {
            return;
        }
        let (decor, in_region) = match self.cave_near(fx as f32, fz as f32) {
            Some(c) => {
                let (x0, z0, x1, z1) = c.chamber;
                let inr = fx >= x0 - 2 && fx <= x1 + 2 && fz >= z0 - 2 && fz <= z1 + 2;
                (c.decor.clone(), inr)
            }
            None => (gen::CaveDecor::default(), false),
        };
        let line = decor.probe_line(in_region);
        // FNV-1a：只要这一行的内容变了就补打
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for b in line.as_bytes() {
            h ^= *b as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        let n = N.fetch_add(1, Ordering::Relaxed);
        let last = LAST.lock().map(|v| *v).unwrap_or(0);
        let since = n.wrapping_sub(AT.load(Ordering::Relaxed));
        // 变 N 不补打（怪物也在问 `walkable`，会让 Y/N 抖）；进洞（变 Y）立即补一行，
        // 其余按 120 次一档打
        if n % 120 == 0 || (h != last && since >= 24 && in_region) {
            println!("{line}");
            if let Ok(mut v) = LAST.lock() {
                *v = h;
            }
            AT.store(n, Ordering::Relaxed);
        }
    }
    #[cfg(target_arch = "wasm32")]
    fn cave_probe_tick(&self, _fx: i32, _fz: i32) {}

    /// 有宝箱的洞穴标记位（(x,y,z)，y 在地板上方一格；实体自己刷）
    pub fn caves_with_chest(&self, cx0: i32, cz0: i32, cx1: i32, cz1: i32) -> Vec<(i32, i32, i32)> {
        self.caves_in_range(cx0, cz0, cx1, cz1)
            .iter()
            .filter_map(|c| c.chest)
            .collect()
    }

    /// 怪物巢穴位（(x,y,z)）
    pub fn cave_nests(&self, cx0: i32, cz0: i32, cx1: i32, cz1: i32) -> Vec<(i32, i32, i32)> {
        let mut out = Vec::new();
        for c in self.caves_in_range(cx0, cz0, cx1, cz1).iter() {
            out.extend(c.nests.iter().copied());
        }
        out
    }

    /// 玩家附近的稀有地标（名字, 中心）
    pub fn landmark_near(&self, x: f32, z: f32) -> Option<(&'static str, i32, i32)> {
        self.gen.landmark_at(x as i32, z as i32)
    }

    pub fn spawn_point(&self) -> Vec3 {
        self.spawn
    }

    pub fn seed(&self) -> u64 {
        self.seed
    }

    // ---- 渲染 ----

    pub fn draw(&self, cam: &Camera3D) {
        let c = cam.target;
        let max_d = (CHUNK as f32) * 8.5;
        // 水面高光总预算（防止大湖把 draw call 打爆）
        let mut water_budget = 220i32;
        for (k, ch) in self.chunks.iter() {
            let ox = (k.0 * CHUNK) as f32 + CHUNK as f32 * 0.5;
            let oz = (k.1 * CHUNK) as f32 + CHUNK as f32 * 0.5;
            let dx = ox - c.x;
            let dz = oz - c.z;
            if dx * dx + dz * dz > max_d * max_d {
                continue;
            }
            let _ = ch.cx;
            let _ = ch.cz;
            for m in ch.meshes.iter() {
                draw_mesh(m);
            }
            // 水面波动高光：抽样画浮动薄片（每格约 1/4 取样，控制 draw call）
            let t = get_time() as f32;
            let mut n = 0usize;
            for (lx, ly, lz) in ch.water_top.iter() {
                n += 1;
                if n % 3 != 0 || water_budget == 0 {
                    continue;
                }
                let wx = (k.0 * CHUNK + lx) as f32;
                let wz = (k.1 * CHUNK + lz) as f32;
                // 用方块实际高度（湖底不平时不会浮空）
                let wy = *ly as f32 + 1.02 + (t * 1.6 + wx * 0.35 + wz * 0.28).sin() * 0.055;
                let a = 0.09 + 0.10 * (t * 2.1 + wx * 0.5).sin().abs();
                draw_cube(
                    vec3(wx + 0.5, wy, wz + 0.5),
                    vec3(0.96, 0.05, 0.96),
                    None,
                    Color::new(0.74, 0.87, 0.98, a),
                );
                water_budget -= 1;
            }
        }
    }
}

#[cfg(test)]
mod air_wall_tests {
    //! 空气墙回归门禁（纯逻辑，不依赖 xvfb / GPU：`World::new` 只生成方块数据）。
    //!
    //! 用户报的现象：「看着是平地却走不动」= **画面上没有任何东西立着，碰撞却挡路**。
    //! 2026-12-05 修复：`blocker_at` 曾经把"地表是 Air 的列"整列判为不可通行
    //! （`!ground.solid()` ⇒ Air 也算墙），而渲染把 Air 地表画成草地（`render2d.rs`
    //! 两处 `let b = if top == Air { Grass } else { top }`）→ 看着平、走不动。
    //!
    //! 本模块把"渲染到底看得见什么"写成可执行的判定（与 `render2d` 的绘制层一一对应）：
    //!   ① 地表那一格（`height_at` 层）：画成一块地砖；Air ⇒ 画成草地（所以 Air 绝不能挡）；
    //!   ② `h+1` 的立绘：树 `Wood`、篱笆 `Fence`、路灯 `Glow`、屋顶 `Roof*`
    //!      —— 与 `world::rendered_as_obstacle` 同一份白名单；
    //!   ③ 房子：`draw_houses` 用**整栋贴图**盖住 `roof_top` 的整个 footprint（含屋檐外扩 1 格），
    //!      所以 footprint 内的方块（`Dirt` 地基 / `Plank` 墙）玩家看得见"那是房子"；
    //!   ④ 水：画成水面，显然不是走道，但**看得见**。
    //! 除以上四种之外的方块挡路 = 空气墙。
    use super::*;

    /// 已登记、**本次不改**的"挡路但画面上只是一块平地"的方块。
    ///
    /// **2026-12-05 收尾后为空**：原来登记的 5 个 kind（`Leaf` 树冠 / `Stone` 石柱与洞穴顶盖 /
    /// `Grave` 墓碑 / `Crystal` 水晶簇 / `Dirt` 野外土堆）经过逐个"有没有立绘、洞穴里是不是
    /// 结构墙"的判定后**全部从 `visibly_blocks` 放开**（判据写在 `visibly_blocks` 的
    /// 逐 kind 规则表里，那是唯一来源）。实测两个 64×64 区域的"无立绘挡路"从 46 / 68
    /// （合计 114）降到 0 / 0。
    ///
    /// 表留着但是空的，含义变了：**此后任何"挡路但画面上没东西"的 kind 都算
    /// 未登记回归**（`above_unregistered` 直接爆红），不再有"登记一下就能过"的后门。
    const REGISTERED_INVISIBLE: [Block; 0] = [];

    /// 某格是否被"整栋房子"贴图盖住（`draw_houses` 的 footprint = `roof_top` 区域，
    /// 屋檐向外多画 0.12~0.26 格，所以按 ±1 格保守算）。
    fn in_house_footprint(w: &World, x: i32, z: i32) -> bool {
        for dz in -1..=1 {
            for dx in -1..=1 {
                let h = w.height_at(x + dx, z + dz);
                for y in (h + 1)..(h + 9) {
                    if matches!(w.block(x + dx, y, z + dz), Block::Roof | Block::RoofGrey | Block::RoofBrown) {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// 渲染口径：这一格在画面上**看起来**是否立着东西（用于判定"挡路是否合理"）。
    #[inline]
    fn visually_blocks(w: &World, x: i32, z: i32, h: i32, y: i32, b: Block) -> bool {
        // ④ 水：画成水面
        if b == Block::Water {
            return true;
        }
        // ① 地表 tile + ② h+1 立绘（与渲染/`rendered_as_obstacle` 同一份白名单）
        if rendered_as_obstacle(h, y, b) {
            return true;
        }
        // ③ 房子整栋贴图
        in_house_footprint(w, x, z)
    }

    #[derive(Debug, Default, Clone, Copy)]
    struct Scan {
        columns: usize,
        /// 地表（`height_at` 层）是 Air 的列数
        air_surface: usize,
        /// Air 地表 + 头顶（h+1/h+2）没有任何实体，**却仍被挡**的列数 —— 旧 bug 的精确形状
        air_open_blocked: usize,
        /// Air 地表被挡、但挡路方块在画面上毫无依据的列数
        air_surface_unjustified: usize,
        /// 挡路层 == 地表层、且画面上不可见的列数（旧判定下这一项会爆）
        ground_invisible: usize,
        /// 地表之上挡路、画面上不可见、且不在登记表里的列数
        above_unregistered: usize,
        /// 地表之上挡路、画面上不可见、但属于已登记欠账的列数（冻结基线，防扩大）
        above_registered: usize,
    }

    /// 分桶样本：每类违规各留前 5 条，失败信息里一眼看出是哪一类
    #[derive(Debug, Default, Clone)]
    struct Samples {
        air: Vec<String>,
        ground: Vec<String>,
        above: Vec<String>,
    }

    fn scan(w: &World, x0: i32, z0: i32, n: i32) -> (Scan, Samples) {
        let mut s = Scan::default();
        let mut samples = Samples::default();
        for z in z0..z0 + n {
            for x in x0..x0 + n {
                s.columns += 1;
                let h = w.height_at(x, z);
                let top = w.block(x, h, z);
                let blocker = w.blocker_at(x as f32 + 0.5, z as f32 + 0.5);

                if top == Block::Air {
                    s.air_surface += 1;
                    if let Some((y, b)) = blocker {
                        let solid_above = w.block(x, h + 1, z).solid() || w.block(x, h + 2, z).solid();
                        if !solid_above {
                            s.air_open_blocked += 1;
                        }
                        if !(visually_blocks(w, x, z, h, y, b) || REGISTERED_INVISIBLE.contains(&b)) {
                            s.air_surface_unjustified += 1;
                            if samples.air.len() < 5 {
                                samples.air.push(format!("Air 地表 ({x},{z}) h={h} 挡={b:?}"));
                            }
                        }
                        if !solid_above && samples.air.len() < 5 {
                            samples.air.push(format!("头顶全空 ({x},{z}) h={h} 挡={b:?}"));
                        }
                    }
                }

                let Some((y, b)) = blocker else { continue };
                if y == h {
                    // 地表层：只有水（看得见）才许挡。旧代码在这里返回 `Some((h, Air))` → 爆表。
                    if b != Block::Water && !rendered_as_obstacle(h, y, b) {
                        s.ground_invisible += 1;
                        if samples.ground.len() < 5 {
                            samples.ground.push(format!("({x},{z}) h={h} 挡={b:?} 地表={top:?}"));
                        }
                    }
                    continue;
                }
                if visually_blocks(w, x, z, h, y, b) {
                    continue;
                }
                if REGISTERED_INVISIBLE.contains(&b) {
                    s.above_registered += 1;
                    if samples.above.len() < 5 {
                        samples.above.push(format!("已登记 ({x},{z}) h={h} y={y} 挡={b:?} 地表={top:?}"));
                    }
                } else {
                    s.above_unregistered += 1;
                    if samples.above.len() < 5 {
                        samples.above.push(format!("未登记 ({x},{z}) h={h} y={y} 挡={b:?} 地表={top:?}"));
                    }
                }
            }
        }
        (s, samples)
    }

    fn join(v: &[String]) -> String {
        if v.is_empty() { "（无）".to_string() } else { v.join(" | ") }
    }

    /// 冻结基线：`(seed, x0, z0, 列数, 无立绘挡路数)`。
    /// 实测值来自当前代码；只允许**变小**，变大 = 空气墙在扩散。
    ///
    /// 2026-12-05 收尾：46 / 68（合计 114）→ **0 / 0**。五个 kind 全部按"无立绘 ⇒ 不挡路"
    /// 放开后，两个区域里已经没有任何"挡路但画面上没东西"的列（明细：
    /// Leaf 28+62、Crystal 8+5、Grave 2+0、Stone 8+1、Dirt 0+0）。基线下沉到 0 之后
    /// 这组常数只剩"防复发"作用：谁再让无立绘方块挡路，`above_unregistered` 立刻红。
    const FROZEN: [(u64, i32, i32, i32, usize); 2] = [
        (12345, 0, 0, 64, 0),
        (2026, 64, 64, 64, 0),
    ];

    // ------------------------------------------------------------------ 断言一

    /// ① Air 地表的列不许被"看不见的东西"挡住（旧 bug：整列判死）。
    #[test]
    fn air_surface_columns_are_walkable() {
        let t = std::time::Instant::now();
        let mut cols = 0usize;
        let mut air = 0usize;
        for &(seed, x0, z0, n, _) in FROZEN.iter() {
            let w = World::new(seed);
            let (s, sm) = scan(&w, x0, z0, n);
            cols += s.columns;
            air += s.air_surface;
            assert_eq!(
                s.air_open_blocked, 0,
                "Air 地表且头顶无实体却走不动 = 空气墙复发（旧判定 `!ground.solid()` 把 Air 当墙）：{}",
                join(&sm.air)
            );
            assert_eq!(
                s.air_surface_unjustified, 0,
                "Air 地表被挡，但画面上没有任何依据：{}",
                join(&sm.air)
            );
        }
        println!(
            "[air_wall] air_surface_columns_are_walkable: {cols} 列 / Air 地表 {air} 列 / {:?}",
            t.elapsed()
        );
    }

    // ------------------------------------------------------------------ 断言二

    /// ② 挡路必须看得见：凡被挡的列，挡路方块要么是 `Water`，要么 `rendered_as_obstacle`
    /// 为真，要么在房子 footprint 内；否则必须在 `REGISTERED_INVISIBLE` 登记表里。
    /// 「新出现的不可见挡路」= 0，登记表只许变干净。
    #[test]
    fn visible_obstacles_match_blockers() {
        let t = std::time::Instant::now();
        for &(seed, x0, z0, n, frozen) in FROZEN.iter() {
            let w = World::new(seed);
            let (s, sm) = scan(&w, x0, z0, n);
            assert_eq!(
                s.above_unregistered, 0,
                "seed={seed} 区域起点({x0},{z0}) {n}×{n}：出现未登记的「挡路但看不见」方块（{}）",
                join(&sm.above)
            );
            assert!(
                s.above_registered <= frozen,
                "seed={seed}：已登记的不可见挡路从 {frozen} 涨到 {}（空气墙在扩散）{}",
                s.above_registered,
                join(&sm.above)
            );
        }
        println!(
            "[air_wall] visible_obstacles_match_blockers: {} 个区域 × 64×64 / {:?}",
            FROZEN.len(),
            t.elapsed()
        );
    }

    // ------------------------------------------------------------------ 断言三

    /// ③ 大区域扫：**挡路但不可见 == 0**（地表层 + 未登记类）：
    ///    · `ground_invisible == 0` —— 这次的空气墙就是这一类，旧代码下这里会是几百；
    ///    · `above_unregistered == 0` —— 以后谁再往 `h+1/h+2` 放"没立绘"的挡路方块，这里红。
    /// 已登记欠账（叶/石/墓/晶/土）单独计数并打印，冻结基线保证不扩大。
    #[test]
    fn no_invisible_wall_in_region() {
        let t = std::time::Instant::now();
        let mut total_cols = 0usize;
        let mut total_reg = 0usize;
        for &(seed, x0, z0, n, frozen) in FROZEN.iter() {
            let w = World::new(seed);
            let (s, sm) = scan(&w, x0, z0, n);
            total_cols += s.columns;
            total_reg += s.above_registered;
            let ctx = format!("seed={seed} 起点({x0},{z0}) {n}×{n} 扫描");
            assert_eq!(s.ground_invisible, 0, "{ctx}：地表层不可见挡路 {} 处 — {}", s.ground_invisible, join(&sm.ground));
            assert_eq!(s.above_unregistered, 0, "{ctx}：地表之上未登记不可见挡路 {} 处 — {}", s.above_unregistered, join(&sm.above));
            assert!(
                s.above_registered <= frozen,
                "{ctx}：已登记欠账 {frozen} → {} — {}",
                s.above_registered,
                join(&sm.above)
            );
        }
        println!(
            "[air_wall] no_invisible_wall_in_region: {total_cols} 列，未登记不可见挡路 0 处；已登记欠账 {total_reg} 处 / {:?}",
            t.elapsed()
        );
    }

    // --------------------------------------------------- 断言四（放开的合法性）

    /// ④ 放开 `Stone` 的合法性证明：**洞穴顶盖恒在地表下 ≥3 格**。
    ///
    /// 本轮把 `Stone` 从"挡路"里放开了，而洞穴的岩壁/顶盖也是 `Stone`。之所以安全，
    /// 是因为碰撞只判 `h+1/h+2` 这两层，而玩家的 Y 由 `surface_y` 钉在地表：
    /// `build_cave` 用 `yb = h - depth`、顶盖写在 `yb + 1`，`depth ≥ 4` ⇒ 顶盖 ≤ 地表 -3，
    /// 所以**脚/头层永远碰不到洞壁**（既不会挡住玩家、放开也不会把洞壁挖开）。
    /// 这条断言把这个前提钉死：谁敢把洞挖到地表高度，这里先红。
    #[test]
    fn cave_roof_stays_below_player_band() {
        let t = std::time::Instant::now();
        let mut n = 0usize;
        let mut worst = i32::MAX;
        for &(seed, ..) in FROZEN.iter() {
            let w = World::new(seed);
            // 冻结区域附近 ±16 chunk 内的全部洞穴（含两个区域内的）
            for c in w.caves_in_range(-16, -16, 20, 20).iter() {
                n += 1;
                // 顶盖（roof_y + 1）必须低于地表至少 3 格：h+1/h+2 那两层里不许出现洞体
                let gap = c.surface - (c.roof_y + 1);
                worst = worst.min(gap);
                assert!(
                    gap >= 3,
                    "洞穴 anchor={:?} mouth={:?}：顶盖 y={} 距地表 y={} 只有 {gap} 格（<3）\
                     → 洞壁会落进碰撞判定的 h+1/h+2，放开 Stone 就会挖开洞壁",
                    c.anchor,
                    c.mouth,
                    c.roof_y + 1,
                    c.surface
                );
                assert!(c.floor_y < c.roof_y, "洞穴 anchor={:?}：地板 y={} 不在顶盖 y={} 之下", c.anchor, c.floor_y, c.roof_y);
                // 玩家站在洞口时的落脚点必须在顶盖之上（否则人就在洞里）
                let foot = w.surface_y(c.mouth.0 as f32 + 0.5, c.mouth.1 as f32 + 0.5) as i32;
                assert!(
                    foot > c.roof_y + 1,
                    "洞穴 anchor={:?}：洞口落脚点 y={foot} 低于顶盖 y={} —— 玩家会掉进洞体",
                    c.anchor,
                    c.roof_y + 1
                );
            }
        }
        assert!(n > 0, "扫不到任何洞穴，这条断言等于没跑");
        println!(
            "[air_wall] cave_roof_stays_below_player_band: {n} 个洞穴，顶盖距地表最小 {worst} 格 / {:?}",
            t.elapsed()
        );
    }

    // ------------------------------------------------------------ 洞内微结构（纯装饰）

    /// 装饰门禁用的三个种子（都有洞，且覆盖面不同）
    const DECOR_SEEDS: [u64; 3] = [12345, 2026, 7];

    /// ⑤ 同 seed 两次生成，洞内装饰**逐块相同**（坐标哈希，没有 RNG）。
    #[test]
    fn cave_decor_is_deterministic() {
        let mut caves = 0usize;
        let mut blocks = 0usize;
        for seed in DECOR_SEEDS {
            let a = World::new(seed);
            let b = World::new(seed);
            for c in a.caves_in_range(-16, -16, 20, 20).iter() {
                let d = b
                    .caves_in_range(c.anchor.0, c.anchor.1, c.anchor.0, c.anchor.1)
                    .into_iter()
                    .find(|x| x.anchor == c.anchor)
                    .expect("同一 seed 两次生成必须都有这个洞穴");
                assert_eq!(c.decor.stalactites, d.decor.stalactites, "钟乳石不确定 seed={seed}");
                assert_eq!(c.decor.puddles, d.decor.puddles, "水洼不确定 seed={seed}");
                assert_eq!(c.decor.rubble, d.decor.rubble, "碎石不确定 seed={seed}");
                assert_eq!(c.decor.moss, d.decor.moss, "苔藓不确定 seed={seed}");
                assert_eq!(c.decor.clusters, d.decor.clusters, "装饰处不确定 seed={seed}");
                // 逐块比对：腔体（外扩 1 格）**整列**（含洞底/洞顶/装饰格）
                //
                // 走 `gen().column()`：`World::block` 对 chunk 未加载的深部格有
                // 「`y <= h-6` 直出 Stone」的快路径（既有优化，与装饰无关），
                // 拿它比对会把装饰层整段跳过 = 恒真。`column()` 才是 chunk 数据本体。
                let (x0, z0, x1, z1) = c.chamber;
                for z in (z0 - 1)..=(z1 + 1) {
                    for x in (x0 - 1)..=(x1 + 1) {
                        let ca = a.gen().column(x, z);
                        let cb = b.gen().column(x, z);
                        for y in c.floor_y..=(c.roof_y + 1) {
                            assert_eq!(
                                ca[y as usize], cb[y as usize],
                                "同 seed 逐块不一致 seed={seed} @({x},{y},{z})"
                            );
                            blocks += 1;
                        }
                    }
                }
                caves += 1;
            }
        }
        assert!(caves > 0 && blocks > 0, "没扫到洞穴（这条等于没跑）");
        println!("[cave] cave_decor_is_deterministic: {caves} 个洞穴 / {blocks} 块逐块一致");
    }

    /// ⑥ **装饰前后 `walkable` / `blocker_at` 逐格完全一致**（硬红线：装饰不碰可行走性）。
    ///
    /// A/B 用 `gen().set_cave_decor(false)` 造"装饰前"的世界（同 seed），
    /// 对每个洞的腔体外扩 2 格逐列比对 —— 只要装饰渗进 `height_at` 那三层，这里立刻红。
    #[test]
    fn stalactites_never_block_walkable() {
        let mut cols = 0usize;
        let mut stal = 0usize;
        let mut floor_decor = 0usize;
        for seed in DECOR_SEEDS {
            let on = World::new(seed);
            let off = World::new(seed);
            off.gen().set_cave_decor(false);
            assert!(!off.gen().cave_decor_on());
            for c in on.caves_in_range(-16, -16, 20, 20).iter() {
                stal += c.decor.stalactites.len();
                floor_decor += c.decor.puddles.len() + c.decor.rubble.len() + c.decor.moss.len();
                let (x0, z0, x1, z1) = c.chamber;
                for z in (z0 - 2)..=(z1 + 2) {
                    for x in (x0 - 2)..=(x1 + 2) {
                        let (fx, fz) = (x as f32 + 0.5, z as f32 + 0.5);
                        assert_eq!(
                            on.walkable(fx, fz),
                            off.walkable(fx, fz),
                            "装饰改变了 walkable seed={seed} @({x},{z})"
                        );
                        assert_eq!(
                            on.blocker_at(fx, fz),
                            off.blocker_at(fx, fz),
                            "装饰改变了 blocker_at seed={seed} @({x},{z})"
                        );
                        cols += 1;
                    }
                }
                // 装饰确实存在（否则这条是恒真测试）
                assert!(
                    !c.decor.stalactites.is_empty() || !c.decor.puddles.is_empty()
                        || !c.decor.rubble.is_empty() || !c.decor.moss.is_empty(),
                    "seed={seed} anchor={:?} 一个装饰都没有，A/B 等于没比",
                    c.anchor
                );
            }
        }
        assert!(stal > 0, "没覆盖到任何钟乳石");
        assert!(floor_decor > 0, "没覆盖到任何地饰");
        println!(
            "[cave] stalactites_never_block_walkable: {cols} 列逐格一致（钟乳石 {stal} 格 / 地饰 {floor_decor} 格）"
        );
    }

    /// ⑦ 水洼**只有 1 格深**：`floor_y` 是 Water，`floor_y + 1` 不是水。
    #[test]
    fn puddles_are_one_deep() {
        let mut n = 0usize;
        let mut loaded_checked = 0usize;
        for seed in DECOR_SEEDS {
            let mut w = World::new(seed);
            let caves = w.caves_in_range(-16, -16, 20, 20);
            for c in caves.iter() {
                for &(x, y, z) in c.decor.puddles.iter() {
                    assert_eq!(y, c.floor_y, "水洼不在洞底那一层 seed={seed} @({x},{y},{z})");
                    // 生成本体（chunk 数据就是它）：只有 floor_y 那一格是水
                    let col = w.gen().column(x, z);
                    assert_eq!(
                        col[y as usize],
                        Block::Water,
                        "水洼格不是水 seed={seed} @({x},{y},{z})"
                    );
                    assert_ne!(
                        col[(y + 1) as usize],
                        Block::Water,
                        "水洼深过 1 格 seed={seed} @({x},{y},{z})"
                    );
                    assert_eq!(
                        col[(y + 2) as usize],
                        Block::Air,
                        "水洼上方两格必须是空的（站立带）seed={seed} @({x},{y},{z})"
                    );
                    n += 1;
                }
            }
            // `World::block` 侧复核一次（chunk 真加载后的路径），防止"只有 column 对"
            if let Some(c) = caves.iter().find(|c| !c.decor.puddles.is_empty()) {
                w.ensure_loaded(ivec2(c.anchor.0 * CHUNK + 8, c.anchor.1 * CHUNK + 8), 2);
                w.tick(2048);
                let (x, y, z) = c.decor.puddles[0];
                assert_eq!(w.block(x, y, z), Block::Water, "加载后 world.block 该格不是水 @({x},{y},{z})");
                assert_ne!(w.block(x, y + 1, z), Block::Water, "加载后水洼深过 1 格 @({x},{y},{z})");
                loaded_checked += 1;
            }
        }
        assert!(n > 0, "一个水洼都没扫到（这条等于没跑）");
        assert!(loaded_checked > 0, "没有复核过任何 `world.block` 路径");
        println!("[cave] puddles_are_one_deep: {n} 格水洼全部 1 格深（+{loaded_checked} 处经 world.block 复核）");
    }

    /// ⑧ 密度克制：**每个 12×12 世界格分区 ≤2 处装饰**（不是满地）。
    #[test]
    fn decor_density_is_sparse() {
        let mut cells_total = 0usize;
        let mut clusters_total = 0usize;
        for seed in DECOR_SEEDS {
            let w = World::new(seed);
            for c in w.caves_in_range(-16, -16, 20, 20).iter() {
                let mut per: std::collections::HashMap<(i32, i32), usize> =
                    std::collections::HashMap::new();
                for &(x, z, k) in c.decor.clusters.iter() {
                    assert!(k <= 3, "未知装饰种类 {k}");
                    *per.entry((x.div_euclid(12), z.div_euclid(12))).or_insert(0) += 1;
                }
                for (&cell, &n) in per.iter() {
                    assert!(
                        n <= 2,
                        "seed={seed} anchor={:?}：12×12 分区 {cell:?} 里有 {n} 处装饰（上限 2）",
                        c.anchor
                    );
                }
                cells_total += per.len();
                clusters_total += c.decor.clusters.len();
                // 一个 9×9 洞最多跨 4 个分区 → 8 处，再多就是密度失控
                assert!(
                    c.decor.clusters.len() <= 8,
                    "seed={seed} anchor={:?} 装饰 {} 处（>8）",
                    c.anchor,
                    c.decor.clusters.len()
                );
            }
        }
        assert!(clusters_total > 0 && cells_total > 0, "没扫到装饰（这条等于没跑）");
        println!(
            "[cave] decor_density_is_sparse: {clusters_total} 处装饰 / {cells_total} 个 12×12 分区（每区 ≤2）"
        );
    }

    /// ⑨ 探针行的计数**非负**且与实际装饰格数一致（`in_region` 只有 Y/N）。
    #[test]
    fn cave_probe_counts_are_non_negative() {
        let w = World::new(12345);
        let mut checked = 0usize;
        for c in w.caves_in_range(-16, -16, 20, 20).iter() {
            for in_region in [true, false] {
                let line = c.decor.probe_line(in_region);
                assert!(line.starts_with("[cave] stalactites="), "探针行格式不对：{line}");
                assert!(
                    line.ends_with(if in_region { "in_region=Y" } else { "in_region=N" }),
                    "in_region 只有 Y/N：{line}"
                );
                let (st, pu, ru) = c.decor.counts();
                let want = format!("stalactites={st} puddles={pu} rubble={ru}");
                assert!(line.contains(&want), "计数与装饰格数不符：{line} vs {want}");
                // 数字部分不许出现负号（探针是计数，不是增量）
                let body = line.replace("[cave] ", "").replace(" in_region=Y", "").replace(" in_region=N", "");
                for tok in body.split(' ') {
                    let v: u64 = tok
                        .split_once('=')
                        .map(|x| x.1)
                        .unwrap_or("x")
                        .parse()
                        .unwrap_or_else(|_| panic!("探针计数不是非负整数：{tok} in {line}"));
                    let _ = v;
                }
                checked += 1;
            }
        }
        assert!(checked > 0, "没扫到洞穴（这条等于没跑）");
        let empty = gen::CaveDecor::default().probe_line(false);
        assert!(empty.contains("stalactites=0 puddles=0 rubble=0 in_region=N"), "{empty}");
        println!("[cave] cave_probe_counts_are_non_negative: {checked} 行（含空装饰兜底行）");
    }

    // ------------------------------------------------- 断言有效性的自证（防"写了个恒真测试"）

    /// 把**修复前**的判定搬进来重算一遍，断言上面那些计数器在旧逻辑下确实会爆表。
    /// 这条测试证明门禁不是摆设：谁把 `blocker_at` 回退成 `!ground.solid()`，前面三条立刻红。
    #[test]
    fn old_air_wall_logic_would_be_caught() {
        fn old_blocker(w: &World, x: f32, z: f32) -> Option<(i32, Block)> {
            let tx = x.floor() as i32;
            let tz = z.floor() as i32;
            let h = w.height_at(tx, tz);
            let ground = w.block(tx, h, tz);
            if !ground.solid() {
                // 旧 bug：Air 不 solid ⇒ 整列当墙
                return Some((h, ground));
            }
            for y in [h + 1, h + 2] {
                let b = w.block(tx, y, tz);
                if b.solid() {
                    return Some((y, b));
                }
            }
            None
        }
        let (seed, x0, z0, n, _) = FROZEN[0];
        let w = World::new(seed);
        let mut old_ground_invisible = 0usize;
        let mut new_ground_invisible = 0usize;
        for z in z0..z0 + n {
            for x in x0..x0 + n {
                let h = w.height_at(x, z);
                if let Some((y, b)) = old_blocker(&w, x as f32 + 0.5, z as f32 + 0.5) {
                    if y == h && b != Block::Water && !rendered_as_obstacle(h, y, b) {
                        old_ground_invisible += 1;
                    }
                }
                if let Some((y, b)) = w.blocker_at(x as f32 + 0.5, z as f32 + 0.5) {
                    if y == h && b != Block::Water && !rendered_as_obstacle(h, y, b) {
                        new_ground_invisible += 1;
                    }
                }
            }
        }
        assert_eq!(new_ground_invisible, 0, "现状应当没有地表层空气墙");
        assert!(
            old_ground_invisible > 100,
            "旧判定下地表层不可见挡路只有 {old_ground_invisible} 处，说明这条门禁抓不住回归"
        );
        println!(
            "[air_wall] 旧逻辑下地表层不可见挡路 = {old_ground_invisible} 处 → 现状 {new_ground_invisible} 处（门禁有效）"
        );
    }

    /// 自证 ②：**"无立绘挡路 114 → 0"确实是放开那 5 个 kind 造成的**，不是计数器失灵。
    ///
    /// 把"脚/头层凡 solid 就挡"的旧口径（= 本轮改之前的 `visibly_blocks` 行为）搬进来重算，
    /// 断言两个冻结区域里"挡路但画面上没东西"的列数会回到 114（46 + 68）；再用现行
    /// `blocker_at` 算一遍，断言是 0。两边都在同一次扫描里数同一种东西 ——
    /// 谁把 `visibly_blocks` 里那 5 行删掉（真删或"改成恒真"），这里立刻对不上。
    #[test]
    fn released_five_kinds_are_what_clears_the_count() {
        const RELEASED: [Block; 5] = [Block::Leaf, Block::Stone, Block::Grave, Block::Crystal, Block::Dirt];
        // 旧口径：脚/头层只要 solid 就挡（`visibly_blocks` 改之前的行为）
        fn old_blocker(w: &World, x: f32, z: f32) -> Option<(i32, Block)> {
            let tx = x.floor() as i32;
            let tz = z.floor() as i32;
            let h = w.height_at(tx, tz);
            if w.block(tx, h, tz) == Block::Water {
                return Some((h, Block::Water));
            }
            for y in [h + 1, h + 2] {
                let b = w.block(tx, y, tz);
                if b.solid() {
                    return Some((y, b));
                }
            }
            None
        }
        let (mut old_total, mut new_total) = (0usize, 0usize);
        let (mut old_rel, mut new_rel) = (0usize, 0usize);
        for &(seed, x0, z0, n, _) in FROZEN.iter() {
            let w = World::new(seed);
            let (mut o, mut nn, mut or, mut nr) = (0usize, 0usize, 0usize, 0usize);
            for z in z0..z0 + n {
                for x in x0..x0 + n {
                    let h = w.height_at(x, z);
                    if let Some((y, b)) = old_blocker(&w, x as f32 + 0.5, z as f32 + 0.5) {
                        if y != h && !visually_blocks(&w, x, z, h, y, b) {
                            o += 1;
                            if RELEASED.contains(&b) {
                                or += 1;
                            }
                        }
                    }
                    if let Some((y, b)) = w.blocker_at(x as f32 + 0.5, z as f32 + 0.5) {
                        if y != h && !visually_blocks(&w, x, z, h, y, b) {
                            nn += 1;
                            if RELEASED.contains(&b) {
                                nr += 1;
                            }
                        }
                    }
                }
            }
            println!(
                "[air_wall] seed={seed} ({x0},{z0}): 旧口径无立绘挡路 {o} 处（其中 5 kind {or}）→ 现状 {nn} 处（5 kind {nr}）"
            );
            old_total += o;
            new_total += nn;
            old_rel += or;
            new_rel += nr;
        }
        assert_eq!(new_total, 0, "现状仍有无立绘挡路 {new_total} 处");
        assert_eq!(new_rel, 0, "现状仍有 5 个 kind 在无立绘挡路（{new_rel} 处）");
        // 旧口径的 `5 kind` 会比冻结基线 114 少几处：旧口径是"h+1 先命中就返回"，
        // 个别列 h+1 是早先那批"平"方块（Moss/MushroomCap…）时，h+2 的那块 Leaf
        // 就不是"被挡的那一格"了 —— 它仍然计在 `old_total`（185）里，只是不算在 5 kind 名下。
        assert!(
            old_total >= 114,
            "旧口径只剩 {old_total} 处无立绘挡路，与冻结基线 114 不符 —— 这条自证抓不住回归"
        );
        assert!(
            old_rel >= 110,
            "旧口径里 5 个 kind 只剩 {old_rel} 处（冻结基线 114），自证抓不住回归"
        );
        println!(
            "[air_wall] 无立绘挡路：旧口径 {old_total} 处（5 kind {old_rel}）→ 现状 {new_total} 处（门禁有效）"
        );
    }
}
