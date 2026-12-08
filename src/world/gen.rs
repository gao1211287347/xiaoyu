//! 世界生成：fBm 高度图 + 生物群系分层 + 自然装饰（树/倒木/蘑菇/南瓜/水晶/石林）
//! + 建筑（小村庄：木屋 / 水井 / 路灯 / 围栏 / 石碑）+ 远处废墟（断墙 / 拱门 / 碎裂石柱）。
//!
//! 确定性：全部由 `seed` 派生的坐标哈希（`hsh`/`r01`）与 Perlin 噪声决定，
//! 不使用任何全局 RNG 状态，因此同 seed 同结果、且可跨 chunk 边界一致地重建。

use super::{Block, CHUNK, SEA_LEVEL, WORLD_H};
use noise::{NoiseFn, Perlin};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

pub type ColKey = (i32, i32);
pub type Column = [Block; WORLD_H as usize];

/// LOD 直映缓存槽数（必须是 2 的幂）。4096 槽 ≈ 80KB 固定开销。
const LOD_CACHE_SLOTS: usize = 4096;

// ---------------------------------------------------------------- 河流参数
//
// 中心线 = 三个低频正弦叠加（波长 1100 / 380 / 90 格，振幅 22 / 10 / 4 格）。
// 最大斜率 ≈ 22·(2π/1100) + 10·(2π/380) + 4·(2π/90) ≈ 0.125 + 0.165 + 0.279 ≈ 0.57 格/格（约 30°）。
// **没有任何高频分量**：最高频那份波长 90 格（≈4 屏才弯一次），所以中心线不会在一屏之内
// 反复跨过同一片地表 —— 那正是"大量平行横条"的成因。
const RIVER_W1: f32 = std::f32::consts::TAU / 1100.0;
const RIVER_W2: f32 = std::f32::consts::TAU / 380.0;
const RIVER_W3: f32 = std::f32::consts::TAU / 90.0;
const RIVER_A1: f32 = 22.0;
const RIVER_A2: f32 = 10.0;
const RIVER_A3: f32 = 4.0;
/// 半宽调制：`2.1 + 0.9·sin(x·TAU/420)` ∈ 1.2~3.0 格 → 总宽 2.4~6 格渐变（波长 420 格，缓变无跳变）
const RIVER_WW: f32 = std::f32::consts::TAU / 420.0;
const RIVER_HW_MID: f32 = 2.1;
const RIVER_HW_AMP: f32 = 0.9;
/// 半宽上限（用于快速排除，与 `RIVER_HW_MID + RIVER_HW_AMP` 一致）
const RIVER_MAX_HW: f32 = RIVER_HW_MID + RIVER_HW_AMP;

// ---------------------------------------------------------------- 哈希工具

#[inline]
fn mix64(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// 三维坐标哈希（确定性、无状态）
#[inline]
fn hsh(seed: u64, a: i32, b: i32, c: i32) -> u64 {
    let mut v = seed;
    v ^= (a as u32 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    v ^= (b as u32 as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
    v ^= (c as u32 as u64).wrapping_mul(0x1656_67B1_9E37_79F9);
    mix64(v)
}

/// 0.0 ..= 1.0 的确定性随机
#[inline]
fn r01(seed: u64, a: i32, b: i32, c: i32) -> f32 {
    (hsh(seed, a, b, c) >> 40) as f32 / 16_777_216.0
}

// ---------------------------------------------------------------- 特征（跨 chunk 的方块叠加层）

/// 一个锚点 chunk 产出的全部叠加方块。
/// `sets` 按列存，便于生成单列时 O(1) 查询。
#[derive(Default, Clone)]
pub struct Feature {
    pub sets: HashMap<ColKey, Vec<(i32, Block)>>,
    /// 闭区间 [y0, y1] 清空（常量折叠为 Air）
    pub carves: HashMap<ColKey, Vec<(i32, i32)>>,
    /// 地表替换层（**覆盖**语义，不受 `only_air` 限制）：泥坑/湿岸这类要改地表方块的微结构用。
    /// 独立于 `sets`，绝大多数 Feature 是空的，`apply` 里靠一次 `is_empty()` 短路。
    pub replace: HashMap<ColKey, Vec<(i32, Block)>>,
    /// 建筑占地（含 1 格外扩），用于拒绝树木穿模
    pub occupied: HashSet<ColKey>,
    /// 包围盒（x0,z0,x1,z1 闭区间）。列不在盒内直接跳过，
    /// 免得每列对 34 个锚点各做两次 HashMap 探测。
    pub bbox: Option<(i32, i32, i32, i32)>,
}

impl Feature {
    #[inline]
    pub fn set(&mut self, x: i32, y: i32, z: i32, b: Block) {
        if y < 0 || y >= WORLD_H {
            return;
        }
        self.sets.entry((x, z)).or_default().push((y, b));
    }

    #[inline]
    pub fn carve(&mut self, x: i32, z: i32, y0: i32, y1: i32) {
        let y0 = y0.max(0);
        let y1 = y1.min(WORLD_H - 1);
        if y0 > y1 {
            return;
        }
        self.carves.entry((x, z)).or_default().push((y0, y1));
    }

    /// 覆盖写地表方块（不受 `only_air` 限制）
    #[inline]
    pub fn replace(&mut self, x: i32, y: i32, z: i32, b: Block) {
        if y < 0 || y >= WORLD_H {
            return;
        }
        self.replace.entry((x, z)).or_default().push((y, b));
    }

    /// 统计包围盒（构建完调用一次）
    pub fn compute_bbox(&mut self) {
        let mut b: Option<(i32, i32, i32, i32)> = None;
        for &(x, z) in self.sets.keys().chain(self.carves.keys()).chain(self.replace.keys()) {
            b = Some(match b {
                None => (x, z, x, z),
                Some((x0, z0, x1, z1)) => (x0.min(x), z0.min(z), x1.max(x), z1.max(z)),
            });
        }
        self.bbox = b;
    }

    #[inline]
    pub fn covers(&self, x: i32, z: i32) -> bool {
        match self.bbox {
            Some((x0, z0, x1, z1)) => x >= x0 && x <= x1 && z >= z0 && z <= z1,
            None => false,
        }
    }

    pub fn fill_box(&mut self, x0: i32, y0: i32, z0: i32, x1: i32, y1: i32, z1: i32, b: Block) {
        for x in x0..=x1 {
            for z in z0..=z1 {
                for y in y0..=y1 {
                    self.set(x, y, z, b);
                }
            }
        }
    }
}

// ---------------------------------------------------------------- 洞内微结构（只加装饰）
//
// **硬红线**：这里只写"本来就是空气 / 地板"的格，绝不参与任何可行走性判定
// （`walkable` / `blocker_at` 只看 `height_at` 那一层 + 上面两格，装饰全在地表以下）。
//
// 种类：
//   * 钟乳石 `CD_STAL`   —— 从洞顶盖往下挂的 Stone 柱（1~3 格，**永不进站立带**）
//   * 水洼   `CD_PUDDLE` —— 地板层换成 Water（**只换 `floor_y` 一格 = 1 格深**，直径 2~4）
//   * 碎石堆 `CD_RUBBLE` —— 地板层换成 Rubble（1~2 格）
//   * 苔藓斑 `CD_MOSS`   —— 地板层换成 Moss（2~3 格的薄片，草地底色的 mossy 变体）
//
// 密度：按 **12×12 世界格**分区，每区 1~2 处（不足一区的小洞就 1~2 处），不是满地。
// 确定性：处的位置/种类/大小全部由 `hsh(seed, …)` 派生，不碰任何 RNG。
pub const CD_STAL: u8 = 0;
pub const CD_PUDDLE: u8 = 1;
pub const CD_RUBBLE: u8 = 2;
pub const CD_MOSS: u8 = 3;

/// 一处装饰的中心（密度门禁/探针用）：`(x, z, kind)`
pub type DecorCluster = (i32, i32, u8);

/// 一个矿洞的全部洞内装饰（坐标都是世界格；`y` 已夹在洞体内部）
#[derive(Default, Clone)]
pub struct CaveDecor {
    /// 钟乳石格（Stone，挂在洞顶下方）
    pub stalactites: Vec<(i32, i32, i32)>,
    /// 水洼格（地板被换成 Water）
    pub puddles: Vec<(i32, i32, i32)>,
    /// 碎石堆格（地板被换成 Rubble）
    pub rubble: Vec<(i32, i32, i32)>,
    /// 苔藓斑格（地板被换成 Moss）
    pub moss: Vec<(i32, i32, i32)>,
    /// "处"的中心（每 12×12 区块 ≤2 条）
    pub clusters: Vec<DecorCluster>,
}

impl CaveDecor {
    /// 探针口径的计数：(钟乳石格, 水洼格, 碎石格)
    pub fn counts(&self) -> (usize, usize, usize) {
        (self.stalactites.len(), self.puddles.len(), self.rubble.len())
    }

    /// 总装饰格数（0 = 这个洞没出装饰；单测/密度门禁用）
    pub fn total(&self) -> usize {
        self.stalactites.len() + self.puddles.len() + self.rubble.len() + self.moss.len()
    }

    /// 探针单行（`XSJ_CAVE_PROBE=1` 每档一行）：
    /// `[cave] stalactites=N puddles=N rubble=N in_region=Y/N`
    pub fn probe_line(&self, in_region: bool) -> String {
        let (st, pu, ru) = self.counts();
        format!(
            "[cave] stalactites={} puddles={} rubble={} in_region={}",
            st,
            pu,
            ru,
            if in_region { "Y" } else { "N" }
        )
    }
}

/// 一处矿洞入口（每个锚点 chunk 至多一处）。
pub struct CaveInfo {
    /// 叠加方块层（门口石框 / 竖井 / 腔体 / 支洞全在里面，可挖穿地层）
    pub feat: Feature,
    /// 所属锚点 chunk
    pub anchor: ColKey,
    /// 洞口门槛中心（世界格；地上、可走的那两格）
    pub mouth: (i32, i32),
    /// 门槛所在的地表高度
    pub surface: i32,
    /// 竖井向下深度（6..=14 格）
    pub depth: i32,
    /// 腔体 XZ 盒（闭区间 x0,z0,x1,z1），不含支洞
    pub chamber: (i32, i32, i32, i32),
    /// 腔体地板层 / 顶盖层（y）
    pub floor_y: i32,
    pub roof_y: i32,
    /// 矿脉节点中心（洞壁上的 Crystal/Glow 簇，每处 2~4 格；2~5 处）
    pub lodes: Vec<(i32, i32, i32)>,
    /// 宝箱标记位（60% 概率有；坐标在地板上方一格，实体由 game 侧刷）
    pub chest: Option<(i32, i32, i32)>,
    /// 怪物巢穴位（1~2 个，同上只出坐标）
    pub nests: Vec<(i32, i32, i32)>,
    /// 洞内微结构（钟乳石 / 水洼 / 碎石 / 苔藓）。**纯装饰**，不参与可行走性。
    pub decor: CaveDecor,
}

/// `build_cave` 的产出（避免返回 6 元组）
struct CaveParts {
    feat: Feature,
    roof_y: i32,
    floor_y: i32,
    lodes: Vec<(i32, i32, i32)>,
    chest: Option<(i32, i32, i32)>,
    nests: Vec<(i32, i32, i32)>,
    decor: CaveDecor,
}

/// 群系核心度：从阈值起算 span 宽度内线性升到 1（用于过渡带宽窄控制）
#[inline]
fn coreness(v: f32, threshold: f32, span: f32) -> f32 {
    ((v - threshold) / span).clamp(0.0, 1.0)
}

pub const K_DECOR: u8 = 0;
pub const K_VILLAGE: u8 = 1;
pub const K_RUIN: u8 = 2;
/// 矿洞入口锚点。**只从 K_DECOR 的哈希区间里切**（village/ruin 的阈值一点没动，
/// 所以既有村庄/废墟/地标锚点全部原地不动）。
pub const K_CAVE: u8 = 3;

// ---- 群系微结构种类
pub const MICRO_FALLEN: u8 = 0; // 森林：倒木堆
pub const MICRO_RING: u8 = 1; // 森林：蘑菇圈
pub const MICRO_MUDPIT: u8 = 2; // 沼泽：泥坑
pub const MICRO_REED: u8 = 3; // 沼泽：芦苇丛
pub const MICRO_RUBBLE: u8 = 4; // 荒野：碎石堆
pub const MICRO_HOODOO: u8 = 5; // 荒野：风蚀蘑菇石

/// 微结构名字（横幅/调试用）
pub fn micro_name(k: u8) -> &'static str {
    match k {
        MICRO_FALLEN => "倒木堆",
        MICRO_RING => "蘑菇圈",
        MICRO_MUDPIT => "泥坑",
        MICRO_REED => "芦苇丛",
        MICRO_RUBBLE => "碎石堆",
        _ => "风蚀蘑菇石",
    }
}

// ---------------------------------------------------------------- 生物群系

/// 生物群系（低频噪声分区，见 `Gen::biome_at`）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Biome {
    /// 沙滩 / 水下
    Beach,
    /// 普通草原（现有默认外观）
    Plains,
    /// 森林：地表更深、落叶层，树密度约 3 倍
    Forest,
    /// 沼泽：水面多、泥地、芦苇与蘑菇
    Swamp,
    /// 荒野石林：土石地表 + 石柱露头成簇
    Badlands,
    /// 雪原
    Snow,
}

/// 森林地表方块。
///
/// 目前用 `Block::Grass` + 落叶层（`Block::Leaf` 洒在地表）表达「更深的林地」。
/// mod.rs 增加 `Block::GrassDark` 之后，把这一行改成 `Block::GrassDark` 即可（1 行切换，
/// 其余逻辑不用动）。art.rs 里给 GrassDark 配深草绿即可。
const TOP_FOREST: Block = Block::GrassDark;

/// 沼泽地表方块。
///
/// 目前用 `Block::Dirt`（湿泥棕），配合水洼 + 水边 `Block::Moss` 表现沼泽。
/// mod.rs 增加 `Block::Mud` 之后把这一行改成 `Block::Mud`。
const TOP_SWAMP: Block = Block::Mud;

/// 地标网格边长（世界格）。每个网格至多 1 个地标 → 稀疏到「100~200 格内至多 1 个」。
const LM: i32 = 160;

/// 地标种类
pub const LM_STONE_CIRCLE: u8 = 0; // 石阵（一圈立石 + 中央祭坛）
pub const LM_TOWER: u8 = 1; // 废弃塔基（断墙 + 楼梯残骸）
pub const LM_DEAD_GROVE: u8 = 2; // 枯树林（无叶树 + 焦土）

/// 走近这个半径（切比雪夫距离，单位：格）就认为进入地标范围
pub const LANDMARK_RADIUS: i32 = 14;

// ---------------------------------------------------------------- 区域（region）

/// 每个群系有几种名字变体（1 个基础名 + 4 个后缀变体）
pub const REGION_VARIANTS: usize = 5;

/// 区域变体按 512 格方块划分（同块同变体 → 走远了就换名字，有「到了另一个地方」的感觉）
pub const REGION_CELL: i32 = 512;

/// 区域名总表：索引 = [群系序号][变体]。
/// 群系序号见 `Gen::region_biome_index`：Beach 0 / Plains 1 / Forest 2 / Swamp 3 / Badlands 4 / Snow 5。
pub static REGION_NAMES: [[&str; REGION_VARIANTS]; 6] = [
    // Beach 静海沙岸
    ["静海沙岸", "静海沙岸·潮间", "静海沙岸·盐洲", "静海沙岸·浅滩", "静海沙岸·旧港"],
    // Plains 青野平原
    ["青野平原", "青野平原·北野", "青野平原·南原", "青野平原·牧道", "青野平原·石桥"],
    // Forest 风语森林
    ["风语森林", "风语森林·北境", "风语森林·雾谷", "风语森林·古径", "风语森林·深林"],
    // Swamp 泥沼湿地
    ["泥沼湿地", "泥沼湿地·瘴洼", "泥沼湿地·枯苇", "泥沼湿地·沉塘", "泥沼湿地·腐木"],
    // Badlands 碎骨荒野
    ["碎骨荒野", "碎骨荒野·裂谷", "碎骨荒野·风蚀", "碎骨荒野·白骨滩", "碎骨荒野·焦石"],
    // Snow 盐雪高原
    ["盐雪高原", "盐雪高原·北寒", "盐雪高原·霜脊", "盐雪高原·白哨", "盐雪高原·极昼"],
];

/// 地标显示名（供 `landmark_at` 返回，UI 直接用）
#[inline]
pub fn landmark_name(kind: u8) -> &'static str {
    match kind {
        LM_STONE_CIRCLE => "石阵",
        LM_TOWER => "废弃塔基",
        LM_DEAD_GROVE => "枯树林",
        _ => "遗迹",
    }
}

/// 区域去抖器：把「每 40 格就可能变一次」的原始 `region_id` 压成
///「真的走进新地方才确认」。
///
/// 用法（Game 里持有一个字段即可，无需自己写定时器）：
/// ```ignore
/// if let Some((name, id)) = self.region.update(&self.world.gen_or_ref, px, pz, dt) {
///     self.banner(format!("进入 · {}", name));
/// }
/// ```
/// 语义：某个 id 连续 `hold_sec` 秒保持不变才确认进入；确认过的 id 不会重复触发
///（除非先离开再回来，符合「进入」语义）。
pub struct RegionTracker {
    raw: u32,
    hold: f32,
    confirmed: u32,
    hold_sec: f32,
    acc: f32,
    /// 每帧都查 region_id 要 3.5µs；节流到 0.15 秒一次，玩家察觉不到（确认本来就要等几秒）。
    sample_every: f32,
}

impl Default for RegionTracker {
    /// 4 秒稳定确认：实测直走 6000 格只会弹 47 次（约每 11 秒 / 128 格一次），
    /// 贴着群系边界来回蹭则基本不触发。
    fn default() -> Self {
        Self::new(4.0)
    }
}

impl RegionTracker {
    pub fn new(hold_sec: f32) -> Self {
        RegionTracker {
            raw: u32::MAX,
            hold: 0.0,
            confirmed: u32::MAX,
            hold_sec: hold_sec.max(0.0),
            acc: 0.0,
            sample_every: 0.15,
        }
    }

    /// 每帧调用。返回 `Some((区域名, 区域 id))` 表示「刚刚确认进入一个新区域」。
    pub fn update(&mut self, g: &Gen, x: i32, z: i32, dt: f32) -> Option<(&'static str, u32)> {
        self.acc += dt;
        if self.raw == u32::MAX || self.acc >= self.sample_every {
            self.acc = 0.0;
            let raw = g.region_id(x, z);
            if raw == self.raw {
                self.hold += dt;
            } else {
                self.raw = raw;
                self.hold = 0.0;
            }
        } else {
            self.hold += dt;
        }
        if self.raw != self.confirmed && self.hold >= self.hold_sec {
            self.confirmed = self.raw;
            return Some((g.region_name(x, z), self.raw));
        }
        None
    }

    /// 当前已确认的区域 id（还没确认过时是 u32::MAX）
    #[inline]
    pub fn confirmed(&self) -> u32 {
        self.confirmed
    }

    /// 传送 / 读档后调用，避免立刻弹一次旧区域
    pub fn reset(&mut self) {
        self.raw = u32::MAX;
        self.hold = 0.0;
        self.confirmed = u32::MAX;
        self.acc = 0.0;
    }
}

// ---------------------------------------------------------------- 生成器

pub struct Gen {
    /// 强制池塘：(cx, cz, rx, rz, 水面高度)
    ponds: Vec<(i32, i32, i32, i32, i32)>,
    pub seed: u64,
    n_cont: Perlin,
    n_hill: Perlin,
    n_det: Perlin,
    n_mask: Perlin,
    n_ridge: Perlin,
    n_tree: Perlin,
    n_temp: Perlin,
    n_path: Perlin,
    /// 生物群系分区（超低频）
    n_biome: Perlin,
    /// 沼泽湿度（中低频）
    n_swamp: Perlin,
    /// 沼泽水洼细节（中频）
    n_puddle: Perlin,
    /// 群系边界抖动（两级频率）
    n_jitter: Perlin,
    /// 群系过渡带斑驳
    n_edge: Perlin,
    /// 强制村庄锚点（出生点附近保证有村庄）
    forced: Vec<ColKey>,
    /// 河流 1（沿 +x 流向）的中心 z 基准与相位
    river_z0: f32,
    river_p1: f32,
    river_p2: f32,
    /// 河流 2（沿 +z 流向）的中心 x 基准与相位（`river_count==1` 时不生效）
    river_x0: f32,
    river_p3: f32,
    river_p4: f32,
    /// 中心线第三分量（波长 90 格）相位：河 1 / 河 2
    river_p5: f32,
    river_p6: f32,
    /// 半宽调制相位：河 1 / 河 2
    river_pw1: f32,
    river_pw2: f32,
    /// 本种子生成几条河（1 或 2）
    river_count: u8,
    /// 单列缓存：mod.rs 的 walkable/surface_y/minimap 常对同一列连查多格，
    /// 命中一次就能省掉整列重建（约 4 倍）
    last_col: RefCell<Option<(i32, i32, Column)>>,
    /// 地标查询缓存：landmark_at 每帧会被 UI 调用，避免重复做平坦度扫描
    lcache: RefCell<HashMap<ColKey, Option<(i32, i32, u8)>>>,
    /// 区域查询缓存：(x, z, region_id)。region_name / region_id 每帧会被调，
    /// 命中后不再采样高度与群系噪声。
    rcache: RefCell<Option<(i32, i32, u32)>>,
    cache: RefCell<HashMap<ColKey, Rc<Feature>>>,
    vcache: RefCell<HashMap<ColKey, Option<Rc<Feature>>>>,
    /// 矿洞入口缓存：锚点 chunk → 洞口信息（含已构建的 Feature）。
    /// 与 vcache 同构：只做一次昂贵校验（平坦度/村庄/地标/水体），之后每列都是 HashMap 命中。
    ccache: RefCell<HashMap<ColKey, Option<Rc<CaveInfo>>>>,
    /// 洞内微结构开关（默认开；`XSJ_CAVE_DECOR_OFF=1` 或单测里 `set_cave_decor(false)`
    /// → 同一个 seed 拍"装饰前/装饰后"两份世界，用来证明 `walkable` 逐格一致）。
    cave_decor_on: Cell<bool>,
    /// LOD 直映缓存：固定 2^k 槽位、按 (x, z, step) 哈希直接索引。
    /// 远景观渲染每帧会问几千次同一批格，命中后不再做任何噪声采样；
    /// 有界内存（不随世界变大），冲突只是重算，不影响正确性。
    lod_cache: RefCell<Vec<Option<(i32, i32, i32, u8)>>>,
}

/// 地板换块（水洼/碎石/苔藓）：**两条一起写**，缺一不可。
///
/// * `replace` = 覆盖语义，`only_air` 的 apply 也会生效（未来若有第二次叠加）；
/// * `set` = 本 Feature 的 `sets` 在 `replace` **之后**应用，而腔体那一遍已经把地板
///   `Stone` 写进了 `sets`（`apply` 的顺序是 carves → replace → sets，同 y 后者胜），
///   只写 `replace` 会被它盖回 Stone —— 单测 `puddles_are_one_deep` 就是抓这个的。
/// 该地板格是否已被别的地饰占了（水洼/碎石/苔藓互不覆盖：一格只有一个装饰身份）
#[inline]
fn decor_floor_taken(d: &CaveDecor, x: i32, z: i32) -> bool {
    d.puddles.iter().any(|&(px, _, pz)| px == x && pz == z)
        || d.rubble.iter().any(|&(px, _, pz)| px == x && pz == z)
        || d.moss.iter().any(|&(px, _, pz)| px == x && pz == z)
}

#[inline]
fn swap_floor(f: &mut Feature, x: i32, y: i32, z: i32, b: Block) {
    f.replace(x, y, z, b);
    f.set(x, y, z, b);
}

/// 洞内微结构默认开关：native 可用 `XSJ_CAVE_DECOR_OFF=1` 关掉（同一份二进制拍 A/B）。
#[cfg(not(target_arch = "wasm32"))]
fn cave_decor_default_on() -> bool {
    std::env::var("XSJ_CAVE_DECOR_OFF").is_err()
}
#[cfg(target_arch = "wasm32")]
fn cave_decor_default_on() -> bool {
    true
}

impl Gen {
    pub fn new(seed: u64) -> Self {
        let sub = |salt: u64| -> u32 { (mix64(seed ^ salt.wrapping_mul(0x9E37_79B9_7F4A_7C15)) >> 32) as u32 };
        Gen {
            seed,
            n_cont: Perlin::new(sub(1)),
            n_hill: Perlin::new(sub(2)),
            n_det: Perlin::new(sub(3)),
            n_mask: Perlin::new(sub(4)),
            n_ridge: Perlin::new(sub(5)),
            n_tree: Perlin::new(sub(6)),
            n_temp: Perlin::new(sub(7)),
            n_path: Perlin::new(sub(8)),
            n_biome: Perlin::new(sub(9)),
            n_swamp: Perlin::new(sub(10)),
            n_puddle: Perlin::new(sub(11)),
            n_jitter: Perlin::new(sub(12)),
            n_edge: Perlin::new(sub(13)),
            forced: Vec::new(),
            river_z0: 26.0 + (mix64(seed ^ 0x5211) % 24) as f32,
            river_p1: (mix64(seed ^ 0x5212) % 6283) as f32 * 0.001,
            river_p2: (mix64(seed ^ 0x5213) % 6283) as f32 * 0.001,
            river_x0: -30.0 - (mix64(seed ^ 0x5214) % 20) as f32,
            river_p3: (mix64(seed ^ 0x5215) % 6283) as f32 * 0.001,
            river_p4: (mix64(seed ^ 0x5216) % 6283) as f32 * 0.001,
            river_p5: (mix64(seed ^ 0x5217) % 6283) as f32 * 0.001,
            river_p6: (mix64(seed ^ 0x5218) % 6283) as f32 * 0.001,
            river_pw1: (mix64(seed ^ 0x5219) % 6283) as f32 * 0.001,
            river_pw2: (mix64(seed ^ 0x521A) % 6283) as f32 * 0.001,
            river_count: if mix64(seed ^ 0x5210) % 2 == 0 { 1 } else { 2 },
            ponds: Vec::new(),
            last_col: RefCell::new(None),
            lcache: RefCell::new(HashMap::new()),
            rcache: RefCell::new(None),
            cache: RefCell::new(HashMap::new()),
            vcache: RefCell::new(HashMap::new()),
            ccache: RefCell::new(HashMap::new()),
            cave_decor_on: Cell::new(cave_decor_default_on()),
            lod_cache: RefCell::new(vec![None; LOD_CACHE_SLOTS]),
        }
    }

    /// 洞内微结构开关（**只影响装饰**，与任何可行走性判定无关）。
    /// 关掉后同一 seed 生成"装饰前"的世界 —— 单测用它做 A/B 证明 `walkable` 逐格一致。
    pub fn set_cave_decor(&self, on: bool) {
        self.cave_decor_on.set(on);
    }

    #[inline]
    pub fn cave_decor_on(&self) -> bool {
        self.cave_decor_on.get()
    }

    pub fn force_village(&mut self, ax: i32, az: i32) {
        if !self.forced.iter().any(|&(a, b)| a == ax && b == az) {
            self.forced.push((ax, az));
        }
    }

    /// 强制在 (cx,cz) 挖一个椭圆池塘（世界格坐标），水面高度 = SEA_LEVEL+1
    pub fn force_pond(&mut self, cx: i32, cz: i32, rx: i32, rz: i32) {
        // 水面取中心地面高度 - 1：不管村庄建在多高的地方都能挖出水面
        let level = self.height(cx, cz) - 1;
        self.ponds.push((cx, cz, rx, rz, level));
    }

    /// 清理远离玩家的特征缓存（避免无限增长）
    pub fn prune(&self, center_chunk: ColKey, radius: i32) {
        let lim = radius + 4;
        self.cache
            .borrow_mut()
            .retain(|&(a, b), _| (a - center_chunk.0).abs() <= lim && (b - center_chunk.1).abs() <= lim);
        self.vcache
            .borrow_mut()
            .retain(|&(a, b), _| (a - center_chunk.0).abs() <= lim && (b - center_chunk.1).abs() <= lim);
        self.lcache
            .borrow_mut()
            .retain(|&(a, b), _| (a - center_chunk.0).abs() <= lim && (b - center_chunk.1).abs() <= lim);
        self.ccache
            .borrow_mut()
            .retain(|&(a, b), _| (a - center_chunk.0).abs() <= lim && (b - center_chunk.1).abs() <= lim);
    }

    // ------------------------------------------------------------ 高度图

    /// fBm 地形高度（地表方块 y）
    pub fn height(&self, x: i32, z: i32) -> i32 {
        let fx = x as f64;
        let fz = z as f64;
        let cont = self.n_cont.get([fx * 0.0062, fz * 0.0062]);
        let hill = self.n_hill.get([fx * 0.0200, fz * 0.0200]);
        let det2 = self.n_det.get([fx * 0.0780, fz * 0.0780]);
        let det1 = self.n_det.get([fx * 0.0310, fz * 0.0310]);
        let mask = (self.n_mask.get([fx * 0.0105, fz * 0.0105]) * 0.5 + 0.5).clamp(0.0, 1.0);
        let mask = mask * mask;
        let ridge = self.n_ridge.get([fx * 0.0045, fz * 0.0045]).abs().clamp(0.0, 1.0);

        let mountain = (ridge * 1.85).powi(3) * 26.0 * (0.30 + 0.70 * mask);
        let mut h = SEA_LEVEL as f64
            + 2.5
            + cont * 13.0
            + hill * 8.5 * mask
            + det1 * 2.2
            + det2 * 1.2
            + mountain;

        // 低洼处压平：湖底不深，方便看清水面与沙滩
        let floor = SEA_LEVEL as f64 - 1.0;
        if h < floor {
            h = floor + (h - floor) * 0.42;
        }
        h.round().clamp(1.0, (WORLD_H - 8) as f64) as i32
    }

    fn snow_line(&self, x: i32, z: i32) -> i32 {
        let t = self.n_temp.get([x as f64 * 0.008, z as f64 * 0.008]);
        (SEA_LEVEL as f64 + 21.0 + t * 7.0) as i32
    }

    fn is_path_band(&self, x: i32, z: i32) -> bool {
        let p = self.n_path.get([x as f64 * 0.0125, z as f64 * 0.0125]);
        p.abs() < 0.030
    }

    // ------------------------------------------------------------ 生物群系

    /// 公开查询：世界格 (x,z) 的群系（供 lead 做小地图 / 音效 / 刷怪权重）
    pub fn biome_at(&self, x: i32, z: i32) -> Biome {
        let h = self.height(x, z);
        self.biome_of(x, z, h)
    }

    /// 群系序号（用于索引 `REGION_NAMES` / `biome_ambient`）
    #[inline]
    pub fn region_biome_index(b: Biome) -> usize {
        match b {
            Biome::Beach => 0,
            Biome::Plains => 1,
            Biome::Forest => 2,
            Biome::Swamp => 3,
            Biome::Badlands => 4,
            Biome::Snow => 5,
        }
    }

    /// 区域所属方块坐标（512 格一块）
    #[inline]
    fn region_cell(x: i32, z: i32) -> (i32, i32) {
        (x.div_euclid(REGION_CELL), z.div_euclid(REGION_CELL))
    }

    /// 平滑群系：脚下 + 4 个正交邻居的多数票（平票取脚下那一格）。
    ///
    /// 目的：单格的群系边界锯齿会让区域名每次都变，5 点多数票把 1~2 格的边界抖动压掉，
    /// 同时仍然贴着玩家实际站的地形（不会像「块主导」那样和脚下差半个屏幕）。
    fn region_biome_smooth(&self, x: i32, z: i32) -> Biome {
        let center = self.biome_of(x, z, self.height(x, z));
        let mut votes = [0u8; 6];
        votes[Self::region_biome_index(center)] += 1;
        for &(dx, dz) in [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)].iter() {
            let (sx, sz) = (x + dx, z + dz);
            let b = self.biome_of(sx, sz, self.height(sx, sz));
            votes[Self::region_biome_index(b)] += 1;
        }
        let mut best = Self::region_biome_index(center);
        let mut best_n = votes[best];
        for (i, n) in votes.iter().enumerate() {
            if *n > best_n {
                best = i;
                best_n = *n;
            }
        }
        Self::index_biome(best)
    }

    /// 区域稳定 id：`(平滑群系, 512 格块哈希变体)` 打包成 u32。
    ///
    /// 语义：**同一个区域 ⇔ 同一个 id**（群系 + 512 格块都相同），且区域名与脚下地形一致。
    /// 群系已做 5 点多数票平滑，压掉 1~2 格的边界锯齿；但仍然会在**群系斑块交界**处变化
    /// （实测约每 100~200 格一次）。建议 lead 侧弹横幅前加 1.5~2 秒「稳定停留」确认，
    /// 只在真的走进新地方时才弹，避免贴着边界来回走刷屏。
    pub fn region_id(&self, x: i32, z: i32) -> u32 {
        {
            let cache = self.rcache.borrow();
            if let Some((cx, cz, id)) = *cache {
                if cx == x && cz == z {
                    return id;
                }
            }
        }
        let b = self.region_biome_smooth(x, z);
        let (gx, gz) = Self::region_cell(x, z);
        let variant = (hsh(self.seed, gx, gz, 7101) % REGION_VARIANTS as u64) as usize;
        let id = ((Self::region_biome_index(b) as u32) << 8) | (variant as u32);
        *self.rcache.borrow_mut() = Some((x, z, id));
        id
    }

    /// 区域中文名：`"风语森林"` / `"风语森林·北境"` / `"泥沼湿地"` / `"碎骨荒野·裂谷"` …
    ///
    /// 名字由 `region_id` 解码得到，保证「同名 ⇔ 同 id」。
    pub fn region_name(&self, x: i32, z: i32) -> &'static str {
        let id = self.region_id(x, z);
        let bi = ((id >> 8) & 0xff) as usize;
        let v = (id & 0xff) as usize;
        REGION_NAMES[bi.min(REGION_NAMES.len() - 1)][v.min(REGION_VARIANTS - 1)]
    }

    /// 群系基础名（不带区域后缀）：`"风语森林"` / `"泥沼湿地"` / …
    #[inline]
    pub fn biome_name(b: Biome) -> &'static str {
        REGION_NAMES[Self::region_biome_index(b)][0]
    }

    /// 脚下那一格所属群系的基础名（不含区域变体；想按「实际站立地形」而非「区域」显示时用）
    pub fn biome_name_at(&self, x: i32, z: i32) -> &'static str {
        Self::biome_name(self.biome_of(x, z, self.height(x, z)))
    }

    /// 群系推荐环境色（乘性色调，1.0 = 不改变；建议把结果轻微 lerp 到画面上）：
    /// 森林偏绿、荒野偏黄褐、雪原偏青、沼泽偏暗绿灰、沙岸偏暖金黄、平原中性。
    pub fn biome_ambient(b: Biome) -> (f32, f32, f32) {
        match b {
            Biome::Beach => (1.00, 0.96, 0.82),
            Biome::Plains => (0.94, 1.00, 0.88),
            Biome::Forest => (0.80, 1.00, 0.80),
            Biome::Swamp => (0.84, 0.90, 0.78),
            Biome::Badlands => (1.00, 0.92, 0.74),
            Biome::Snow => (0.86, 0.96, 1.00),
        }
    }

    /// 当前坐标所属群系的环境色（region_name 同源的快速路径，命中缓存时不再采样噪声）。
    pub fn ambient_at(&self, x: i32, z: i32) -> (f32, f32, f32) {
        let id = self.region_id(x, z);
        let bi = ((id >> 8) & 0xff) as usize;
        Self::biome_ambient(Self::index_biome(bi))
    }

    #[inline]
    fn index_biome(i: usize) -> Biome {
        match i {
            0 => Biome::Beach,
            1 => Biome::Plains,
            2 => Biome::Forest,
            3 => Biome::Swamp,
            4 => Biome::Badlands,
            _ => Biome::Snow,
        }
    }

    /// 群系判定（低频噪声 + 海拔）。纯函数，确定性。
    fn biome_of(&self, x: i32, z: i32, h: i32) -> Biome {
        self.biome_field(x, z, h).0
    }

    /// 群系边界判定用的噪声差宽度（越小过渡带越窄）
    const EDGE_SPAN: f32 = 0.015;
    /// 群系「核心度」渐变宽度（控制落叶层/碎石露头的稀疏到密集）
    const CORE_SPAN: f32 = 0.26;

    /// 群系 + 核心度（0 = 紧贴边界，1 = 群系内部）。
    ///
    /// `core` 用于边界过渡带：地表方块在边缘与草原色斑驳混合，避免「地图拼贴」的硬切线。
    /// 边界本身用两级抖动噪声扰动阈值，因此分界线呈 1~2 格锯齿而不是几何直线。
    fn biome_field(&self, x: i32, z: i32, h: i32) -> (Biome, f32, f32) {
        if h <= SEA_LEVEL + 1 {
            return (Biome::Beach, 1.0, 1.0);
        }
        // snow_line 大约在 SEA+39±7；低海拔直接跳过，省一次 Perlin
        if h > SEA_LEVEL + 13 && h >= self.snow_line(x, z) {
            return (Biome::Snow, 1.0, 1.0);
        }
        // 边界抖动：把阈值扰动成 1~2 格锯齿，而不是几何直线（单层采样：每列只多一次噪声）
        let jit = (self.n_jitter.get([x as f64 * 0.075, z as f64 * 0.075]) * 0.055) as f32;

        // 沼泽：中频湿度高 + 低海拔（水网密布的低地）
        const WET_T: f32 = 0.01;
        let wet = self.n_swamp.get([x as f64 * 0.0045, z as f64 * 0.0045]) as f32;
        if wet > WET_T + jit && h < SEA_LEVEL + 11 {
            return (
                Biome::Swamp,
                coreness(wet, WET_T, 0.30),
                coreness(wet, WET_T, Self::EDGE_SPAN),
            );
        }
        // 超低频分区：森林 / 荒野石林
        const FOR_T: f32 = 0.24;
        let b = self.n_biome.get([x as f64 * 0.0034, z as f64 * 0.0034]) as f32;
        if b > FOR_T + jit {
            return (
                Biome::Forest,
                coreness(b, FOR_T, Self::CORE_SPAN),
                coreness(b, FOR_T, Self::EDGE_SPAN),
            );
        }
        const BAD_T: f32 = -0.16;
        if b < BAD_T + jit && h > SEA_LEVEL + 6 {
            return (
                Biome::Badlands,
                coreness(-b, -BAD_T, 0.24),
                coreness(-b, -BAD_T, Self::EDGE_SPAN),
            );
        }
        (Biome::Plains, 1.0, 1.0)
    }

    /// 该 anchor chunk 是否承载一个地标；返回 (中心 x, 中心 z, 种类)
    ///
    /// 稀疏规则：160×160 格的网格单元，45% 概率有 1 个地标，位置在单元内哈希散开，
    /// 只有「地标中心所在 chunk」负责生成它（邻居 chunk 通过 ±1 chunk 的 feature 查询拿到
    /// 跨越边界的部分），因此确定性且不会重复生成。要求平坦陆地、避开村庄。
    pub fn landmark_anchor(&self, ax: i32, az: i32) -> Option<(i32, i32, u8)> {
        if let Some(v) = self.lcache.borrow().get(&(ax, az)) {
            return *v;
        }
        let built = self.compute_landmark_anchor(ax, az);
        self.lcache.borrow_mut().insert((ax, az), built);
        built
    }

    /// 按**世界格坐标**查询附近地标：返回 (名字, 中心 x, 中心 z)。
    ///
    /// 用于走近地标时弹横幅（`LANDMARK_RADIUS` 格内命中最近的一个）。
    /// 纯查询、无副作用；结果走 `lcache`，每帧调用不会重复做平坦度扫描。
    pub fn landmark_at(&self, x: i32, z: i32) -> Option<(&'static str, i32, i32)> {
        let acx = x.div_euclid(CHUNK);
        let acz = z.div_euclid(CHUNK);
        let mut best: Option<(&'static str, i32, i32, i32)> = None;
        for dz in -1..=1 {
            for dx in -1..=1 {
                let hit = match self.landmark_anchor(acx + dx, acz + dz) {
                    Some(v) => v,
                    None => continue,
                };
                let (lx, lz, k) = hit;
                let d = (x - lx).abs().max((z - lz).abs());
                if d > LANDMARK_RADIUS {
                    continue;
                }
                if best.map_or(true, |b| d < b.3) {
                    best = Some((landmark_name(k), lx, lz, d));
                }
            }
        }
        best.map(|b| (b.0, b.1, b.2))
    }

    fn compute_landmark_anchor(&self, ax: i32, az: i32) -> Option<(i32, i32, u8)> {
        let ccx = ax * CHUNK + 8;
        let ccz = az * CHUNK + 8;
        for dj in -1..=1 {
            for di in -1..=1 {
                let gi = ccx.div_euclid(LM) + di;
                let gj = ccz.div_euclid(LM) + dj;
                if r01(self.seed, gi, gj, 4001) > 0.45 {
                    continue;
                }
                let px = gi * LM + 16 + (r01(self.seed, gi, gj, 4002) * (LM - 32) as f32) as i32;
                let pz = gj * LM + 16 + (r01(self.seed, gi, gj, 4003) * (LM - 32) as f32) as i32;
                // 只由地标中心所在的 chunk 生成
                if px.div_euclid(CHUNK) != ax || pz.div_euclid(CHUNK) != az {
                    continue;
                }
                if self.kind(ax, az) == K_VILLAGE {
                    continue;
                }
                let h = self.height(px, pz);
                if h <= SEA_LEVEL + 1 || !self.flat_area(px, pz, 6) {
                    continue;
                }
                if self.in_village(px, pz) {
                    continue;
                }
                // 地标类型跟群系走：森林/雪原是枯树林，荒野/沼泽是石阵，其余（草原）是塔基
                let kind = match self.biome_of(px, pz, h) {
                    Biome::Forest | Biome::Snow => LM_DEAD_GROVE,
                    Biome::Badlands | Biome::Swamp => LM_STONE_CIRCLE,
                    _ => LM_TOWER,
                };
                return Some((px, pz, kind));
            }
        }
        None
    }

    /// (地表方块, 表层下填充方块)
    ///
    /// 签名被外部依赖，保持不变；群系差异在这里落地，所以地表多样性会直接进 tilemap。
    fn surface_pair(&self, x: i32, z: i32, h: i32) -> (Block, Block) {
        let (biome, core, edge) = self.biome_field(x, z, h);
        self.surface_pair_with(x, z, h, biome, core, edge)
    }

    /// 带群系核心度的地表选择（column 已算过 biome_field，直接传进来省一次噪声）。
    ///
    /// 过渡带：`core` 低（贴近边界）时，按中频噪声 `n_edge` 把地表在
    /// 「本群系地表」与「草原地表」之间斑驳混合 —— 形成 1~2 格的中间态色带。
    fn surface_pair_with(
        &self,
        x: i32,
        z: i32,
        h: i32,
        biome: Biome,
        _core: f32,
        edge: f32,
    ) -> (Block, Block) {
        if h <= SEA_LEVEL + 1 {
            return (Block::Sand, Block::Sand);
        }
        if h >= self.snow_line(x, z) {
            return (Block::Snow, Block::Stone);
        }
        let path = self.is_path_band(x, z) && h > SEA_LEVEL + 2;
        // 过渡带采样：只作用在「最贴近边界的约 2 格」内（core < 0.2），
        // 且用高频噪声（波长 ~3 格）让这 2 格本身呈斑驳，而不是一条均匀色带。
        // edge 是「离边界多近」，EDGE_SPAN 保证带子只有 1~2 格；m 让这 2 格本身斑驳。
        // 只有贴近边界（约 5% 的格）才采样斑驳噪声，避免每列多一次 Perlin。
        let blend = edge < 0.75
            && ((self.n_edge.get([x as f64 * 0.33, z as f64 * 0.33]) * 0.5 + 0.5) as f32) < 0.62;
        match biome {
            Biome::Swamp => {
                if blend {
                    // 沼泽边缘：湿泥与普通土交错
                    (Block::Dirt, Block::Dirt)
                } else {
                    (TOP_SWAMP, Block::Dirt)
                }
            }
            Biome::Badlands => {
                if blend {
                    (Block::Grass, Block::Dirt)
                } else {
                    (Block::Dirt, Block::Stone)
                }
            }
            Biome::Forest => {
                if path {
                    (Block::Path, Block::Dirt)
                } else if blend {
                    // 林缘：深草与普通草斑驳
                    (Block::Grass, Block::Dirt)
                } else {
                    (TOP_FOREST, Block::Dirt)
                }
            }
            _ => {
                if path {
                    (Block::Path, Block::Dirt)
                } else {
                    (Block::Grass, Block::Dirt)
                }
            }
        }
    }

    // ------------------------------------------------------------ 单列生成

    /// 只算「地表方块」的快速路径：不建整列、不套特征层（无树/房/地标）。
    ///
    /// 成本约 `column` 的 1/2~1/3（省掉 64 格的填充与全部特征锚点探测），
    /// 供远距离 LOD 与大地图缩略使用。与 `column(x,z)[h]`（未受特征覆盖时）一致。
    pub fn surface_block(&self, x: i32, z: i32) -> Block {
        let h = self.height(x, z);
        match self.river_kind(x, z, h) {
            2 | 3 => Block::Water,
            1 => Block::Sand,
            _ => self.surface_pair(x, z, h).0,
        }
    }

    /// 降采样地表抽样：`(x, z)` 是一个 `step×step` 格的补丁左上角，返回该补丁的代表方块。
    ///
    /// - `step = 1` → 单格地表，等价于 `surface_block(x, z)`
    /// - `step = 2/4` → 中心 + 两个对角共 3 个样本做多数票（平票保留中心）
    ///
    /// 抽样数固定为 3（与 step 无关），走 `lod_cache` 直映缓存：
    /// 命中 ≈ 0.05µs，未命中 ≈ 3 次 `surface_block`。有界内存、无跨帧状态。
    pub fn lod_block(&self, x: i32, z: i32, step: i32) -> Block {
        let step = step.max(1);
        let key = ((x as u32).wrapping_mul(0x27d4_eb2d)
            ^ (z as u32).wrapping_mul(0x9e37_79b9)
            ^ (step as u32).wrapping_mul(0x85eb_ca6b)) as usize
            & (LOD_CACHE_SLOTS - 1);
        if let Some(Some((cx, cz, cs, v))) = self.lod_cache.borrow().get(key) {
            if *cx == x && *cz == z && *cs == step {
                return Block::from_u8(*v);
            }
        }
        let s = step - 1;
        let center = self.surface_block(x + s / 2, z + s / 2);
        let pick = if s == 0 {
            center
        } else {
            let c0 = self.surface_block(x, z);
            let c1 = self.surface_block(x + s, z + s);
            if c0 == c1 {
                c0
            } else if c0 == center || c1 == center {
                center
            } else {
                c0
            }
        };
        self.lod_cache.borrow_mut()[key] = Some((x, z, step, pick as u8));
        pick
    }

    /// 该格是否落在某个强制池塘内（返回水面高度）
    fn pond_level(&self, x: i32, z: i32) -> Option<i32> {
        for &(cx, cz, rx, rz, level) in self.ponds.iter() {
            let dx = (x - cx) as f32 / rx.max(1) as f32;
            let dz = (z - cz) as f32 / rz.max(1) as f32;
            if dx * dx + dz * dz <= 1.0 {
                return Some(level);
            }
        }
        None
    }

    /// 该格是否为「紧贴水洼的湿边」：四邻里有任一格的水洼噪声越过水面阈值。
    ///
    /// 只比本格多算 2~4 次低频噪声（水洼阈值附近会提前退出），用来给水面刷一圈湿沙岸。
    #[inline]
    fn next_to_puddle(&self, x: i32, z: i32, here: f32) -> bool {
        if here > 0.16 {
            return false; // 自己就是水面
        }
        let _ = here;
        for &(dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)].iter() {
            let pn = self
                .n_puddle
                .get([(x + dx) as f64 * 0.055, (z + dz) as f64 * 0.055]) as f32;
            if pn > 0.16 {
                return true;
            }
        }
        false
    }

    // ------------------------------------------------------------ 河流
    //
    // ⚠ 历史事故（DEV 遗留）：这版河流曾在整片地表切出**大量平行横条**。根因三条，全部在这里修掉：
    //
    //   1. **中心线只靠"一个基准 + 高频小振幅"**：`river_z0 + 24sin(0.0042x) + 8sin(0.0171x)
    //      + 2.5·perlin(x*0.043)`。低频项让河是一条贯穿整个世界宽度的**固定 z 横带**，
    //      而 2.5 格振幅、波长仅 ~23 格的高频 perlin 又让它在一屏（24 格宽）里反复跨过
    //      同一片地表 —— 正交叠加的结果就是一排排平行短横条。
    //      现在中心线 = 三个**低频**正弦，最高频分量波长 90 格（≈4 屏才弯一次），
    //      振幅 4 格，最大斜率 A1W1+A2W2+A3W3 ≈ 0.57 格/格（≈30°）：
    //      在视野里是一条明确朝某个方向流的、连续蜿蜒的河，不再来回穿行。
    //   2. **宽度逻辑没接上**：`let _ = hw;` 把算好的半宽丢掉了，真正的判定是写死的
    //      `d < 4.0` / `d > hw + 1.2`（且 `hw` 用的是**二维**噪声 `n_river(x*0.011, z*0.011)`：
    //      同一横断面上不同 z 拿到不同半宽 → 岸边出现阶梯/锯齿断口）。
    //      现在半宽 = `2.0 + sin(x * TAU/420)` ∈ 1.0~3.0（总宽 2~6 格渐变），
    //      且**只依赖流向轴** → 同一横断面等宽，岸边是一条平滑曲线而不是锯齿。
    //   3. **距离用纯坐标差**：弯道处 `|z-c|` 会把河道"胀宽"（斜率越大越宽）。
    //      现在用垂距 `|z-c| / sqrt(1+c'^2)`，`c'` 解析求导、零额外噪声采样。
    //
    // 中心线仍是**纯坐标函数**（只依赖流向那一个轴），所以天然跨 chunk 连续、无断头/错位；
    // 水依旧拍在 `col[h]`（与 `render2d::draw_water_overlay` 的 `block(x, height_at, z)==Water`
    // 约定一致，改河面高度会让水波/荷叶/岸线整片消失）。
    // 遇到村庄/池塘/地标/洞穴仍然**收窄到 0**（该列不再是河，绝不覆盖），策略不变。

    /// 河 1（沿 +x 流）中心线：`x → (中心 z, dc/dx)`。三个低频正弦叠加，导数解析给出。
    #[inline]
    fn river1_path(&self, x: f32) -> (f32, f32) {
        let (a, b, c) = (
            x * RIVER_W1 + self.river_p1,
            x * RIVER_W2 + self.river_p2,
            x * RIVER_W3 + self.river_p5,
        );
        (
            self.river_z0 + RIVER_A1 * a.sin() + RIVER_A2 * b.sin() + RIVER_A3 * c.sin(),
            RIVER_A1 * RIVER_W1 * a.cos() + RIVER_A2 * RIVER_W2 * b.cos() + RIVER_A3 * RIVER_W3 * c.cos(),
        )
    }

    /// 河 2（沿 +z 流）中心线：`z → (中心 x, dc/dz)`。
    #[inline]
    fn river2_path(&self, z: f32) -> (f32, f32) {
        let (a, b, c) = (
            z * RIVER_W1 + self.river_p3,
            z * RIVER_W2 + self.river_p4,
            z * RIVER_W3 + self.river_p6,
        );
        (
            self.river_x0 + RIVER_A1 * a.sin() + RIVER_A2 * b.sin() + RIVER_A3 * c.sin(),
            RIVER_A1 * RIVER_W1 * a.cos() + RIVER_A2 * RIVER_W2 * b.cos() + RIVER_A3 * RIVER_W3 * c.cos(),
        )
    }

    /// 河 1 半宽（格）：1.0~3.0 → 总宽 2~6 格渐变。只跟流向轴 x 有关 → 同断面等宽。
    #[inline]
    fn river1_hw(&self, x: f32) -> f32 {
        RIVER_HW_MID + RIVER_HW_AMP * (x * RIVER_WW + self.river_pw1).sin()
    }

    /// 河 2 半宽（格）。
    #[inline]
    fn river2_hw(&self, z: f32) -> f32 {
        RIVER_HW_MID + RIVER_HW_AMP * (z * RIVER_WW + self.river_pw2).sin()
    }

    /// 河段判定：0=无，1=湿岸(Sand)，2=水(深 1 格)，3=水(深 2 格)
    ///
    /// 河面与两岸齐平（`col[h] = Water`），河床在 h-1 / h-2 → 「河床比两岸低 1~2 格」。
    /// 遇到村庄/池塘/地标/洞穴就**收窄到 0**（该列不再是河），不做任何覆盖。
    fn river_kind(&self, x: i32, z: i32, h: i32) -> u8 {
        if !river_enabled() {
            return 0;
        }
        if h <= SEA_LEVEL {
            return 0; // 已经是海/湖面，不重复挖
        }
        // ---- 到两条河中心线的**垂距**（弯道不胀宽）与各自的半宽，取归一化最"靠中心"的那条
        let (fx, fz) = (x as f32, z as f32);
        let mut score = f32::MAX; // d / hw：<1 中心水，<=1+1/hw 湿岸
        let mut hw_best = 0.0f32;
        {
            let (c, s) = self.river1_path(fx);
            let dz = fz - c;
            if dz.abs() <= RIVER_MAX_HW + 2.0 {
                let hw = self.river1_hw(fx);
                let d = dz.abs() * (1.0 + s * s).sqrt().recip();
                if d <= hw + 1.0 {
                    score = d / hw;
                    hw_best = hw;
                }
            }
        }
        if self.river_count >= 2 {
            let (c, s) = self.river2_path(fz);
            let dx = fx - c;
            if dx.abs() <= RIVER_MAX_HW + 2.0 {
                let hw = self.river2_hw(fz);
                let d = dx.abs() * (1.0 + s * s).sqrt().recip();
                if d <= hw + 1.0 && d / hw < score {
                    score = d / hw;
                    hw_best = hw;
                }
            }
        }
        if score == f32::MAX {
            return 0; // 绝大多数列在这里返回（只花了 6 次 sin/cos，没有噪声采样）
        }
        // ---- 尊重既有地形：村庄 / 洞穴 / 地标 / 池塘 全部让路（该列收窄到 0，绝不覆盖）
        let (acx, acz) = (x.div_euclid(CHUNK), z.div_euclid(CHUNK));
        // 村庄：只让**建筑真的压到这一列**的地方让路（`covers` 精确到格）。
        // 以前用 `kind==K_VILLAGE` 一刀切 3×3 chunk（≈48 格）→ 出生点周围 80×80 之内
        // 一条河都没有，且河被切成一段段（横条事故的放大器）。策略不变：该列收窄到 0。
        for dz in -2..=2 {
            for dx in -2..=2 {
                if let Some(v) = self.village(acx + dx, acz + dz) {
                    if v.covers(x, z) {
                        return 0;
                    }
                }
            }
        }
        // 洞穴：同样只让**真的覆盖这一列**的洞口让路（`ccache` 已缓存真实挖洞范围）。
        for dz in -1..=1 {
            for dx in -1..=1 {
                if self.kind(acx + dx, acz + dz) != K_CAVE {
                    continue;
                }
                if let Some(c) = self.cave(acx + dx, acz + dz) {
                    if c.feat.covers(x, z) {
                        return 0;
                    }
                }
            }
        }
        if let Some((lx, lz, _)) = self.landmark_anchor(acx, acz) {
            if (x - lx).abs().max((z - lz).abs()) <= LANDMARK_RADIUS + 3 {
                return 0;
            }
        }
        if self.pond_level(x, z).is_some() {
            return 0;
        }
        if score > 1.0 {
            return 1; // 湿岸：两岸各 1 格
        }
        // 中心较深：河床低 2 格（半径 1 格内，窄河时自然退化为全浅水）
        if score < 1.0 - 1.0 / hw_best.max(1.0) && h > SEA_LEVEL + 3 {
            3
        } else {
            2
        }
    }

    pub fn column(&self, x: i32, z: i32) -> Column {
        let mut col: Column = [Block::Air; WORLD_H as usize];
        let h = self.height(x, z);
        let (biome, core, edge) = self.biome_field(x, z, h);
        let (top, filler) = self.surface_pair_with(x, z, h, biome, core, edge);

        let stone_top = h - 3;
        let mut y = 0;
        while y <= h && y < WORLD_H {
            col[y as usize] = if y == h {
                top
            } else if y > stone_top {
                filler
            } else {
                Block::Stone
            };
            y += 1;
        }
        // 水
        if h < SEA_LEVEL {
            let mut y = h + 1;
            while y <= SEA_LEVEL && y < WORLD_H {
                col[y as usize] = Block::Water;
                y += 1;
            }
        }

        // ---- 强制池塘：挖到水面高度以下并灌水（只在低洼处生效，形成自然岸线）
        if let Some(level) = self.pond_level(x, z) {
            {
                let bottom = level - 3;
                for y in 0..WORLD_H {
                    if y > level {
                        col[y as usize] = Block::Air;
                    }
                }
                for y in bottom.max(0)..=level {
                    col[y as usize] = if y <= bottom + 1 { Block::Sand } else { Block::Water };
                }
            }
        }

        // ---- 沼泽：局部浅水洼（水面多、泥岸、芦苇），只在湿地低洼处生效
        // 与强制池塘重叠时让池塘优先，避免出现两层水面
        if biome == Biome::Swamp
            && h > SEA_LEVEL + 1
            && h < SEA_LEVEL + 9
            && self.pond_level(x, z).is_none()
        {
            let p = self.n_puddle.get([x as f64 * 0.055, z as f64 * 0.055]) as f32;
            if p > 0.16 {
                // 水面比周围地表低 2 格：走路会被挡住（Water 不可走），形成湿地水网
                let level = (h - 2).max(SEA_LEVEL - 1).max(1);
                let bottom = (level - 2).max(0);
                let mut y = level + 1;
                while y < WORLD_H {
                    col[y as usize] = Block::Air;
                    y += 1;
                }
                let mut y = bottom;
                while y <= level {
                    col[y as usize] = if y <= bottom + 1 {
                        Block::Dirt
                    } else {
                        Block::Water
                    };
                    y += 1;
                }
            } else if p > 0.03 && self.next_to_puddle(x, z, p) {
                // 湿边：水洼外一圈换成 Sand（湿沙岸），让水面不再和泥地硬接
                col[h as usize] = Block::Sand;
                if r01(self.seed, x, z, 611) < 0.20 {
                    col[(h + 1) as usize] = Block::Moss; // 岸边芦苇
                }
            } else if p > 0.02 {
                if r01(self.seed, x, z, 611) < 0.12 {
                    col[(h + 1) as usize] = Block::Moss;
                }
            }
        }

        // ---- 森林：地表洒落叶层（Leaf 比 Grass 暗一档 → 画面立刻能看出是林地）
        // 密度随核心度渐变：林缘 8% → 森林内部 32%，边界自然过渡
        if biome == Biome::Forest && col[h as usize] == TOP_FOREST {
            let dens = 0.08 + 0.24 * core;
            if r01(self.seed, x, z, 331) < dens {
                col[h as usize] = Block::Leaf;
            }
        }

        // ---- 荒野石林：地表碎石露头（边缘稀疏，核心密集）
        if biome == Biome::Badlands && col[h as usize] == Block::Dirt {
            let r = r01(self.seed, x, z, 341) * (0.5 + 0.5 * core);
            if r < 0.10 {
                col[(h + 1) as usize] = Block::Rubble;
            } else if r < 0.15 {
                col[h as usize] = Block::Stone;
            }
        }

        // ---- 河流（在自然装饰之后、建筑叠加之前：水面盖住草地/落叶层，且不覆盖建筑）
        match self.river_kind(x, z, h) {
            k @ (2 | 3) => {
                col[h as usize] = Block::Water;
                if h >= 2 {
                    if k == 3 {
                        col[(h - 1) as usize] = Block::Water;
                        col[(h - 2) as usize] = Block::Sand;
                    } else {
                        col[(h - 1) as usize] = Block::Sand;
                    }
                }
            }
            1 => {
                if h >= 1 {
                    col[h as usize] = Block::Sand; // 湿岸
                }
            }
            _ => {}
        }

        // ---- 叠加层：先村庄（可清空地形），再自然装饰（只填空气，绝不覆盖建筑）
        let acx = x.div_euclid(CHUNK);
        let acz = z.div_euclid(CHUNK);
        for dz in -2..=2 {
            for dx in -2..=2 {
                if let Some(v) = self.village(acx + dx, acz + dz) {
                    if v.covers(x, z) {
                        Self::apply(&mut col, h, &v, x, z, false);
                    }
                }
            }
        }
        for dz in -1..=1 {
            for dx in -1..=1 {
                let f = self.feature(acx + dx, acz + dz);
                if f.covers(x, z) {
                    Self::apply(&mut col, h, &f, x, z, true);
                }
            }
        }
        // ---- 矿洞入口：最后叠加（可挖穿地层/树根）。
        //
        // 性能关键：先用 `kind()`（一次哈希）筛锚点，只有 K_CAVE 锚点才去 `cave()`
        // 做昂贵校验。全扫 9 个锚点做校验会把冷列 p90 从 15.9µs 抬到 30µs。
        for dz in -1..=1 {
            for dx in -1..=1 {
                let k = (acx + dx, acz + dz);
                if self.kind(k.0, k.1) != K_CAVE {
                    continue;
                }
                let Some(c) = self.cave(k.0, k.1) else { continue };
                if c.feat.covers(x, z) {
                    Self::apply(&mut col, h, &c.feat, x, z, false);
                }
            }
        }
        col
    }

    fn apply(col: &mut [Block], h: i32, f: &Feature, x: i32, z: i32, only_air: bool) {
        let key = (x, z);
        if !only_air {
            if let Some(carves) = f.carves.get(&key) {
                for &(y0, y1) in carves.iter() {
                    for y in y0..=y1 {
                        if y >= 0 && y < WORLD_H {
                            col[y as usize] = Block::Air;
                        }
                    }
                }
            }
        }
        // 地表替换层（泥坑/湿岸）：无论 only_air 都要生效
        if !f.replace.is_empty() {
            if let Some(rep) = f.replace.get(&key) {
                for &(y, b) in rep.iter() {
                    if y >= 0 && y < WORLD_H {
                        col[y as usize] = b;
                    }
                }
            }
        }
        let sets = match f.sets.get(&key) {
            Some(s) => s,
            None => return,
        };
        let mut min_y = i32::MAX;
        for &(y, b) in sets.iter() {
            if y < 0 || y >= WORLD_H {
                continue;
            }
            if y < min_y {
                min_y = y;
            }
            if only_air && col[y as usize] != Block::Air {
                continue;
            }
            col[y as usize] = b;
        }
        // 地基：建筑最低方块之下到地表之间补土，避免悬空/夺坡露缝
        if !only_air && min_y > h + 1 && min_y <= WORLD_H {
            for y in (h + 1)..min_y {
                if y < 0 || y >= WORLD_H {
                    continue;
                }
                let cur = col[y as usize];
                if cur == Block::Air || cur == Block::Water {
                    col[y as usize] = Block::Dirt;
                }
            }
        }
    }

    /// 单方块查询（chunk 未加载时的兜底，与 chunk 数据完全一致）
    pub fn sample_block(&self, x: i32, y: i32, z: i32) -> Block {
        if y < 0 || y >= WORLD_H {
            return Block::Air;
        }
        // 深部（地表以下 6 格起）必为石层：O(1) 直出，不必重建整列
        let h = self.height(x, z);
        if y <= h - 6 {
            return Block::Stone;
        }
        if y > h + 12 {
            return Block::Air;
        }
        let mut slot = self.last_col.borrow_mut();
        let hit = match *slot {
            Some((cx, cz, _)) => cx == x && cz == z,
            None => false,
        };
        if !hit {
            let col = self.column(x, z);
            *slot = Some((x, z, col));
        }
        match *slot {
            Some((_, _, col)) => col[y as usize],
            None => Block::Air,
        }
    }

    // ------------------------------------------------------------ 特征锚点

    pub fn kind(&self, ax: i32, az: i32) -> u8 {
        if self.forced.iter().any(|&(a, b)| a == ax && b == az) {
            return K_VILLAGE;
        }
        let r = (hsh(self.seed, ax, az, 21) % 1000) as i32;
        if r < 16 {
            K_VILLAGE
        } else if r < 66 {
            K_RUIN
        } else if r >= 970 {
            K_CAVE // 3% 的锚点：矿洞入口（从装饰区间尾巴切出来，不影响上面两条阈值）
        } else {
            K_DECOR
        }
    }

    pub fn feature(&self, ax: i32, az: i32) -> Rc<Feature> {
        if let Some(f) = self.cache.borrow().get(&(ax, az)) {
            return f.clone();
        }
        let mut feat = self.build_decor(ax, az);
        feat.compute_bbox();
        let built = Rc::new(feat);
        self.cache.borrow_mut().insert((ax, az), built.clone());
        built
    }

    pub fn village(&self, ax: i32, az: i32) -> Option<Rc<Feature>> {
        if let Some(v) = self.vcache.borrow().get(&(ax, az)) {
            return v.clone();
        }
        let built = if self.kind(ax, az) == K_VILLAGE {
            self.build_village(ax, az).map(|mut f| {
                f.compute_bbox();
                Rc::new(f)
            })
        } else {
            None
        };
        self.vcache.borrow_mut().insert((ax, az), built.clone());
        built
    }

    /// 锚点 chunk 的矿洞入口（每个锚点至多一处，结果缓存）。
    ///
    /// step1：先给出结构与缓存通道，生成逻辑在 `compute_cave` 里（下一步填）。
    pub fn cave(&self, cx: i32, cz: i32) -> Option<Rc<CaveInfo>> {
        if let Some(c) = self.ccache.borrow().get(&(cx, cz)) {
            return c.clone();
        }
        let built = self.compute_cave(cx, cz).map(Rc::new);
        self.ccache.borrow_mut().insert((cx, cz), built.clone());
        built
    }

    /// 确定性判定：该锚点 chunk 是否出矿洞入口，出的话建出叠加层。
    ///
    /// 全部由 `(seed, cx, cz)` 派生的哈希决定，不碰任何全局 RNG；
    /// 校验顺序从便宜到贵（哈希 → 高度 → 平坦度 → 水体 → 地标 → 村庄），
    /// 因此绝大多数列只花一次哈希就被否决，不会拖慢 `sample_block`。
    fn compute_cave(&self, cx: i32, cz: i32) -> Option<CaveInfo> {
        let s = self.seed;
        // 调用方（column）已用 `kind() == K_CAVE` 先筛过一遍（省一次缓存查询）；
        // 这里再判一次，保证 `cave()` 被任何地方直接调用时语义一致。
        if self.kind(cx, cz) != K_CAVE {
            return None;
        }
        // 洞口留在本 chunk 内（竖井在 z+1，腔体 ±4 仍落在本 chunk / 相邻 chunk）
        let ex = cx * CHUNK + 4 + (r01(s, cx, cz, 7002) * 7.0) as i32; // +4..=+10
        let ez = cz * CHUNK + 5 + (r01(s, cx, cz, 7003) * 6.0) as i32; // +5..=+10
        let h = self.height(ex, ez);
        // 3) 太矮/太低：向下 6~14 格会穿到世界底或水下
        if h < 14 || h <= SEA_LEVEL + 6 {
            return None;
        }
        if !self.flat_area(ex, ez, 3) {
            return None;
        }
        // 4) 不压池塘 / 既有地标 / 村庄范围
        if self.pond_level(ex, ez).is_some() || self.pond_level(ex + 1, ez).is_some() {
            return None;
        }
        if self.landmark_at(ex, ez).is_some() {
            return None;
        }
        // 村庄：用「5×5 锚点环里有村庄锚点就否决」代替 in_village。
        // in_village 会真的把村庄 Feature 建出来（首建 80µs+，是冷列 p90 的唯一尖刺源）；
        // 而洞的占地 ≤11×11 格、中心必在本 chunk 内，只要邻域有村庄锚点就否决即已足够安全
        // （比 in_village 更保守，绝不会覆盖村庄建筑）。
        for dz2 in -2..=2 {
            for dx2 in -2..=2 {
                if self.kind(cx + dx2, cz + dz2) == K_VILLAGE {
                    return None;
                }
            }
        }
        let depth = (6 + (r01(s, cx, cz, 7004) * 9.0) as i32).min(h - 6).max(4); // 6..=14
        let sz = 5 + 2 * (r01(s, cx, cz, 7005) * 3.0) as i32; // 与 build_cave 同源
        let parts = self.build_cave(cx, cz, ex, ez, h, depth);
        Some(CaveInfo {
            anchor: (cx, cz),
            mouth: (ex, ez),
            surface: h,
            depth,
            chamber: (ex - (sz / 2), ez + 1 - (sz / 2), ex + (sz / 2), ez + 1 + (sz / 2)),
            floor_y: parts.floor_y,
            roof_y: parts.roof_y,
            lodes: parts.lodes,
            chest: parts.chest,
            nests: parts.nests,
            decor: parts.decor,
            feat: parts.feat,
        })
    }

    /// 洞壁方块：Stone 为主、混 Rubble 制造碎石感（确定性）
    fn wall_block(seed: u64, x: i32, y: i32, z: i32) -> Block {
        if hsh(seed, x, y, z) % 7 == 0 {
            Block::Rubble
        } else {
            Block::Stone
        }
    }

    /// 建矿洞入口叠加层：门口石框(2×3) + 竖井(向下 depth) + 腔体(5/7/9 见方) + 1~2 条短支洞。
    fn build_cave(&self, ax: i32, az: i32, ex: i32, ez: i32, h: i32, depth: i32) -> CaveParts {
        let s = self.seed;
        let mut f = Feature::default();
        let yb = (h - depth).max(4); // 竖井底 = 腔体顶
        let yf = (yb - 3).max(1); // 腔体地板

        // ---- 1) 门口石框：两格宽的门槛保持「脚底实心 + 头两格空」→ 洞口可走
        //
        // 关键：`walkable` 是按**该列自己的** `height_at` 取地面的，而平坦度只保证 ±3 格高差，
        // 所以门槛/立柱必须逐列取自己的地表高度，否则坡上那一格的门洞会被判成不可走。
        let mut top_h = h;
        for x in [ex, ex + 1] {
            let hh = self.height(x, ez);
            top_h = top_h.max(hh);
            f.carve(x, ez, hh + 1, hh + 3); // 清掉挡在门洞里的树/灌木
            f.set(x, hh, ez, Block::StoneBrick); // 脚底实心 → 可走
        }
        for x in [ex - 1, ex + 2] {
            let hh = self.height(x, ez);
            top_h = top_h.max(hh);
            f.carve(x, ez, hh + 1, hh + 3);
            for y in (hh + 1)..=(hh + 3) {
                f.set(x, y, ez, Block::StoneBrick); // 两侧立柱
            }
        }
        for x in (ex - 1)..=(ex + 2) {
            f.set(x, top_h + 3, ez, Block::Pillar); // 门楣（取最高那列的顶）
        }
        // 门口两格宽石砖小路（3 格长，接住外面地形；不覆盖水面）
        for z in (ez - 3)..ez {
            for x in [ex, ex + 1] {
                let hh = self.height(x, z);
                if hh > SEA_LEVEL + 1 && self.pond_level(x, z).is_none() {
                    f.set(x, hh, z, Block::StoneBrick);
                }
            }
        }

        // ---- 2) 竖井：门后 2×2 直下（地表挖穿 → 坑口本身不可走，坑口一圈是石）
        for x in ex..=(ex + 1) {
            for z in (ez + 1)..=(ez + 2) {
                let hh = self.height(x, z);
                f.carve(x, z, yb.min(hh), hh);
            }
        }
        for x in (ex - 1)..=(ex + 2) {
            for z in (ez + 1)..=(ez + 3) {
                if (ex..=(ex + 1)).contains(&x) && ((ez + 1)..=(ez + 2)).contains(&z) {
                    continue; // 坑口本体
                }
                let hh = self.height(x, z);
                f.set(x, hh, z, Block::Stone); // 坑口石圈
            }
        }

        // ---- 3) 腔体：5/7/9 见方 + 3 格净高，洞壁 Stone/Rubble，洞底偶发微光
        let sz = 5 + 2 * (r01(s, ax, az, 7005) * 3.0) as i32; // 5 / 7 / 9
        let half = sz / 2;
        let (ccx, ccz) = (ex, ez + 1);
        // 至少一个微光点：中心地板换 Glow（偶发额外 Crystal/Glow 仍在下面按哈希撒）
        let (x0, x1, z0, z1) = (ccx - half, ccx + half, ccz - half, ccz + half);
        for x in x0..=x1 {
            for z in z0..=z1 {
                f.carve(x, z, yf + 1, yb); // 空腔（地板保留）
                let r = r01(s, x, z, 7007);
                let floor = if r < 0.03 {
                    Block::Crystal
                } else if r < 0.07 {
                    Block::Glow
                } else {
                    Block::Stone
                };
                f.set(x, yf, z, floor);
                // 顶盖：竖井开口（门后 2×2）必须是空的，否则会把井筒堵死
                let shaft_hole = x >= ex && x <= ex + 1 && z >= ez + 1 && z <= ez + 2;
                if !shaft_hole {
                    f.set(x, yb + 1, z, Block::Stone);
                }
            }
        }
        f.set(ccx, yf, ccz, Block::Glow); // 洞心长明微光（保证每个洞都有光源）
        for x in (x0 - 1)..=(x1 + 1) {
            for z in (z0 - 1)..=(z1 + 1) {
                if x >= x0 && x <= x1 && z >= z0 && z <= z1 {
                    continue; // 内圈已处理
                }
                for y in yf..=(yb + 1) {
                    f.set(x, y, z, Self::wall_block(s, x, y, z));
                }
            }
        }

        // ---- 4) 短支洞 1~2 条：2 宽 × 2 高 × 3~6 长，尽头封口
        let nb = 1 + (r01(s, ax, az, 7006) * 2.0) as i32; // 1..=2
        for bi in 0..nb {
            let dir = (r01(s, ax, az, 7100 + bi) * 4.0) as i32; // 0 北 1 南 2 西 3 东
            let len = 3 + (r01(s, ax, az, 7200 + bi) * 4.0) as i32; // 3..=6
            let (mut tx, mut tz) = match dir {
                0 => (ccx - 1, z0 - 1),
                1 => (ccx - 1, z1 + 1),
                2 => (x0 - 1, ccz - 1),
                _ => (x1 + 1, ccz - 1),
            };
            // 支洞的壳（侧壁/顶盖）绝不能写进主腔体内部，否则会把腔体边缘堵掉
            let in_chamber = |x: i32, z: i32| x >= x0 && x <= x1 && z >= z0 && z <= z1;
            for step in 0..len {
                for dx in 0..2 {
                    for dz in 0..2 {
                        let (x, z) = (tx + dx, tz + dz);
                        f.carve(x, z, yf + 1, yf + 2); // 2 格净高
                        f.set(x, yf, z, Block::Stone); // 支洞地板
                        if !in_chamber(x, z) {
                            f.set(x, yf + 3, z, Block::Stone); // 顶
                        }
                    }
                }
                // 两侧壁（垂直于行进方向）
                let mut wall = |x: i32, z: i32| {
                    if !in_chamber(x, z) {
                        for y in (yf + 1)..=(yf + 2) {
                            f.set(x, y, z, Self::wall_block(s, x, y, z));
                        }
                    }
                };
                if dir <= 1 {
                    for z in [tz, tz + 1] {
                        for x in [tx - 1, tx + 2] {
                            wall(x, z);
                        }
                    }
                } else {
                    for x in [tx, tx + 1] {
                        for z in [tz - 1, tz + 2] {
                            wall(x, z);
                        }
                    }
                }
                if step + 1 < len {
                    match dir {
                        0 => tz -= 1,
                        1 => tz += 1,
                        2 => tx -= 1,
                        _ => tx += 1,
                    }
                }
            }
            // 尽头封口（2×3 的石/Rubble 墙），避免支洞漏到天然土层里像"断头路"
            for dx in 0..2 {
                for dz in 0..2 {
                    let (x, z) = match dir {
                        0 => (tx + dx, tz - 1 + dz),
                        1 => (tx + dx, tz + 2 + dz),
                        2 => (tx - 1 + dz, tz + dx),
                        _ => (tx + 2 + dz, tz + dx),
                    };
                    if x >= x0 && x <= x1 && z >= z0 && z <= z1 {
                        continue; // 落回主腔体的位置不封口
                    }
                    for y in yf..=(yf + 3) {
                        f.set(x, y, z, Self::wall_block(s, x, y, z));
                    }
                }
            }
        }

        // ---- 5) 洞内内容（矿脉 / 宝箱位 / 巢穴位），确定性
        let (lodes, chest, nests) = self.cave_content(&mut f, ax, az, x0, x1, z0, z1, yf, yb);

        // ---- 6) 洞内微结构（钟乳石 / 水洼 / 碎石 / 苔藓）：**纯装饰**，不动可行走性
        //
        // 宝箱/巢穴所在列不铺地饰（否则宝箱会"浮在水洼上"）；竖井口不挂钟乳石。
        let mut avoid: Vec<(i32, i32)> = Vec::with_capacity(3);
        if let Some((cx2, _, cz2)) = chest {
            avoid.push((cx2, cz2));
        }
        for &(nx, _, nz) in nests.iter() {
            avoid.push((nx, nz));
        }
        let decor = if self.cave_decor_on() {
            self.cave_decor(
                &mut f,
                ax,
                az,
                (x0, x1, z0, z1),
                (yf, yb),
                (ex, ez + 1, ex + 1, ez + 2),
                &avoid,
            )
        } else {
            CaveDecor::default()
        };

        f.compute_bbox();
        CaveParts {
            feat: f,
            roof_y: yb,
            floor_y: yf,
            lodes,
            chest,
            nests,
            decor,
        }
    }

    /// 洞内微结构：钟乳石 / 水洼 / 碎石堆 / 苔藓斑（**只加装饰，不改可行走性**）。
    ///
    /// 纪律（每条都对应一条单测）：
    /// * 钟乳石只挂在"上面是洞顶盖"的腔体列，从 `roof_y` 往下最多 3 格，
    ///   但**最下一格不低于 `floor_y + 2`** → 站立带 `floor_y+1 / floor_y+2` 永远干净；
    ///   竖井口（`shaft` 盒）与地饰避让列（宝箱/巢穴）不挂。
    /// * 地饰（水洼/碎石/苔藓）只**换 `floor_y` 那一格**，且只换原本是 Stone 的地板
    ///   （Crystal/Glow 的发光地板与洞心长明灯不动）→ 水洼天然 1 格深。
    /// * 位置/种类/大小全由 `hsh(seed, …)` 派生；密度按 12×12 世界格分区，每区 1~2 处。
    fn cave_decor(
        &self,
        f: &mut Feature,
        ax: i32,
        az: i32,
        ch: (i32, i32, i32, i32),
        fy: (i32, i32),
        shaft: (i32, i32, i32, i32),
        avoid: &[(i32, i32)],
    ) -> CaveDecor {
        const CELL: i32 = 12;
        let s = self.seed;
        let (x0, x1, z0, z1) = ch;
        let (yf, yb) = fy;
        let mut d = CaveDecor::default();
        // 钟乳石的最下一格：比站立带高一格起（yf+1 脚 / yf+2 头 两层永远不碰）
        let hang_lo = yf + 2;
        let (ccx, ccz) = ((x0 + x1) / 2, (z0 + z1) / 2); // 洞心（长明灯，不许覆盖）
        let in_shaft = |x: i32, z: i32| x >= shaft.0 && x <= shaft.2 && z >= shaft.1 && z <= shaft.3;
        // 地板原本是不是可换的 Stone（Crystal/Glow 的发光地板留给光源，不动）
        let floor_plain = |x: i32, z: i32| {
            !(x == ccx && z == ccz)
                && x >= x0
                && x <= x1
                && z >= z0
                && z <= z1
                && !in_shaft(x, z)
                && !avoid.contains(&(x, z))
                && r01(s, x, z, 7007) >= 0.07
        };
        // 12×12 分区（世界格对齐 → 与洞心无关，同 seed 同分区）
        let (cxa, cxb) = (x0.div_euclid(CELL), x1.div_euclid(CELL));
        let (cza, czb) = (z0.div_euclid(CELL), z1.div_euclid(CELL));
        for cx in cxa..=cxb {
            for cz in cza..=czb {
                // 本分区与腔体的交集（空 → 不出装饰）
                let ix0 = (cx * CELL).max(x0);
                let ix1 = (cx * CELL + CELL - 1).min(x1);
                let iz0 = (cz * CELL).max(z0);
                let iz1 = (cz * CELL + CELL - 1).min(z1);
                if ix0 > ix1 || iz0 > iz1 {
                    continue;
                }
                // 每区 1~2 处（哈希决定，不是满地）
                let n = 1 + (hsh(s, cx, cz, 7600) % 2) as i32;
                for i in 0..n {
                    let wx = ix1 - ix0 + 1;
                    let wz = iz1 - iz0 + 1;
                    let px = ix0 + (hsh(s, cx, cz, 7610 + i) % wx as u64) as i32;
                    let pz = iz0 + (hsh(s, cx * 31 + 7, cz, 7620 + i) % wz as u64) as i32;
                    // 种类按分区轮转，保证小洞也容易三种都出（"不是满地"靠分区数限制）
                    let kind = ((hsh(s, cx, cz, 7630 + i)
                        + i as u64
                        + ax.rem_euclid(4) as u64 * 3
                        + az.rem_euclid(4) as u64 * 5)
                        % 4) as u8;
                    match kind {
                        CD_STAL => {
                            // 钟乳石：从洞顶盖（yb+1）往下挂 1~3 格，夹住站立带
                            if in_shaft(px, pz) || avoid.contains(&(px, pz)) {
                                continue;
                            }
                            let want = 1 + (hsh(s, px, pz, 7640) % 3) as i32; // 1..=3
                            let lo = hang_lo.max(yb - want + 1);
                            let mut hit = false;
                            for y in lo..=yb {
                                if y < hang_lo {
                                    continue;
                                }
                                f.set(px, y, pz, Block::Stone);
                                d.stalactites.push((px, y, pz));
                                hit = true;
                            }
                            if hit {
                                d.clusters.push((px, pz, CD_STAL));
                            }
                        }
                        CD_PUDDLE => {
                            // 水洼：d×d（d=2..4）的浅池，**只换地板那一格** → 1 格深
                            let dd = 2 + (hsh(s, px, pz, 7650) % 3) as i32; // 2..=4
                            let mut any = false;
                            for x in px..(px + dd).min(x1 + 1) {
                                for z in pz..(pz + dd).min(z1 + 1) {
                                    if !floor_plain(x, z) || decor_floor_taken(&d, x, z) {
                                        continue;
                                    }
                                    swap_floor(f, x, yf, z, Block::Water);
                                    d.puddles.push((x, yf, z));
                                    any = true;
                                }
                            }
                            if any {
                                d.clusters.push((px, pz, CD_PUDDLE));
                            }
                        }
                        CD_RUBBLE => {
                            // 碎石堆：1~2 格 Rubble 躺在地板上
                            let cnt = 1 + (hsh(s, px, pz, 7660) % 2) as i32;
                            let mut any = false;
                            for k in 0..cnt {
                                let (x, z) = (px + (k & 1), pz + (k >> 1));
                                if !floor_plain(x, z) || decor_floor_taken(&d, x, z) {
                                    continue;
                                }
                                swap_floor(f, x, yf, z, Block::Rubble);
                                d.rubble.push((x, yf, z));
                                any = true;
                            }
                            if any {
                                d.clusters.push((px, pz, CD_RUBBLE));
                            }
                        }
                        _ => {
                            // 苔藓斑：2~3 格的 Moss 薄片（草地底色的 mossy 变体）
                            let cnt = 2 + (hsh(s, px, pz, 7670) % 2) as i32;
                            let mut any = false;
                            for k in 0..cnt {
                                let (x, z) = (px + (k & 1), pz + (k >> 1));
                                if !floor_plain(x, z) || decor_floor_taken(&d, x, z) {
                                    continue;
                                }
                                swap_floor(f, x, yf, z, Block::Moss);
                                d.moss.push((x, yf, z));
                                any = true;
                            }
                            if any {
                                d.clusters.push((px, pz, CD_MOSS));
                            }
                        }
                    }
                }
            }
        }
        d
    }

    /// 洞内内容：矿脉(2~5 处 × 2~4 格，固定在腔体边缘的洞壁上) + 宝箱标记位(60%) + 巢穴位(1~2)
    ///
    /// 只往 Feature 里写方块/返回坐标，不引入任何实体；game 侧按坐标刷宝箱与怪。
    fn cave_content(
        &self,
        f: &mut Feature,
        ax: i32,
        az: i32,
        x0: i32,
        x1: i32,
        z0: i32,
        z1: i32,
        yf: i32,
        yb: i32,
    ) -> (Vec<(i32, i32, i32)>, Option<(i32, i32, i32)>, Vec<(i32, i32, i32)>) {
        let s = self.seed;
        let mut lodes = Vec::new();
        // 矿脉：沿腔体四周的洞壁（外圈一圈）撒 2~5 处，每处竖着 2~4 格，Crystal/Glow 混
        let n_lode = 2 + (r01(s, ax, az, 5300) * 4.0) as i32; // 2..=5
        for i in 0..n_lode {
            // 沿周长均匀取位 + 抖动，保证分布不扎堆
            let side = (r01(s, ax, az, 5310 + i) * 4.0) as i32; // 0 北 1 南 2 西 3 东
            let t = r01(s, ax, az, 5320 + i);
            let (wx, wz) = match side {
                0 => (x0 + (t * (x1 - x0) as f32) as i32, z0 - 1),
                1 => (x0 + (t * (x1 - x0) as f32) as i32, z1 + 1),
                2 => (x0 - 1, z0 + (t * (z1 - z0) as f32) as i32),
                _ => (x1 + 1, z0 + (t * (z1 - z0) as f32) as i32),
            };
            let len = 2 + (r01(s, ax, az, 5330 + i) * 3.0) as i32; // 2..=4
            let y0 = (yf + 1 + (r01(s, ax, az, 5340 + i) * 1.5) as i32).min(yb - len + 1);
            let glow_vein = r01(s, ax, az, 5350 + i) < 0.35;
            for k in 0..len {
                let y = y0 + k;
                let b = if glow_vein {
                    Block::Glow
                } else if r01(s, ax, az, 5360 + i) < 0.7 {
                    Block::Crystal
                } else {
                    Block::Glow
                };
                f.set(wx, y, wz, b);
            }
            lodes.push((wx, y0 + len / 2, wz));
        }

        // 宝箱标记位：60% 概率，放在中心附近的地板上方一格
        let chest = if r01(s, ax, az, 5301) < 0.6 {
            let (cx, cz) = (x0 + (x1 - x0) / 2, z0 + (z1 - z0) / 2);
            let ox = (r01(s, ax, az, 5302) * 3.0) as i32 - 1; // -1..=1
            let oz = (r01(s, ax, az, 5303) * 3.0) as i32 - 1;
            Some((cx + ox, yf + 1, cz + oz))
        } else {
            None
        };

        // 巢穴位：1~2 个，偏离中心 1~2 格（不要和宝箱重叠）
        let n_nest = 1 + (r01(s, ax, az, 5304) * 2.0) as i32; // 1..=2
        let mut nests = Vec::new();
        let (ccx, ccz) = (x0 + (x1 - x0) / 2, z0 + (z1 - z0) / 2);
        for i in 0..n_nest {
            // 注意：`r01(..) as i32` 恒为 0，必须乘完再 cast，否则两个巢穴会重叠成同一个坐标
            let sign_x = if r01(s, ax, az, 5370 + i) < 0.5 { -1 } else { 1 };
            let sign_z = if r01(s, ax, az, 5380 + i) < 0.5 { -1 } else { 1 };
            let p = (ccx + sign_x * 2, yf + 1, ccz + sign_z * 2);
            if Some(p) != chest && !nests.contains(&p) {
                nests.push(p);
            }
        }
        if nests.is_empty() {
            nests.push((ccx, yf + 1, ccz));
        }
        (lodes, chest, nests)
    }

    fn in_village(&self, x: i32, z: i32) -> bool {
        let acx = x.div_euclid(CHUNK);
        let acz = z.div_euclid(CHUNK);
        for dz in -2..=2 {
            for dx in -2..=2 {
                let (bx, bz) = (acx + dx, acz + dz);
                if self.kind(bx, bz) != K_VILLAGE {
                    continue;
                }
                if let Some(v) = self.village(bx, bz) {
                    if v.occupied.contains(&(x, z)) {
                        return true;
                    }
                }
            }
        }
        false
    }

    fn flat_area(&self, cx: i32, cz: i32, r: i32) -> bool {
        let mut lo = i32::MAX;
        let mut hi = i32::MIN;
        for dz in -1..=1 {
            for dx in -1..=1 {
                let h = self.height(cx + dx * r, cz + dz * r);
                lo = lo.min(h);
                hi = hi.max(h);
            }
        }
        lo > SEA_LEVEL + 1 && hi - lo <= 3
    }

    fn area_max_height(&self, cx: i32, cz: i32, r: i32) -> i32 {
        let mut hi = i32::MIN;
        for dz in -1..=1 {
            for dx in -1..=1 {
                hi = hi.max(self.height(cx + dx * r, cz + dz * r));
            }
        }
        hi
    }

    // ------------------------------------------------------------ 自然装饰

    fn build_decor(&self, ax: i32, az: i32) -> Feature {
        let mut f = Feature::default();
        let landmark = self.landmark_anchor(ax, az);
        let has_landmark = landmark.is_some();
        if let Some((lx, lz, kind)) = landmark {
            self.build_landmark(&mut f, lx, lz, kind);
        }
        // 废墟与地标互斥，避免同一片地叠两套石头
        if !has_landmark && self.kind(ax, az) == K_RUIN {
            if let Some(r) = self.build_ruins(ax, az) {
                return r;
            }
        }
        let s = self.seed;
        let bx = ax * CHUNK;
        let bz = az * CHUNK;

        // ---- 群系：决定树密度与装饰倾向（用 chunk 中心采样，单点判定以保证同 chunk 一致）
        let mid_h = self.height(bx + 8, bz + 8);
        let biome = self.biome_of(bx + 8, bz + 8, mid_h);

        // ---- 群系微结构（每 chunk ≤1 处；只在群系内部）
        self.add_micro(&mut f, ax, az);

        // 树：2..4 棵；森林约 3 倍密度，荒野几乎不长树，沼泽减半
        let base_n = 2 + (r01(s, ax, az, 31) * 3.0) as i32;
        let n = match biome {
            Biome::Forest => (base_n * 3).min(14),
            Biome::Badlands => 1,
            Biome::Swamp => (base_n / 2).max(1),
            _ => base_n,
        };
        for i in 0..n {
            let x = bx + (r01(s, ax, az, 40 + i * 3) * 15.9) as i32;
            let z = bz + (r01(s, ax, az, 41 + i * 3) * 15.9) as i32;
            self.try_tree(&mut f, x, z, r01(s, ax, az, 42 + i * 3));
        }

        // 荒野石林：石柱成簇露头（荒野群系的辨识度）
        if biome == Biome::Badlands {
            let cnt = 2 + (r01(s, ax, az, 160) * 4.0) as i32;
            for i in 0..cnt {
                let x = bx + (r01(s, ax, az, 161 + i * 2) * 15.9) as i32;
                let z = bz + (r01(s, ax, az, 162 + i * 2) * 15.9) as i32;
                let h = self.height(x, z);
                if h <= SEA_LEVEL + 1 || f.occupied.contains(&(x, z)) {
                    continue;
                }
                let th = 1 + (r01(s, x, z, 170 + i) * 3.0) as i32;
                for y in 1..=th {
                    f.set(
                        x,
                        h + y,
                        z,
                        if y == th { Block::Stone } else { Block::Pillar },
                    );
                }
            }
        }

        // 倒木 + 树桩
        // 地面细节：草丛小花（不挡路，纯视觉）
        if r01(s, ax, az, 100) < 0.45 {
            let cnt = 1 + (r01(s, ax, az, 101) * 3.0) as i32;
            for i in 0..cnt {
                let x = bx + (r01(s, ax, az, 102 + i * 2) * 15.9) as i32;
                let z = bz + (r01(s, ax, az, 103 + i * 2) * 15.9) as i32;
                let h = self.height(x, z);
                let (top, _) = self.surface_pair(x, z, h);
                if top != Block::Grass || f.occupied.contains(&(x, z)) {
                    continue;
                }
                let kind = match (r01(s, ax, az, 120 + i) * 3.0) as i32 {
                    0 => Block::Flower,
                    1 => Block::FlowerWhite,
                    _ => Block::FlowerPink,
                };
                f.set(x, h + 1, z, kind);
            }
        }

        if r01(s, ax, az, 60) < 0.5 {
            let x = bx + (r01(s, ax, az, 61) * 15.9) as i32;
            let z = bz + (r01(s, ax, az, 62) * 15.9) as i32;
            self.fallen_log(&mut f, x, z, r01(s, ax, az, 63));
        }

        // 蘑菇簇
        if r01(s, ax, az, 70) < 0.55 {
            let x = bx + (r01(s, ax, az, 71) * 15.9) as i32;
            let z = bz + (r01(s, ax, az, 72) * 15.9) as i32;
            self.mushrooms(&mut f, x, z, 1 + (r01(s, ax, az, 73) * 3.0) as i32);
        }

        // 南瓜
        if r01(s, ax, az, 80) < 0.3 {
            let x = bx + (r01(s, ax, az, 81) * 15.9) as i32;
            let z = bz + (r01(s, ax, az, 82) * 15.9) as i32;
            let h = self.height(x, z);
            if h > SEA_LEVEL + 2 {
                f.set(x, h + 1, z, Block::Pumpkin);
                f.set(x, h + 2, z, Block::Moss);
            }
        }

        // 水晶矿簇（高地 / 山脊）
        if r01(s, ax, az, 90) < 0.22 {
            let x = bx + (r01(s, ax, az, 91) * 15.9) as i32;
            let z = bz + (r01(s, ax, az, 92) * 15.9) as i32;
            let h = self.height(x, z);
            if h > SEA_LEVEL + 12 {
                self.crystal_cluster(&mut f, x, z, h, 2 + (r01(s, ax, az, 93) * 3.0) as i32);
            }
        }

        // 石林（罕见地标）
        if r01(s, ax, az, 96) < 0.06 {
            self.stone_forest(&mut f, ax, az);
        }
        f
    }

    // ------------------------------------------------------------ 群系微结构
    //
    // 每种群系 2 种「只在群系内部」的小结构，每个锚点 chunk **至多 1 处**（满足 ≤1/16 格），
    // 全部由 `(seed, ax, az)` 哈希决定，且放在已有的 decor Feature 里 →
    // 不新增任何每列循环，`sample_block` 冷列成本基本不变。

    /// 群系微结构判定：返回 (种类, 中心 x, 中心 z)。没有则 None。
    ///
    /// 只在群系核心区（`core >= 0.45`，过渡带不放），且避开村庄/废墟/地标/池塘/洞穴锚点。
    pub fn micro_at(&self, ax: i32, az: i32) -> Option<(u8, i32, i32)> {
        let s = self.seed;
        // 先过最便宜的门槛：一半的锚点在这里就返回，几乎零成本
        if r01(s, ax, az, 5200) > 0.30 {
            return None;
        }
        let bx = ax * CHUNK;
        let bz = az * CHUNK;
        let mid_h = self.height(bx + 8, bz + 8);
        let (biome, core, _edge) = self.biome_field(bx + 8, bz + 8, mid_h);
        if core < 0.45 {
            return None; // 群系过渡带不放，保证「只在群系内部」
        }
        let px = bx + 3 + (r01(s, ax, az, 5202) * 9.0) as i32;
        let pz = bz + 3 + (r01(s, ax, az, 5203) * 9.0) as i32;
        if self.height(px, pz) <= SEA_LEVEL + 1 {
            return None;
        }
        let pick = r01(s, ax, az, 5201) < 0.5;
        let kind = match biome {
            Biome::Forest => {
                if pick { MICRO_FALLEN } else { MICRO_RING }
            }
            Biome::Swamp => {
                if pick { MICRO_MUDPIT } else { MICRO_REED }
            }
            Biome::Badlands => {
                if pick { MICRO_RUBBLE } else { MICRO_HOODOO }
            }
            _ => return None,
        };
        // 不动既有内容：本锚点不能是村庄/废墟/洞穴，邻域不能有村庄，也不压地标/池塘
        match self.kind(ax, az) {
            K_VILLAGE | K_RUIN | K_CAVE => return None,
            _ => {}
        }
        if self.landmark_anchor(ax, az).is_some() {
            return None;
        }
        for dz in -1..=1 {
            for dx in -1..=1 {
                if self.kind(ax + dx, az + dz) == K_VILLAGE {
                    return None;
                }
            }
        }
        if self.pond_level(px, pz).is_some() {
            return None;
        }
        Some((kind, px, pz))
    }

    /// 落地一个微结构（`build_decor` 里调用；只有命中 `micro_at` 才写方块）
    fn add_micro(&self, f: &mut Feature, ax: i32, az: i32) {
        let Some((kind, px, pz)) = self.micro_at(ax, az) else {
            return;
        };
        let s = self.seed;
        match kind {
            // 森林①：倒木堆 —— 2~4 格横躺 Wood + 苔藓
            MICRO_FALLEN => {
                let n = 2 + (r01(s, ax, az, 5210) * 3.0) as i32; // 2..=4
                let horiz = r01(s, ax, az, 5211) < 0.5;
                for i in 0..n {
                    let (x, z) = if horiz { (px + i, pz) } else { (px, pz + i) };
                    let h = self.height(x, z);
                    if h <= SEA_LEVEL + 1 {
                        continue; // 村庄已由 micro_at 的 3×3 锚点环排除，这里不再查（in_village 会建村庄，很贵）
                    }
                    f.set(x, h + 1, z, Block::Wood); // 横躺的一节
                    if r01(s, x, z, 5212) < 0.45 {
                        f.set(x, h + 2, z, Block::Moss); // 长苔的段
                    }
                    // 倒木两侧苔藓/蘑菇，做出"堆"的层次
                    let (mx, mz) = if horiz { (x, z + 1) } else { (x + 1, z) };
                    let mh = self.height(mx, mz);
                    if mh > SEA_LEVEL + 1 && r01(s, mx, mz, 5213) < 0.5 && !f.occupied.contains(&(mx, mz)) {
                        f.set(mx, mh + 1, mz, if r01(s, mx, mz, 5214) < 0.6 { Block::Moss } else { Block::MushroomCap });
                    }
                }
            }
            // 森林②：蘑菇圈 —— 半径 2~3 的一圈蘑菇
            MICRO_RING => {
                let rad = 2 + (r01(s, ax, az, 5220) * 2.0) as i32; // 2..=3
                let cnt = if rad == 2 { 6 } else { 5 }; // 采样数（环上 5~6 个点）
                for i in 0..cnt {
                    let ang = i as f32 / cnt as f32 * std::f32::consts::TAU
                        + r01(s, ax, az, 5221 + i) * 0.4;
                    let (x, z) = (
                        px + (ang.cos() * rad as f32).round() as i32,
                        pz + (ang.sin() * rad as f32).round() as i32,
                    );
                    let h = self.height(x, z);
                    if h <= SEA_LEVEL + 1 {
                        continue;
                    }
                    f.set(x, h + 1, z, Block::MushroomCap);
                    f.set(x, h + 2, z, Block::MushroomStem);
                }
                // 圈心留一格苔藓，视觉上把圆环点出来
                let hc = self.height(px, pz);
                if hc > SEA_LEVEL + 1 {
                    f.set(px, hc + 1, pz, Block::Moss);
                }
            }
            // 沼泽①：泥坑 —— 2×2 泥地 + 一圈湿沙浅岸
            MICRO_MUDPIT => {
                for dx in 0..2 {
                    for dz in 0..2 {
                        let (x, z) = (px + dx, pz + dz);
                        let h = self.height(x, z);
                        if h <= SEA_LEVEL + 1 {
                            continue;
                        }
                        f.replace(x, h, z, Block::Mud); // 覆盖地表 → 泥
                    }
                }
                for (dx, dz) in [(-1, 0), (2, 0), (0, -1), (0, 2)] {
                    let (x, z) = (px + dx, pz + dz);
                    let h = self.height(x, z);
                    if h <= SEA_LEVEL + 1 {
                        continue;
                    }
                    f.replace(x, h, z, Block::Sand); // 浅湿岸
                }
            }
            // 沼泽②：芦苇丛 —— 成片 Moss（水边感）
            MICRO_REED => {
                let n = 4 + (r01(s, ax, az, 5230) * 4.0) as i32;
                for i in 0..n {
                    let x = px + (r01(s, ax, az, 5231 + i * 2) * 4.0) as i32 - 2;
                    let z = pz + (r01(s, ax, az, 5232 + i * 2) * 4.0) as i32 - 2;
                    let h = self.height(x, z);
                    if h <= SEA_LEVEL + 1 {
                        continue;
                    }
                    f.set(x, h + 1, z, Block::Moss);
                    if r01(s, x, z, 5233) < 0.4 {
                        f.set(x, h + 2, z, Block::Moss); // 高一点的芦苇
                    }
                }
            }
            // 荒野①：碎石堆 —— Rubble 成簇露头
            MICRO_RUBBLE => {
                let n = 5 + (r01(s, ax, az, 5240) * 5.0) as i32; // 5..=9
                for i in 0..n {
                    let x = px + (r01(s, ax, az, 5241 + i * 2) * 5.0) as i32 - 2;
                    let z = pz + (r01(s, ax, az, 5242 + i * 2) * 5.0) as i32 - 2;
                    let h = self.height(x, z);
                    if h <= SEA_LEVEL + 1 {
                        continue;
                    }
                    f.set(x, h + 1, z, Block::Rubble);
                    if r01(s, x, z, 5243) < 0.3 {
                        f.set(x, h + 2, z, Block::Rubble); // 叠一层
                    }
                }
            }
            // 荒野②：风蚀蘑菇石 —— 下窄上宽，露出 2~4 格
            _ => {
                let h = self.height(px, pz);
                if h <= SEA_LEVEL + 1 {
                    return;
                }
                let high = 2 + (r01(s, ax, az, 5250) * 3.0) as i32; // 2..=4
                for y in 1..high {
                    f.set(px, h + y, pz, Block::StoneBrick); // 细柱（下窄）
                }
                // 上宽：3×3 的岩帽，缺角用哈希去掉一点，避免过于规整
                for dx in -1..=1 {
                    for dz in -1..=1 {
                        if dx != 0 && dz != 0 && r01(s, px + dx, pz + dz, 5251) < 0.45 {
                            continue;
                        }
                        f.set(px + dx, h + high, pz + dz, Block::Pillar);
                    }
                }
            }
        }
    }

    fn try_tree(&self, f: &mut Feature, x: i32, z: i32, r: f32) {
        let h = self.height(x, z);
        if h <= SEA_LEVEL + 1 {
            return;
        }
        let (top, _) = self.surface_pair(x, z, h);
        if !matches!(top, Block::Grass | Block::Snow | Block::Dirt) {
            return;
        }
        let biome = self.biome_of(x, z, h);
        // 密度噪声：只在林地长树。阈值按群系放开 —— 森林几乎是「见缝就长」
        let dens = self.n_tree.get([x as f64 * 0.028, z as f64 * 0.028]);
        let need = match biome {
            Biome::Forest => -0.12,
            Biome::Swamp => 0.30,
            Biome::Badlands => 0.62,
            Biome::Snow => 0.42,
            _ => {
                if top == Block::Snow {
                    0.42
                } else {
                    0.10
                }
            }
        };
        if dens < need {
            return;
        }
        if self.in_village(x, z) {
            return;
        }
        match biome {
            Biome::Forest => {
                if r < 0.42 {
                    self.tree_oak(f, x, z, h, r);
                } else if r < 0.78 {
                    self.tree_pine(f, x, z, h, r);
                } else {
                    self.tree_birch(f, x, z, h, r);
                }
            }
            Biome::Swamp => self.tree_birch(f, x, z, h, r),
            Biome::Badlands => self.dead_tree(f, x, z, h, r),
            _ => {
                if top == Block::Snow || r < 0.30 {
                    self.tree_pine(f, x, z, h, r);
                } else if r < 0.62 {
                    self.tree_oak(f, x, z, h, r);
                } else {
                    self.tree_birch(f, x, z, h, r);
                }
            }
        }
    }

    /// 枯树：无叶树干 + 少量断枝 + 顶部苔藓（枯树林 / 荒野地标用）
    fn dead_tree(&self, f: &mut Feature, x: i32, z: i32, g: i32, r: f32) {
        let th = 3 + (r * 4.0) as i32; // 3..7
        for y in 1..=th {
            f.set(x, g + y, z, Block::Wood);
        }
        if r01(self.seed, x, z, 901) < 0.6 {
            f.set(x + 1, g + th - 1, z, Block::Wood);
        }
        if r01(self.seed, x, z, 902) < 0.5 {
            f.set(x, g + th - 2, z - 1, Block::Wood);
        }
        if r01(self.seed, x, z, 903) < 0.35 {
            f.set(x, g + th, z, Block::Moss);
        }
    }

    fn tree_oak(&self, f: &mut Feature, x: i32, z: i32, g: i32, r: f32) {
        let th = 4 + (r * 3.0) as i32; // 4..6
        let top = g + th;
        for y in (g + 1)..=top {
            f.set(x, y, z, Block::Wood);
        }
        for dy in -2i32..=2 {
            let rad = 2.5 - (dy.abs() as f32) * 0.45;
            for dx in -3..=3 {
                for dz in -3..=3 {
                    if dx == 0 && dz == 0 {
                        continue;
                    }
                    let d2 = (dx * dx + dz * dz) as f32;
                    if d2 <= rad * rad + 0.35 {
                        f.set(x + dx, top + dy, z + dz, Block::Leaf);
                    }
                }
            }
        }
        f.set(x, top + 2, z, Block::Leaf);
    }

    fn tree_pine(&self, f: &mut Feature, x: i32, z: i32, g: i32, r: f32) {
        let th = 6 + (r * 4.0) as i32; // 6..9
        for y in (g + 1)..=(g + th) {
            f.set(x, y, z, Block::Wood);
        }
        for i in 0..(th - 2) {
            let y = g + 2 + i;
            let rad = (((th - 2 - i) as f32) * 0.45).min(2.7);
            let ri = rad.round() as i32;
            for dx in -ri..=ri {
                for dz in -ri..=ri {
                    if dx * dx + dz * dz <= ri * ri {
                        if dx == 0 && dz == 0 && y <= g + th {
                            continue;
                        }
                        f.set(x + dx, y, z + dz, Block::Leaf);
                    }
                }
            }
        }
        f.set(x, g + th + 1, z, Block::Leaf);
    }

    fn tree_birch(&self, f: &mut Feature, x: i32, z: i32, g: i32, r: f32) {
        let th = 6 + (r * 3.0) as i32;
        let top = g + th;
        for y in (g + 1)..=top {
            f.set(x, y, z, Block::Wood);
        }
        for dy in 0..=3 {
            let rad = 1.9 - (dy as f32) * 0.35;
            let ri = rad.round() as i32;
            for dx in -ri..=ri {
                for dz in -ri..=ri {
                    if dx == 0 && dz == 0 && dy == 0 {
                        continue;
                    }
                    if dx * dx + dz * dz <= ri * ri {
                        f.set(x + dx, top - 1 + dy, z + dz, Block::Leaf);
                    }
                }
            }
        }
    }

    fn fallen_log(&self, f: &mut Feature, x: i32, z: i32, r: f32) {
        let h = self.height(x, z);
        if h <= SEA_LEVEL + 1 || self.in_village(x, z) {
            return;
        }
        let len = 3 + (r * 3.0) as i32;
        let along_x = r > 0.5;
        // 一端留一个树桩
        f.set(x, h, z, Block::Stump);
        for i in 0..len {
            let (px, pz) = if along_x { (x + i, z) } else { (x, z + i) };
            let g = self.height(px, pz);
            if g <= SEA_LEVEL {
                continue;
            }
            f.set(px, g + 1, pz, Block::Wood);
            if r01(self.seed, px, pz, 5) < 0.45 {
                f.set(px, g + 2, pz, Block::Moss);
            }
        }
    }

    fn mushrooms(&self, f: &mut Feature, x: i32, z: i32, n: i32) {
        for i in 0..n {
            let px = x + (r01(self.seed, x, z, 10 + i) * 3.0) as i32 - 1;
            let pz = z + (r01(self.seed, x, z, 20 + i) * 3.0) as i32 - 1;
            let h = self.height(px, pz);
            if h <= SEA_LEVEL + 1 || self.in_village(px, pz) {
                continue;
            }
            f.set(px, h + 1, pz, Block::MushroomStem);
            f.set(px, h + 2, pz, Block::MushroomCap);
        }
    }

    fn crystal_cluster(&self, f: &mut Feature, x: i32, z: i32, g: i32, n: i32) {
        f.set(x, g, z, Block::Stone);
        for i in 0..n {
            let px = x + (r01(self.seed, x, z, 30 + i) * 3.0) as i32 - 1;
            let pz = z + (r01(self.seed, x, z, 40 + i) * 3.0) as i32 - 1;
            let hg = self.height(px, pz);
            let kh = 1 + (r01(self.seed, px, pz, 50 + i) * 3.0) as i32; // 1..3
            for y in 1..=kh {
                f.set(px, hg + y, pz, Block::Crystal);
            }
        }
    }

    fn stone_forest(&self, f: &mut Feature, ax: i32, az: i32) {
        let s = self.seed;
        let cx = ax * CHUNK + 8;
        let cz = az * CHUNK + 8;
        let n = 5 + (r01(s, ax, az, 100) * 5.0) as i32;
        for i in 0..n {
            let px = cx + (r01(s, ax, az, 110 + i * 2) * 14.0) as i32 - 7;
            let pz = cz + (r01(s, ax, az, 111 + i * 2) * 14.0) as i32 - 7;
            let h = self.height(px, pz);
            if h <= SEA_LEVEL + 1 {
                continue;
            }
            let th = 3 + (r01(s, px, pz, 120 + i) * 6.0) as i32;
            for y in 1..=th {
                let b = if y == th { Block::Stone } else if i % 3 == 0 { Block::Pillar } else { Block::Stone };
                f.set(px, h + y, pz, b);
            }
            if r01(s, px, pz, 130 + i) < 0.6 {
                f.set(px + 1, h + 1, pz, Block::Rubble);
            }
        }
    }

    // ------------------------------------------------------------ 村庄

    fn build_village(&self, ax: i32, az: i32) -> Option<Feature> {
        let forced = self.forced.iter().any(|&(a, b)| a == ax && b == az);
        let s = self.seed;
        // 找平坦地块
        let mut site: Option<(i32, i32)> = None;
        for t in 0..20 {
            let ox = (r01(s, ax, az, 100 + t * 2) * 2.0 - 1.0) * 15.0;
            let oz = (r01(s, ax, az, 101 + t * 2) * 2.0 - 1.0) * 15.0;
            let cx = ax * CHUNK + 8 + ox as i32;
            let cz = az * CHUNK + 8 + oz as i32;
            if self.flat_area(cx, cz, 8) {
                site = Some((cx, cz));
                break;
            }
        }
        let (vx, vz) = match site {
            Some(p) => p,
            None => {
                if forced {
                    (ax * CHUNK + 8, az * CHUNK + 8)
                } else {
                    return None;
                }
            }
        };
        let base = self.area_max_height(vx, vz, 3);
        if base <= SEA_LEVEL + 1 {
            return None;
        }

        let mut f = Feature::default();
        self.add_well(&mut f, vx, vz, base);

        let nh = 3 + (r01(s, ax, az, 200) * 4.0) as i32; // 3..6
        for i in 0..nh {
            let ang = (i as f32) / (nh as f32) * std::f32::consts::TAU
                + (r01(s, ax, az, 300 + i) - 0.5) * 0.8;
            let rad = 8.0 + r01(s, ax, az, 400 + i) * 5.0;
            let hx = vx + (ang.cos() * rad).round() as i32;
            let hz = vz + (ang.sin() * rad).round() as i32;
            let w = 5 + (r01(s, ax, az, 500 + i) * 2.0) as i32;
            let d = 4 + (r01(s, ax, az, 600 + i) * 2.0) as i32;

            // 已与其他建筑重叠则跳过，保证每间屋可进入
            let mut clash = false;
            for x in (hx - w / 2 - 1)..=(hx + w / 2 + 1) {
                for z in (hz - d / 2 - 1)..=(hz + d / 2 + 1) {
                    if f.occupied.contains(&(x, z)) {
                        clash = true;
                    }
                }
            }
            if clash {
                continue;
            }

            let xs = hx - w / 2;
            let zs = hz - d / 2;
            let hb = self.area_max_height(hx, hz, 2).min(base + 2).max(base - 1);
            self.add_path(&mut f, hx, hz, vx, vz);
            self.add_house(&mut f, xs, zs, w, d, hb, r01(s, ax, az, 700 + i));
            if r01(s, ax, az, 750 + i) < 0.5 {
                self.add_lamp(&mut f, xs - 2, zs - 1);
            }
        }

        // 路灯沿路
        for i in 0..2 {
            let ang = (i as f32) * 2.6 + r01(s, ax, az, 800 + i);
            let lx = vx + (ang.cos() * 5.0).round() as i32;
            let lz = vz + (ang.sin() * 5.0).round() as i32;
            self.add_lamp(&mut f, lx, lz);
        }

        // 石碑 / 墓碑
        for i in 0..2 {
            let gx = vx + (r01(s, ax, az, 850 + i) * 2.0 - 1.0).round() as i32 * 6;
            let gz = vz + (r01(s, ax, az, 860 + i) * 2.0 - 1.0).round() as i32 * 6;
            if f.occupied.contains(&(gx, gz)) {
                continue;
            }
            let h = self.height(gx, gz);
            if h <= SEA_LEVEL + 1 {
                continue;
            }
            f.set(gx, h, gz, Block::StoneBrick);
            f.set(gx, h + 1, gz, Block::Grave);
            f.set(gx, h + 2, gz, Block::Grave);
        }

        // 村口围栏（两段短板条）
        for i in 0..2 {
            let fx = vx + if i == 0 { 10 } else { -10 };
            let fz = vz + if i == 0 { -3 } else { 3 };
            for j in 0..4 {
                let px = fx + j;
                let h = self.height(px, fz);
                if h > SEA_LEVEL + 1 && !f.occupied.contains(&(px, fz)) {
                    f.set(px, h + 1, fz, Block::Fence);
                }
            }
        }
        Some(f)
    }

    fn add_house(&self, f: &mut Feature, xs: i32, zs: i32, w: i32, d: i32, hb: i32, r: f32) {
        let y0 = hb + 1;
        let x1 = xs + w - 1;
        let z1 = zs + d - 1;

        // 地板 + 清空（屋顶高度一起清，防止地形穿透）
        for x in xs..=x1 {
            for z in zs..=z1 {
                f.carve(x, z, y0, hb + 7);
                f.set(x, hb, z, Block::PlankFloor);
            }
        }
        // 墙体 + 深色角柱（描边感）
        for x in xs..=x1 {
            for z in zs..=z1 {
                let ex = x == xs || x == x1;
                let ez = z == zs || z == z1;
                if !ex && !ez {
                    continue;
                }
                let corner = ex && ez;
                for y in y0..=(y0 + 2) {
                    f.set(x, y, z, if corner { Block::Beam } else { Block::Plank });
                }
            }
        }
        // 门（两格高）
        let door = ((r * 4.0) as i32) & 3;
        let mx = (xs + x1) / 2;
        let mz = (zs + z1) / 2;
        for y in y0..=(y0 + 1) {
            match door {
                0 => f.set(mx, y, zs, Block::Air),
                1 => f.set(mx, y, z1, Block::Air),
                2 => f.set(xs, y, mz, Block::Air),
                _ => f.set(x1, y, mz, Block::Air),
            }
        }
        // 窗（其余三面各开一扇）
        let wy = y0 + 1;
        if door != 0 {
            f.set(mx, wy, zs, Block::Air);
        }
        if door != 1 {
            f.set(mx, wy, z1, Block::Air);
        }
        if door != 2 {
            f.set(xs, wy, mz, Block::Air);
        }
        if door != 3 {
            f.set(x1, wy, mz, Block::Air);
        }
        // 阶梯收坡屋顶（带一格挑檐），屋面配色分三档
        let roof = match ((r * 5.0) as i32) % 3 {
            0 => Block::Roof,
            1 => Block::RoofGrey,
            _ => Block::RoofBrown,
        };
        for layer in 0..3 {
            let ins = layer;
            let rx0 = xs - 1 + ins;
            let rx1 = x1 + 1 - ins;
            let rz0 = zs - 1 + ins;
            let rz1 = z1 + 1 - ins;
            if rx0 > rx1 || rz0 > rz1 {
                continue;
            }
            let y = y0 + 3 + layer;
            for x in rx0..=rx1 {
                for z in rz0..=rz1 {
                    f.set(x, y, z, roof);
                }
            }
        }
        // 屋内灯（挂墙高两层，照亮桌面/室内）
        f.set(xs + 1, y0 + 2, zs + 1, Block::Glow);
        f.set(x1 - 1, y0 + 2, z1 - 1, Block::Glow);

        // 院子：房子外侧 1 格围一圈矮篱笆，正面留门（不做碰撞，纯装饰）
        {
            let gx0 = xs - 2;
            let gx1 = x1 + 2;
            let gz0 = zs - 2;
            let gz1 = z1 + 2;
            let gate_x = (xs + x1) / 2;
            for x in gx0..=gx1 {
                for z in [gz0, gz1] {
                    let hh = self.height(x, z);
                    if x == gate_x && z == gz1 {
                        continue; // 正门留空
                    }
                    if !f.occupied.contains(&(x, z)) {
                        f.set(x, hh + 1, z, Block::Fence);
                    }
                }
            }
            for z in (gz0 + 1)..gz1 {
                for x in [gx0, gx1] {
                    let hh = self.height(x, z);
                    if !f.occupied.contains(&(x, z)) {
                        f.set(x, hh + 1, z, Block::Fence);
                    }
                }
            }
        }

        for x in (xs - 1)..=(x1 + 1) {
            for z in (zs - 1)..=(z1 + 1) {
                f.occupied.insert((x, z));
            }
        }
    }

    fn add_well(&self, f: &mut Feature, cx: i32, cz: i32, base: i32) {
        for x in (cx - 1)..=(cx + 1) {
            for z in (cz - 1)..=(cz + 1) {
                f.carve(x, z, base + 1, base + 4);
                let rim = x != cx || z != cz;
                f.set(x, base, z, if rim { Block::StoneBrick } else { Block::Water });
            }
        }
        for &(px, pz) in [(cx - 1, cz - 1), (cx + 1, cz + 1)].iter() {
            f.set(px, base + 1, pz, Block::Beam);
            f.set(px, base + 2, pz, Block::Beam);
        }
        for x in (cx - 1)..=(cx + 1) {
            for z in (cz - 1)..=(cz + 1) {
                f.set(x, base + 3, z, Block::Roof);
            }
        }
        for x in (cx - 2)..=(cx + 2) {
            for z in (cz - 2)..=(cz + 2) {
                f.occupied.insert((x, z));
            }
        }
    }

    fn add_lamp(&self, f: &mut Feature, x: i32, z: i32) {
        let h = self.height(x, z);
        if h <= SEA_LEVEL + 1 || f.occupied.contains(&(x, z)) {
            return;
        }
        f.carve(x, z, h + 1, h + 2);
        f.set(x, h + 1, z, Block::Fence);
        f.set(x, h + 2, z, Block::Fence);
        f.set(x, h + 3, z, Block::Glow);
        f.occupied.insert((x, z));
    }

    fn add_path(&self, f: &mut Feature, x0: i32, z0: i32, x1: i32, z1: i32) {
        let mut x = x0;
        let mut z = z0;
        let mut guard = 0;
        while (x != x1 || z != z1) && guard < 96 {
            for dx in 0..2 {
                for dz in 0..2 {
                    let px = x + dx;
                    let pz = z + dz;
                    let h = self.height(px, pz);
                    if h > SEA_LEVEL + 1 {
                        f.set(px, h, pz, Block::Path);
                    }
                }
            }
            if (x - x1).abs() > (z - z1).abs() {
                x += (x1 - x).signum();
            } else {
                z += (z1 - z).signum();
            }
            guard += 1;
        }
    }

    // ------------------------------------------------------------ 地标（稀有大结构）

    fn build_landmark(&self, f: &mut Feature, cx: i32, cz: i32, kind: u8) {
        match kind {
            LM_STONE_CIRCLE => self.lm_stone_circle(f, cx, cz),
            LM_DEAD_GROVE => self.lm_dead_grove(f, cx, cz),
            _ => self.lm_tower_base(f, cx, cz),
        }
    }

    /// 石阵：一圈高低不一的立石（部分断头）+ 中央祭坛（发光水晶柱 + 四角火盆）
    fn lm_stone_circle(&self, f: &mut Feature, cx: i32, cz: i32) {
        let s = self.seed;
        let g = self.area_max_height(cx, cz, 2);
        if g <= SEA_LEVEL + 1 {
            return;
        }
        let n = 8 + (r01(s, cx, cz, 501) * 5.0) as i32; // 8..12 根
        for i in 0..n {
            let ang = (i as f32) / (n as f32) * std::f32::consts::TAU + 0.15;
            let rad = 6.0 + r01(s, cx, cz, 502 + i) * 1.6;
            let px = cx + (ang.cos() * rad).round() as i32;
            let pz = cz + (ang.sin() * rad).round() as i32;
            let h = self.height(px, pz);
            if h <= SEA_LEVEL {
                continue;
            }
            let th = 2 + (r01(s, px, pz, 510 + i) * 3.0) as i32; // 2..4
            f.set(px, h, pz, Block::StoneBrick); // 底座
            for y in 1..=th {
                f.set(
                    px,
                    h + y,
                    pz,
                    if y == th {
                        Block::Stone
                    } else {
                        Block::Pillar
                    },
                );
            }
            if r01(s, px, pz, 520 + i) < 0.35 {
                f.set(px, h + th + 1, pz, Block::Rubble); // 断头碎石
            }
        }
        // 中央祭坛：3×3 石台 + 中心水晶柱（顶面最亮的自发光柱）
        let gh = self.height(cx, cz);
        if gh <= SEA_LEVEL {
            return;
        }
        for dx in -1..=1 {
            for dz in -1..=1 {
                f.carve(cx + dx, cz + dz, gh + 1, gh + 6);
                f.set(cx + dx, gh, cz + dz, Block::StoneBrick);
                f.set(cx + dx, gh + 1, cz + dz, Block::StoneBrick);
            }
        }
        f.set(cx, gh + 2, cz, Block::Crystal);
        f.set(cx, gh + 3, cz, Block::Crystal);
        f.set(cx, gh + 4, cz, Block::Glow);
        for &(dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)].iter() {
            f.set(cx + dx, gh + 2, cz + dz, Block::Glow); // 四角灯
        }
        for x in (cx - 8)..=(cx + 8) {
            for z in (cz - 8)..=(cz + 8) {
                f.occupied.insert((x, z));
            }
        }
    }

    /// 废弃塔基：9×9 石基 + 残缺外墙（缺口 + 高低不一）+ 内部楼梯残骸 + 碎石/石碑
    fn lm_tower_base(&self, f: &mut Feature, cx: i32, cz: i32) {
        let s = self.seed;
        let g = self.area_max_height(cx, cz, 4);
        if g <= SEA_LEVEL + 1 {
            return;
        }
        let r = 4;
        for dx in -r..=r {
            for dz in -r..=r {
                if dx * dx + dz * dz > r * r {
                    continue;
                }
                let h = self.height(cx + dx, cz + dz);
                if h <= SEA_LEVEL {
                    continue;
                }
                f.set(cx + dx, h, cz + dz, Block::StoneBrick); // 铺石地基
                f.carve(cx + dx, cz + dz, h + 1, h + 9); // 内部清空
            }
        }
        // 外墙残骸：16 个方位，35% 整段缺失
        for a in 0..16 {
            let ang = (a as f32) / 16.0 * std::f32::consts::TAU;
            let px = cx + (ang.cos() * (r as f32 - 0.1)).round() as i32;
            let pz = cz + (ang.sin() * (r as f32 - 0.1)).round() as i32;
            if r01(s, px, pz, 601) < 0.35 {
                continue;
            }
            let h = self.height(px, pz);
            if h <= SEA_LEVEL {
                continue;
            }
            let hh = 1 + (r01(s, px, pz, 602) * 4.0) as i32; // 1..5
            for y in 1..=hh {
                f.set(px, h + y, pz, Block::StoneBrick);
            }
        }
        // 内部楼梯残骸（贴南侧，逐级升高到墙的一半）
        for k in 0..5 {
            let px = cx - r + 2 + k;
            let pz = cz + r - 1;
            let h = self.height(px, pz);
            if h <= SEA_LEVEL {
                continue;
            }
            for y in 1..=(1 + k / 2) {
                f.set(px, h + y, pz, Block::StoneBrick);
            }
        }
        // 中央碎石与石碑
        for i in 0..6 {
            let px = cx + ((r01(s, cx, cz, 610 + i) * 2.0 - 1.0) * 2.5).round() as i32;
            let pz = cz + ((r01(s, cx, cz, 620 + i) * 2.0 - 1.0) * 2.5).round() as i32;
            let h = self.height(px, pz);
            if h <= SEA_LEVEL {
                continue;
            }
            f.set(
                px,
                h + 1,
                pz,
                if i == 0 {
                    Block::Grave
                } else {
                    Block::Rubble
                },
            );
        }
        for x in (cx - 6)..=(cx + 6) {
            for z in (cz - 6)..=(cz + 6) {
                f.occupied.insert((x, z));
            }
        }
    }

    /// 枯树林：焦土（Dirt + Rubble）+ 7~12 棵无叶枯树
    fn lm_dead_grove(&self, f: &mut Feature, cx: i32, cz: i32) {
        let s = self.seed;
        let g0 = self.height(cx, cz);
        if g0 <= SEA_LEVEL + 1 {
            return;
        }
        for dx in -7..=7 {
            for dz in -7..=7 {
                if dx * dx + dz * dz > 49 {
                    continue;
                }
                let h = self.height(cx + dx, cz + dz);
                if h <= SEA_LEVEL {
                    continue;
                }
                let rr = r01(s, cx + dx, cz + dz, 771);
                if rr < 0.45 {
                    f.set(cx + dx, h, cz + dz, Block::Dirt); // 焦土
                } else if rr < 0.55 {
                    f.set(cx + dx, h + 1, cz + dz, Block::Rubble);
                }
            }
        }
        let n = 7 + (r01(s, cx, cz, 701) * 6.0) as i32; // 7..12
        for i in 0..n {
            let px = cx + ((r01(s, cx, cz, 710 + i * 2) * 2.0 - 1.0) * 6.0).round() as i32;
            let pz = cz + ((r01(s, cx, cz, 711 + i * 2) * 2.0 - 1.0) * 6.0).round() as i32;
            let h = self.height(px, pz);
            if h <= SEA_LEVEL + 1 {
                continue;
            }
            self.dead_tree(f, px, pz, h, r01(s, px, pz, 720 + i));
        }
        for x in (cx - 8)..=(cx + 8) {
            for z in (cz - 8)..=(cz + 8) {
                f.occupied.insert((x, z));
            }
        }
    }

    // ------------------------------------------------------------ 废墟

    fn build_ruins(&self, ax: i32, az: i32) -> Option<Feature> {
        let s = self.seed;
        let mut site = None;
        for t in 0..8 {
            let ox = (r01(s, ax, az, 900 + t * 2) * 2.0 - 1.0) * 10.0;
            let oz = (r01(s, ax, az, 901 + t * 2) * 2.0 - 1.0) * 10.0;
            let cx = ax * CHUNK + 8 + ox as i32;
            let cz = az * CHUNK + 8 + oz as i32;
            if self.flat_area(cx, cz, 6) {
                site = Some((cx, cz));
                break;
            }
        }
        let (rx, rz) = site?;
        let mut f = Feature::default();

        // 断墙
        let n = 2 + (r01(s, ax, az, 950) * 2.0) as i32;
        for i in 0..n {
            let horiz = r01(s, ax, az, 960 + i) > 0.5;
            let len = 3 + (r01(s, ax, az, 970 + i) * 4.0) as i32;
            let hgt = 1 + (r01(s, ax, az, 980 + i) * 3.0) as i32;
            let sx = rx + ((r01(s, ax, az, 990 + i) * 2.0 - 1.0) * 6.0) as i32;
            let sz = rz + ((r01(s, ax, az, 1000 + i) * 2.0 - 1.0) * 6.0) as i32;
            for j in 0..len {
                let (px, pz) = if horiz { (sx + j, sz) } else { (sx, sz + j) };
                let h = self.height(px, pz);
                if h <= SEA_LEVEL + 1 {
                    continue;
                }
                let taper = 1 + ((j as f32 / len as f32) * hgt as f32) as i32;
                let hh = hgt.min(taper).max(1);
                for y in 1..=hh {
                    f.set(px, h + y, pz, Block::StoneBrick);
                }
                if r01(s, px, pz, 7) < 0.35 {
                    f.set(px, h + 1, pz + 1, Block::Rubble);
                }
            }
        }

        // 拱门残骸
        let gx = rx + ((r01(s, ax, az, 1100) * 2.0 - 1.0) * 5.0) as i32;
        let gz = rz + ((r01(s, ax, az, 1101) * 2.0 - 1.0) * 5.0) as i32;
        let gh = self.height(gx, gz);
        if gh > SEA_LEVEL + 1 {
            for y in 1..=4 {
                f.set(gx, gh + y, gz, Block::Pillar);
                f.set(gx + 3, gh + y, gz, Block::Pillar);
            }
            f.set(gx + 1, gh + 4, gz, Block::StoneBrick);
            // 拱顶缺一块 → 残破感
            f.set(gx + 3, gh + 4, gz, Block::StoneBrick);
        }

        // 碎裂石柱
        let cnt = 3 + (r01(s, ax, az, 1200) * 4.0) as i32;
        for i in 0..cnt {
            let px = rx + ((r01(s, ax, az, 1210 + i) * 2.0 - 1.0) * 8.0) as i32;
            let pz = rz + ((r01(s, ax, az, 1230 + i) * 2.0 - 1.0) * 8.0) as i32;
            let h = self.height(px, pz);
            if h <= SEA_LEVEL + 1 {
                continue;
            }
            let th = 1 + (r01(s, ax, az, 1250 + i) * 3.0) as i32;
            for y in 1..=th {
                f.set(px, h + y, pz, Block::Pillar);
            }
            if r01(s, ax, az, 1270 + i) < 0.5 {
                f.set(px + 1, h + 1, pz, Block::Rubble);
                f.set(px, h + 1, pz + 1, Block::Rubble);
            }
        }
        Some(f)
    }
}

/// 河流开关：**默认开启**。`XSJ_NO_RIVER=1` 关闭（A/B 与回归对比用），
/// `XSJ_RIVER=0` 也认（旧脚本习惯）。
///
/// 为什么横条消失：旧实现是「一个基准 z + 高频小振幅噪声」的固定横带，噪声波长只有 ~23 格，
/// 在一屏（24 格宽）之内就反复跨过同一片地表 → 一屏里出现一排排平行横条；宽度还用了二维
/// 噪声（同一断面上不同 z 拿到不同半宽）并写死 4 格硬阈值，岸边有阶梯断口。现在的中心线是
/// 三个低频正弦（最高频波长 90 格），半宽只依赖流向轴、2~6 格渐变，距离用垂距 —— 一屏里
/// 只会穿过一条连续蜿蜒的河。
fn river_enabled() -> bool {
    use std::sync::OnceLock;
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        if std::env::var("XSJ_NO_RIVER").map(|v| v != "0").unwrap_or(false) {
            return false;
        }
        match std::env::var("XSJ_RIVER") {
            Ok(v) => v != "0" && !v.is_empty(),
            Err(_) => true,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gen_seeded(seed: u64) -> Gen {
        let mut g = Gen::new(seed);
        g.force_village(0, 0);
        g.force_village(1, 1);
        g
    }

    /// 河流**默认开启**（`XSJ_NO_RIVER=1` 才关）：锁住"不许再靠门禁默认关掉绕过"。
    #[test]
    fn river_default_is_on() {
        assert!(
            std::env::var("XSJ_NO_RIVER").is_err() && std::env::var("XSJ_RIVER").is_err(),
            "本测试要求干净环境（不要带 XSJ_NO_RIVER / XSJ_RIVER 跑）"
        );
        assert!(river_enabled(), "河流默认必须开启");
    }

    #[test]
    fn river_centerline_is_smooth() {
        for seed in [0x5EED_2026u64, 1205, 777, 42, 20260101] {
            let g = Gen::new(seed);
            let mut max_step = 0.0f32;
            let mut prev = g.river1_path(-3000.0).0;
            let mut x = -3000.0f32;
            while x < 3000.0 {
                x += 1.0;
                let c = g.river1_path(x).0;
                max_step = max_step.max((c - prev).abs());
                prev = c;
            }
            assert!(max_step <= 0.62, "seed {seed} 河1 中心线单格位移 {max_step:.3}（高频抖动回归）");
            let mut max_step = 0.0f32;
            let mut prev = g.river2_path(-3000.0).0;
            let mut z = -3000.0f32;
            while z < 3000.0 {
                z += 1.0;
                let c = g.river2_path(z).0;
                max_step = max_step.max((c - prev).abs());
                prev = c;
            }
            assert!(max_step <= 0.62, "seed {seed} 河2 中心线单格位移 {max_step:.3}");
        }
    }

    /// 半宽必须在 1.2~3.0（总宽 2.4~6 格）之间**缓变**：单格变化 < 0.02（波长 420 格）。
    #[test]
    fn river_width_tapers_smoothly() {
        for seed in [0x5EED_2026u64, 1205, 777] {
            let g = Gen::new(seed);
            let (mut lo, mut hi, mut max_step) = (f32::MAX, 0.0f32, 0.0f32);
            let mut prev = g.river1_hw(-3000.0);
            let mut x = -3000.0f32;
            while x < 3000.0 {
                let hw = g.river1_hw(x);
                max_step = max_step.max((hw - prev).abs());
                lo = lo.min(hw);
                hi = hi.max(hw);
                prev = hw;
                x += 1.0;
            }
            assert!(max_step < 0.02, "seed {seed} 半宽单格跳变 {max_step:.4}（会出阶梯断口）");
            assert!(lo >= 1.19 && hi <= 3.01, "seed {seed} 半宽越界 {lo:.3}..{hi:.3}");
        }
    }

    /// 沿中心线走：绝大多数列都该是河（只有村庄/池塘/地标/海面才收窄到 0）。
    /// 同时统计横断面水宽：必须在 2~7 格（垂距口径下斜切会略宽于 2.4~6）。
    #[test]
    fn river_follows_its_centerline() {
        let g = gen_seeded(0x5EED_2026);
        let (mut on, mut total, mut wid_lo, mut wid_hi) = (0, 0, i32::MAX, 0);
        for x in -600..600 {
            let cz = g.river1_path(x as f32).0.round() as i32;
            let h = g.height(x, cz);
            if h <= SEA_LEVEL {
                continue;
            }
            total += 1;
            if g.river_kind(x, cz, h) >= 2 {
                on += 1;
            }
            if g.river_kind(x, cz, h) < 2 {
                continue; // 这一列被村庄/池塘/海面收窄到 0，断面宽度没有意义
            }
            let (mut w, mut runs, mut prev) = (0, 0, false);
            for z in (cz - 12)..=(cz + 12) {
                let hz = g.height(x, z);
                let wet = matches!(g.river_kind(x, z, hz), 2 | 3);
                if wet {
                    w += 1;
                }
                if wet && !prev {
                    runs += 1;
                }
                prev = wet;
            }
            assert_eq!(runs, 1, "x={x} 断面被切成 {runs} 段（阶梯断口回归）");
            wid_lo = wid_lo.min(w);
            wid_hi = wid_hi.max(w);
        }
        let frac = on as f32 / total.max(1) as f32;
        assert!(frac > 0.75, "中心线命中率只有 {frac:.2}（河被打断了）");
        assert!(wid_lo >= 2 && wid_hi <= 7, "横断面水宽 {wid_lo}..{wid_hi} 超出 2~7");
    }

    /// 一屏 240×120 格（远大于 24×11 的实际视野）里最多只能穿过几条河：
    /// 横条事故的特征就是一屏几十条平行带。
    #[test]
    fn river_band_count_is_small() {
        for seed in [0x5EED_2026u64, 1205, 777] {
            let g = gen_seeded(seed);
            let mut bands = 0;
            let mut prev_any = false;
            for z in -60..60 {
                let mut any = false;
                for x in -120..120 {
                    let h = g.height(x, z);
                    if g.river_kind(x, z, h) > 0 {
                        any = true;
                        break;
                    }
                }
                if any && !prev_any {
                    bands += 1;
                }
                prev_any = any;
            }
            assert!(bands <= 3, "seed {seed} 一屏 240×120 里出现 {bands} 条平行河带（横条回归）");
        }
    }
}
