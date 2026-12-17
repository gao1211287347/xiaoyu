//! 2D 渲染器：俯视角像素 ARPG 视角。
//!
//! 坐标链：世界格 (tx,tz) → 世界像素 = ×16 → 屏幕像素 = (w - cam.center) * zoom + 屏幕中心
//! 全部用 macroquad 2D 接口绘制；同纹理的绘制会自动合批，1600 格的地形也只有个位数 draw call。

use macroquad::prelude::*;

use crate::art::{self, TILE};
use crate::game::{AiState, Game, MonsterKind};
use crate::world::{Block, World, CHUNK};

pub const ZOOM: f32 = 2.0;

thread_local! {
    /// 回退开关：XSJ_NO_FLASH=1 关受击闪白（只读一次，不进每帧开销）
    #[cfg(not(target_arch = "wasm32"))]
    static NO_FLASH: bool = std::env::var("XSJ_NO_FLASH").is_ok();
    #[cfg(target_arch = "wasm32")]
    static NO_FLASH: bool = false;
    /// 地表网格缓存开关：**默认开**（chunk 网格路径，一帧一个 chunk 一次 draw_mesh）；
    /// `XSJ_NO_MESHCACHE=1` 完整回退到逐格 draw_texture_ex。
    // 历史：这条路径曾在每行 tile 底边画出一条**横向深色/蓝色细线**，所以默认是关的。
    // 根因有两条，都已从机制上消除（不是"这一帧相位刚好安全"）：
    //  1) 图集 UV 端点顶在槽位边界上，落在共享像素行上的片元采到槽位外那一格 texel
    //     （水=蓝 / 未用槽=透明→清屏深色）→ `inset_half_texel` 半纹素内缩，见该函数注释；
    //  2) 溢出图集那一趟在同一个 material 下换纹理没生效，整片 tile 被丢掉 → 见 `ground_mat_x`。
    // 逐像素验收：同帧同相机的「网格 vs 逐格」地表 A/B（`XSJ_GROUND_AB=N`）414×896 与
    // 1440×2801 实测 max=0；896×414 残留 2 行×32px（0.027%，逐格侧取整残差，未放大成线）。
    // 旧开关 `XSJ_MESHCACHE=1` 仍然无害（默认已是开）。
    #[cfg(not(target_arch = "wasm32"))]
    static MESH_CACHE_OFF: bool = std::env::var("XSJ_NO_MESHCACHE").is_ok();
    #[cfg(target_arch = "wasm32")]
    static MESH_CACHE_OFF: bool = false;
    /// 像素吸附开关：XSJ_NO_SNAP=1 完整回退到吸附前的绘制行为（A/B 用，与 main 的同名开关一致）
    #[cfg(not(target_arch = "wasm32"))]
    static NO_SNAP: bool = std::env::var("XSJ_NO_SNAP").is_ok();
    #[cfg(target_arch = "wasm32")]
    static NO_SNAP: bool = false;
    /// 溢出图集开关：**默认开**（全变体两趟绘制）。XSJ_NO_EXTRA=1 把变体取模压回
    /// `atlas_variants()`，退化成"仅主图集"档 —— 只用于 fps A/B，不改单帧结构。
    #[cfg(not(target_arch = "wasm32"))]
    static NO_EXTRA: bool = std::env::var("XSJ_NO_EXTRA").is_ok();
    #[cfg(target_arch = "wasm32")]
    static NO_EXTRA: bool = false;
    /// 本帧场景 RT 相对屏幕的缩放（横向, 纵向），由 `refresh_scene_scale` 每帧刷新
    static RT_SCALE: std::cell::Cell<(f32, f32)> = std::cell::Cell::new((1.0, 1.0));
    /// `Art::scene_scale` 的本帧快照（默认 1.0 = 以探针值为准）。w2s 是 `&self` 拿不到 Art，
    /// 所以由绘制入口写进 thread-local —— 外部（main）一旦给它写真实值，对齐网格立刻跟着变。
    static ART_SCENE_SCALE: std::cell::Cell<f32> = std::cell::Cell::new(1.0);
    /// 诊断行节流计数（每 60 帧打一行 [autoshot] mesh2d …）
    static STAT_N: std::cell::Cell<u32> = std::cell::Cell::new(0);
    /// A/B 开关：XSJ_NO_PROPS=1 关掉 h+1/h+2 层景观立绘（同一份二进制就能拍"改前/改后"）
    #[cfg(not(target_arch = "wasm32"))]
    static NO_PROPS: bool = std::env::var("XSJ_NO_PROPS").is_ok();
    #[cfg(target_arch = "wasm32")]
    static NO_PROPS: bool = false;
    /// 诊断行节流计数（每 60 帧打一行 [props] …：h+1/h+2 层景观立绘的确定性计数）
    static PROP_N: std::cell::Cell<u32> = std::cell::Cell::new(0);
    /// 洞口覆盖层回退开关：`XSJ_HOLES_OFF=1`（同一份二进制拍"改前/改后"）。
    /// 关掉时 `hole_deep` 恒 false → 两处 tile 分支都不跳格、覆盖层整段不跑，
    /// 画面与「坑洞修复前」逐像素一致（逐帧开销也回到原样）。
    #[cfg(not(target_arch = "wasm32"))]
    static HOLES_OFF: bool = std::env::var("XSJ_HOLES_OFF").is_ok();
    #[cfg(target_arch = "wasm32")]
    static HOLES_OFF: bool = false;
    /// 诊断行节流计数（每 60 帧打一行 `[holes] cols=… deep=…`）
    static HOLES_N: std::cell::Cell<u32> = std::cell::Cell::new(0);
    /// 洞口覆盖层耗时的 60 帧累加（ms），打印后清零
    static HOLES_MS: std::cell::Cell<f32> = std::cell::Cell::new(0.0);
    /// 本帧排队待画的洞口地标（世界格坐标）。`draw_holes` 收集、`draw_hole_marks` 统一画：
    /// 收集与绘制分开是为了**合批** —— 全部地标集中在道具图集那一段连续绘制
    /// （与 props 相邻、同纹理），不打断地表/覆盖层/实体的批次，所以 `calls` 不涨。
    static HOLE_MARKS: std::cell::RefCell<Vec<(i32, i32)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

// ---------------------------------------------------------------- 洞口（坑深判据）
//
// 背景：地表为 `Air` 的列有两种，历史上被一视同仁画成草地
// （`let b = if top == Block::Air { Block::Grass } else { top };`）：
//   1) **1 格小凹**（地表被挖掉一层）→ 画草地合理；
//   2) **洞口/竖井**（地表被挖穿，下面还有很深的空间）→ 画草地错误：玩家看不到洞，
//      走过去才知道掉下去。
//
// 判据用**几何**（向下扫几格找第一个实心块），不依赖 `world::CaveInfo`/`caves_in_range`
// —— 矿洞入口是 gen 侧的 `Feature` 叠加层，渲染侧只看方块本身，所以任何来源的坑
// （矿洞竖井、塌方、将来的新结构）都自动成立。
//
// 成本纪律：只有 `top == Air` 的列才调用（正常草地列连一次向下扫都不付），
// 向下扫上限 `HOLE_SCAN_DEPTH` 格、命中即停。判断本身不缓存也不建纹理。

/// 向下扫的最大格数（含）。地面以下 6 格起 gen 直出 Stone（`sample_block` 的深部快路径），
/// 所以 6 格足够把"1 格小凹 / 浅坑"与"真竖井"分开。
const HOLE_SCAN_DEPTH: i32 = 6;

/// 洞内壁（整格底色）
const HOLE_WALL: Color = Color::new(0.072, 0.062, 0.058, 1.0);
/// 洞底（内缩 22%，比内壁更暗）
const HOLE_FLOOR: Color = Color::new(0.030, 0.028, 0.036, 1.0);
/// 洞口边缘高光（只在"洞外那一侧"画一条细边，2×2 竖井内部不会出现网格亮线）
const HOLE_LIP: Color = Color::new(0.42, 0.375, 0.315, 1.0);

// ---------------------------------------------------------------- 坑内深度切片
//
// 洞内渲染通道第一批：**把已有的那块黑坑画细，不是新增暗区**。
//
// 数据层（`world::gen` 的钟乳石 / 水洼 / 碎石）早就有了，但 `draw_holes` 只画
// 两个纯色矩形 → 一块死黑，读不出"这是个竖井"。这一批只做坑**内部**的层次：
// 光口分层下坠 + 闭合侧内倒角 + 腔体有水的反光点，几何全部由 `pit_bands` 产出。
//
// 口径（可测形式，见 `pit_band_tests`）：
//   * 每条带都**在坑列矩形内部**（归一化 0..=1）→ 坑的可见足迹一个像素都不外扩；
//   * 纯函数：不读世界 / 相机 / env / 时钟 → 单测能直接喂参数，不吃机位。

/// 坑内深度切片的一条带。几何用**归一化**坐标（相对所在坑列的屏幕矩形），
/// 绘制侧只做一次线性映射 `(px*u, pxy*v, px*w, pxy*h)`。
///
/// 归一化而不是像素，是为了把几何抽成纯函数喂单测：像素要相机、缩放、纹素吸附，
/// 那些东西一进来就测不动了（上一批就是死在"没有可喂的确定性机位"上）。
#[derive(Debug, Clone, Copy, PartialEq)]
struct PitBand {
    u: f32,
    v: f32,
    w: f32,
    h: f32,
    rgba: [f32; 4],
}

/// 颜色乘一个系数（保持 alpha）。给"同一族颜色随深度变暗"用。
#[inline]
fn pit_shade(c: Color, k: f32) -> [f32; 4] {
    [c.r * k, c.g * k, c.b * k, c.a]
}

/// 光口分层的逐层压暗系数（第 i 层 = `HOLE_FLOOR * PIT_STEP_SHADE^i`）。
/// 单独抽成常量是为了让"越深越暗"这条能量化成断言：见 `pit_bands_go_darker_with_depth`。
const PIT_STEP_SHADE: f32 = 0.62;

/// 一层坑内深度切片的几何。**纯函数**：不读世界、不读相机、不读 env、不读时钟。
///
/// * `d` —— `hole_depth` 的返回值：`2..=6` 是洞口深度，`HOLE_SCAN_DEPTH + 1` 是
///   扫满 6 格仍全空的深竖井。`< 2` = 不是洞 → 返回空（绘制侧原样不画）。
/// * `open` —— 四邻"洞还在延续"的掩码 `(北, 南, 西, 东)`，与 `draw_holes` 里的
///   `inner()` **同一口径**：只有**闭合**侧才出内倒角，开口侧不许画壁，
///   否则 2×2 竖井的四格之间会出现网格亮线（那是老 bug 的形态）。
/// * `wet` —— 该列下方腔体有水洼（`CaveDecor.puddles` 命中这一列）。
/// * `glow` —— 该列下方腔体有晶体微光（`CaveInfo.lodes` 命中这一列）。
///
/// 绘制顺序即返回顺序：坑壁底 → 光口分层（由外到内）→ 闭合侧内倒角 → 水/微光点。
fn pit_bands(d: i32, open: (bool, bool, bool, bool), wet: bool, glow: bool) -> Vec<PitBand> {
    if d < 2 {
        return Vec::new();
    }
    // 深竖井（扫满）按最深层算：再深也只是更黑，不需要更多层
    let dd = d.clamp(2, HOLE_SCAN_DEPTH);
    // 层数随深度涨：2 格坑 1 层、3~4 格 2 层、5 格以上 3 层
    let steps = match dd {
        2 => 1,
        3 | 4 => 2,
        _ => 3,
    };
    let mut out: Vec<PitBand> = Vec::with_capacity(2 + steps * 2 + 4);

    // ① 坑壁底色（整列）——与改前同一块 `HOLE_WALL`，观感基线不动
    out.push(PitBand { u: 0.0, v: 0.0, w: 1.0, h: 1.0, rgba: [HOLE_WALL.r, HOLE_WALL.g, HOLE_WALL.b, HOLE_WALL.a] });

    // ② 光口分层：同心内缩，逐层收窄 + 逐层变暗 = "往下看到更深处"。
    //    每层顶边压一条**受光台阶边**（ledger）：纯黑之间只有 3/255 的差是看不见的
    //    （实测：只靠明度乘法，max delta 仅 14/255），台阶边才是"看得出有层"的东西。
    const PIT_STEP_SHRINK: f32 = 0.14;
    const PIT_LEDGER_H: f32 = 0.035;
    const PIT_LEDGER: [f32; 4] = [0.16, 0.145, 0.13, 1.0];
    let mut s = 0.56f32;
    let mut k = 1.0f32;
    for _ in 0..steps {
        let i = (1.0 - s) * 0.5;
        out.push(PitBand { u: i, v: i, w: s, h: s, rgba: pit_shade(HOLE_FLOOR, k) });
        // 台阶边只压在本层顶边内侧（闭合北侧才有光打进来）
        if !open.0 {
            out.push(PitBand {
                u: i,
                v: i,
                w: s,
                h: PIT_LEDGER_H * s,
                rgba: pit_shade(Color::new(PIT_LEDGER[0], PIT_LEDGER[1], PIT_LEDGER[2], 1.0), k.min(1.0)),
            });
        }
        s = (s - PIT_STEP_SHRINK).max(0.20);
        k *= PIT_STEP_SHADE;
    }

    // ③ 受光内壁带（北侧闭合）：这是"这块黑坑"读成竖井的主线索 ——
    //    从坑口往里 14%~32% 是一条暖灰带，明度是坑壁底的 3 倍以上（单测钉住"看得见"）。
    //    开口侧不画：2×2 竖井的四格之间不能出现横向亮带（那是老 bug 的形态）。
    const WALL_BAND_V: f32 = 0.14;
    const WALL_BAND_H: f32 = 0.18;
    const WALL_LIT: [f32; 4] = [0.26, 0.225, 0.19, 1.0];
    if !open.0 {
        out.push(PitBand { u: 0.0, v: WALL_BAND_V, w: 1.0, h: WALL_BAND_H, rgba: WALL_LIT });
    }
    // 近侧（南）内壁背光：一条更暗的窄带，给坑"前壁"一点厚度
    const NEAR_H: f32 = 0.10;
    if !open.1 {
        out.push(PitBand {
            u: 0.0,
            v: 1.0 - NEAR_H,
            w: 1.0,
            h: NEAR_H,
            rgba: pit_shade(HOLE_WALL, 0.55),
        });
    }

    // ④ 腔体事实：水洼反光点 / 晶体微光点。都只在"真的挖到 4 格以上"才出，
    //    免得浅坑上凭空长出一个亮点（图上会读成 bug）。
    if dd >= 4 {
        let mid = (1.0 - 0.30) * 0.5;
        if wet {
            out.push(PitBand {
                u: mid,
                v: mid + 0.08,
                w: 0.30,
                h: 0.10,
                rgba: [0.075, 0.105, 0.145, 1.0],
            });
        }
        if glow {
            let g = (1.0 - 0.14) * 0.5;
            out.push(PitBand { u: g, v: g, w: 0.14, h: 0.14, rgba: [0.16, 0.19, 0.26, 1.0] });
        }
    }
    out
}


// ---------------------------------------------------------------- 洞腔真值缓冲
//
// `draw_holes` 每帧要两次用到同一批 `CaveInfo`（暗腔投影 + 坑内装饰事实）。
// 直接 `caves_in_range()` 每帧都会 new 一个 Vec —— 120Hz 目标下这类"每帧小分配"
// 会堆成 GC 压力之外的内存抖动（stress 的 RSS 抖动就是这么被看出来的）。
// 这里用 thread_local 复用同一块 Vec：稳态只 clear+push，容量只涨不还。

thread_local! {
    /// `draw_holes` 专用的 `CaveInfo` 缓冲（只在这个文件里用，不跨模块共享）
    static CAVE_BUF: std::cell::RefCell<Vec<std::rc::Rc<crate::world::gen::CaveInfo>>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// 取出缓冲（已清空，容量保留）→ 调用方填 → 用 `cave_buf_put` 还回去。
fn cave_buf_take() -> Vec<std::rc::Rc<crate::world::gen::CaveInfo>> {
    CAVE_BUF.with(|c| {
        let mut v = std::mem::take(&mut *c.borrow_mut());
        v.clear();
        v
    })
}

/// 还回缓冲（容量留着，下一帧接着用）
fn cave_buf_put(mut v: Vec<std::rc::Rc<crate::world::gen::CaveInfo>>) {
    v.clear();
    CAVE_BUF.with(|c| *c.borrow_mut() = v);
}

// ---------------------------------------------------------------- 暗腔足迹（chamber 投影）
//
// 12-10 用户点头后的视觉决策：`CaveInfo.chamber` 是 5/7/9 见方的**地下**腔体，俯视角下
// 它本来完全不可见（只有 2×2 井口那一小块黑坑）。这一层把它**投影到地表**画成
// "沉下去的暗腔" —— 用半透明叠加而不是纯色块，草皮/砖石纹理还透得出来，读成凹陷而不是贴纸。
//
// 为什么不读 `block()` 叠画：洞腔特征只活在 `Chunk.pad` 里，`block()` 在真洞口处读不到
// Air（上一批实测 `y=32..34 全 Stone`）→ 只能以 `CaveInfo.chamber` 为真值。

/// 暗腔底色（半透明叠加，草纹透得出来）
const HOLE_ROOF: Color = Color::new(0.020, 0.022, 0.030, 1.0);
/// 暗腔外沿高光（很淡，只勾一圈"这里是边"）
const HOLE_ROOF_RIM: Color = Color::new(0.42, 0.375, 0.315, 1.0);

/// 暗腔上逐格画的装饰种类（与 `gen::CaveDecor` 的四个 Vec 一一对应）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DecorKind {
    /// 钟乳石（挂洞顶）→ 俯视看是个小尖点
    Stalactite,
    /// 水洼（地板换成 Water）→ 一小块暗蓝
    Puddle,
    /// 碎石堆 → 一小撮灰点
    Rubble,
    /// 苔藓斑 → 一小片暗绿
    Moss,
}

/// 装饰标记的几何 + 颜色（**纯函数**，归一化到所在格）。
///
/// 每格出**两块错开的碎片**而不是一整块矩形：一块矩形画在小格子上会读成
/// "贴了一张蓝色便利贴"（第一版实拍就是这样），两块错开才有"底下有东西"的感觉。
///
/// 返回值 `(碎片列表, 颜色)`；`(u,v,w,h)` 均为归一化坐标。单测钉死：
/// 每块都在格内、总面积 ≤ 35%、同种同参数、四种互不相同。
fn decor_mark(kind: DecorKind) -> (Vec<(f32, f32, f32, f32)>, [f32; 4]) {
    match kind {
        // 钟乳石（挂洞顶）：俯视是个偏上的小尖点，加一小片底影
        DecorKind::Stalactite => (
            vec![(0.40, 0.30, 0.20, 0.20), (0.46, 0.48, 0.10, 0.08)],
            [0.30, 0.29, 0.33, 1.0],
        ),
        // 水洼：横向两块错开、暗蓝（比暗腔略亮一点就够，不许变成"蓝块"）
        DecorKind::Puddle => (
            vec![(0.16, 0.42, 0.46, 0.26), (0.50, 0.50, 0.30, 0.20)],
            [0.075, 0.125, 0.185, 1.0],
        ),
        // 碎石堆：一小撮 + 一粒散石
        DecorKind::Rubble => (
            vec![(0.40, 0.46, 0.22, 0.18), (0.62, 0.38, 0.10, 0.10)],
            [0.25, 0.23, 0.20, 1.0],
        ),
        // 苔藓斑：最扁的两片
        DecorKind::Moss => (
            vec![(0.12, 0.30, 0.42, 0.30), (0.52, 0.42, 0.26, 0.20)],
            [0.11, 0.21, 0.13, 1.0],
        ),
    }
}

/// 一处洞穴里的四种装饰格（世界格坐标 + 种类）。纯收集，不碰世界状态。
fn cave_decor_cells(decor: &crate::world::gen::CaveDecor) -> Vec<(i32, i32, DecorKind)> {
    let mut out = Vec::with_capacity(decor.total());
    for &(x, _, z) in decor.stalactites.iter() {
        out.push((x, z, DecorKind::Stalactite));
    }
    for &(x, _, z) in decor.puddles.iter() {
        out.push((x, z, DecorKind::Puddle));
    }
    for &(x, _, z) in decor.rubble.iter() {
        out.push((x, z, DecorKind::Rubble));
    }
    for &(x, _, z) in decor.moss.iter() {
        out.push((x, z, DecorKind::Moss));
    }
    out
}

/// 暗腔里一格的明暗：`ring` = 到足迹边缘的最小格距（0 = 最外一圈），`rings` = 总环数。
/// 返回 `(alpha, 是否外沿)`。越往里越暗 → 读成"往下沉的腔"。
///
/// 纯函数（不读世界/相机/env/时钟），单测在 `chamber_tiles_tests`。
fn chamber_cell(ring: i32, rings: i32) -> (f32, bool) {
    // 第一版用 0.42→0.86 的线性渐变，实测**太黑**、读成一块 UI 黑贴纸
    // （整块视野里像个矩形遮罩，而不是地面凹陷）。改成低起点、薄步进：
    // 外圈 0.18（草纹/砖纹明显透得出来）→ 每往里一环 +0.11，封顶 0.62。
    let ring = ring.max(0);
    let _ = rings;
    ((0.18 + 0.11 * ring as f32).min(0.62), ring == 0)
}

/// 把一处洞腔足迹按"环"枚举出来，裁到可见矩形。
///
/// 返回 `(tx, tz, ring, rings, sides)`，`sides` 是 bit0=北 / bit1=南 / bit2=西 / bit3=东，
/// 置位表示**这一侧是足迹边界**（只有边界侧才画外沿）。
/// 纯函数：同样入参两次结果逐位相同；与可见区无交集时返回空。
fn chamber_tiles(
    chamber: (i32, i32, i32, i32),
    vis: (i32, i32, i32, i32),
) -> Vec<(i32, i32, i32, i32, u8)> {
    let (cx0, cz0, cx1, cz1) = chamber;
    let (vx0, vz0, vx1, vz1) = vis;
    let (x0, z0) = (cx0.max(vx0), cz0.max(vz0));
    let (x1, z1) = (cx1.min(vx1), cz1.min(vz1));
    if x1 < x0 || z1 < z0 {
        return Vec::new();
    }
    let rings = (cx1 - cx0 + 1).min(cz1 - cz0 + 1) / 2 + 1;
    let mut out = Vec::with_capacity(((x1 - x0 + 1) * (z1 - z0 + 1)) as usize);
    for tz in z0..=z1 {
        for tx in x0..=x1 {
            let ring = (tx - cx0).min(cx1 - tx).min(tz - cz0).min(cz1 - tz);
            let mut sides = 0u8;
            if tz == cz0 {
                sides |= 1; // 北
            }
            if tz == cz1 {
                sides |= 2; // 南
            }
            if tx == cx0 {
                sides |= 4; // 西
            }
            if tx == cx1 {
                sides |= 8; // 东
            }
            out.push((tx, tz, ring, rings, sides));
        }
    }
    out
}

/// 坑深判据的返回值（供 `[holes]` 探针与绘制分支共用，语义单一）：
/// 0 = **不是洞**（1 格以内的小凹 / 第一个非 Air 是水面 / 池底），保持原观感画草地；
/// 2..=6 = 洞口，值 = 向下第几格碰到第一个实心块；
/// `HOLE_SCAN_DEPTH + 1` = 扫满 6 格仍全是 Air（深竖井），同样按洞口画。
#[inline]
fn hole_depth(w: &World, tx: i32, tz: i32, h: i32) -> i32 {
    let mut d = 1;
    while d <= HOLE_SCAN_DEPTH {
        match w.block(tx, h - d, tz) {
            Block::Air => {}
            // 水面/水洼（强制池塘、沼泽浅水洼）：地表之上是空的但下面是 Water，
            // 那不是洞，保持原来"画草地"的观感。
            Block::Water => return 0,
            _ => return if d < 2 { 0 } else { d },
        }
        d += 1;
    }
    // 6 格内全空：可能是真竖井，也可能是**池塘/水洼边坡**上的高列（水面比它低 7 格以上，
    // 下扫 6 格够不到水面）。这两种在几何上分不开，用"挨着水面"来区分：
    // 洞口一圈是坑口石圈/实地，池塘边坡必有相邻的水面列。只对这一种罕见列付 4 次探测。
    if hole_is_pond_rim(w, tx, tz) {
        return 0;
    }
    HOLE_SCAN_DEPTH + 1
}

/// 四邻里是否有"地表就是水面"的列（池塘/水洼边坡的特征，真竖井口不会有）
#[inline]
fn hole_is_pond_rim(w: &World, tx: i32, tz: i32) -> bool {
    for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
        let (nx, nz) = (tx + dx, tz + dz);
        let nh = w.height_at(nx, nz);
        if w.block(nx, nh, nz) == Block::Water {
            return true;
        }
    }
    false
}

/// 该列是否是"洞口"（深坑）。两处 tile 取值分支（chunk 网格 / 逐格 legacy）**共用**
/// 这一个入口，保证两条路径同口径 —— 否则 A/B 一开就露馅。
#[inline]
fn hole_deep(w: &World, tx: i32, tz: i32, h: i32) -> bool {
    !holes_off() && hole_depth(w, tx, tz, h) >= 2
}

/// `XSJ_HOLES_OFF=1` → 完整回退到"洞口画草地"的老行为（A/B、逐像素比对）
#[inline]
fn holes_off() -> bool {
    HOLES_OFF.with(|v| *v)
}

// ---------------------------------------------------------------- 地表取块（唯一来源）
//
// 这一段是**故意**独立成函数的：`top == Air` 的列"该画什么 / 是不是洞"曾经在两条路径
// 各写一遍（chunk 网格 `build_chunk_mesh` / 逐格 legacy `draw_ground_tiles`），然后各自
// 演化，被咬过两次，两次都是**同一类**故障——一份改了、另一份没改：
//
//   1) **溢出图集那趟换纹理没生效**：chunk 路径第二趟（`mesh_extra`）与 legacy 的材质/
//      取块口径不一致时，同帧「网格 vs 逐格」A/B 量到的其实是"两份实现的差"而不是渲染差，
//      整帧差到 74.6% —— 谁都不信 A/B 数了，真正的横线 bug 就藏在噪声里。
//   2) **洞口渲染只改一处**：`hole_deep` 加进 legacy 的取块分支却漏了 chunk 路径（或反过来），
//      同一个洞口在 mesh 路径上是一块草地、在 legacy 上是黑坑 → 一开 `XSJ_NO_MESHCACHE=1`
//      就露馅（反过来也成立：只改一处时，A/B 看起来"有差"，实际是漏改而不是回归）。
//
// 结论写死在这里：**"这一列的地表绘制决定"只能有一个实现**。要改判据（`hole_depth` 阈值、
// Air 落回哪个方块、以后加的新地表规则）**只改 `ground_tile_of` 一处**，mesh 与 legacy
// 必然同步 —— 它们连 `height_at` / `block` 的调用次数都一样。
// 不要为了"省一次函数调用"在任一路径里内联重写这几个分支：那正是上面两次事故的起点。

/// 该列的地表绘制决定：`tile` = 要画的方块（Air 落回 Grass），`hole` = 是否洞口（画坑不画 tile）。
///
/// * `hole == true` → 调用方**跳过这块地表 tile**（洞由 `draw_holes` 覆盖层画成黑坑），
///   此时 `tile` 恒为 `Air`（含义是"这一列没有可铺的地表"）。
/// * `hole == false` → 照 `tile` 铺一块地表；`top == Air` 的 **1 格小凹**在这里已经落回
///   `Grass`（历史观感：小凹看起来仍是草地）。非 Air 的正经地表原样返回。
///
/// 纯函数（只读 `World`、只读两个 A/B 开关），不碰任何渲染状态 → 单测可以直接调；
/// 洞口判据全部走 `hole_deep`，所以 `XSJ_HOLES_OFF=1` 对**两条路径同时**生效。
#[inline]
fn ground_tile_of(w: &World, tx: i32, tz: i32) -> (Block, bool) {
    let h = w.height_at(tx, tz);
    let top = w.block(tx, h, tz);
    if top == Block::Air {
        // 洞口/竖井（≥2 格深）不铺地表 tile —— 交给 `draw_holes` 覆盖层画成洞
        if hole_deep(w, tx, tz, h) {
            return (Block::Air, true);
        }
        // 1 格小凹 / 池底：保持"画草地"的原观感
        return (Block::Grass, false);
    }
    (top, false)
}

// ---------------------------------------------------------------- 洞口地标（远看可辨）
//
// 问题：洞口只有在近处（`draw_holes` 那块黑坑）才看得见，玩家在几十格外只能瞎走。
// 做法：每个洞口**连通块**在外沿的实地格上立一块地标（`P_HOLE_MARK`，同一张道具图集），
// 纯渲染、不碰世界数据/碰撞/遮挡排序（世界侧本来就没有"地标"这个方块）。
//
// 两条判据各自解决一个坑：
//   · `hole_mark_rep`  → **同一个洞口只画一次**（2×2 竖井不许画 4 个地标）
//   · `hole_mark_cell` → 地标落在**洞外那一侧**的实地格上（不画在洞里/水里/树里）

/// 洞口连通块 BFS 的访问上限（实测洞口 2×2~4×4，这个数只是防病态形状炸开销；
/// 触顶时退化成"只看已扫到的部分"，最坏结果是一块多画一个地标，不会画丢）。
const HOLE_BLOCK_CAP: usize = 40;

/// 该洞口格是不是**所在连通块的代表格**（`(tz, tx)` 字典序最小，先 z 后 x）。
///
/// 块 = 地表为 `Air` 且 `hole_depth ≥ 2` 的 4 邻连通列。**故意不要求同一高度**：
/// 洞口边沿常常一格一台阶（实测口沿 h=41/42 混着），按高度切会把同一个 2×2 坑拆成
/// 两块 → 并排立两个地标。按平面连通算，2×2 竖井 4 格 → 恰好 1 个地标。
/// 只有代表格才排地标（"一个洞口只画一次"）。
/// 快筛先看北/西邻：只要邻接就是洞口格，它必然更小 → 直接否（长条裂缝只在两端付 BFS）。
fn hole_mark_rep(w: &World, tx: i32, tz: i32, _h: i32) -> bool {
    let is_hole = |x: i32, z: i32| -> bool {
        let hh = w.height_at(x, z);
        w.block(x, hh, z) == Block::Air && hole_depth(w, x, z, hh) >= 2
    };
    if is_hole(tx, tz - 1) || is_hole(tx - 1, tz) {
        return false;
    }
    let mut seen: Vec<(i32, i32)> = Vec::with_capacity(HOLE_BLOCK_CAP);
    let mut stack: Vec<(i32, i32)> = Vec::with_capacity(HOLE_BLOCK_CAP);
    seen.push((tx, tz));
    stack.push((tx, tz));
    while let Some((cx, cz)) = stack.pop() {
        for (dx, dz) in [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)] {
            let (nx, nz) = (cx + dx, cz + dz);
            if seen.iter().any(|&p| p == (nx, nz)) || !is_hole(nx, nz) {
                continue;
            }
            // 块内还有更小的 (tz, tx) → 自己不是代表格（这个洞口已经有主了）
            if nz < tz || (nz == tz && nx < tx) {
                return false;
            }
            if seen.len() >= HOLE_BLOCK_CAP {
                continue;
            }
            seen.push((nx, nz));
            stack.push((nx, nz));
        }
    }
    true
}

/// 地标站在哪一格：洞口格**外沿**那块实地格。
///
/// 判据（全部是"能不能立"而不是"好不好看"）：地表不是 `Air`/`Water`
/// （= 洞外那一侧，沿用 `draw_holes` 里"朝外那侧"的同一套 `inner()` 口径）、
/// 与洞口格的高程差 ≤ 2（口沿一格台阶也算边缘，差太多就是别的地形了）、
/// 而且上方 2 格空（不塞进树/篱笆/墙/屋顶里）。方向顺序固定 → 同一洞口每帧落点相同。
fn hole_mark_cell(w: &World, tx: i32, tz: i32, h: i32) -> Option<(i32, i32)> {
    for (dx, dz) in [(0i32, -1i32), (-1, 0), (0, 1), (1, 0)] {
        let (nx, nz) = (tx + dx, tz + dz);
        let nh = w.height_at(nx, nz);
        if (nh - h).abs() > 2 {
            continue;
        }
        let top = w.block(nx, nh, nz);
        if matches!(top, Block::Air | Block::Water) {
            continue;
        }
        if !w.block(nx, nh + 1, nz).is_air() || !w.block(nx, nh + 2, nz).is_air() {
            continue;
        }
        return Some((nx, nz));
    }
    None
}

/// 地表一格的 RT 纵向尺寸（与 `draw_ground_tiles` 同口径：分轴 k/s；
/// `XSJ_NO_SNAP=1` 时直接用未量化的 zoom）。洞口覆盖层必须与 tile 用同一份，
/// 否则洞口比地表格高/矮 0.0165px，边上会露一条缝。
#[inline]
fn tile_ph(cam: &Cam2D) -> f32 {
    if snap_on() {
        let s = rt_scale();
        let (k, _t) = cam.k_trans();
        TILE as f32 * k.y / s.y
    } else {
        TILE as f32 * cam.zoom
    }
}


/// 一次性找机位探针：`XSJ_HOLES_PROBE=1` 在相机（可用 `XSJ_CAM_PIN` 钉住）周围
/// `PROBE_R` 格内列出「洞口列」与「1 格小凹列」的世界格坐标 + 世界像素坐标，
/// 截图时直接把机位钉在算出来的坐标上（别用 `XSJ_CAM_OFF` 猜）。
/// 只跑一次、原生构建专属，wasm 上整段 cfg 掉。
#[cfg(not(target_arch = "wasm32"))]
fn holes_probe_once(w: &World, cam: &Cam2D) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static DONE: AtomicBool = AtomicBool::new(false);
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("XSJ_HOLES_PROBE").is_ok()) {
        return;
    }
    if DONE.swap(true, Ordering::Relaxed) {
        return;
    }
    // 半径可用 XSJ_HOLES_PROBE_R 放大（全图扫 shallow 用；一次性，不影响帧开销）
    let r: i32 = std::env::var("XSJ_HOLES_PROBE_R")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(48);
    let cx = (cam.center.x / TILE as f32).floor() as i32;
    let cz = (cam.center.y / TILE as f32).floor() as i32;
    let (mut air, mut deep, mut shallow, mut water, mut shaft) = (0u32, 0u32, 0u32, 0u32, 0u32);
    println!("[holes-probe] center_tile=({cx},{cz}) r={r}");
    for tz in (cz - r)..=(cz + r) {
        for tx in (cx - r)..=(cx + r) {
            let h = w.height_at(tx, tz);
            if w.block(tx, h, tz) != Block::Air {
                continue;
            }
            air += 1;
            // 与 `hole_depth` 完全同一口径，另外把"第一个非 Air 是什么"也报出来
            let mut d = 1;
            let mut first = Block::Air;
            while d <= HOLE_SCAN_DEPTH {
                let b = w.block(tx, h - d, tz);
                if b != Block::Air {
                    first = b;
                    break;
                }
                d += 1;
            }
            if first == Block::Air {
                // 6 格内全空 = 深竖井
                shaft += 1;
                if shaft <= 6 {
                    println!("[holes-probe] shaft ({tx},{tz}) h={h} d=6+ px={} pz={}", tx * TILE, tz * TILE);
                }
            } else if first == Block::Water {
                water += 1;
            } else if d == 1 {
                shallow += 1;
                if shallow <= 6 {
                    println!("[holes-probe] shallow ({tx},{tz}) h={h} first={first:?} px={} pz={}", tx * TILE, tz * TILE);
                }
            } else {
                deep += 1;
                if deep <= 6 {
                    println!("[holes-probe] deep ({tx},{tz}) h={h} d={d} first={first:?} px={} pz={}", tx * TILE, tz * TILE);
                }
            }
        }
    }
    println!("[holes-probe] air={air} deep={deep} shaft={shaft} shallow={shallow} water={water}");
}

// ---------------------------------------------------------------- 渲染像素吸附
//
// 用户直报（比帧率更影响观感）：地形上的高对比小点（草皮白点/三叶草、沙地深色石子）
// 在角色移动时"乱动"。两层成因叠加：
//   1) 绘制位置是小数 + Nearest 采样 → 每帧采样落到的纹素格子在变；
//   2) 场景先画进 scene RT（scene_scale 0.55~1.0）再放大出屏 → 1 个屏幕像素只对应
//      0.x 个 RT 像素，采样相位更容易跨格。
// 所以吸附单位必须是**渲染像素 = RT 像素**，不是屏幕像素。
//
// 本文件的对齐三件套（缺一个就抖或出缝）：
//   1) world→RT 的缩放 k 用探针真值量化到 n/TILE（一格 = 整数 RT 像素，且必须分轴：
//      806×372 的横纵缩放本来就不相等）；
//   2) 整场景只有**一个**平移量 T，且 T 落在格点上（1 个美术像素 = k 个 RT 像素，
//      k 为整数时就是整世界像素；否则退回 1 RT 像素）；
//   3) 每个点用 floor(world*k/L)*L + T，而不是各自 round(屏幕坐标)：相邻格共用的那条
//      边 world 坐标完全相同 → floor 结果必然相同 → 不会有 1px 缝。

/// 探测场景 RT 相对屏幕的缩放（RT 宽/屏幕宽, RT 高/屏幕高）。
///
/// 【必须分轴】RT 尺寸是 `(sw*scale) as u32 × (sh*scale) as u32` 两次整数截断的结果：
/// 896×414 @0.9 → 806×372，于是横向 806/896 = 0.899554、纵向 372/414 = 0.898551，
/// 两者差 0.11%。只按宽度算一个 s，纵向就会每格漂 0.036 RT 像素、十几行就是 0.4 像素，
/// 格子的横边离开整数像素 → 同一帧里各行的采样相位不同 → 一移动纹理内部就被挤 1px。
///
/// 这个系数只有 `gfx::Gfx` 知道，而渲染器只拿到 `Cam2D`（center/zoom），拿不到 `Gfx` 句柄，
/// 所以直接从当前绑定的 render pass 反查它自己的贴图尺寸。纯读：不提交、不改任何 GL 状态；
/// 失败（无 render pass / 后端不支持）返回 (1.0, 1.0) —— 退化成"按屏幕像素吸附"。
fn probe_scene_scale() -> (f32, f32) {
    let sw = screen_width().max(1.0);
    let sh = screen_height().max(1.0);
    // SAFETY: 只读取内部 GL 上下文里的当前 render pass 与贴图尺寸，不提交绘制、不改状态。
    unsafe {
        let gl = get_internal_gl();
        if let Some(pass) = gl.quad_gl.get_active_render_pass() {
            let id = gl.quad_context.render_pass_texture(pass);
            let (w, h) = gl.quad_context.texture_size(id);
            if w > 0 && h > 0 {
                let sx = w as f32 / sw;
                let sy = h as f32 / sh;
                if sx.is_finite() && sy.is_finite() && sx > 0.0 && sy > 0.0 {
                    return (sx.clamp(0.2, 4.0), sy.clamp(0.2, 4.0));
                }
            }
        }
    }
    (1.0, 1.0)
}

/// 每个绘制入口刷新一次（成本 = 一次状态查询；缩放变了才写回）
#[inline]
fn refresh_scene_scale() {
    let (x, y) = probe_scene_scale();
    RT_SCALE.with(|c| {
        let (ox, oy) = c.get();
        if (ox - x).abs() > 1e-6 || (oy - y).abs() > 1e-6 {
            c.set((x, y));
        }
    });
}

/// 写入 `Art::scene_scale` 的本帧快照（1.0 = 不额外修正探针值）
#[inline]
fn set_art_scene_scale(v: f32) {
    let v = if v.is_finite() && v > 0.0 { v } else { 1.0 };
    ART_SCENE_SCALE.with(|c| {
        if (c.get() - v).abs() > 1e-6 {
            c.set(v);
        }
    });
}

/// 屏幕像素 → 渲染像素（RT 像素）的分轴倍率。
///
/// 默认用探针实测值（RT 宽高 / 屏幕宽高，含 806×372 这种整数截断后的真值）。
/// `Art::scene_scale` 是外部修正口：留 1.0（默认）＝完全听探针；
/// 写真实值（例如 `art.scene_scale = gfx.scene_scale`）时，只有在**探针不可用**
/// （返回 1.0）或与外部值明显不符（>3%，说明探针拿到的是别的 pass）时才采用外部值 ——
/// 这样 main 里补那一行不会把已经正确的探针值覆盖成偏 0.05%/0.15% 的近似值。
#[inline]
fn rt_scale() -> Vec2 {
    let (px, py) = RT_SCALE.with(|c| c.get());
    let a = ART_SCENE_SCALE.with(|c| c.get());
    let ext = a > 0.0 && a.is_finite() && a != 1.0 && (a - px).abs() > 0.03;
    if ext {
        let a = a.clamp(0.05, 8.0);
        vec2(a, a)
    } else {
        vec2(px.clamp(0.05, 8.0), py.clamp(0.05, 8.0))
    }
}


/// 吸附开关（XSJ_NO_SNAP=1 → 全部退回原行为）
#[inline]
fn snap_on() -> bool {
    !NO_SNAP.with(|v| *v)
}

/// 对齐格子的边长，单位 = 渲染像素（RT px）。
///
/// 1 = 每个 RT 像素一个格子：相机每移动 1 RT 像素（≈1.1 屏幕像素）画面平移 1 像素，
/// 是像素画最细的位移粒度，纹理采样相位恒定（不再"抖"），但亚像素相位的四种取值仍会
/// 落在 0/1/2 三个不同格子里 → 逐像素 std 剩下"刚性 1 像素平移"的差值。
const SNAP_LATTICE: f32 = 1.0;

/// 世界像素 v 对齐到渲染像素网格：`floor(v*k / L) * L / k`
/// （k = world→RT 倍率 = zoom*scene_scale，L = 格子边长 RT px）。
///
/// 这是本文件对外的唯一对齐口径。用 floor(world*k) 而不是各自 round(屏幕坐标)：
/// 相邻两格的公共边 world 坐标完全相同 → floor 结果必然相同 → 不会撕出 1px 缝。
#[inline]
fn align(v: f32, k: f32) -> f32 {
    if !(k > 1e-4) || !k.is_finite() {
        return v * k;
    }
    let q = lattice(k);
    (v * k / q).floor() * q
}

/// 一个轴上的格子边长（RT px）。
///
/// 【为什么整世界像素最合适】k 是整数时（本项目 2.0：896 屏 ×0.9 → 806 RT，一格 16 世界像素
/// 正好 32 RT 像素），一个"美术像素"就是 1 个世界像素 = k 个 RT 像素。相机只要落在整数
/// 世界像素上，整幅画面就只可能整体平移整数个 RT 像素，纹理采样相位恒定 —— 亚像素抖动
/// 对画面零影响（这才是"抖动压到 0"的定义）。k 不是整数时退回 1 RT 像素：格边界仍然是
/// 整数 RT 像素（16*k = n 必为整数），只是位移粒度更细。
#[inline]
fn lattice(k: f32) -> f32 {
    let ki = k.round();
    if (k - ki).abs() < 1e-3 && ki >= 1.0 && ki % 1.0 == 0.0 && ki <= 16.0 {
        // 整数 k：16 世界像素 = 16k RT 像素，一定是 k 的整数倍 → 格边界仍落在格子上
        ki
    } else {
        SNAP_LATTICE
    }
}


/// world→RT 的缩放 k，量化到 n/TILE（n 整数）：一格在 RT 上正好占整数个像素。
///
/// 只量化 zoom 不够 —— `main::snap_cam` 用的 `gfx.scene_scale` 是未截断值（0.9000），
/// 而 RT 实际宽是 `(896*0.9) as u32 = 806`（真值 806/896 = 0.89955），差 0.05%。
/// 这 0.05% 摊到一格上就是 0.016 RT 像素、摊到 ±25 格就是 0.4 像素：格边界离开整数
/// 像素，同一帧里各格采到的相位不同 → 移动时纹理内部被"挤"1px，指标卡在 10 上下。
/// 所以这里必须用**探针测到的真值**再量化一次，让 world→RT 正好等于 n/TILE。
#[inline]
fn quant_k(zoom: f32, s: f32) -> f32 {
    let kr = zoom * s;
    if !(kr > 1e-4) || !kr.is_finite() {
        return kr;
    }
    let n = (kr * TILE as f32).round().max(4.0);
    n / TILE as f32
}

/// 分轴的 (kx, ky)：world→RT 的倍率，各自量化到 n/TILE（n 整数）
#[inline]
fn quant_k2(zoom: f32, s: Vec2) -> Vec2 {
    vec2(quant_k(zoom, s.x), quant_k(zoom, s.y))
}

// ---------------------------------------------------------------- 地表 chunk 网格
//
// 旧路径：每格一次 `draw_texture_ex`（图集 UV 不同 → 每格一个 quad），一屏 300~1500 次提交，
// 每次都要查地形、算 hash 选变体、走 sprite 批处理。新路径：把一个 16×16 chunk 的地表
// 拼成一块 `Mesh`（顶点直接烘焙世界像素坐标 + 图集 UV + WHITE），一帧一个 chunk 一次
// `draw_mesh`。相机只进 uniform（`u_xf`），所以网格与相机位置/缩放无关，不会因为移动失效。

/// 缓存的 chunk mesh 上限（超出按最久未用淘汰）。单块 ≈ 256 格 × 4 顶点 × 36B ≈ 39KB → 上限约 2.5MB。
const MESH_CACHE_MAX: usize = 64;

/// 图集槽位 rect → 采样 rect：四边各内缩半个纹素。
///
/// 【横线根因】地表是平铺层，相邻格共用一条边。格边界正好落在 RT 像素中心上时
/// （纵向 `t.y = 屏高×0.5×s` 是半整数 → 1440×2801 这种奇数高画布必现），落在
/// 那条共享行上的片元，uv 会插到 v ≈ 1.0 甚至恰好 1.0：UV 端点顶在槽位边界时，
/// Nearest 取到的是槽位**外面**的第一个 texel —— 图集里正下方那一槽（水=蓝、
/// 沙/未用槽=透明→清屏深色）→ 每行 tile 底边一条横线。纵向有、横向无，是因为
/// 横向 `t.x` 是整数（边界落相邻两像素中心之间，永远采不到 1.0）。
/// 这也解释了周期是 40px 一格、而不是 16 格一个 chunk。
///
/// 内缩半个纹素后：四角正好落在首/末 texel 的**中心**，插值出来的 uv 恒落在
/// [首 texel, 末 texel] 里，任何相位、任何精度都取不到槽位外 —— 这是机制上的
/// 保证，不靠"这一帧相位刚好安全"。
#[inline]
fn inset_half_texel(src: Rect) -> Rect {
    Rect::new(src.x + 0.5, src.y + 0.5, src.w - 1.0, src.h - 1.0)
}

/// 调试：`XSJ_GROUND_AB=<第N次 draw_world>` 触发「地表同帧双路径 A/B」。
///
/// 为什么必须同进程同帧：实体动画 / 相机跟随跨进程不可复现（实测同配置连跑两次
/// `max=418 / 0.244%` 像素不同，加 `XSJ_SEED`+`XSJ_FIXED_DT` 后仍有 45px 残差），
/// 跨进程比出来的差异混着"两帧不同"，会把 0.02px 级别的真实偏差淹掉。
/// 本探针在同一帧、同一相机、同一 `rt_scale` 下把**只有地表**的两条路径各画一次到
/// 两张与 scene RT 等尺寸的 RT，落盘后退出 —— 差异 100% 来自路径本身。
#[cfg(not(target_arch = "wasm32"))]
fn ground_ab_frame() -> Option<u32> {
    thread_local! {
        static F: Option<u32> = std::env::var("XSJ_GROUND_AB")
            .ok()
            .and_then(|v| v.parse::<u32>().ok())
            .filter(|v| *v > 0);
    }
    F.with(|v| *v)
}

/// 每帧预建 chunk mesh 的预算（进入视野前先烘好；可见区内不受限）。
/// `XSJ_MESH_BUDGET=N` 可覆盖，0 = 不预建（只为 A/B 排查）。
fn mesh_budget() -> u32 {
    thread_local! {
        static B: u32 = std::env::var("XSJ_MESH_BUDGET")
            .ok()
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(2);
    }
    B.with(|v| *v)
}

/// 一块 chunk 的地表网格（世界像素坐标烘焙，不随相机变化）
struct ChunkMesh {
    cx: i32,
    cz: i32,
    /// 生成时的世界判据（见 `Art::world_key`）：不符即重建
    world_key: u64,
    /// 第一趟：落在主图集（hd_atlas / 32 版图集）的格子，整块共用一个纹理
    mesh: Mesh,
    /// 第二趟：落在溢出图集（`hd::tile_atlas_extra()`）的格子。本块没有溢出变体时为 None。
    mesh_extra: Option<Mesh>,
    /// LRU 时标（帧序号）
    last_use: u64,
}

/// 地表网格顶点着色器：`u_xf`(xy=缩放 zw=屏幕平移) 把烘焙进顶点的世界像素搬到屏幕像素，
/// 再由 macroquad 注入的 Projection/Model 变换到裁剪空间。语义与 `Cam2D::w2s` 完全一致：
///   screen = world * zoom + (屏幕中心 − 相机中心 * zoom)
const GROUND_VS: &str = r#"#version 100
attribute vec3 position;
attribute vec2 texcoord;
attribute vec4 color0;
uniform mat4 Projection;
uniform mat4 Model;
uniform vec4 u_xf;
varying lowp vec2 v_uv;
varying lowp vec4 v_col;
void main() {
    v_uv = texcoord;
    // 【踩过的坑 / 白粉事故根因】macroquad 的 Vertex.color 是 Byte4 属性，进 shader 时
    // 是 0..255 的未归一化值（默认管线也写的是 color0/255.0）。地表顶点是全白，少除这
    // 个 255 就等于把图集采样值乘 255：整片地形被压成不透明纯白，合成趟 scene×lightmap
    // 之后就表现为"暗处粉紫、灯下纯白"（复现图 /root/preview/meshcache.png）。
    // 任何自定义材质的 color0 都必须 /255.0 再用，否则一定复现该事故。
    v_col = color0 / 255.0;
    vec2 sp = position.xy * u_xf.xy + u_xf.zw;
    gl_Position = Projection * Model * vec4(sp, 0.0, 1.0);
}
"#;

const GROUND_FS: &str = r#"#version 100
precision mediump float;
uniform sampler2D Texture;
varying lowp vec2 v_uv;
varying lowp vec4 v_col;
void main() {
    gl_FragColor = texture2D(Texture, v_uv) * v_col;
}
"#;

/// 地表网格材质：只为拿到一个能带自定义 uniform 的直通管线（失败则整条缓存路径回退）
fn make_ground_mat() -> Option<Material> {
    load_material(
        ShaderSource::Glsl {
            vertex: GROUND_VS,
            fragment: GROUND_FS,
        },
        MaterialParams {
            uniforms: vec![UniformDesc::new("u_xf", UniformType::Float4)],
            textures: vec![],
            ..Default::default()
        },
    )
    .ok()
}

/// 旧版玩家精灵的世界占位（32×44）。HD 精灵是同尺寸画布的 2 倍像素（64×88），
/// 绘制时一律按这张表折算 dest_size —— 这样 `use_hd` 只改清晰度，不改世界几何。
const PLAYER_W_WORLD: f32 = 32.0;
const PLAYER_H_WORLD: f32 = 44.0;

/// 旧版传送门精灵的世界占位（32×48）。HD 传送门源图 64×96（枢轴 = 底边中心 (32,96)），
/// dest 一律取这张表 × zoom —— 占地范围与旧版一致，`use_hd` 只改清晰度。
const PORTAL_W_WORLD: f32 = 32.0;
const PORTAL_H_WORLD: f32 = 48.0;

/// HD 武器（源 64×64）的握把枢轴：素材约定 (32,52)，绘制时把这一点对到角色的握持点。
const WEAPON_PIVOT_SRC: Vec2 = Vec2::new(32.0, 52.0);

/// HD 武器的世界占位：沿用 32 版武器精灵的画布 32×32（源像素翻倍，这里只画密度）。
/// dest 一律取这张表 × zoom —— 换 HD 只改清晰度，武器大小与位置与 32 版同口径。
const WEAPON_W_WORLD: f32 = 32.0;

/// 握持点（相对角色脚点、世界像素、乘 zoom）：取玩家精灵右手位置
/// —— HD 玩家源 64×88 的握剑手中心 (48,66) 经 dest 32×44 折算 → (+8, +13)。
const WEAPON_GRIP_WORLD: Vec2 = Vec2::new(8.0, 13.0);

/// HD 挥击弧（源 96×96、弧心枢轴 (48,48)、素材朝上 -Y 扫出）的世界画布宽。
/// 素材外缘半径 ≈ 40/96 画布 → 世界半径 ≈ 1.5 格，内缘 ≈ 0.7 格；
/// 与旧版 32 版挥击光点圆（半径 px*1.6 格、光点落在 0.88~1.6 格环带）观感一致，
/// 96 源只换密度不改世界几何，`use_hd` 不影响画面尺度。
const SLASH_W_WORLD: f32 = 115.0;

/// 近战职业 → `art::hd::slash_arc` 的 kind（0 长剑 / 1 斧 / 2 匕首）。
/// 远程三职业（法/弓/牧）挥动的是施法手势，仍走旧版光点弧。
fn slash_kind_for(cls: crate::game::Class) -> Option<u8> {
    match cls {
        crate::game::Class::Berserker => Some(1),
        crate::game::Class::Assassin => Some(2),
        c if c.is_melee() => Some(0),
        _ => None,
    }
}

pub struct Cam2D {
    /// 相机中心（世界像素坐标）
    pub center: Vec2,
    pub zoom: f32,
}

impl Cam2D {
    /// 本帧真正用于绘制的相机：把 `zoom` 换成"世界像素 → RT 像素正好等于 kx"的那个值
    /// （kx = nx/TILE，nx 整数）。`center` 一个字节都不动 —— 相机吸中心会让跟随变顿挫，
    /// 真正的像素对齐发生在 `w2s` 里（对每个点做 floor）。
    ///
    /// 只影响绘制：逻辑相机 `self.cam`、碰撞、遮挡排序、AI 取值全部不变。
    #[inline]
    pub fn aligned(&self) -> Cam2D {
        if !snap_on() {
            return Cam2D { center: self.center, zoom: self.zoom };
        }
        let s = rt_scale();
        let k = quant_k2(self.zoom, s);
        if !(k.x > 1e-4) || !k.x.is_finite() || !(k.y > 1e-4) || !k.y.is_finite() {
            return Cam2D { center: self.center, zoom: self.zoom };
        }
        // 尺寸类（dest_size / px）用横向口径；纵向的 0.1% 各向异性由 w2s 与网格 u_xf 各自吃掉
        Cam2D {
            center: self.center,
            zoom: k.x / s.x,
        }
    }

    /// 本帧的 (world→RT 倍率 kx,ky, 整场景共用的 RT 平移量 T)。
    ///
    /// T 必须**只有一份**、且必须是格子边长的整数倍：地表 mesh、装饰、实体全部共用它，
    /// 场景才不会在相邻帧之间改变采样相位；格与格之间也不会因为各自取整而错开。
    #[inline]
    fn k_trans(&self) -> (Vec2, Vec2) {
        let s = rt_scale();
        let k = quant_k2(self.zoom, s);
        let half = vec2(screen_width() * 0.5 * s.x, screen_height() * 0.5 * s.y);
        // 平移量吸到**格子**的整数倍：格子 = 1 个世界像素（k 为整数时）或 1 个 RT 像素
        let (lx, ly) = (lattice(k.x), lattice(k.y));
        let t = vec2(
            half.x - (self.center.x * k.x / lx).round() * lx,
            half.y - (self.center.y * k.y / ly).round() * ly,
        );
        (k, t)
    }

    pub fn w2s(&self, w: Vec2) -> Vec2 {
        // XSJ_NO_SNAP=1：完整回退到吸附前的行为（逐行 A/B 用）
        if !snap_on() {
            return (w - self.center) * self.zoom
                + vec2(screen_width() * 0.5, screen_height() * 0.5);
        }
        let (k, t) = self.k_trans();
        let s = rt_scale();
        if !(k.x > 1e-4) || !k.x.is_finite() || !(k.y > 1e-4) || !k.y.is_finite() {
            return (w - self.center) * self.zoom
                + vec2(screen_width() * 0.5, screen_height() * 0.5);
        }
        // 该点落到哪一格：floor(world*k / L) * L 后再加**唯一**的平移 T（T 也是格点）。
        // 两格共用的那条边 world 坐标相同 → floor 相同 → 严丝合缝，无 1px 缝。
        vec2(
            (align(w.x, k.x) + t.x) / s.x,
            (align(w.y, k.y) + t.y) / s.y,
        )
    }
    /// 实体落点：与地表同一套 floor 基准（同一 k、同一 L、同一 T）。
    ///
    /// 也就是说实体踩在和地表同一张像素网格上 —— 这就是"草皮白点从角色身上爬过去"的根治：
    /// 角色和地形同步跳格，不会再各自按自己的亚像素位置重采样。位移粒度 = 1 个美术像素
    /// （2 屏幕像素，像素画的标准粒度），观感不会变顿。
    /// 只改绘制坐标：`game.player.pos` / 碰撞 / 遮挡排序一律不动。
    #[inline]
    pub fn w2s_ent(&self, w: Vec2) -> Vec2 {
        self.w2s(w)
    }

    /// 调试：XSJ_CAM_PIN="x,y[,eps]" 把绘制相机钉在固定世界坐标（读一次缓存，不逐帧 getenv）。
    /// 逐像素 A/B 时用来消除相机跟随带来的非确定性；不影响正常游玩。
    fn temp_pin(&self) -> Cam2D {
        thread_local! {
            static PIN: Option<(f32, f32, f32)> = std::env::var("XSJ_CAM_PIN").ok().and_then(|v| {
                let p: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                if p.len() >= 2 {
                    Some((p[0], p[1], *p.get(2).unwrap_or(&0.0)))
                } else {
                    None
                }
            });
        }
        let zoom = self.zoom;
        match PIN.with(|p| *p) {
            Some((x, y, eps)) => Cam2D { center: vec2(x, y + eps), zoom },
            None => Cam2D { center: self.center, zoom },
        }
    }

    /// 可见格范围：与 `main::Camera` 用同一份 center，但 zoom 取对齐后的值更保守
    pub fn visible_tile_rect(&self) -> (i32, i32, i32, i32) {
        let half_w = screen_width() * 0.5 / self.zoom;
        let half_h = screen_height() * 0.5 / self.zoom;
        let x0 = ((self.center.x - half_w) / TILE as f32).floor() as i32 - 1;
        let x1 = ((self.center.x + half_w) / TILE as f32).ceil() as i32 + 1;
        let y0 = ((self.center.y - half_h) / TILE as f32).floor() as i32 - 1;
        let y1 = ((self.center.y + half_h) / TILE as f32).ceil() as i32 + 1;
        (x0, y0, x1, y1)
    }
}

// ---------------------------------------------------------------- 美术资源

pub struct Art {
    /// 高清地表图集（64×64/格，512×256）；use_hd=false 时回退 32 版图集
    hd_atlas: Texture2D,
    /// 溢出图集（512×64，8 槽）：只装主图集塞不下的变体（Grass 4/5、Sand 3/4/5、Mud 2/3）。
    /// `None` = 不走全变体（XSJ_NO_HD=1 / XSJ_NO_EXTRA=1 / 素材不可用）→ 第二趟整段不跑，
    /// 画面与改动前逐像素一致。
    hd_extra_atlas: Option<Texture2D>,
    /// 是否使用高清图集（可运行时切回旧图，用于对比与回退）
    pub use_hd: bool,
    /// 白昼系数缓存（0 夜 / 1 正午）：draw_houses 拿不到 Game，由 main 每帧写入
    pub daylight: f32,
    /// 画质系数：0.55 低档 / 1.0 中档 / 1.4 高档（由设备能力决定，运行时也会被 FPS 自适应调整）
    pub quality: f32,
    /// 场景 RT 相对屏幕的缩放（RT 像素 / 屏幕像素）。1.0 = 用 `probe_scene_scale` 的实测值
    /// （默认，无需外部写入即可工作）；外部若知道 `gfx.scene_scale` 精确值，写进来会覆盖探针，
    /// 画面对齐网格立刻跟着变 —— 只影响地表/装饰/实体的绘制坐标取整，不碰任何逻辑。
    pub scene_scale: f32,
    atlas: art::Atlas,
    // 说明：stone / snow / path / dirt 四张单图同样只被 `atlas` 取代后遗留，
    // 从未被读取；2026-12-14 体检删掉（连同构造）。
    tree: Texture2D,
    tree_pine: Texture2D,
    tree_birch: Texture2D,
    /// HD 树（2 变体/种）：世界占位与 32 版一致（尺寸 /2）
    tree_pine_hd: Vec<Texture2D>,
    tree_birch_hd: Vec<Texture2D>,
    chest_open_fx: Texture2D,
    portal_c: Texture2D,
    lamp: Texture2D,
    window_tile: Texture2D,
    door_tile: Texture2D,
    grass_cluster: Texture2D,
    rubble_pile: Texture2D,
    barrel: Texture2D,
    water_jar: Texture2D,
    /// 晾衣绳 32 版（48×28）：`use_hd=false` 的回退源，同时是 HD 版世界占位的基准
    clothesline_l32: Texture2D,
    /// HD 酒桶（源 32×40，枢轴 = 底边中心 (16,40)）：dest 取 32 版世界占位 20×24
    barrel_hd: Texture2D,
    /// HD 水缸（源 32×36，枢轴 (16,36)）：dest 取 32 版世界占位 20×24
    jar_hd: Texture2D,
    /// HD 货箱（源 32×32，枢轴 (16,32)）：32 版无对应素材，世界尺寸按 HD 源 ×5/8（20×20）
    crate_hd: Texture2D,
    /// HD 晾衣绳 3 帧轻摆（源 32×32，枢轴 (16,32)）：frame = ((t/0.35) as u32) % 3；
    /// dest 取 32 版世界占位 48×28。构造时一次生成，绝不逐帧重建
    clothesline_hd: Vec<Texture2D>,
    /// HD 草垛（源 32×36，枢轴 (16,36)）：32 版无对应素材，世界尺寸按 HD 源 ×5/8（20×22.5）
    haystack_hd: Texture2D,
    /// HD 路灯柱（源 32×48，枢轴 (16,48)）：dest 取 32 版世界占位 32×80（lamp_sprite 16×40 ×2）。
    /// 暖光晕已烘进贴图 → 一律 WHITE 直画，绝不叠 glow/光圈
    lamp_hd: Texture2D,
    flower_bush: Texture2D,
    mushroom_patch: Texture2D,
    chest_closed: Texture2D,
    chest_open: Texture2D,
    /// HD 宝箱闭合态（64×64，源尺寸是 32 版 2 倍，绘制时 dest 尺寸 /2）
    chest_closed_hd: Texture2D,
    /// HD 宝箱开启态：frame 0..2 = 金光强弱（构造时一次生成，绝不逐帧重建）
    chest_open_hd: Vec<Texture2D>,
    portal_a: Texture2D,
    portal_b: Texture2D,
    /// HD 传送门三帧旋涡（源 64×96，自带接地暗影；构造时一次生成，绝不逐帧重建）
    portal_hd: Vec<Texture2D>,
    /// HD 投射物（源 32×32，中心枢轴 (16,16)，朝 +X）：kind*2+frame 共 8 张
    /// kind 编号按 `art::hd::projectile`：0 箭矢 / 1 法术弹 / 2 圣光弹 / 3 敌方火球；
    /// 构造时一次生成，绝不逐帧重建
    proj_hd: Vec<Texture2D>,
    /// HD 武器（64×64、透明底、刃朝上、握把枢轴 (32,52)）：kind*2+frame 共 12 张。
    /// kind 编号同 `art::hd::weapon`：0 剑 / 1 法杖 / 2 弓 / 3 匕首 / 4 圣器 / 5 斧；
    /// frame 0/1 只做刃面高光位移与宝石呼吸（造型不变）。构造时一次生成，绝不逐帧重建。
    weapon_hd: Vec<Texture2D>,
    /// HD 近战挥击弧（源 96×96、弧心枢轴 (48,48)）：kind*3+frame 共 9 张。
    /// kind 编号同 `art::hd::slash_arc`：0 长剑（蓝白）/ 1 斧重击（厚且暖）/ 2 匕首（细且冷）；
    /// frame 0/1/2 是扫掠递进（头角 +0.62rad、拖尾变长、末帧断续散开）。
    /// 拖尾 alpha 已烘进贴图 —— 绘制时一律 WHITE 直画，绝不乘全局 alpha。
    /// 构造时一次生成，绝不逐帧重建。
    slash_hd: Vec<Texture2D>,
    roof_tiles: Vec<Texture2D>, // 红 / 灰 / 棕
    /// HD 房屋部件（墙 / 屋顶三色 / 窗 亮暗 / 门），use_hd 时替代 32 版图集切片
    house_wall_hd: Texture2D,
    house_roof_hd: Vec<Texture2D>,
    house_window_hd: Texture2D,
    house_window_lit_hd: Texture2D,
    house_door_hd: Texture2D,
    player: Vec<Texture2D>,  // dir*2 + frame
    monsters: Vec<Texture2D>, // kind*2 + frame
    /// 高清玩家精灵（64×88，dir*2+frame 共 8 张）：构造时一次生成，绝不逐帧重建
    player_hd: Vec<Texture2D>,
    /// 高清怪物精灵（kind*2+frame，7 种共 14 张）：kind 编号同 `art::hd::monster_sprite`
    monsters_hd: Vec<Texture2D>,
    /// 上一帧远景 LOD 实际画出的格数（纯调试/性能观测，不上屏）
    pub far_tiles: std::cell::Cell<u32>,
    /// 地表 chunk 网格缓存：`(cx,cz)` → 一块烘焙好世界坐标的 Mesh
    chunk_meshes: std::cell::RefCell<std::collections::HashMap<(i32, i32), ChunkMesh>>,
    /// 缓存时标（LRU 用），每绘制一帧 +1
    mesh_tick: std::cell::Cell<u64>,
    /// 地表网格材质（None = 着色器创建失败 → 整条路径回退逐格绘制）
    ground_mat: Option<Material>,
    /// 溢出图集专用材质：**必须**和主图集分成两个实例，别想着"一个 material 两趟换纹理"。
    ///
    /// 实测（本机 896×414，逐像素比逐格路径）：同一个 material 下先画主图集网格、再画
    /// 溢出图集网格，第二趟的 tile 基本没上屏 —— 整帧 **74.6% 像素**不同（地表大片变蓝底）；
    /// 把两趟顺序对调或给第二趟换一个 material 实例，立刻降到 2.6%（只剩实体/HUD 帧间残差）。
    /// 也就是说"同 pipeline 连续两次 draw_mesh 各自带不同 texture"这条不成立，第二趟采到的
    /// 不是它自己的图集。分实例 → 分 pipeline → `quad_gl` 必定为第二趟开新 draw call，稳定。
    ///
    /// 代价：多一份 shader program（同源码，编译两次），一帧多 0~1 次 draw call。
    ground_mat_x: Option<Material>,
    /// 缓存路径是否启用（XSJ_NO_MESHCACHE=1 关闭）
    mesh_cache: bool,
    /// 上一帧地表 pass 诊断：(格数, draw_mesh 次数, 顶点数, 耗时 ms)
    pub ground_stats: std::cell::Cell<(u32, u32, u32, f32)>,
    /// 房子扫描的复用缓冲（每帧 Vec::new() 会在移动/穿村时反复扩容 → 这里一次性预留）
    house_buf: std::cell::RefCell<Vec<(i32, i32, i32, i32)>>,
    /// 实体排序复用缓冲（怪+玩家+NPC 的 z 排序表；每帧清空复用，不重复分配）
    entity_buf: std::cell::RefCell<Vec<(f32, DrawWho)>>,
    /// 屋顶位图复用缓冲（见 `draw_houses`）
    roof_mask: std::cell::RefCell<Vec<u8>>,
    /// h+1/h+2 层景观立绘图集（石柱/水晶/墓碑/树冠/土堆）：**一张**纹理、构造期烘焙，
    /// 一整屏立绘因此只多 1 次 draw call（同纹理连续绘制自动合批）
    prop_atlas: Texture2D,
    /// 上一帧景观立绘诊断：(扫过的列数, 画的四边形数, 耗时 ms)
    pub prop_stats: std::cell::Cell<(u32, u32, f32, [u32; 10])>,
}

/// 绘制排序项：怪 / 玩家 / NPC（按 z 排序做前后遮挡）。
/// 提到模块级是为了能装在 `Art::entity_buf` 里复用（每帧 `Vec::new()` 会反复扩容）。
#[derive(Clone, Copy)]
enum DrawWho {
    Monster(usize),
    Player,
    Npc(usize),
}

#[inline]
fn roof_top(w: &World, tx: i32, tz: i32) -> bool {
    let h = w.height_at(tx, tz);
    for y in (h + 1)..(h + 9) {
        match w.block(tx, y, tz) {
            Block::Roof | Block::RoofGrey | Block::RoofBrown => return true,
            _ => {}
        }
    }
    false
}

// ------------------------------------------------ 景观立绘（h+1/h+2 层装饰）图集
//
// 世界生成把石柱 / 水晶簇 / 墓碑 / 树冠 / 土堆放在地表**之上**（`h+1`/`h+2`），
// 但本渲染器每列只画 `height_at` 那一格的地表 tile → 这些地貌整片"不可见"
// （`world::visibly_blocks` 已按"无立绘 ⇒ 不挡路"把它们放开，画面与碰撞一致地当它们不存在）。
// 这里一次性把它们画成**立着的物件**，让石林/水晶/墓碑/树冠成为可见内容。
//
// 结构约束：
//   · 全部 11 个道具烘进**同一张** 128×144 图集（4 列 × 3 行槽位，槽 32×48）→
//     连续绘制同纹理，macroquad 自动合批：一整屏立绘只多 1 次 draw call，
//     **不逐格换纹理、不逐格新 uniform**。
//   · 每个道具自带**接地阴影**（半透明椭圆烘在贴图底部），不额外调 draw_rectangle：
//     阴影与本体同一张纹理 → 不会把合批打断，也不会出现"阴影画在别处"的错位。
//   · 素材口径与 32 版一致（1 像素 = 1 世界像素），`use_hd` 不改变世界占位。
const PROP_SLOT_W: i32 = 32;
const PROP_SLOT_H: i32 = 48;
const PROP_COLS: i32 = 4;
/// 图集行数：0..=10 是上一轮的 11 个槽，11..=13 是 `StoneBrick` 砖砌柱族（3 槽），
/// 14..=17 是碎石/苔藓/蘑菇柄/蘑菇帽（4 槽），18 是洞口地标（1 槽）→ 19 个槽
/// 仍落在 5 行 × 4 列里（128×240）。**仍然同一张纹理、同一次 `tex()`**，
/// 所以 `calls` 一个都不涨。
const PROP_ROWS: i32 = 5;

const P_STONE_SHAFT: u8 = 0; // 石柱中段（可纵向平铺）
const P_STONE_CAP: u8 = 1; // 石柱断头（顶层那一格的顶面）
const P_COL_FOOT: u8 = 2; // 柱脚台座 + 接地阴影
const P_PILLAR_SHAFT: u8 = 3; // 打磨石柱中段（竖槽 + 灰缝）
const P_PILLAR_CAP: u8 = 4; // 柱头（柱帽 / 檐口）
const P_CRYSTAL: u8 = 5; // 水晶簇（三根晶柱 + 亮尖）
const P_GRAVE_TALL: u8 = 6; // 墓碑（2 格高，圆顶 + 铭文）
const P_GRAVE_SHORT: u8 = 7; // 短石碑（1 格高）
const P_LEAF_A: u8 = 8; // 树冠叶簇 A
const P_LEAF_B: u8 = 9; // 树冠叶簇 B
const P_DIRT: u8 = 10; // 野外土堆（扇形）
// ---- StoneBrick 砖砌柱族（本文件新增的第 7 类立绘）
// 与 `Stone`/`Pillar` 走同一条"整根一次画完"的柱族路径，但**材质必须能分辨**：
// `Stone` 是灰噪点 + 竖裂，`Pillar` 是打磨竖槽，`StoneBrick` 用**砖缝/砌块**（错缝砌筑 + 亮灰缝）。
const P_BRICK_SHAFT: u8 = 11; // 砖砌中段（横向 16 宽，纵缝错开半块 → 纵向可平铺）
const P_BRICK_CAP: u8 = 12;   // 砖柱顶帽（压顶石 + 砖檐）
const P_BRICK_FOOT: u8 = 13;  // 砖砌柱脚台座 + 接地阴影
// ---- 第三批 h+1 装饰：碎石堆 / 苔藓斑 / 蘑菇（柄 + 帽两个槽）
//
// 这四类在 `visibly_blocks` 里本来就不挡路（"无立绘 ⇒ 不挡路"），所以这一轮只补画，
// 不碰任何碰撞判定。画法口径与前面 14 槽一致：1px 暗描边 + 烘进贴图的接地阴影 + 噪点。
// `Path` / `PlankFloor` **故意不在这里**（见 `draw_layer_props` 的注释）：它们是地面纹理，
// 由地表 tile 层 / 房屋整栋贴图负责，再贴一层立绘只会在已经铺好的地面上糊一块脏斑。
const P_RUBBLE: u8 = 14;      // 碎石堆（3~4 块灰石 + 接地阴影）
const P_MOSS: u8 = 15;        // 苔藓斑（贴地薄片，故意只占底部几像素）
const P_MUSH_STEM: u8 = 16;   // 蘑菇柄组（2~3 根，最长那根顶到帽底）
const P_MUSH_CAP: u8 = 17;    // 蘑菇帽组（2~3 顶小伞，帽面带高光）
// ---- 第四批：洞口地标（1 槽）
//
// 只服务"洞口在几十格外看不出来"这一条：洞口本身（`draw_holes`）近处是一块黑坑，
// 远处只剩一小撮暗点。地标是**同一张图集里的一个槽**，所以 `calls` 一格不涨
// （与其它 18 个道具同纹理、相邻绘制 → 同一次合批）。
const P_HOLE_MARK: u8 = 18;   // 洞口地标（碎石堆 + 一根竖木桩 + 顶部横木/浅色布条）
/// 洞口地标的像素尺寸（世界像素：底边贴该格地面下沿、横向居中于格心）
const HOLE_MARK_W: f32 = 26.0;
const HOLE_MARK_H: f32 = 24.0;

#[inline]
fn prop_slot_org(slot: u8) -> (i32, i32) {
    (
        (slot as i32 % PROP_COLS) * PROP_SLOT_W,
        (slot as i32 / PROP_COLS) * PROP_SLOT_H,
    )
}

/// 道具在图集里的源矩形：`w`/`h` = 道具自身像素尺寸；水平居中进 32 宽槽位、
/// 底边贴槽位底边（= 贴地枢轴，绘制时把它对齐到该格地面下沿）。
#[inline]
fn prop_src(slot: u8, w: i32, h: i32) -> Rect {
    let (ox, oy) = prop_slot_org(slot);
    Rect::new(
        (ox + (PROP_SLOT_W - w) / 2) as f32,
        (oy + PROP_SLOT_H - h) as f32,
        w as f32,
        h as f32,
    )
}

#[inline]
fn p_hash(x: i32, y: i32, s: u32) -> u32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B9)
        ^ (y as u32).wrapping_mul(0x85EB_CA6B)
        ^ s.wrapping_mul(0xC2B2_AE35);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2545_F491);
    h ^= h >> 13;
    h
}

#[inline]
fn p_rnd(x: i32, y: i32, s: u32) -> f32 {
    (p_hash(x, y, s) & 0xFFFF) as f32 / 65535.0
}

/// 实心椭圆（接地阴影 / 叶簇 / 土堆都靠它）
fn p_ellipse(c: &mut art::Canvas, cx: i32, cy: i32, rx: i32, ry: i32, col: Color) {
    for j in -ry..=ry {
        let t = 1.0 - (j as f32 / ry.max(1) as f32).powi(2);
        if t <= 0.0 {
            continue;
        }
        let hw = (rx as f32 * t.sqrt()).round() as i32;
        for i in -hw..=hw {
            if i * i * ry * ry + j * j * rx * rx <= rx * rx * ry * ry {
                c.px(cx + i, cy + j, col);
            }
        }
    }
}

/// 带 1px 暗描边 + 上部受光的实心块（碎石 / 蘑菇帽共用）：
/// 轮廓按椭圆取，边缘一圈统一走 `edge`，上半部走 `lite`、下半部走 `face` 并按格 hash 混 `face`/`edge` 噪点。
/// 这样远看是"一块有体积的石头 / 一顶伞"，近看有像素噪点，与既有 14 槽口径一致。
fn p_blob(
    c: &mut art::Canvas,
    cx: i32,
    cy: i32,
    rx: i32,
    ry: i32,
    face: Color,
    lite: Color,
    edge: Color,
    seed: u32,
) {
    for j in -ry..=ry {
        let t = 1.0 - (j as f32 / ry.max(1) as f32).powi(2);
        if t <= 0.0 {
            continue;
        }
        let hw = (rx as f32 * t.sqrt()).round() as i32;
        for i in -hw..=hw {
            if i * i * ry * ry + j * j * rx * rx > rx * rx * ry * ry {
                continue;
            }
            let r = p_rnd(cx + i, cy + j, seed);
            let on_edge = hw <= 1 || i >= hw || i <= -hw || j == -ry || j == ry;
            let col = if on_edge {
                edge
            } else if j < -(ry / 2) {
                lite // 顶面受光
            } else if r < 0.22 {
                edge // 下部噪点（凹坑）
            } else {
                face
            };
            c.px(cx + i, cy + j, col);
        }
    }
}

/// 烘焙全部景观立绘（构造期一次，绝不逐帧重建）
fn build_prop_atlas() -> Texture2D {
    let mut c = art::Canvas::new(PROP_SLOT_W * PROP_COLS, PROP_SLOT_H * PROP_ROWS);
    // 石 / 打磨石
    let st_a = Color::new(0.44, 0.45, 0.49, 1.0);
    let st_b = Color::new(0.58, 0.59, 0.63, 1.0);
    let st_e = Color::new(0.25, 0.26, 0.31, 1.0); // 暗边
    let st_l = Color::new(0.70, 0.71, 0.75, 1.0); // 受光棱
    let pl_a = Color::new(0.56, 0.55, 0.52, 1.0);
    let pl_b = Color::new(0.68, 0.67, 0.63, 1.0);
    let pl_e = Color::new(0.34, 0.33, 0.31, 1.0);
    // 墓碑
    let gr_body = Color::new(0.33, 0.35, 0.40, 1.0);
    let gr_edge = Color::new(0.17, 0.18, 0.23, 1.0);
    let gr_hi = Color::new(0.55, 0.59, 0.66, 1.0);
    // 叶 / 土
    let lf_0 = Color::new(0.13, 0.28, 0.17, 1.0);
    let lf_1 = Color::new(0.20, 0.40, 0.22, 1.0);
    let lf_2 = Color::new(0.30, 0.55, 0.28, 1.0);
    let dt_d = Color::new(0.26, 0.18, 0.12, 1.0);
    let dt_m = Color::new(0.40, 0.29, 0.19, 1.0);
    let dt_l = Color::new(0.52, 0.39, 0.25, 1.0);
    // 接地阴影（半透明烘进贴图底部）
    let shd = Color::new(0.02, 0.02, 0.04, 0.30);

    // ---- 柱脚台座 24×16（含接地阴影）
    {
        let (ox, oy) = prop_slot_org(P_COL_FOOT);
        let x0 = ox + 4; // 24 宽居中
        let bot = oy + PROP_SLOT_H;
        p_ellipse(&mut c, x0 + 12, bot - 3, 11, 4, shd);
        c.noise_fill(x0 + 3, bot - 8, 18, 8, st_a, st_b, 0x51);
        c.rect(x0 + 3, bot - 8, 18, 1, st_l);
        c.rect(x0 + 3, bot - 2, 18, 2, st_e);
        c.rect(x0 + 3, bot - 8, 2, 8, st_e);
        c.rect(x0 + 19, bot - 8, 2, 8, st_e);
        c.noise_fill(x0 + 5, bot - 16, 14, 8, st_a, st_b, 0x52);
        c.rect(x0 + 5, bot - 16, 2, 8, st_e);
        c.rect(x0 + 17, bot - 16, 2, 8, st_e);
    }

    // ---- 石柱中段 14×16（纵向可平铺：上下沿不留线）
    {
        let (ox, oy) = prop_slot_org(P_STONE_SHAFT);
        let x0 = ox + 9;
        let y0 = oy + PROP_SLOT_H - 16;
        c.noise_fill(x0, y0, 14, 16, st_a, st_b, 0x61);
        c.rect(x0, y0, 2, 16, st_e);
        c.rect(x0 + 2, y0, 1, 16, st_l);
        c.rect(x0 + 12, y0, 2, 16, st_e);
        for k in 0..3 {
            let yy = y0 + 2 + k * 5;
            c.rect(x0 + 6, yy, 1, 3, st_e);
            c.rect(x0 + 9, yy + 2, 2, 1, st_e);
        }
    }

    // ---- 石柱断头 16×16
    {
        let (ox, oy) = prop_slot_org(P_STONE_CAP);
        let x0 = ox + 8;
        let y0 = oy + PROP_SLOT_H - 16;
        c.noise_fill(x0, y0, 16, 16, st_a, st_b, 0x71);
        for i in 0..16 {
            let step = 1 + (p_rnd(x0 + i, y0, 0x72) * 4.0) as i32; // 断口高低
            c.rect(x0 + i, y0, 1, step, Color::new(0.0, 0.0, 0.0, 0.0));
            c.px(x0 + i, y0 + step, st_e); // 断口暗边
            if i % 3 == 0 {
                c.px(x0 + i, y0 + step - 1, st_l);
            }
        }
        c.rect(x0, y0 + 12, 2, 4, st_e);
        c.rect(x0 + 14, y0 + 12, 2, 4, st_e);
    }

    // ---- 打磨石柱中段 14×16（竖槽 + 灰缝）
    {
        let (ox, oy) = prop_slot_org(P_PILLAR_SHAFT);
        let x0 = ox + 9;
        let y0 = oy + PROP_SLOT_H - 16;
        c.noise_fill(x0, y0, 14, 16, pl_a, pl_b, 0x81);
        c.rect(x0, y0, 2, 16, pl_e);
        c.rect(x0 + 12, y0, 2, 16, pl_e);
        for k in 0..2 {
            c.rect(x0 + 4 + k * 4, y0, 1, 16, pl_e); // 竖槽
            c.rect(x0 + 5 + k * 4, y0, 1, 16, Color::new(0.74, 0.73, 0.69, 1.0));
        }
    }

    // ---- 柱头 16×16（檐口 + 底面投影）
    {
        let (ox, oy) = prop_slot_org(P_PILLAR_CAP);
        let x0 = ox + 8;
        let y0 = oy + PROP_SLOT_H - 16;
        c.noise_fill(x0 + 1, y0 + 5, 14, 11, pl_a, pl_b, 0x91);
        c.rect(x0 + 1, y0 + 5, 2, 11, pl_e);
        c.rect(x0 + 13, y0 + 5, 2, 11, pl_e);
        c.rect(x0, y0 + 1, 16, 3, pl_b); // 檐口
        c.rect(x0, y0 + 1, 16, 1, Color::new(0.78, 0.77, 0.72, 1.0));
        c.rect(x0, y0 + 4, 16, 1, pl_e);
        c.rect(x0 + 1, y0 + 5, 14, 1, pl_e);
    }

    // ---- 水晶簇 20×28（三根晶柱 + 底部碎石 + 接地阴影）
    {
        let (ox, oy) = prop_slot_org(P_CRYSTAL);
        let x0 = ox + 6;
        let bot = oy + PROP_SLOT_H;
        let y0 = bot - 28;
        p_ellipse(&mut c, x0 + 10, bot - 3, 8, 3, shd);
        c.noise_fill(x0 + 3, bot - 8, 14, 6, st_a, st_b, 0xA1);
        c.rect(x0 + 3, bot - 3, 14, 1, st_e);
        let base = bot - 6;
        for &(bx, hw, tx, ty) in [
            (x0 + 5i32, 2i32, x0 + 4i32, y0 + 11i32),
            (x0 + 10, 3, x0 + 11, y0),
            (x0 + 15, 2, x0 + 16, y0 + 14),
        ]
        .iter()
        {
            for y in ty..=base {
                let t = (y - ty) as f32 / (base - ty).max(1) as f32;
                let w = ((hw as f32) * (0.18 + 0.82 * t)).round() as i32;
                let cx = (tx as f32 + (bx - tx) as f32 * t).round() as i32;
                for i in -w..=w {
                    let rel = if w > 0 { i as f32 / w as f32 } else { 0.0 };
                    let col = if rel < -0.30 {
                        Color::new(0.76, 0.97, 1.0, 1.0) // 受光棱
                    } else if rel < 0.36 {
                        Color::new(0.42, 0.83, 0.92, 1.0) // 晶面
                    } else {
                        Color::new(0.18, 0.48, 0.66, 1.0) // 背光
                    };
                    c.px(cx + i, y, col);
                }
            }
            c.px(tx, ty, Color::new(0.95, 1.0, 1.0, 1.0)); // 尖端亮点
            c.px(tx, ty + 1, Color::new(0.80, 0.98, 1.0, 1.0));
        }
    }

    // ---- 墓碑 18×34（圆顶碑身 + 台座 + 铭文 + 接地阴影）
    {
        let (ox, oy) = prop_slot_org(P_GRAVE_TALL);
        let x0 = ox + 7;
        let bot = oy + PROP_SLOT_H;
        let y0 = bot - 34;
        p_ellipse(&mut c, x0 + 9, bot - 3, 8, 3, shd);
        c.noise_fill(x0 + 1, bot - 9, 16, 7, st_a, st_b, 0xB1);
        c.rect(x0 + 1, bot - 9, 16, 1, st_l);
        c.rect(x0 + 1, bot - 3, 16, 1, st_e);
        let top = y0 + 1;
        for y in top..(bot - 9) {
            let ins = (5 - (y - top)).max(0);
            let (xa, xb) = (x0 + 3 + ins, x0 + 15 - ins);
            for x in xa..xb {
                let col = if x == xa || x == xb - 1 { gr_edge } else { gr_body };
                c.px(x, y, col);
            }
        }
        // 铭文：十字 + 两道刻线
        c.rect(x0 + 8, top + 7, 2, 1, gr_hi);
        c.rect(x0 + 7, top + 8, 4, 1, gr_hi);
        c.rect(x0 + 6, top + 13, 6, 1, Color::new(0.46, 0.49, 0.55, 1.0));
        c.rect(x0 + 6, top + 15, 4, 1, Color::new(0.46, 0.49, 0.55, 1.0));
        // 顶部受光
        c.rect(x0 + 8, top, 4, 1, Color::new(0.60, 0.64, 0.70, 1.0));
    }

    // ---- 短石碑 16×20
    {
        let (ox, oy) = prop_slot_org(P_GRAVE_SHORT);
        let x0 = ox + 8;
        let bot = oy + PROP_SLOT_H;
        let y0 = bot - 20;
        p_ellipse(&mut c, x0 + 8, bot - 3, 7, 3, shd);
        c.noise_fill(x0 + 1, bot - 6, 14, 5, st_a, st_b, 0xC1);
        c.rect(x0 + 1, bot - 6, 14, 1, st_l);
        c.rect(x0 + 1, bot - 2, 14, 1, st_e);
        let top = y0 + 1;
        for y in top..(bot - 6) {
            let ins = (4 - (y - top)).max(0);
            let (xa, xb) = (x0 + 2 + ins, x0 + 14 - ins);
            for x in xa..xb {
                let col = if x == xa || x == xb - 1 { gr_edge } else { gr_body };
                c.px(x, y, col);
            }
        }
        c.rect(x0 + 5, top + 5, 6, 1, gr_hi);
        c.rect(x0 + 5, top + 7, 4, 1, Color::new(0.46, 0.49, 0.55, 1.0));
    }

    // ---- 树冠叶簇 32×20 ×2 变体：横向铺满整格（相邻格连成一片树冠，不是一颗颗孤立的球）
    for (slot, seed) in [(P_LEAF_A, 0xD1u32), (P_LEAF_B, 0xD2u32)] {
        let (ox, oy) = prop_slot_org(slot);
        let x0 = ox; // 32 宽 = 整格
        let bot = oy + PROP_SLOT_H;
        let y0 = bot - 26;
        let off = if slot == P_LEAF_B { 2 } else { 0 };
        // 主体铺满一格（rx=16 顶满左右边界），上下各留 2px 抖动空间 → 轮廓自然衔接
        p_ellipse(&mut c, x0 + 16, y0 + 16, 16, 10, lf_0);
        p_ellipse(&mut c, x0 + 16, y0 + 12, 15, 9, lf_1);
        p_ellipse(&mut c, x0 + 11 + off, y0 + 8, 9, 7, lf_2);
        p_ellipse(&mut c, x0 + 24 - off, y0 + 9, 7, 6, lf_1);
        // 上沿锯齿（只削 0~2px，既保留轮廓起伏又不留缝）：上下相邻的叶簇能连成一片
        for i in 0..32 {
            let top = (p_rnd(i, slot as i32, seed) * 2.5) as i32;
            if top > 0 {
                c.rect(x0 + i, y0, 1, top, Color::new(0.0, 0.0, 0.0, 0.0));
            }
        }
        for k in 0..22 {
            let x = x0 + (p_rnd(k, slot as i32 + 3, seed) * 31.0) as i32;
            let y = y0 + 4 + (p_rnd(k, slot as i32 + 11, seed) * 18.0) as i32;
            c.px(x, y, if k % 4 == 0 { lf_2 } else { lf_0 });
        }
        c.rect(x0 + 9 + off, y0 + 7, 5, 1, Color::new(0.40, 0.66, 0.34, 1.0));
        // 叶簇下沿压暗（树冠底面暗部：树冠吊在空中，不落地，所以不画地面投影）
        c.rect(x0 + 1, y0 + 22, 30, 1, Color::new(0.09, 0.19, 0.12, 0.45));
        c.rect(x0 + 3, y0 + 23, 26, 2, Color::new(0.09, 0.19, 0.12, 0.28));
    }

    // ---- StoneBrick 砖砌柱族：柱脚台座 / 中段 / 顶帽（砖缝错缝砌筑 + 亮灰缝）
    //
    // 与 `Stone`（灰噪点+竖裂）、`Pillar`（打磨竖槽）刻意拉开：砖族的识别特征是
    // **横向砖缝 + 每层错开半块的竖缝 + 偏暖的浅灰砖面**，远看是"砌起来的墙"。
    // 中段 16 宽（比石柱的 14 宽半像素级更宽一点），纵缝按层错开 → 纵向平铺不出现"柱眼"。
    {
        let bk_a = Color::new(0.47, 0.455, 0.435, 1.0); // 砖面
        let bk_b = Color::new(0.565, 0.545, 0.515, 1.0); // 受光砖面
        let bk_m = Color::new(0.705, 0.695, 0.665, 1.0); // 灰缝（亮）
        let bk_e = Color::new(0.225, 0.225, 0.245, 1.0); // 暗边 / 缝底

        // -- 中段 16×16：4 层砖，每层 4px（1px 灰缝 + 3px 砖面），奇偶层竖缝错开 4px
        {
            let (ox, oy) = prop_slot_org(P_BRICK_SHAFT);
            let x0 = ox;
            let y0 = oy + PROP_SLOT_H - 16;
            c.noise_fill(x0, y0, 16, 16, bk_a, bk_b, 0xF1);
            for row in 0..4 {
                let yy = y0 + row * 4;
                c.rect(x0, yy, 16, 1, bk_m); // 横向灰缝（落在 y%4==0 → 上下瓦片接缝连续）
                c.rect(x0, yy + 1, 16, 1, bk_b); // 灰缝下的受光棱
                let off = if row % 2 == 0 { 0 } else { 4 };
                for k in 0..2 {
                    let xx = x0 + (off + k * 8) % 16;
                    c.rect(xx, yy + 1, 1, 3, bk_m); // 竖缝（半块错缝）
                }
            }
            c.rect(x0, y0, 1, 16, bk_e); // 两侧暗边
            c.rect(x0 + 15, y0, 1, 16, bk_e);
            c.rect(x0 + 1, y0, 1, 16, Color::new(0.60, 0.585, 0.555, 1.0)); // 左缘受光
        }

        // -- 顶帽 16×16：压顶石（2px 亮顶 + 檐下阴影）+ 下方 3 层砖
        {
            let (ox, oy) = prop_slot_org(P_BRICK_CAP);
            let x0 = ox;
            let y0 = oy + PROP_SLOT_H - 16;
            c.noise_fill(x0 + 1, y0 + 4, 14, 11, bk_a, bk_b, 0xF2);
            for row in 0..3 {
                let yy = y0 + 4 + row * 4;
                c.rect(x0 + 1, yy, 14, 1, bk_m);
                let off = if row % 2 == 0 { 4 } else { 0 };
                for k in 0..2 {
                    let xx = x0 + 1 + (off + k * 6) % 14;
                    c.rect(xx, yy + 1, 1, 3, bk_m);
                }
            }
            c.rect(x0 + 1, y0 + 4, 1, 11, bk_e);
            c.rect(x0 + 14, y0 + 4, 1, 11, bk_e);
            // 压顶石：比砖体宽 1px 的檐口，顶面受光、底面投影
            c.rect(x0, y0 + 1, 16, 2, Color::new(0.66, 0.645, 0.615, 1.0));
            c.rect(x0, y0 + 1, 16, 1, Color::new(0.755, 0.745, 0.715, 1.0));
            c.rect(x0, y0 + 3, 16, 1, bk_e);
            c.rect(x0 + 1, y0 + 4, 14, 1, Color::new(0.18, 0.18, 0.20, 1.0));
        }

        // -- 柱脚台座 24×16：砌块窄上宽下的台座 + 接地阴影
        {
            let (ox, oy) = prop_slot_org(P_BRICK_FOOT);
            let x0 = ox + 4; // 24 宽居中
            let bot = oy + PROP_SLOT_H;
            p_ellipse(&mut c, x0 + 12, bot - 3, 11, 4, shd);
            c.noise_fill(x0 + 3, bot - 8, 18, 8, bk_a, bk_b, 0xF3); // 台座下段
            c.rect(x0 + 3, bot - 8, 18, 1, bk_m);
            c.rect(x0 + 3, bot - 7, 18, 1, bk_b);
            c.rect(x0 + 3, bot - 2, 18, 2, bk_e);
            c.rect(x0 + 3, bot - 8, 2, 8, bk_e);
            c.rect(x0 + 19, bot - 8, 2, 8, bk_e);
            c.noise_fill(x0 + 5, bot - 16, 14, 8, bk_a, bk_b, 0xF4); // 台座上段（内缩）
            c.rect(x0 + 5, bot - 16, 14, 1, Color::new(0.66, 0.645, 0.615, 1.0));
            for k in 0..2 {
                let xx = x0 + 5 + 4 + k * 6;
                c.rect(xx, bot - 16, 1, 8, bk_m); // 上段竖缝
            }
            c.rect(x0 + 5, bot - 16, 2, 8, bk_e);
            c.rect(x0 + 17, bot - 16, 2, 8, bk_e);
        }
    }

    // ---- 野外土堆 22×14（扇形 + 干壳顶面 + 接地阴影）
    {
        let (ox, oy) = prop_slot_org(P_DIRT);
        let x0 = ox + 5;
        let bot = oy + PROP_SLOT_H;
        let cy = bot - 5;
        p_ellipse(&mut c, x0 + 11, bot - 3, 10, 3, shd);
        for j in -8..=1 {
            let t = 1.0 - (j as f32 / 8.0).powi(2);
            if t <= 0.0 {
                continue;
            }
            let hw = (10.0 * t.sqrt()).round() as i32;
            for i in -hw..=hw {
                let r = p_rnd(x0 + 11 + i, cy + j, 0xE1);
                let col = if j < -5 {
                    dt_l // 顶面受光（干燥的壳）
                } else if r < 0.32 {
                    dt_d
                } else {
                    dt_m
                };
                c.px(x0 + 11 + i, cy + j, col);
            }
        }
        c.rect(x0 + 8, cy - 7, 6, 1, dt_l);
        c.px(x0 + 6, cy - 2, Color::new(0.58, 0.55, 0.50, 1.0)); // 两颗小石子
        c.px(x0 + 15, cy - 1, Color::new(0.58, 0.55, 0.50, 1.0));
    }

    // ---- 碎石堆 24×16（3~4 块灰石叠成一堆 + 接地阴影）
    //
    // 世界里 `Rubble` 是"断头石 / 塌下来的碎石"，不是柱子：所以这里画**一堆**，
    // 后排两块小的先画（被前排压住一部分），前排两块大的后画，每块都带 1px 暗描边与受光顶面。
    {
        let (ox, oy) = prop_slot_org(P_RUBBLE);
        let x0 = ox + 4;
        let bot = oy + PROP_SLOT_H;
        p_ellipse(&mut c, x0 + 12, bot - 3, 11, 3, shd);
        // 后排（先画，位置偏高偏后）
        p_blob(&mut c, x0 + 8, bot - 11, 5, 3, st_a, st_b, st_e, 0x1101);
        p_blob(&mut c, x0 + 17, bot - 10, 4, 3, st_a, st_b, st_e, 0x1102);
        // 前排（大块，压住后排下沿）
        p_blob(&mut c, x0 + 7, bot - 6, 7, 5, st_a, st_b, st_e, 0x1103);
        p_blob(&mut c, x0 + 17, bot - 5, 6, 4, st_a, st_b, st_e, 0x1104);
        // 两块碎屑 + 前排接地压暗（阴影已烘在底边，这里只补一条接触线）
        c.px(x0 + 12, bot - 2, st_e);
        c.px(x0 + 21, bot - 2, st_e);
        c.rect(x0 + 4, bot - 1, 15, 1, Color::new(0.18, 0.19, 0.22, 0.35));
    }

    // ---- 苔藓斑 28×10（贴地薄片：**故意画矮**，只有底部 ~8px，看起来是平面上的斑）
    {
        let ms_d = Color::new(0.07, 0.16, 0.09, 1.0); // 暗边
        let ms_m = Color::new(0.13, 0.29, 0.15, 1.0); // 主体
        let ms_l = Color::new(0.23, 0.44, 0.21, 1.0); // 受光绒粒
        let (ox, oy) = prop_slot_org(P_MOSS);
        let x0 = ox + 2;
        let bot = oy + PROP_SLOT_H;
        // 外圈暗边 → 主体 → 内圈亮绒（三层同心扁椭圆，纵向压到 ry=3，绝不像立起来的球）
        p_ellipse(&mut c, x0 + 14, bot - 3, 13, 4, ms_d);
        p_ellipse(&mut c, x0 + 14, bot - 3, 12, 3, ms_m);
        p_ellipse(&mut c, x0 + 11, bot - 4, 7, 2, ms_l);
        // 上沿随机削 1~2px（斑块轮廓不齐，不像贴图圆片）
        for i in 0..28 {
            let cut = (p_rnd(i, P_MOSS as i32, 0x1201) * 2.0) as i32;
            if cut > 0 {
                c.rect(x0 + i, bot - 8, 1, cut, Color::new(0.0, 0.0, 0.0, 0.0));
            }
        }
        // 绒粒噪点：几颗亮绿 + 几颗近黑，让斑点有"毛绒"感
        for k in 0..16 {
            let x = x0 + 2 + (p_rnd(k, 7, 0x1202) * 25.0) as i32;
            let y = bot - 6 + (p_rnd(k, 9, 0x1203) * 3.0) as i32;
            c.px(x, y, if k % 3 == 0 { ms_l } else { ms_d });
        }
    }

    // ---- 蘑菇：柄 24×10 + 帽 24×12（两槽共用同一套水平位置 → 画出来必然对齐）
    //
    // 世界侧两种写法都要能看：`mushrooms()` 是 stem@h+1 + cap@h+2，`MICRO_RING` 把
    // cap/stem 写反了（cap@h+1 + stem@h+2）。所以绘制侧不看"谁在哪一格"，只按"这一列有蘑菇 ⭢
    // 在 h+1 那格的地面画一整株"，柄贴地、帽压柄顶，两种写法观感一致。
    // 柄三根高 7 / 10 / 6 px，帽底落在 gbot-7 → 最长那根顶进帽 3px，另两根刚好接上帽底。
    {
        let sm_d = Color::new(0.58, 0.54, 0.47, 1.0); // 柄暗侧 / 描边
        let sm_m = Color::new(0.80, 0.77, 0.70, 1.0);
        let sm_l = Color::new(0.93, 0.91, 0.86, 1.0); // 柄受光
        let mc_d = Color::new(0.36, 0.10, 0.10, 1.0); // 帽描边 / 帽底
        let mc_m = Color::new(0.70, 0.27, 0.23, 1.0); // 帽面
        let mc_l = Color::new(0.90, 0.55, 0.44, 1.0); // 帽面高光
        // -- 柄组：三根，位置 x = 5 / 12 / 19（与帽组同 x）
        {
            let (ox, oy) = prop_slot_org(P_MUSH_STEM);
            let x0 = ox + 4;
            let bot = oy + PROP_SLOT_H;
            p_ellipse(&mut c, x0 + 12, bot - 2, 10, 2, shd);
            for &(sx, sw, sh) in [(5i32, 2i32, 7i32), (12, 3, 10), (19, 2, 6)].iter() {
                let x = x0 + sx;
                c.rect(x, bot - sh, sw, sh, sm_m);
                c.rect(x, bot - sh, 1, sh, sm_l); // 左缘受光
                c.rect(x + sw - 1, bot - sh, 1, sh, sm_d); // 右缘暗边
                c.rect(x - 1, bot - sh - 1, sw + 2, 1, sm_d); // 柄顶暗边（被帽压住一半）
                c.px(x + sw / 2, bot - 1, sm_d); // 菌柄根部压暗
            }
        }
        // -- 帽组：三顶小伞，帽底平（贴一条 mc_d）、帽面 domed、左上高光 + 白点
        {
            let (ox, oy) = prop_slot_org(P_MUSH_CAP);
            let x0 = ox + 4;
            let bot = oy + PROP_SLOT_H;
            for &(sx, rx, ry) in [(5i32, 4i32, 4i32), (12, 5, 5), (19, 4, 3)].iter() {
                let cx = x0 + sx;
                let cy = bot - 1 - ry; // 帽底贴 sprite 底边
                p_blob(&mut c, cx, cy, rx, ry, mc_m, mc_l, mc_d, 0x1301 + sx as u32);
                // 帽底压平 + 帽檐下沿暗线（伞盖的"裙边"）
                for i in -rx..=rx {
                    c.px(cx + i, cy + ry - 1, mc_d);
                }
                c.rect(cx - rx + 1, cy + ry, rx * 2 - 1, 1, mc_d);
                // 高光与白点（帽面左上受光，第二顶点一颗反光）
                c.px(cx - 2, cy - 1, Color::new(1.0, 0.86, 0.78, 1.0));
                c.px(cx - 1, cy - 1, Color::new(1.0, 0.80, 0.72, 1.0));
                c.px(cx + 2, cy, Color::new(0.98, 0.95, 0.92, 1.0));
            }
        }
    }

    // ---- 洞口地标 26×24：一堆碎石 + 一根插着的木桩（顶部一小截浅色布条 + 横木）
    //
    // 为什么要这个形状（远看可辨 / 近看不挡视线）：
    //   · **轮廓**：竖桩 + 顶部横木 = 一个"T"字头，下压一堆碎石。T 字头与树冠的圆团、
    //     石柱的直筒、墓碑的圆顶都不一样，几十格外扫一眼就能从草地/土路上摘出来。
    //   · **对比**：桩面压暗（0.34→0.19 的背光面），布条近白 (0.95,0.92,0.80) —— 是整张
    //     道具图集里最亮的一小块。光照图对环境是**乘法**（`light_pass` 的 ambient），
    //     亮暗比原样保留，所以 `daylight≈0.2` 的夜里这块亮面仍是画面里最跳的一点，
    //     不靠光圈/自发光。
    //   · **碎石**：直接复用 `P_RUBBLE` 的口径（`p_blob` 的 1px 暗描边 + 受光顶面 + 噪点），
    //     只是缩小一圈压在桩脚，读作"这洞口有人动过石头"。
    //   · **占地**：26×24 世界像素（0.8×0.75 格），站在洞口**外沿**那块实地格上
    //     （见 `hole_mark_cell`），底边贴该格地面下沿、横向居中于格心 → 画在洞的旁边，
    //     不盖住洞口那块黑坑。
    {
        let (ox, oy) = prop_slot_org(P_HOLE_MARK);
        let x0 = ox + 3; // = `prop_src` 对 26 宽居中后的左边界：底边贴地、水平居中
        let bot = oy + PROP_SLOT_H;
        let wd_d = Color::new(0.19, 0.13, 0.08, 1.0); // 木桩暗边 / 背光面
        let wd_m = Color::new(0.34, 0.23, 0.14, 1.0); // 木桩面
        let wd_l = Color::new(0.48, 0.34, 0.21, 1.0); // 受光棱
        let wd_t = Color::new(0.60, 0.46, 0.29, 1.0); // 桩顶/横木顶面（端面受光）
        let fl_p = Color::new(0.95, 0.92, 0.80, 1.0); // 布条面（夜里最亮）
        let fl_e = Color::new(0.70, 0.56, 0.28, 1.0); // 布条暗边
        // ① 接地阴影（烘进贴图，随图集一次采样 → 不涨 calls）
        p_ellipse(&mut c, x0 + 13, bot - 2, 12, 3, shd);
        // ② 碎石堆：与 `P_RUBBLE` 同一套画法（后排放小、前排放大压住后排下沿）
        //   前排比单块石头更宽一点：地标常落在洞口外沿的**石砖地**上，碎石要和灰色地面
        //   分得开才看得见 —— 靠 `p_blob` 自带的一圈暗描边（st_e）来切轮廓。
        p_blob(&mut c, x0 + 7, bot - 10, 5, 3, st_a, st_b, st_e, 0x1401);
        p_blob(&mut c, x0 + 19, bot - 10, 4, 3, st_a, st_b, st_e, 0x1402);
        p_blob(&mut c, x0 + 5, bot - 5, 7, 5, st_a, st_b, st_e, 0x1403);
        p_blob(&mut c, x0 + 19, bot - 4, 6, 4, st_a, st_b, st_e, 0x1404);
        c.px(x0 + 11, bot - 2, st_e);
        c.px(x0 + 22, bot - 2, st_e);
        c.rect(x0 + 4, bot - 1, 17, 1, Color::new(0.18, 0.19, 0.22, 0.35));
        // ③ 一根竖木桩 8×18：左二列受光、右二列背光（与其它道具同一套左上打光）
        c.rect(x0 + 9, bot - 20, 8, 18, wd_m);
        c.rect(x0 + 9, bot - 20, 8, 1, wd_t); // 桩顶端面
        c.rect(x0 + 9, bot - 20, 2, 18, wd_l);
        c.rect(x0 + 15, bot - 20, 2, 18, wd_d);
        c.px(x0 + 16, bot - 20, wd_d);
        // 木纹（稀疏暗刻，远看是一根"有质感的木头"而不是一根色条）
        for k in (0..18).step_by(5) {
            c.px(x0 + 12, bot - 5 - k, wd_d);
            c.px(x0 + 14, bot - 7 - k, wd_d);
        }
        // ④ 顶部横木（12×2，比桩宽 → "T" 字头轮廓，远看的第二道识别特征）
        c.rect(x0 + 7, bot - 23, 12, 2, wd_t);
        c.rect(x0 + 7, bot - 21, 12, 1, wd_d);
        c.px(x0 + 7, bot - 23, wd_d);
        c.px(x0 + 18, bot - 23, wd_d);
        // ⑤ 浅色布条：从横木右端垂下来 4×8，近白 + 暖色暗边（夜里最亮的一点，
        //   也是"几十格外一眼认出这里有个标记"的那块亮斑）
        c.rect(x0 + 16, bot - 22, 4, 9, fl_e);
        c.rect(x0 + 16, bot - 21, 3, 8, fl_p);
        c.rect(x0 + 16, bot - 21, 1, 1, Color::new(1.0, 0.99, 0.92, 1.0)); // 布条高光
        c.px(x0 + 18, bot - 14, fl_e);
        c.px(x0 + 15, bot - 13, fl_e); // 布条被风掀起的一角
    }

    c.tex()
}

impl Art {
    /// 每帧刷新：探针测到的 RT 缩放 + `scene_scale` 覆盖值（1.0 = 用探针）
    #[inline]
    fn refresh_scale(&self) {
        refresh_scene_scale();
        set_art_scene_scale(self.scene_scale);
    }

    pub fn new() -> Self {
        Self::new_with_look(&art::CharLook::default())
    }

    pub fn new_with_look(look: &art::CharLook) -> Self {
        // 说明：这里原本还构造了 grass(4) / sand(3) / water(2) 三组贴图，
        // 但地表渲染早已统一走 `atlas`（`tile_src` 读的是 `a.grass/sand/water`），
        // 于是这 9 张纹理**构造完没人读**。2026-12-14 代码体检删掉，省 9 次纹理上传。

        let mut player = Vec::new();
        for dir in 0..4u8 {
            for frame in 0..2u8 {
                player.push(art::player_sprite_look(dir, frame, look).tex());
            }
        }
        let mut monsters = Vec::new();
        let kinds: [(Color, u8, i32); 5] = [
            (MonsterKind::Slime.color(), 0, 32),
            (MonsterKind::Wolf.color(), 1, 36),
            (MonsterKind::Bat.color(), 2, 32),
            (MonsterKind::Golem.color(), 3, 40),
            (MonsterKind::Shaman.color(), 4, 36),
        ];
        for (col, id, size) in kinds.iter() {
            for frame in 0..2u8 {
                monsters.push(art::monster_sprite(*col, *id, frame, *size).tex());
            }
        }

        // 高清精灵：只在构造时生成一次并上传 GPU（Canvas::tex() 会重新上传，逐帧重建实测 0.73ms/帧）
        // 玩家 8 张（dir*2+frame），怪物 7 种 × 2 帧 = 14 张（kind 编号同 art::hd::monster_sprite）
        let mut player_hd = Vec::new();
        let mut monsters_hd = Vec::new();
        if art::hd::available() {
            for dir in 0..4u8 {
                for frame in 0..2u8 {
                    player_hd.push(art::hd::player_sprite_look(dir, frame, look).tex());
                }
            }
            for id in 0..7u8 {
                let size = art::hd::monster_size(id);
                let col = Self::monster_hd_color(id);
                for frame in 0..2u8 {
                    monsters_hd.push(art::hd::monster_sprite(col, id, frame, size).tex());
                }
            }
        }

        Self {
            quality: 1.0,
            atlas: art::Atlas::build(),
            tree: art::tree_sprite(111).tex(),
            tree_pine: art::tree_pine().tex(),
            tree_birch: art::tree_birch().tex(),
            tree_pine_hd: (0..2).map(|v| art::hd::tree_pine(v, 700 + v as u32).tex()).collect(),
            tree_birch_hd: (0..2).map(|v| art::hd::tree_birch(v, 710 + v as u32).tex()).collect(),
            chest_open_fx: art::chest_sprite_fx(true, 1).tex(),
            portal_c: art::portal_sprite(2).tex(),
            lamp: art::lamp_sprite().tex(),
            window_tile: art::window_tile().tex(),
            door_tile: art::door_tile().tex(),
            grass_cluster: art::grass_cluster().tex(),
            rubble_pile: art::rubble_pile(301).tex(),
            barrel: art::barrel().tex(),
            water_jar: art::water_jar().tex(),
            clothesline_l32: art::clothesline(31).tex(),
            // HD 装饰件：构造期一次性烘焙，绝不每帧重建
            barrel_hd: art::hd::barrel().tex(),
            jar_hd: art::hd::water_jar().tex(),
            crate_hd: art::hd::crate_box().tex(),
            clothesline_hd: (0..3u8).map(|f| art::hd::clothesline_frame(f).tex()).collect(),
            haystack_hd: art::hd::haystack().tex(),
            lamp_hd: art::hd::lamp_post().tex(),
            flower_bush: art::flower_bush().tex(),
            mushroom_patch: art::mushroom_patch().tex(),
            chest_closed: art::chest_sprite(false).tex(),
            chest_open: art::chest_sprite(true).tex(),
            chest_closed_hd: art::hd::chest(false, 0).tex(),
            chest_open_hd: (0..3).map(|f| art::hd::chest(true, f as u8).tex()).collect(),
            portal_a: art::portal_sprite(0).tex(),
            portal_b: art::portal_sprite(1).tex(),
            portal_hd: (0..3u8).map(|f| art::hd::portal(f).tex()).collect(),
            // HD 投射物：4 kind × 2 frame = 8 张，构造期一次性烘焙（绝不每帧重建）
            proj_hd: (0..4u8)
                .flat_map(|k| (0..2u8).map(move |f| (k, f)))
                .map(|(k, f)| art::hd::projectile(k, f).tex())
                .collect(),
            // HD 武器：6 kind × 2 frame = 12 张，构造期一次性烘焙（绝不每帧重建）
            weapon_hd: (0..6u8)
                .flat_map(|k| (0..2u8).map(move |f| (k, f)))
                .map(|(k, f)| art::hd::weapon(k, f).tex())
                .collect(),
            // HD 挥击弧：3 kind × 3 frame = 9 张，构造期一次性烘焙（绝不每帧重建）
            slash_hd: (0..3u8)
                .flat_map(|k| (0..3u8).map(move |f| (k, f)))
                .map(|(k, f)| art::hd::slash_arc(f, k).tex())
                .collect(),
            roof_tiles: vec![
                art::roof_tile(art::ROOF_RED, 201).tex(),
                art::roof_tile(art::ROOF_GREY, 202).tex(),
                art::roof_tile(art::ROOF_BROWN, 203).tex(),
            ],
            house_wall_hd: art::hd::house_wall(611).tex(),
            house_roof_hd: vec![
                art::hd::house_roof(0, 621).tex(),
                art::hd::house_roof(1, 622).tex(),
                art::hd::house_roof(2, 623).tex(),
            ],
            house_window_hd: art::hd::house_window(false).tex(),
            house_window_lit_hd: art::hd::house_window(true).tex(),
            house_door_hd: art::hd::house_door().tex(),
            player,
            monsters,
            player_hd,
            monsters_hd,
            hd_atlas: art::hd::tile_atlas().clone(),
            // 只在真走高清档时生成溢出图集；XSJ_NO_HD=1 / XSJ_NO_EXTRA=1 → None，第二趟彻底不存在
            hd_extra_atlas: if art::hd::available() && !NO_EXTRA.with(|v| *v) {
                Some(art::hd::tile_atlas_extra().clone())
            } else {
                None
            },
            use_hd: art::hd::available(),
            daylight: 1.0,
            scene_scale: 1.0,
            far_tiles: std::cell::Cell::new(0),
            chunk_meshes: std::cell::RefCell::new(std::collections::HashMap::new()),
            mesh_tick: std::cell::Cell::new(0),
            ground_mat: make_ground_mat(),
            ground_mat_x: make_ground_mat(),
            mesh_cache: !MESH_CACHE_OFF.with(|v| *v),
            ground_stats: std::cell::Cell::new((0, 0, 0, 0.0)),
            house_buf: std::cell::RefCell::new(Vec::with_capacity(64)),
            entity_buf: std::cell::RefCell::new(Vec::with_capacity(256)),
            roof_mask: std::cell::RefCell::new(Vec::new()),
            prop_atlas: build_prop_atlas(),
            prop_stats: std::cell::Cell::new((0, 0, 0.0, [0; 10])),
        }
    }

    /// 地表 tile → 图集里的源矩形（同纹理会自动合批，手机帧率关键）
    fn tile_src(&self, b: Block, tx: i32, tz: i32) -> Option<Rect> {
        let a = &self.atlas;
        let h = (tx.wrapping_mul(31) ^ tz.wrapping_mul(17)).unsigned_abs() as usize;
        Some(match b {
            Block::Grass | Block::Moss | Block::Flower | Block::FlowerWhite | Block::FlowerPink => {
                a.grass[h % a.grass.len()]
            }
            Block::GrassDark => a.grass[h % a.grass.len()],
            Block::Sand => a.sand[h % a.sand.len()],
            Block::Water => a.water[h % a.water.len()],
            Block::Snow => a.snow,
            Block::Stone | Block::Rubble | Block::Pillar | Block::StoneBrick | Block::Grave | Block::Glow | Block::Crystal => a.stone,
            Block::Path | Block::PlankFloor => a.path,
            Block::Dirt | Block::Stump | Block::MushroomStem | Block::Mud => a.dirt,
            Block::Wood | Block::Beam | Block::Fence | Block::Plank => a.path,
            Block::Roof | Block::RoofGrey | Block::RoofBrown => a.path,
            Block::Leaf | Block::MushroomCap | Block::Pumpkin => a.grass[0],
            Block::Air => return None,
        })
    }

    /// 高清图集的地表映射：与 32 版 `tile_src` 同语义，只是换成 64×64 的 hd 图层。
    /// 返回 (Kind, variant)，variant 取格坐标哈希保证同一格花纹稳定。
    /// 取模上限 = `Kind::variants()`（不在代码里写死数字）：Grass/Sand 6、Mud 4，
    /// 超出的变体由 `hd_tile_src()` 分流到溢出图集。
    fn tile_kind_hd(b: Block, tx: i32, tz: i32) -> Option<(art::hd::Kind, u8)> {
        use art::hd::Kind;
        let h = (tx.wrapping_mul(31) ^ tz.wrapping_mul(17)).unsigned_abs() as usize;
        // `XSJ_NO_EXTRA=1` → 上限压回主图集容量，等价于"仅主图集"档（fps A/B 用）
        let m = |k: Kind| -> usize {
            if NO_EXTRA.with(|v| *v) { k.atlas_variants() as usize } else { k.variants() as usize }
        };
        Some(match b {
            Block::Grass | Block::Flower | Block::FlowerWhite | Block::FlowerPink => {
                (Kind::Grass, (h % m(Kind::Grass)) as u8)
            }
            Block::GrassDark | Block::Leaf | Block::MushroomCap | Block::Pumpkin => {
                (Kind::GrassDark, (h % m(Kind::GrassDark)) as u8)
            }
            Block::Moss => (Kind::GrassDark, (h % m(Kind::GrassDark)) as u8),
            Block::Sand => (Kind::Sand, (h % m(Kind::Sand)) as u8),
            Block::Water => (Kind::Water, (h % m(Kind::Water)) as u8),
            Block::Snow => (Kind::Snow, (h % m(Kind::Snow)) as u8),
            Block::Stone
            | Block::Rubble
            | Block::Pillar
            | Block::StoneBrick
            | Block::Grave
            | Block::Glow
            | Block::Crystal => (Kind::Stone, (h % m(Kind::Stone)) as u8),
            Block::Path | Block::PlankFloor | Block::Wood | Block::Beam | Block::Fence | Block::Plank => {
                (Kind::Path, (h % m(Kind::Path)) as u8)
            }
            Block::Dirt | Block::Stump | Block::MushroomStem => (Kind::Dirt, (h % m(Kind::Dirt)) as u8),
            Block::Mud => (Kind::Mud, (h % m(Kind::Mud)) as u8),
            Block::Roof | Block::RoofGrey | Block::RoofBrown => (Kind::Stone, (h % m(Kind::Stone)) as u8),
            Block::Air => return None,
        })
    }

    /// 取源矩形 + 该变体落在哪张图集：`false` = 主图集(hd_atlas)，`true` = 溢出图集(extra)。
    /// 语义与 `art::hd::tile_ref()` 一致，只是把"哪张图"抽成一个 bool，好让绘制分两趟。
    #[inline]
    fn hd_tile_src(kind: art::hd::Kind, v: u8) -> (Rect, bool) {
        if v < kind.atlas_variants() {
            (art::hd::slot_rect(kind.slot_base() + v), false)
        } else {
            let slot = art::hd::OVERFLOW
                .iter()
                .position(|(k, ov)| *k == kind && *ov == v)
                .unwrap_or(0) as u8;
            (art::hd::slot_rect(slot), true)
        }
    }

    /// 是否处于「高清精灵」路径：开关打开、素材可用、且构造期确实生成了 HD 贴图
    #[inline]
    fn hd_sprites(&self) -> bool {
        self.use_hd && art::hd::available() && !self.player_hd.is_empty() && !self.monsters_hd.is_empty()
    }

    /// 枚举 → `art::hd::monster_sprite` 的 kind 编号
    /// （0 史莱姆 1 狼 2 蝙蝠 3 石傀儡 4 骷髅法师 5 爆裂虫 6 BOSS，与公共签名一致）
    fn monster_kind_u8(kind: MonsterKind) -> u8 {
        match kind {
            MonsterKind::Slime => 0,
            MonsterKind::Wolf => 1,
            MonsterKind::Bat => 2,
            MonsterKind::Golem => 3,
            MonsterKind::Shaman => 4,
            MonsterKind::Bomber => 5,
            MonsterKind::Boss => 6,
        }
    }

    /// HD 怪物配色：沿用旧版 `MonsterKind::color()`，保证两种画质下同一怪同色系
    fn monster_hd_color(id: u8) -> Color {
        match id {
            1 => MonsterKind::Wolf.color(),
            2 => MonsterKind::Bat.color(),
            3 => MonsterKind::Golem.color(),
            4 => MonsterKind::Shaman.color(),
            5 => MonsterKind::Bomber.color(),
            6 => MonsterKind::Boss.color(),
            _ => MonsterKind::Slime.color(),
        }
    }

    /// 旧 32 版 sprite 索引：Bomber 复用骷髅法师(4)、Boss 复用石傀儡(3)。
    /// 历史美术即如此，`use_hd=false` 时画面必须与改动前逐像素一致，故这张表不动。
    fn monster_old_id(kind: MonsterKind) -> u8 {
        match kind {
            MonsterKind::Slime => 0,
            MonsterKind::Wolf => 1,
            MonsterKind::Bat => 2,
            MonsterKind::Golem => 3,
            MonsterKind::Shaman => 4,
            MonsterKind::Bomber => 4,
            MonsterKind::Boss => 3,
        }
    }

    /// 各 kind 在世界上占的边长（旧版 32 像素口径）：0/2=32、1/4/5=36、3/6=40。
    /// 绘制一律乘这张表，HD 的 64/72/80/96 只影响清晰度，不改世界范围。
    /// 「这只怪能不能打到」的提示判定（**纯函数**，单测可喂）。
    ///
    /// 返回 `Some(true)` = 在攻击范围内（金色环）；`Some(false)` = 差一步（灰环）；
    /// `None` = 不提示。手机上没有鼠标悬停，"我这一刀挥得到吗"只能靠这个。
    fn target_hint(dist: f32, reach: f32, near: f32) -> Option<bool> {
        if !dist.is_finite() || dist < 0.0 || dist > near {
            return None;
        }
        Some(dist <= reach)
    }

    /// 地面光环（压扁的圆）。像素画里用 16 段折线，避免 draw_circle 的正圆看着"浮在半空"。
    fn ground_ring(c: Vec2, r: f32, col: Color, seg: usize) {
        let n = seg.max(6);
        let seg_h = r * 0.34;   // 竖向压扁比例：贴地感
        let mut prev = vec2(c.x + r, c.y);
        for i in 1..=n {
            let a = i as f32 / n as f32 * std::f32::consts::TAU;
            let p = vec2(c.x + a.cos() * r, c.y + a.sin() * seg_h);
            draw_line(prev.x, prev.y, p.x, p.y, 1.6, col);
            prev = p;
        }
    }

    fn monster_world_size(id: u8) -> f32 {
        match id {
            1 | 4 | 5 => 36.0,
            3 | 6 => 40.0,
            _ => 32.0,
        }
    }

    /// 只有放大到接近 1:1 时用 HD 素材才划算（远景小图反而多耗带宽）
    fn close_zoom(&self, cam: &Cam2D) -> bool {
        cam.zoom >= 1.0
    }

    /// 装饰件选源：`use_hd` 且素材在位 → HD 贴图；返回的世界尺寸**永远是 32 版贴图的像素尺寸**，
    /// 调用处只按 ×zoom 折成 dest —— 于是「底边中心 + 世界占地」与旧版逐像素一致，HD 只负责源更密。
    #[inline]
    fn prop_tex<'a>(&'a self, hd: &'a Texture2D, base32: &'a Texture2D) -> (&'a Texture2D, f32, f32) {
        let (w, h) = (base32.width(), base32.height());
        if self.use_hd {
            (hd, w, h)
        } else {
            (base32, w, h)
        }
    }

    /// 32 版专属小装饰（草丛 / 花丛 / 蘑菇 / 碎石）：世界尺寸 = 贴图自身尺寸，无 HD 对应件
    #[inline]
    fn plain<'a>(&self, t: &'a Texture2D) -> (&'a Texture2D, f32, f32) {
        (t, t.width(), t.height())
    }

    /// 景观立绘的一次绘制：`slot` 取自 prop 图集，`w`/`h` 是道具像素尺寸，
    /// `cx` = 该格水平中心（RT 像素），`bottom` = 贴地线（该格地面下沿，RT 像素）。
    ///
    /// 全部道具共用 `self.prop_atlas` 一张纹理 → 相邻调用落在同一批里；
    /// 单次绘制不改材质/混合模式，也不 per-cell 新建 uniform。
    #[inline]
    fn prop_quad(&self, slot: u8, w: f32, h: f32, cx: f32, bottom: f32, zoom: f32) {
        let dw = w * zoom;
        let dh = h * zoom;
        draw_texture_ex(
            &self.prop_atlas,
            cx - dw * 0.5,
            bottom - dh,
            WHITE,
            DrawTextureParams {
                dest_size: Some(vec2(dw, dh)),
                source: Some(inset_half_texel(prop_src(slot, w as i32, h as i32))),
                ..Default::default()
            },
        );
    }

    /// `Pillar` 只在**野外**画：该列附近 3 格内没有任何屋顶（`Roof*`）才算野外独立石柱。
    /// 房屋墙体里的 `Plank/Beam/Pillar/StoneBrick` 由 `draw_houses` 的整栋贴图负责，
    /// 这里再画一遍就是重复（而且会被整栋贴图盖住，纯浪费四边形）。
    fn wild_pillar_column(&self, w: &World, tx: i32, tz: i32) -> bool {
        for dz in -3i32..=3 {
            for dx in -3i32..=3 {
                if roof_top(w, tx + dx, tz + dz) {
                    return false;
                }
            }
        }
        true
    }

    /// ③.6 h+1/h+2 层景观立绘：把"世界里有、画面上没有"的六类地貌画成立着的物件。
    ///
    /// 画法（每类都带烘进贴图的接地阴影，见 `build_prop_atlas`）：
    ///   · `Stone` / 野外 `Pillar` / 野外 `StoneBrick` —— **柱族**从 h+1 起连续向上，
    ///     **整根一次画完**：柱脚台座 + 中段平铺（N 段）+ 断头/柱帽。只画柱底那一列
    ///     （h+1 恒为柱底），所以一根 8 格高的柱子不是 8 次"贴地斑点"，而是一根立起来的柱子。
    ///     `StoneBrick` 走同一条路径但换**砖缝槽**（`P_BRICK_*`）：石阵中央祭坛的
    ///     `StoneBrick` 平台因此有了"接地的一格砌体"，祭坛水晶不再悬空一格；
    ///     荒野风蚀蘑菇石的"`StoneBrick` 细柱 + 顶部 `Pillar` 岩帽"也终于柱子可见。
    ///     柱顶之上吊着的水晶（祭坛）由柱顶那一格的基线继续向上补画 → 坐在柱顶上。
    ///   · `Crystal` —— 水晶簇一根（三根晶柱 + 亮尖），簇底画一次。
    ///   · `Grave` —— 墓碑：h+2 也是 Grave 就画 2 格高的碑，否则画短石碑。
    ///   · `Leaf` —— 树冠叶簇：h+1/h+2 每格一簇（两变体按格 hash 交替），
    ///     树干那一列不重复画（树精灵已经画了冠）。
    ///   · `Dirt` —— 野外土堆；房子地基的填土（footprint 内）跳过。
    ///
    /// 返回 `(扫过的列数, 画的四边形数)` —— 确定性计数，验收拿它对比，不看 `ft_ms`。
    fn draw_layer_props(
        &self,
        w: &World,
        cam: &Cam2D,
        r: (i32, i32, i32, i32),
    ) -> (u32, u32, [u32; 10]) {
        let (x0, y0, x1, y1) = r;
        let px = TILE as f32 * cam.zoom;
        let zoom = cam.zoom;
        let mut quads = 0u32;
        let mut cols = 0u32;
        // 见到（不一定要画）的十类格数：stone/pillar/crystal/grave/leaf/dirt/brick
        // + rubble/moss/mush（第三批 h+1 装饰：碎石堆 / 苔藓 / 蘑菇，蘑菇两 kind 合一个计数）
        let mut seen = [0u32; 10];
        let fam = |b: Block| matches!(b, Block::Stone | Block::Pillar | Block::StoneBrick);
        for tz in y0..=y1 {
            for tx in x0..=x1 {
                cols += 1;
                let h = w.height_at(tx, tz);
                let b1 = w.block(tx, h + 1, tz);
                let b2 = w.block(tx, h + 2, tz);
                let drawable = |b: Block| {
                    matches!(
                        b,
                        Block::Stone
                            | Block::Pillar
                            | Block::StoneBrick
                            | Block::Crystal
                            | Block::Grave
                            | Block::Dirt
                            | Block::Leaf
                            | Block::Rubble
                            | Block::Moss
                            | Block::MushroomCap
                            | Block::MushroomStem
                    )
                    // `Block::Path` / `Block::PlankFloor` **故意留在这里面之外**：它们是
                    // **地面纹理**而不是立着的东西（小径 = 草地换色，木地板 = 室内地面）。
                    // 地表 tile 层（`tile_kind_hd` / `tile_src`）与房屋整栋贴图已经在它们该在的
                    // 位置铺好了对应的面；这里再贴一层立绘，等于在干净地面上糊一块带描边带
                    // 阴影的脏斑（Path 尤其明显：一格格小方块拼在草地上，像撒了石头）。
                    // 观感要求：`Path` / `PlankFloor` 不画——世界给的是"能走的地面"，不是道具。
                };
                // 快速剔除：h+1 不是本次补绘的 kind，且 h+2 也不是"吊着的树冠/水晶"
                if !drawable(b1) && !matches!(b2, Block::Leaf | Block::Crystal) {
                    continue;
                }
                let p = cam.w2s(vec2(tx as f32 * TILE as f32, tz as f32 * TILE as f32));
                let cx = p.x + px * 0.5;
                let gbot = p.y + px; // 该格地面下沿（贴地线）
                match b1 {
                    Block::Stone => seen[0] += 1,
                    Block::Pillar => seen[1] += 1,
                    Block::Crystal => seen[2] += 1,
                    Block::Grave => seen[3] += 1,
                    Block::Leaf => seen[4] += 1,
                    Block::Dirt => seen[5] += 1,
                    Block::StoneBrick => seen[6] += 1,
                    Block::Rubble => seen[7] += 1,
                    Block::Moss => seen[8] += 1,
                    Block::MushroomCap | Block::MushroomStem => seen[9] += 1,
                    _ => {}
                }
                let hs = (tx.wrapping_mul(2654435761u32 as i32) ^ tz.wrapping_mul(40503))
                    .unsigned_abs();
                if fam(b1) {
                    // 柱族：从 h+1 起连续向上（上限 8 格，和世界生成的最长石柱一致）
                    let mut kinds = [Block::Stone; 8];
                    let mut n = 0usize;
                    while n < 8 && fam(w.block(tx, h + 1 + n as i32, tz)) {
                        kinds[n] = w.block(tx, h + 1 + n as i32, tz);
                        n += 1;
                    }
                    // 含 Pillar / StoneBrick 的柱子要过"野外"判据（房内墙体由 draw_houses 整栋贴图负责，
                    // 判据对 StoneBrick 同样生效 → 房子墙里的砖柱不会重复画）
                    if kinds[..n]
                        .iter()
                        .any(|b| matches!(b, Block::Pillar | Block::StoneBrick))
                        && !self.wild_pillar_column(w, tx, tz)
                    {
                        continue;
                    }
                    // 柱族材质按格取槽：砖 / 打磨石 / 毛石
                    let (foot_slot, foot_w) = if kinds[0] == Block::StoneBrick {
                        (P_BRICK_FOOT, 24.0)
                    } else {
                        (P_COL_FOOT, 24.0)
                    };
                    self.prop_quad(foot_slot, foot_w, 16.0, cx, gbot, zoom);
                    quads += 1;
                    for i in 1..n {
                        let yb = gbot - 16.0 * zoom * i as f32;
                        // 砖族 16 宽（砌块），石族 14 宽 → 远看就能分出"砌的"和"凿的"
                        let (slot, wq) = match kinds[i] {
                            Block::Pillar => (P_PILLAR_SHAFT, 14.0),
                            Block::StoneBrick => (P_BRICK_SHAFT, 16.0),
                            _ => (P_STONE_SHAFT, 14.0),
                        };
                        self.prop_quad(slot, wq, 16.0, cx, yb, zoom);
                        quads += 1;
                    }
                    let ytop_cell = gbot - 16.0 * zoom * (n - 1) as f32;
                    if n >= 2 {
                        // 断头/柱帽/压顶石压在最上面那一格的上半部
                        let (slot, wq) = match kinds[n - 1] {
                            Block::Pillar => (P_PILLAR_CAP, 16.0),
                            Block::StoneBrick => (P_BRICK_CAP, 16.0),
                            _ => (P_STONE_CAP, 16.0),
                        };
                        self.prop_quad(slot, wq, 16.0, cx, ytop_cell, zoom);
                        quads += 1;

                        // 悬出的岩帽（风蚀蘑菇石）：顶格是 `Pillar` 且它压在别的材质上
                        // （= 柱子细、帽宽出 1 格）→ 把同一高度上"没有自己柱基"的侧格
                        // `Pillar` 也画成柱帽，3×3 的帽才不是只剩中间一格。
                        if kinds[n - 1] == Block::Pillar && kinds[n - 2] != Block::Pillar {
                            let ytop = h + n as i32; // 顶格的世界 y
                            for dz in -1i32..=1 {
                                for dx in -1i32..=1 {
                                    if dx == 0 && dz == 0 {
                                        continue;
                                    }
                                    let (sx, sz) = (tx + dx, tz + dz);
                                    if w.block(sx, ytop, sz) != Block::Pillar {
                                        continue;
                                    }
                                    // 侧格自己有柱基 → 由它那一列自己画，这里不重复
                                    let hs2 = w.height_at(sx, sz);
                                    if fam(w.block(sx, hs2 + 1, sz)) {
                                        continue;
                                    }
                                    if !self.wild_pillar_column(w, sx, sz) {
                                        continue;
                                    }
                                    let p2 = cam.w2s(vec2(
                                        sx as f32 * TILE as f32,
                                        sz as f32 * TILE as f32,
                                    ));
                                    let yb2 = p2.y + px - 16.0 * zoom * ((ytop - hs2 - 1) as f32);
                                    self.prop_quad(
                                        P_PILLAR_CAP,
                                        16.0,
                                        16.0,
                                        p2.x + px * 0.5,
                                        yb2,
                                        zoom,
                                    );
                                    quads += 1;
                                }
                            }
                        }
                    }

                    // 柱顶之上吊着的水晶（石阵中央祭坛：水晶簇坐在 StoneBrick 平台上）：
                    // 柱族只画到柱顶为止，水晶这一格由柱顶基线继续向上画 → 水晶**落在柱顶上**
                    match w.block(tx, h + 1 + n as i32, tz) {
                        Block::Crystal => {
                            self.prop_quad(
                                P_CRYSTAL,
                                20.0,
                                28.0,
                                cx,
                                gbot - 16.0 * zoom * n as f32,
                                zoom,
                            );
                            quads += 1;
                        }
                        _ => {}
                    }
                } else {
                    match b1 {
                        Block::Crystal => {
                            self.prop_quad(P_CRYSTAL, 20.0, 28.0, cx, gbot, zoom);
                            quads += 1;
                        }
                        Block::Grave => {
                            let tall = b2 == Block::Grave;
                            if tall {
                                self.prop_quad(P_GRAVE_TALL, 18.0, 34.0, cx, gbot, zoom);
                            } else {
                                self.prop_quad(P_GRAVE_SHORT, 16.0, 20.0, cx, gbot, zoom);
                            }
                            quads += 1;
                        }
                        Block::Leaf => {
                            let slot = if hs & 1 == 0 { P_LEAF_A } else { P_LEAF_B };
                            self.prop_quad(slot, 32.0, 26.0, cx, gbot, zoom);
                            quads += 1;
                        }
                        Block::Dirt => {
                            // footprint 内的填土由整栋贴图负责，不撒土堆
                            if !roof_top(w, tx, tz) {
                                self.prop_quad(P_DIRT, 22.0, 14.0, cx, gbot, zoom);
                                quads += 1;
                            }
                        }
                        Block::Rubble => {
                            // 碎石堆：一堆石头，**不是柱子**——所以只画在 h+1 这一格，
                            // 即便 h+2 还有一层 Rubble 也只画一堆（世界里的"叠一层"只是数据上的
                            // 0.3 概率，画成两层石头会变成"石柱"，和 Rubble 的语义冲突）。
                            self.prop_quad(P_RUBBLE, 24.0, 16.0, cx, gbot, zoom);
                            quads += 1;
                        }
                        Block::Moss => {
                            // 苔藓斑：贴地薄片，只占该格地面上的 10px 高（**不画高**）。
                            // 只处理 h+1 的 Moss：h+2 的 Moss 是"倒木上长苔"（`fallen_log`），
                            // 而倒木本身（Wood@h+1）这一层不画立绘 → 这里的苔藓会悬在空中。
                            self.prop_quad(P_MOSS, 28.0, 10.0, cx, gbot, zoom);
                            quads += 1;
                        }
                        Block::MushroomStem | Block::MushroomCap => {
                            // 蘑菇：柄贴地、帽压柄顶（柄 10 高，帽底抬到 gbot-7 → 帽盖住柄顶）。
                            // 两个 kind 都走这里：`mushrooms()` 是 stem@h+1+cap@h+2，
                            // `MICRO_RING` 把 cap/stem 写反（cap@h+1+stem@h+2），
                            // 两种数据都只在这一格地面上画"一整株"，观感一致且不会画两次。
                            self.prop_quad(P_MUSH_STEM, 24.0, 10.0, cx, gbot, zoom);
                            self.prop_quad(P_MUSH_CAP, 24.0, 12.0, cx, gbot - 7.0 * zoom, zoom);
                            quads += 2;
                        }
                        _ => {
                            // h+1 不是可画的道具：只有"吊在 h+2 的树冠/祭坛水晶"要补
                            match b2 {
                                Block::Leaf => {
                                    let slot = if hs & 1 == 0 { P_LEAF_A } else { P_LEAF_B };
                                    self.prop_quad(
                                        slot,
                                        32.0,
                                        26.0,
                                        cx,
                                        gbot - 16.0 * zoom,
                                        zoom,
                                    );
                                    quads += 1;
                                }
                                Block::Crystal => {
                                    self.prop_quad(
                                        P_CRYSTAL,
                                        20.0,
                                        28.0,
                                        cx,
                                        gbot - 16.0 * zoom,
                                        zoom,
                                    );
                                    quads += 1;
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
        }
        (cols, quads, seen)
    }

    /// 32 版无对应素材的装饰件（货箱 / 草垛）：世界尺寸按 HD 源 × 5/8 ——
    /// 与旧件同口径（32×40 的酒桶 = 20×24 世界，正是 5/8），只是旧件另有 32 版尺寸可直接沿用。
    #[inline]
    fn prop_hd_world(t: &Texture2D) -> (f32, f32) {
        (t.width() * 0.625, t.height() * 0.625)
    }

    /// Game 的投射物 kind 下标（0 敌方法术 / 1 箭矢 / 2 法术弹 / 3 圣光）
    /// → `art::hd::projectile` 的 kind 下标（0 箭矢 / 1 法术弹 / 2 圣光弹 / 3 敌方火球）×2 帧槽
    #[inline]
    fn proj_hd_slot(kind: u8) -> usize {
        (((kind.wrapping_add(3)) & 3) as usize) * 2
    }

    fn monster_tex(&self, kind: MonsterKind, frame: u8) -> &Texture2D {
        let f = frame as usize % 2;
        if self.hd_sprites() {
            let id = Self::monster_kind_u8(kind) as usize;
            return &self.monsters_hd[(id * 2 + f).min(self.monsters_hd.len() - 1)];
        }
        let id = Self::monster_old_id(kind) as usize;
        &self.monsters[(id * 2 + f).min(self.monsters.len() - 1)]
    }

    fn player_tex(&self, dir: u8, frame: u8) -> &Texture2D {
        let i = (dir as usize % 4) * 2 + (frame as usize % 2);
        if self.hd_sprites() {
            return &self.player_hd[i.min(self.player_hd.len() - 1)];
        }
        &self.player[i]
    }

    /// HD 武器贴图槽：kind*2 + frame（kind 同 `art::hd::weapon`）。
    /// `use_hd=false` 或素材不足时返回 None —— 调用处整条回退，与改动前逐像素一致。
    #[inline]
    fn weapon_hd_tex(&self, kind: u8, frame: u8) -> Option<&Texture2D> {
        if !self.use_hd || self.weapon_hd.len() < 12 {
            return None;
        }
        let i = (kind.min(5) as usize) * 2 + (frame as usize % 2);
        self.weapon_hd.get(i)
    }

    /// HD 挥击弧取图：index = kind*3 + frame（kind 0/1/2、frame 0..2）。
    /// `use_hd=false`（XSJ_NO_HD=1）或素材缺失 → None，调用处整条回退 32 版光点弧。
    #[inline]
    fn slash_hd_tex(&self, kind: u8, frame: u8) -> Option<&Texture2D> {
        if !self.use_hd || self.slash_hd.len() < 9 {
            return None;
        }
        self.slash_hd.get((kind.min(2) as usize) * 3 + (frame as usize % 3))
    }

    // ------------------------------------------------------------ 世界

    pub fn draw_world(&self, w: &World, cam: &Cam2D, t: f32) {
        // 本帧的"渲染像素"尺寸（scene RT 缩放）——所有吸附都引用它
        self.refresh_scale();
        // 绘制相机：world→RT 缩放钉成 n/TILE。center 不动（只吸平移，不吸跟随）
        let cam = &cam.temp_pin().aligned();
        let (x0, y0, x1, y1) = cam.visible_tile_rect();
        let px = TILE as f32 * cam.zoom;
        let night = 1.0;

        // ① 地表 tile：走 chunk 网格缓存（一帧一个 chunk 一次 draw_mesh），或回退逐格绘制
        #[cfg(not(target_arch = "wasm32"))]
        holes_probe_once(w, cam);
        let gt0 = get_time();
        let (tiles, chunk_draws, verts) = if self.mesh_cache && self.ground_mat.is_some() {
            self.draw_ground_mesh(w, cam, (x0, y0, x1, y1))
        } else {
            (self.draw_ground_tiles(w, cam, (x0, y0, x1, y1)), 0u32, 0u32)
        };
        // 水面波纹 / 荷叶 / 浅滩是逐帧动画，不并入静态 mesh，只对可见水格单独画一层
        self.draw_water_overlay(w, cam, (x0, y0, x1, y1), t);

        // ①.5 洞口覆盖层（地表 top==Air 且坑深 ≥2 的列画成洞）——必须在 tile 之上。
        // 探针 `[holes] cols=N deep=M marks=K` 每 60 帧一行：cols = 可见区里地表为 Air 的列数，
        // deep = 其中判为洞口、真正走了深坑分支的列数，marks = 本帧排了几个洞口地标
        // （判据是"洞口连通块的代表格" → 2×2 竖井 4 格也必须只有 marks=1）。
        let hz0 = get_time();
        let (hcols, hdeep, hmarks, hcav, hdeco) = self.draw_holes(w, cam, (x0, y0, x1, y1));
        let h_ms = (get_time() - hz0) as f32 * 1000.0;
        HOLES_MS.with(|c| c.set(c.get() + h_ms));
        HOLES_N.with(|c| {
            let n = c.get() + 1;
            if n % 60 == 0 {
                println!(
                    "[holes] cols={} deep={} marks={} cav={} deco={} ms={:.3} path={} off={}",
                    hcols,
                    hdeep,
                    hmarks,
                    hcav,
                    hdeco,
                    HOLES_MS.with(|m| m.get()) / 60.0,
                    if chunk_draws > 0 { "mesh" } else { "legacy" },
                    holes_off() as u8
                );
                HOLES_MS.with(|m| m.set(0.0));
                c.set(0);
            } else {
                c.set(n);
            }
        });
        // 调试：地表双路径同帧 A/B（XSJ_GROUND_AB=N，见 `ground_ab_probe`）
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(f) = ground_ab_frame() {
            thread_local! {
                static AB_N: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
            }
            let n = AB_N.with(|c| {
                let n = c.get() + 1;
                c.set(n);
                n
            });
            if n == f {
                self.ground_ab_probe(w, cam, (x0, y0, x1, y1));
            }
        }
        let g_ms = (get_time() - gt0) as f32 * 1000.0;
        self.ground_stats.set((tiles, chunk_draws, verts, g_ms));
        let _ = night;
        STAT_N.with(|c| {
            let n = c.get() + 1;
            if n % 60 == 0 {
                println!(
                    "[autoshot] mesh2d path={} tiles={} chunk_draws={} verts={} ground_ms={:.3}",
                    if chunk_draws > 0 { "mesh" } else { "legacy" },
                    tiles,
                    chunk_draws,
                    verts,
                    g_ms
                );
                c.set(0);
            } else {
                c.set(n);
            }
        });

        // ② 高度断崖阴影（相邻格更高时压一条暗边）
        for tz in y0..=y1 {
            for tx in x0..=x1 {
                let h = w.height_at(tx, tz);
                let right = w.height_at(tx + 1, tz);
                let down = w.height_at(tx, tz + 1);
                let p = cam.w2s(vec2(tx as f32 * TILE as f32, tz as f32 * TILE as f32));
                if right > h {
                    draw_rectangle(p.x + px - px * 0.18, p.y, px * 0.18, px, Color::new(0.0, 0.0, 0.0, 0.16));
                }
                if down > h {
                    draw_rectangle(p.x, p.y + px - px * 0.18, px, px * 0.18, Color::new(0.0, 0.0, 0.0, 0.16));
                }
            }
        }

        // ③ 装饰：树 / 房子 / 灯
        for tz in y0..=y1 {
            for tx in x0..=x1 {
                let h = w.height_at(tx, tz);
                let above = w.block(tx, h + 1, tz);
                let above2 = w.block(tx, h + 2, tz);
                let p = cam.w2s(vec2(tx as f32 * TILE as f32, tz as f32 * TILE as f32));
                match above {
                    Block::Wood => {
                        // 树影（低画质只画一层）
                        if self.quality >= 0.8 {
                            let sx = p.x + px * 0.5;
                            let sy = p.y + px * 0.86;
                            draw_rectangle(sx - px * 0.62, sy - px * 0.16, px * 1.24, px * 0.32, Color::new(0.0, 0.0, 0.0, 0.20));
                            draw_rectangle(sx - px * 0.44, sy - px * 0.24, px * 0.88, px * 0.48, Color::new(0.0, 0.0, 0.0, 0.16));
                        }
                        // 树：精灵向上延伸
                        // 三种树按位置 hash 混生
                        let th_var = (tx.wrapping_mul(2654435761u32 as i32).wrapping_add(tz.wrapping_mul(40503))).unsigned_abs() % 10;
                        // HD 树：2 变体/种，世界占位固定为旧版的 1/2 像素尺度（尺寸 /2），
                        // 所以树干脚位、树冠遮挡范围与 32 版完全一致。
                        let hd_ok = self.use_hd && self.close_zoom(cam) && !self.tree_pine_hd.is_empty();
                        let (tree_tex, div) = if hd_ok {
                            let vi = (th_var as usize) & 1;
                            if th_var < 4 {
                                (&self.tree_pine_hd[vi], 2.0)
                            } else if th_var < 8 {
                                (&self.tree_pine_hd[vi], 2.0)
                            } else {
                                (&self.tree_birch_hd[vi], 2.0)
                            }
                        } else if th_var < 4 {
                            (&self.tree_pine, 1.0)
                        } else if th_var < 8 {
                            (&self.tree, 1.0)
                        } else {
                            (&self.tree_birch, 1.0)
                        };
                        let tw = tree_tex.width() * cam.zoom / div;
                        let th = tree_tex.height() * cam.zoom / div;
                        draw_texture_ex(
                            tree_tex,
                            p.x + px * 0.5 - tw * 0.5,
                            p.y - th + px,
                            WHITE,
                            DrawTextureParams {
                                dest_size: Some(vec2(tw, th)),
                                ..Default::default()
                            },
                        );
                    }
                    Block::Roof | Block::RoofGrey | Block::RoofBrown => {}
                    Block::Fence => {
                        // 篱笆：两根立柱 + 一道横杆
                        let u = cam.zoom;
                        for k in [0.25f32, 0.72] {
                            draw_rectangle(p.x + px * k, p.y + px * 0.28, 1.6 * u, px * 0.5, Color::new(0.42, 0.29, 0.18, 1.0));
                        }
                        draw_rectangle(p.x + px * 0.18, p.y + px * 0.44, px * 0.64, 1.6 * u, Color::new(0.50, 0.36, 0.22, 1.0));
                    }
                    Block::Glow => {
                        // HD 路灯：源 32×48 / 枢轴 (16,48)，dest 仍取 32 版世界占位
                        // （lamp_sprite 16×40 的 ×2）—— 底边中心贴该格地面中心，世界占位一像素不改。
                        // 暖光晕已烘进 HD 贴图 → HD 路径只 WHITE 直画，绝不叠第二层 glow/光圈。
                        let hd_lamp = self.use_hd;
                        let tex = if hd_lamp { &self.lamp_hd } else { &self.lamp };
                        let lw = self.lamp.width() * cam.zoom * 2.0;
                        let lh = self.lamp.height() * cam.zoom * 2.0;
                        draw_texture_ex(
                            tex,
                            p.x + px * 0.5 - lw * 0.5,
                            p.y - lh + px,
                            WHITE,
                            DrawTextureParams {
                                dest_size: Some(vec2(lw, lh)),
                                ..Default::default()
                            },
                        );
                        // 光晕只在 32 版补（HD 已烘进贴图，叠了就是双光圈）
                        if !hd_lamp {
                            let glow = 0.20 + 0.10 * (t * 2.0).sin().abs();
                            draw_circle(p.x + px * 0.5, p.y + px * 0.5, px * 1.2, Color::new(1.0, 0.85, 0.4, glow * 0.35));
                        }
                    }
                    _ => {
                        let _ = above2;
                    }
                }
            }
        }

        // ③.4 地表装饰物（稀疏，按 hash 放置，纯视觉）
        for tz in y0..=y1 {
            for tx in x0..=x1 {
                let h = w.height_at(tx, tz);
                let top = w.block(tx, h, tz);
                // 屋顶/墙/水/路上不撒
                if matches!(top, Block::Water | Block::Path | Block::PlankFloor | Block::Air) {
                    continue;
                }
                let hs = (tx.wrapping_mul(73856093) ^ tz.wrapping_mul(19349663)).unsigned_abs();
                let p = cam.w2s(vec2(tx as f32 * TILE as f32, tz as f32 * TILE as f32));
                let pick = hs % 100;
                // (贴图, 世界宽, 世界高)：世界尺寸与 use_hd 无关，HD 只换源
                let sel: Option<(&Texture2D, f32, f32)> = match top {
                    Block::Grass | Block::GrassDark | Block::Moss => match pick {
                        0..=5 => Some(self.plain(&self.grass_cluster)),
                        6..=8 => Some(self.plain(&self.flower_bush)),
                        9 => Some(self.plain(&self.mushroom_patch)),
                        _ => None,
                    },
                    Block::Stone | Block::Rubble | Block::Dirt | Block::Mud => match pick {
                        0..=3 => Some(self.plain(&self.rubble_pile)),
                        _ => None,
                    },
                    // 库房门槛上的酒桶 / 水缸（此格被上面 skip 挡着，真正摆放见 ③.45）
                    Block::PlankFloor => match pick {
                        0..=1 => Some(self.prop_tex(&self.barrel_hd, &self.barrel)),
                        2..=3 => Some(self.prop_tex(&self.jar_hd, &self.water_jar)),
                        _ => None,
                    },
                    _ => None,
                };
                if let Some((t, ww, wh)) = sel {
                    let dw = ww * cam.zoom;
                    let dh = wh * cam.zoom;
                    draw_texture_ex(
                        t,
                        p.x + px * 0.5 - dw * 0.5,
                        p.y + px - dh,
                        WHITE,
                        DrawTextureParams { dest_size: Some(vec2(dw, dh)), ..Default::default() },
                    );
                }
            }
        }

        // ③.45 库房 / 庭院装饰件（酒桶 / 水缸 / 货箱 / 晾衣绳 / 草垛）
        //
        //   · 摆放与世界占位两版完全共用：同一格 hash → 同一格、同一底边中心、
        //     同一世界尺寸（贴地公式同 ③.4：底边 = 该格地面下沿，横向居中于格心）。
        //   · `use_hd` 只换源：酒桶 / 水缸 / 晾衣绳 / 路灯取 HD 图、dest 仍按 32 版尺寸；
        //     货箱 / 草垛在 32 版从无对应素材 → 仅 HD 路径出现，世界尺寸按 HD 源 ×5/8。
        //   · 晾衣绳 HD 三帧轻摆：0.35s/帧循环；`use_hd=false` 回退 32 版静帧。
        for tz in y0..=y1 {
            for tx in x0..=x1 {
                let h = w.height_at(tx, tz);
                let top = w.block(tx, h, tz);
                let yard = matches!(
                    top,
                    Block::Grass
                        | Block::GrassDark
                        | Block::Moss
                        | Block::Dirt
                        | Block::Path
                        | Block::PlankFloor
                        | Block::Stone
                );
                // 上方 4 格全空：树 / 墙 / 屋顶 / 灯柱占的格不撒，
                // 地板抬高地形之上的房内格（脚下是地形、屋体在上方）也不算
                if !yard || !(1..=4).all(|k| w.block(tx, h + k, tz).is_air()) {
                    continue;
                }
                // 摆放判据（两版共用，与 use_hd 无关）：
                //   · 墙 / 篱笆边 → 四成空地摆件（库房 / 庭院的天然落点）
                //   · 开阔地 → 8% 零星撒（草垛、酒桶在野外也合理）
                // 同一格 hash 决定摆不摆、格坐标决定摆哪件，所以切 32 版后
                // 位置、底边中心、世界占地方位都不变。
                let hq = (tx.wrapping_mul(0x27d4_eb2du32 as i32)
                    ^ tz.wrapping_mul(0x1656_67b1u32 as i32)
                    ^ 0x9e37_79b9u32 as i32)
                    .unsigned_abs();
                let wall_near = [(-1i32, 0i32), (1, 0), (0, -1), (0, 1)].iter().any(|&(dx, dz)| {
                    let nh = w.height_at(tx + dx, tz + dz);
                    (1..=3).any(|k| {
                        matches!(
                            w.block(tx + dx, nh + k, tz + dz),
                            Block::Plank | Block::Beam | Block::Fence
                        )
                    })
                });
                if !(wall_near && hq % 100 < 40) && (hq / 100) % 100 >= 8 {
                    continue;
                }
                // 类型按格坐标错开（相邻格不同件）
                let sel: Option<(&Texture2D, f32, f32)> =
                    match tx.wrapping_add(tz.wrapping_mul(3)).rem_euclid(5) {
                        0 => Some(self.prop_tex(&self.barrel_hd, &self.barrel)), // 酒桶
                        1 => Some(self.prop_tex(&self.jar_hd, &self.water_jar)), // 水缸
                        2 => {
                            // 货箱：32 版无对应素材 → 仅 HD 路径出现
                            if self.use_hd {
                                let (ww, wh) = Self::prop_hd_world(&self.crate_hd);
                                Some((&self.crate_hd, ww, wh))
                            } else {
                                None
                            }
                        }
                        3 => {
                            // 晾衣绳：HD 三帧轻摆（0.35s/帧）；32 版回退静帧，占位同 48×28
                            let (ww, wh) =
                                (self.clothesline_l32.width(), self.clothesline_l32.height());
                            if self.use_hd && self.clothesline_hd.len() >= 3 {
                                let f = ((t / 0.35) as u32 % 3) as usize;
                                Some((&self.clothesline_hd[f], ww, wh))
                            } else {
                                Some((&self.clothesline_l32, ww, wh))
                            }
                        }
                        _ => {
                            // 草垛：32 版无对应素材 → 仅 HD 路径出现
                            if self.use_hd {
                                let (ww, wh) = Self::prop_hd_world(&self.haystack_hd);
                                Some((&self.haystack_hd, ww, wh))
                            } else {
                                None
                            }
                        }
                    };
                if let Some((tex, ww, wh)) = sel {
                    let p = cam.w2s(vec2(tx as f32 * TILE as f32, tz as f32 * TILE as f32));
                    let dw = ww * cam.zoom;
                    let dh = wh * cam.zoom;
                    draw_texture_ex(
                        tex,
                        p.x + px * 0.5 - dw * 0.5,
                        p.y + px - dh,
                        WHITE,
                        DrawTextureParams { dest_size: Some(vec2(dw, dh)), ..Default::default() },
                    );
                }
            }
        }

        // ③.6 h+1/h+2 层景观立绘（石柱/水晶/墓碑/树冠/土堆/野外石柱）
        //     —— 世界把这些装饰放在地表之上，之前一格都没画；这里补成立着的物件。
        //     放在 ③.4/③.45（地面小件）之后、③.5（房子）之前：立绘能盖住脚下的小件，
        //     房子整栋贴图仍然盖住自家墙面/柱。
        let lp0 = get_time();
        let (prop_cols, prop_quads, prop_seen) = if NO_PROPS.with(|v| *v) {
            (0u32, 0u32, [0u32; 10])
        } else {
            self.draw_layer_props(w, cam, (x0, y0, x1, y1))
        };
        self.prop_stats.set((
            prop_cols,
            prop_quads,
            (get_time() - lp0) as f32 * 1000.0,
            prop_seen,
        ));
        PROP_N.with(|c| {
            let n = c.get() + 1;
            if n % 60 == 0 {
                let (pc, pq, pms, ps) = self.prop_stats.get();
                println!(
                    "[props] cols={} quads={} ms={:.3} stone={} pillar={} crystal={} grave={} leaf={} dirt={} brick={} rubble={} moss={} mush={} zoom={:.3} rect={}x{}",
                    pc, pq, pms, ps[0], ps[1], ps[2], ps[3], ps[4], ps[5], ps[6], ps[7], ps[8],
                    ps[9], px / TILE as f32, (x1 - x0 + 1), (y1 - y0 + 1)
                );
                c.set(0);
            } else {
                c.set(n);
            }
        });

        // ③.6b 洞口地标：**紧接着** ③.6 的立绘画（同一张 `prop_atlas` → 同一批，
        // `calls` 不涨）。放在房子之前：地标只有 1.6×1.9 格，整栋房子照旧压住它；
        // 又因为它在洞口**外沿**的实地格上（不是洞里），近看不会挡住洞口那块黑坑。
        let _marks_drawn = self.draw_hole_marks(cam);

        // ③.5 房子（独立一层，按底边排序）
        self.draw_houses(w, cam);

        // ④ 远景 LOD（可见区外的一圈廉价色块，只在地形层之上兜底）
        // 远景 LOD 暂不调用：visible_tile_rect 已整屏覆盖，外环完全在屏幕外（实测 0.29ms/帧 全白费）。
        // 函数保留，等做"缩小视野/大地图穿行"时再启用。
        // self.draw_far_lod(w, cam);
    }

    // ---------------------------------------------------- 地表：chunk 网格（① 层）

    /// 逐格绘制地表（旧路径 = XSJ_NO_MESHCACHE=1 / 材质不可用时的回退）。返回格数。
    /// 全变体时同样两趟：第一趟主图集、第二趟溢出图集（每趟只切一次纹理）。
    fn draw_ground_tiles(&self, w: &World, cam: &Cam2D, r: (i32, i32, i32, i32)) -> u32 {
        let (x0, y0, x1, y1) = r;
        let px = TILE as f32 * cam.zoom;
        // 纵向尺寸必须用本轴的 k/s 单独算（`cam.zoom` 是横向口径 kx/sx）。
        // 地表是平铺层，行距是 16*ky/sy = 32 RT px；用横向口径算高度会得到 32.0165 px
        // → 每格比行距高 0.0165px，相邻格互相重叠，那条共享像素行归谁随相位跳变
        //（= 纵向 1px 抖动/横线源）。宽高各按本轴 → 严丝合缝。
        // XSJ_NO_SNAP=1 时 w2s 直接用未量化的 `zoom`，行距也是 16*zoom，这里必须同口径。
        let pxy = tile_ph(cam);
        let mut n = 0u32;
        // 没有溢出图集（XSJ_NO_HD=1 / XSJ_NO_EXTRA=1）→ 只跑第一趟，行为与改动前一致
        let passes = if self.hd_extra_atlas.is_some() { 2 } else { 1 };
        for pass in 0..passes {
            for tz in y0..=y1 {
                for tx in x0..=x1 {
                    // 地表取块：**唯一来源** `ground_tile_of`（见该函数头的两次事故）。
                    // mesh 路径（`build_chunk_mesh`）调的是同一支，改判据只改那里。
                    let (b, hole) = ground_tile_of(w, tx, tz);
                    if hole {
                        continue; // 洞口：不铺 tile，交给 `draw_holes` 覆盖层画成洞
                    }
                    let hd = if self.use_hd { Self::tile_kind_hd(b, tx, tz) } else { None };
                    // (源矩形, 贴图, 是否溢出章)：HD 走 hd_tile_src，32 版走 tile_src（永远主图集）
                    let pick = match hd {
                        Some((k, v)) => {
                            let (src, extra) = Self::hd_tile_src(k, v);
                            Some((src, if extra { 1u8 } else { 0u8 }))
                        }
                        None => self.tile_src(b, tx, tz).map(|src| (src, 0u8)),
                    };
                    let Some((src, which)) = pick else { continue };
                    if which != pass as u8 {
                        continue;
                    }
                    let tex = match which {
                        0 if hd.is_some() => &self.hd_atlas,
                        0 => &self.atlas.tex,
                        _ => match &self.hd_extra_atlas {
                            Some(t) => t,
                            None => continue,
                        },
                    };
                    let p = cam.w2s(vec2(tx as f32 * TILE as f32, tz as f32 * TILE as f32));
                    draw_texture_ex(
                        tex,
                        p.x,
                        p.y,
                        WHITE,
                        DrawTextureParams {
                            dest_size: Some(vec2(px, pxy)),
                            // UV 端点内缩半个纹素（见 `build_chunk_mesh` 的长注释）：
                            // 顶在槽位边界上时，落在共享像素行上的片元会采到**槽位外**的
                            // 那一个 texel（下一槽 = 水/沙 → 蓝/浅色横线）。
                            source: Some(inset_half_texel(src)),
                            ..Default::default()
                        },
                    );
                    n += 1;
                }
            }
        }
        n
    }

    /// 洞口覆盖层：`top == Air` 且坑深 ≥ 2 的列画成洞。
    ///
    /// 为什么是覆盖层而不是把这几个 quad 塞进 chunk mesh：
    /// 地表材质是 `texture2D(Texture, uv) * v_col`（见 `GROUND_FS`），顶点色只能给图集
    /// **染色**——洞要的是中性暗灰，乘在草皮 texel 上会得到暗绿，亮边也会变成亮绿。
    /// 所以洞口走 `draw_rectangle`（默认材质、纯色、**不新建任何纹理**），
    /// 两条 tile 路径都在同一处 `continue` 掉洞口格，画法天然一致（A/B 无差）。
    ///
    /// 每格三笔，全部几何：整格 = 洞内壁，内缩 22% = 更深的洞底，四边各 14% 细边 = 洞口
    /// 边缘高光（只有"洞外那一侧"画，2×2 竖井内部不会出现十字亮线）。
    ///
    /// 另外**顺手排地标**：`hole_mark_rep` 挑出洞口连通块的代表格，`hole_mark_cell` 找
    /// 外沿那块实地格 → 压进 `HOLE_MARKS` 队列（真正绘制在 `draw_hole_marks`，为了合批）。
    ///
    /// 返回 `(top==Air 的可见列数, 其中走了深坑分支的列数, 本帧排了几个地标)` ——
    /// `[holes]` 探针逐项打印，`marks` 就是"一个洞口只画一次"的核对口径。
    fn draw_holes(&self, w: &World, cam: &Cam2D, r: (i32, i32, i32, i32)) -> (u32, u32, u32, u32, u32) {
        // 队列每帧重排：地标是"这一帧的洞口视野"决定的，不缓存、不跨帧累积
        HOLE_MARKS.with(|m| m.borrow_mut().clear());
        if holes_off() {
            return (0, 0, 0, 0, 0);
        }
        let (x0, y0, x1, y1) = r;
        let px = TILE as f32 * cam.zoom;
        let pxy = tile_ph(cam);
        let (sw, sh) = (px * 0.14, pxy * 0.14);
        let mut cols = 0u32;
        let mut deep = 0u32;
        let mut marks = 0u32;
        // 洞腔真值（只读）：**暗腔投影和坑内切片共用这一批 `CaveInfo`**。
        // 走 `gen().cave()` 逐 chunk 取（`Rc` 缓存命中），填进复用的缓冲 —— 稳态零分配。
        let mut caves = cave_buf_take();
        {
            let (ax0, az0) = (x0.div_euclid(CHUNK), y0.div_euclid(CHUNK));
            let (ax1, az1) = (x1.div_euclid(CHUNK), y1.div_euclid(CHUNK));
            for az in az0..=az1 {
                for ax in ax0..=ax1 {
                    if let Some(c) = w.gen().cave(ax, az) {
                        caves.push(c);
                    }
                }
            }
        }
        // ① 暗腔足迹（chamber 投影到地表）——必须在洞口黑坑**之前**画，
        //    否则半透明叠加会盖到井口上、把刚画细的坑重新糊掉。
        let mut cav = 0u32;
        let mut deco = 0u32;
        for c in caves.iter() {
            for (tx, tz, ring, rings, sides) in chamber_tiles(c.chamber, r) {
                let (a, rim) = chamber_cell(ring, rings);
                let p = cam.w2s(vec2(tx as f32 * TILE as f32, tz as f32 * TILE as f32));
                draw_rectangle(p.x, p.y, px, pxy, Color::new(HOLE_ROOF.r, HOLE_ROOF.g, HOLE_ROOF.b, a));
                if rim {
                    // 外沿：只在"这一侧是足迹边界"的边上勾一条细线（12% 带宽）
                    let t = 0.12;
                    let c_rim = Color::new(HOLE_ROOF_RIM.r, HOLE_ROOF_RIM.g, HOLE_ROOF_RIM.b, 0.12);
                    if sides & 1 != 0 {
                        draw_rectangle(p.x, p.y, px, pxy * t, c_rim);
                    }
                    if sides & 2 != 0 {
                        draw_rectangle(p.x, p.y + pxy * (1.0 - t), px, pxy * t, c_rim);
                    }
                    if sides & 4 != 0 {
                        draw_rectangle(p.x, p.y, px * t, pxy, c_rim);
                    }
                    if sides & 8 != 0 {
                        draw_rectangle(p.x + px * (1.0 - t), p.y, px * t, pxy, c_rim);
                    }
                }
                cav += 1;
            }
            // ③ 暗腔上的逐格装饰（钟乳石 / 水洼 / 碎石 / 苔藓）。
            //    数据层 `CaveDecor` 早就有坐标（跨 5 seed 确定性生成、walkable 逐格不变），
            //    第一批/第二批只是没有"能被看见的地方" —— 暗腔就是那个地方。
            for (dx, dz, kind) in cave_decor_cells(&c.decor) {
                if dx < x0 || dx > x1 || dz < y0 || dz > y1 {
                    continue;
                }
                let (pieces, rgba) = decor_mark(kind);
                let p = cam.w2s(vec2(dx as f32 * TILE as f32, dz as f32 * TILE as f32));
                let col = Color::new(rgba[0], rgba[1], rgba[2], rgba[3]);
                for (u, v, w, h) in pieces {
                    draw_rectangle(p.x + px * u, p.y + pxy * v, px * w, pxy * h, col);
                }
                deco += 1;
            }
        }
        for tz in y0..=y1 {
            for tx in x0..=x1 {
                let h = w.height_at(tx, tz);
                // 正常草地列：这一发 `block` 就退出，**不进向下扫**
                if w.block(tx, h, tz) != Block::Air {
                    continue;
                }
                cols += 1;
                // 判据与取块同源（`hole_deep`，见 `ground_tile_of`）：这里以前自己写
                // `hole_depth(...) >= 2`，是"≥2 格才算洞"的**第三份**抄本；`holes_off()`
                // 已在函数头提前返回，所以换成留一次 `hole_depth` 与原来的表达式逐位等价。
                let hd = hole_depth(w, tx, tz, h);
                if hd < 2 {
                    continue; // 1 格小凹 / 池底：保持原来画草地的观感
                }
                deep += 1;
                // 洞口地标：只在本连通块的代表格上排（同一洞口 = 1 个地标），
                // 落在洞外那侧的实地格；画不画得到由可见区裁掉（`marks` 只数真正画的）。
                if hole_mark_rep(w, tx, tz, h) {
                    if let Some((nx, nz)) = hole_mark_cell(w, tx, tz, h) {
                        if nx >= x0 && nx <= x1 && nz >= y0 && nz <= y1 {
                            // 调试打印开关必须 native-only：wasm 上 `env::var` 恒 Err，
                            // 留着就是每帧一次无谓 getenv（探针隔离门禁会红）。
                            #[cfg(not(target_arch = "wasm32"))]
                            HOLE_MARKS.with(|m| m.borrow_mut().push((nx, nz)));
                            marks += 1;
                        }
                    }
                }
                let p = cam.w2s(vec2(tx as f32 * TILE as f32, tz as f32 * TILE as f32));
                // 邻列在同一高度也是 Air → 洞还在延续，那一侧不画高光、也不画内倒角
                let inner = |dx: i32, dz: i32| w.block(tx + dx, h, tz + dz) == Block::Air;
                // 腔体事实（只读，`CaveInfo` 是数据层真值）：这一列下方有水洼 / 晶体
                let (wet, glow) = match caves.iter().find(|c| {
                    let (cx0, cz0, cx1, cz1) = c.chamber;
                    tx >= cx0 - 1 && tx <= cx1 + 1 && tz >= cz0 - 1 && tz <= cz1 + 1
                }) {
                    Some(c) => (
                        c.decor.puddles.iter().any(|&(x, _, z)| x == tx && z == tz),
                        c.lodes.iter().any(|&(x, _, z)| x == tx && z == tz),
                    ),
                    None => (false, false),
                };
                // 坑内深度切片：几何来自纯函数 `pit_bands`（单测在 `pit_band_tests`），
                // 这里只做一次归一化 → 屏幕像素的线性映射。每条带都在坑列内部画，
                // **坑的可见足迹不外扩** —— 这是"把已有的黑坑画细、不新增暗区"的口径。
                let open = (inner(0, -1), inner(0, 1), inner(-1, 0), inner(1, 0));
                for b in pit_bands(hd, open, wet, glow).iter() {
                    draw_rectangle(
                        p.x + px * b.u,
                        p.y + pxy * b.v,
                        px * b.w,
                        pxy * b.h,
                        Color::new(b.rgba[0], b.rgba[1], b.rgba[2], b.rgba[3]),
                    );
                }

                if !inner(0, -1) {
                    draw_rectangle(p.x, p.y, px, sh, HOLE_LIP);
                }
                if !inner(0, 1) {
                    draw_rectangle(p.x, p.y + pxy - sh, px, sh, HOLE_LIP);
                }
                if !inner(-1, 0) {
                    draw_rectangle(p.x, p.y, sw, pxy, HOLE_LIP);
                }
                if !inner(1, 0) {
                    draw_rectangle(p.x + px - sw, p.y, sw, pxy, HOLE_LIP);
                }
            }
        }
        cave_buf_put(caves);
        (cols, deep, marks, cav, deco)
    }

    /// 洞口地标统一绘制（`draw_holes` 排好队的那些格）。
    ///
    /// 全部走 `prop_quad` = 同一张 `prop_atlas`、与 ③.6 的景观立绘**相邻**绘制
    /// → 落在同一批里，`calls` 一个不涨（不新开纹理、不换材质、不加 uniform）。
    /// `bottom` 用 `tile_ph(cam)`（与地表 tile 同口径），底边严丝合缝贴在该格地面下沿。
    fn draw_hole_marks(&self, cam: &Cam2D) -> u32 {
        if holes_off() {
            return 0;
        }
        let px = TILE as f32 * cam.zoom;
        let pxy = tile_ph(cam);
        let mut n = 0u32;
        HOLE_MARKS.with(|m| {
            for &(nx, nz) in m.borrow().iter() {
                let p = cam.w2s(vec2(nx as f32 * TILE as f32, nz as f32 * TILE as f32));
                self.prop_quad(
                    P_HOLE_MARK,
                    HOLE_MARK_W,
                    HOLE_MARK_H,
                    p.x + px * 0.5,
                    p.y + pxy,
                    cam.zoom,
                );
                n += 1;
            }
        });
        n
    }

    /// 水面动态覆盖层（水波 / 荷叶 / 岸边浅滩）：只对可见水格逐帧画，不并入静态 mesh。
    fn draw_water_overlay(&self, w: &World, cam: &Cam2D, r: (i32, i32, i32, i32), t: f32) {
        let (x0, y0, x1, y1) = r;
        let px = TILE as f32 * cam.zoom;
        for tz in y0..=y1 {
            for tx in x0..=x1 {
                let h = w.height_at(tx, tz);
                if w.block(tx, h, tz) != Block::Water {
                    continue;
                }
                let p = cam.w2s(vec2(tx as f32 * TILE as f32, tz as f32 * TILE as f32));
                // 水波
                let a = 0.10 + 0.10 * (t * 1.7 + tx as f32 * 0.6 + tz as f32 * 0.4).sin().abs();
                draw_rectangle(p.x, p.y, px, px, Color::new(0.55, 0.75, 0.95, a));
                // 荷叶（靠 hash 稀疏分布）
                let lh = (tx.wrapping_mul(40503).wrapping_add(tz.wrapping_mul(2654435761u32 as i32))) as u32;
                if lh % 9 == 0 {
                    let ox = p.x + px * (0.2 + (lh >> 8) as f32 % 0.5);
                    let oy = p.y + px * (0.2 + (lh >> 14) as f32 % 0.5);
                    let r = px * 0.16;
                    draw_circle(ox, oy, r * 1.25, Color::new(0.20, 0.44, 0.24, 1.0));
                    draw_circle(ox, oy, r, Color::new(0.30, 0.58, 0.30, 1.0));
                    draw_rectangle(ox - r * 0.18, oy - r * 0.18, r * 0.36, r * 0.36, Color::new(0.95, 0.78, 0.55, 1.0));
                }
                // 浅滩：与水相邻的陆地格往水里压一圈浅色，做出"岸线"
                let shallow = Color::new(0.42, 0.68, 0.78, 0.55);
                let e = px * 0.22;
                for (dx, dz) in [(0i32, -1i32), (0, 1), (-1, 0), (1, 0)] {
                    let n = w.block(tx + dx, h, tz + dz);
                    if n == Block::Water {
                        continue;
                    }
                    match (dx, dz) {
                        (0, -1) => draw_rectangle(p.x, p.y, px, e, shallow),
                        (0, 1) => draw_rectangle(p.x, p.y + px - e, px, e, shallow),
                        (-1, 0) => draw_rectangle(p.x, p.y, e, px, shallow),
                        _ => draw_rectangle(p.x + px - e, p.y, e, px, shallow),
                    }
                }
            }
        }
    }

    /// 调试探针：同一帧把地表分别用「网格路径」「逐格路径」画进两张同尺寸 RT 并落盘，
    /// 然后直接退出进程（不打扰后续帧，也不去伪造恢复相机）。
    #[cfg(not(target_arch = "wasm32"))]
    fn ground_ab_probe(&self, w: &World, cam: &Cam2D, r: (i32, i32, i32, i32)) {
        let s = rt_scale();
        let (sw, sh) = (screen_width().max(1.0), screen_height().max(1.0));
        // 与 scene RT 同尺寸：`probe_scene_scale` 反查的就是这个比值，
        // 只有尺寸一致，路径里的 world→RT 量化 k 才和真实管线是同一套。
        let rtw = ((sw * s.x).round() as u32).max(1);
        let rth = ((sh * s.y).round() as u32).max(1);
        let mk_cam = |rt: &RenderTarget| Camera2D {
            zoom: vec2(2.0 / sw, -2.0 / sh),
            target: vec2(sw * 0.5, sh * 0.5),
            render_target: Some(rt.clone()),
            ..Default::default()
        };
        let rt_mesh = render_target(rtw, rth);
        rt_mesh.texture.set_filter(FilterMode::Nearest);
        let rt_tile = render_target(rtw, rth);
        rt_tile.texture.set_filter(FilterMode::Nearest);
        {
            let c = mk_cam(&rt_mesh);
            set_camera(&c);
            clear_background(BLACK);
            self.draw_ground_mesh(w, cam, r);
        }
        {
            let c = mk_cam(&rt_tile);
            set_camera(&c);
            clear_background(BLACK);
            self.draw_ground_tiles(w, cam, r);
        }
        set_default_camera();
        // GL 读回是下原点，两张都翻，compare 仍严格成立
        rt_mesh.texture.get_texture_data().export_png("/tmp/ab_mesh.png");
        rt_tile.texture.get_texture_data().export_png("/tmp/ab_tiles.png");
        println!(
            "[ab] ground mesh-vs-tiles rt={}x{} s=({:.6},{:.6}) rect={:?} -> /tmp/ab_mesh.png /tmp/ab_tiles.png",
            rtw, rth, s.x, s.y, r
        );
        std::process::exit(0);
    }

    /// chunk 网格路径：每 chunk 一次 `draw_mesh`。返回 (格数, draw_mesh 次数, 顶点数)。
    /// 全变体时两趟：先遍历所有 chunk 画主图集网格，再遍历所有 chunk 画溢出图集网格 ——
    /// 每趟只绑一次纹理，避免一格一切图集。tile 层是单一平铺层（格与格不重叠），
    /// 两趟不改变任何遮挡关系：层内顺序在视觉上不可分辨。
    fn draw_ground_mesh(&self, w: &World, cam: &Cam2D, r: (i32, i32, i32, i32)) -> (u32, u32, u32) {
        let Some(mat) = &self.ground_mat else {
            return (self.draw_ground_tiles(w, cam, r), 0, 0);
        };
        let (x0, y0, x1, y1) = r;
        // 相机只进 uniform：世界像素 → 场景像素（与 Cam2D::w2s 同式），网格本身不动。
        // 平移量用**吸附后**的相机中心：整块地表（全部 chunk 共用这一个 uniform）的位移
        // 因此恒为整数个 RT 像素 —— 采样相位跨帧恒定，白点/黑石子不再抖动；又因为只有
        // 一个统一平移量，相邻格之间不会出现 1px 缝。
        let s = rt_scale();
        let (k, t) = cam.k_trans();
        // 地表顶点是整数世界像素（格边界 16*tx），k = n/TILE 让每格正好 n 个 RT 像素，
        // 平移量 T 又和 `w2s` 用的是同一个整数 —— 网格与逐点 floor 落在同一张格子上。
        // xy 分轴：RT 的横纵缩放本来就不相等（整数截断），混用一个 s 会让纵向每格漂 0.03px。
        let xf = vec4(k.x / s.x, k.y / s.y, t.x / s.x, t.y / s.y);
        mat.set_uniform("u_xf", xf);
        if let Some(mx) = &self.ground_mat_x {
            mx.set_uniform("u_xf", xf);
        }
        let key = self.world_key(w);
        let tick = self.mesh_tick.get() + 1;
        self.mesh_tick.set(tick);
        let (cx0, cz0) = (x0.div_euclid(CHUNK), y0.div_euclid(CHUNK));
        let (cx1, cz1) = (x1.div_euclid(CHUNK), y1.div_euclid(CHUNK));
        let (mut draws, mut verts) = (0u32, 0u32);
        // 每帧最多新建 N 块 chunk mesh（N 可配，默认 2）。剩下的排队到后面几帧。
        // 因为有"预建一圈"（见下），真正进入视野的 chunk 早已烘好，预算不会拖慢画面；
        // 它只保证「跨 chunk 边界那一帧」不会因为同时烘 3~6 块而冒尖（单块实测 ≈0.3ms）。
        let budget0 = mesh_budget();
        let mut budget = budget0;
        gl_use_material(mat);
        {
            let mut cache = self.chunk_meshes.borrow_mut();
            // 先把本帧可见 chunk 全部烘好并打 LRU 时标（两趟共用同一份缓存，第二趟不再重建）
            // 外扩一圈 = lookahead：新 chunk 在"进入视野前"就建好，进入当帧零构建成本。
            for cz in (cz0 - 1)..=(cz1 + 1) {
                for cx in (cx0 - 1)..=(cx1 + 1) {
                    let in_view = cx >= cx0 && cx <= cx1 && cz >= cz0 && cz <= cz1;
                    let stale = match cache.get(&(cx, cz)) {
                        Some(cm) => cm.world_key != key || cm.cx != cx || cm.cz != cz,
                        None => true,
                    };
                    if stale {
                        // 可见区内的必须保证当帧可用；只有预建圈吃预算
                        if !in_view {
                            if budget == 0 {
                                continue;
                            }
                            budget -= 1;
                        }
                        if !cache.contains_key(&(cx, cz)) {
                            Self::evict_lru(&mut cache);
                        }
                        cache.insert((cx, cz), self.build_chunk_mesh(w, cx, cz, key, tick));
                    }
                    if let Some(cm) = cache.get_mut(&(cx, cz)) {
                        cm.last_use = tick;
                    }
                }
            }
            // 第一趟：主图集
            for cz in cz0..=cz1 {
                for cx in cx0..=cx1 {
                    if let Some(cm) = cache.get(&(cx, cz)) {
                        draw_mesh(&cm.mesh);
                        draws += 1;
                        verts += cm.mesh.vertices.len() as u32;
                    }
                }
            }
            // 第二趟：溢出图集（只有全变体档才可能有内容）。**必须换材质实例**，
            // 否则同一 pipeline 下的纹理会沿用主图集（见 `ground_mat_x` 字段注释）。
            if self.hd_extra_atlas.is_some() {
                if let Some(mx) = &self.ground_mat_x {
                    gl_use_material(mx);
                }
                for cz in cz0..=cz1 {
                    for cx in cx0..=cx1 {
                        if let Some(cm) = cache.get(&(cx, cz)) {
                            if let Some(me) = &cm.mesh_extra {
                                draw_mesh(me);
                                draws += 1;
                                verts += me.vertices.len() as u32;
                            }
                        }
                    }
                }
            }
        }
        gl_use_default_material();
        (verts / 4, draws, verts)
    }

    /// 失效判据：世界种子 + 图集档位（use_hd）。
    /// 地形对 (seed, cx, cz) 是确定性的，且运行期没有任何就地改写地形的入口
    /// （`World` 对外只读，`Chunk.pad` 只在 `tick` 里由 `Gen` 生成一次），
    /// 所以这两项相同就代表这块 chunk 的地表内容仍是同一份。
    /// 相机位置 / zoom / 屏幕尺寸都只进 uniform，不参与 key（也就不会因移动重建）。
    fn world_key(&self, w: &World) -> u64 {
        let mut k = w.seed() ^ 0x9E37_79B9_7F4A_7C15;
        if self.use_hd {
            k ^= 0x85EB_CA6B_2C1F_4E27;
        }
        k
    }

    /// 把一块 chunk 的 16×16 地表拼成两块 Mesh：顶点 = 世界像素坐标，uv = 图集 Rect 归一化，
    /// color = WHITE。每块只含一张图集（主图集 / 溢出图集各一块），绘制时整块一次 draw_mesh。
    fn build_chunk_mesh(&self, w: &World, cx: i32, cz: i32, key: u64, tick: u64) -> ChunkMesh {
        let mut verts: Vec<Vertex> = Vec::with_capacity(256 * 4);
        let mut idx: Vec<u16> = Vec::with_capacity(256 * 6);
        let mut verts_x: Vec<Vertex> = Vec::with_capacity(256 * 4);
        let mut idx_x: Vec<u16> = Vec::with_capacity(256 * 6);
        let (tex, tex_w, tex_h) = if self.use_hd {
            let (tw, th) = (self.hd_atlas.width(), self.hd_atlas.height());
            (&self.hd_atlas, tw, th)
        } else {
            let (tw, th) = (self.atlas.tex.width(), self.atlas.tex.height());
            (&self.atlas.tex, tw, th)
        };
        let (tw, th) = (tex_w.max(1.0), tex_h.max(1.0));
        // 溢出图集尺寸（512×64）与主图集（512×256）不同，uv 归一化必须各按各的分母
        let (xtw, xth) = match &self.hd_extra_atlas {
            Some(x) => (x.width().max(1.0), x.height().max(1.0)),
            None => (1.0, 1.0),
        };
        let tsz = TILE as f32;
        for tz in (cz * CHUNK)..((cz + 1) * CHUNK) {
            for tx in (cx * CHUNK)..((cx + 1) * CHUNK) {
                // 地表取块：**唯一来源** `ground_tile_of`（见该函数头的两次事故）。
                // 逐格 legacy 路径（`draw_ground_tiles`）调的是同一支。
                let (b, hole) = ground_tile_of(w, tx, tz);
                if hole {
                    continue; // 洞口：不铺 tile，交给 `draw_holes` 覆盖层画成洞
                }
                let hd = if self.use_hd { Self::tile_kind_hd(b, tx, tz) } else { None };
                // (源矩形, 是否溢出章)：32 版路径永远落在主图集
                let (src, extra) = match hd {
                    Some((k, v)) => Self::hd_tile_src(k, v),
                    None => match self.tile_src(b, tx, tz) {
                        Some(src) => (src, false),
                        None => continue,
                    },
                };
                let (vw, vh) = if extra { (xtw, xth) } else { (tw, th) };
                // 内缩半个纹素（`inset_half_texel` 有完整根因）：端点顶在槽位边界时，
                // 落在共享像素行上的片元会取到槽位外的 texel → 每行 tile 底边一条横线。
                let isrc = inset_half_texel(src);
                let (u0, v0) = (isrc.x / vw, isrc.y / vh);
                let (u1, v1) = ((isrc.x + isrc.w) / vw, (isrc.y + isrc.h) / vh);
                let (ax, ay) = (tx as f32 * tsz, tz as f32 * tsz);
                let (bx, by) = (ax + tsz, ay + tsz);
                // 两个顶点缓冲各用自己的基址，索引不跨界
                let (vs, is) = if extra { (&mut verts_x, &mut idx_x) } else { (&mut verts, &mut idx) };
                let base = vs.len() as u16;
                vs.push(Vertex::new(ax, ay, 0.0, u0, v0, WHITE));
                vs.push(Vertex::new(bx, ay, 0.0, u1, v0, WHITE));
                vs.push(Vertex::new(bx, by, 0.0, u1, v1, WHITE));
                vs.push(Vertex::new(ax, by, 0.0, u0, v1, WHITE));
                is.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
            }
        }
        let mesh_extra = if verts_x.is_empty() {
            None
        } else {
            Some(Mesh {
                vertices: verts_x,
                indices: idx_x,
                texture: self.hd_extra_atlas.as_ref().map(|x| x.clone()),
            })
        };
        ChunkMesh {
            cx,
            cz,
            world_key: key,
            mesh: Mesh {
                vertices: verts,
                indices: idx,
                texture: Some(tex.clone()),
            },
            mesh_extra,
            last_use: tick,
        }
    }

    /// 缓存装满时淘汰最久未用的那块
    fn evict_lru(cache: &mut std::collections::HashMap<(i32, i32), ChunkMesh>) {
        if cache.len() < MESH_CACHE_MAX {
            return;
        }
        let mut worst: Option<((i32, i32), u64)> = None;
        for (k, v) in cache.iter() {
            if worst.map(|(_, t)| v.last_use < t).unwrap_or(true) {
                worst = Some((*k, v.last_use));
            }
        }
        if let Some((k, _)) = worst {
            cache.remove(&k);
        }
    }

    /// 房子：因为屋顶在"地形高度+3~5 层"，必须先扫描再画。
    /// 做法：找到所有"上方有屋顶"的格，取左上角，向右/下扩展出 footprint，按底边 z 排序绘制。
    fn draw_houses(&self, w: &World, cam: &Cam2D) {
        let (x0, y0, x1, y1) = cam.visible_tile_rect();
        let px = TILE as f32 * cam.zoom;
        // 屋顶位图：`roof_top` 本身要扫 8 层方块，旧写法对每个可见格算 3 次（自身 + 左 + 上）
        // → 一屏 1536 格 ≈ 4.6k 次、约 1 万次 `block` 探测。这里先按「可见区 + 1 格外扩」
        // 算一遍位图（≈1.6k 次），邻居判定直接查位图；只有房屋尺寸扩展（±8 格、每屏仅几栋）
        // 才回落到直接查询。位图与房子表都复用缓冲，移动时不产生堆分配。
        let (mx0, my0, mx1, my1) = (x0 - 1, y0 - 1, x1 + 1, y1 + 1);
        let mw = (mx1 - mx0 + 1).max(1) as usize;
        let mh = (my1 - my0 + 1).max(1) as usize;
        let mut mask = self.roof_mask.borrow_mut();
        mask.clear();
        mask.reserve(mw * mh);
        for tz in my0..=my1 {
            for tx in mx0..=mx1 {
                mask.push(roof_top(w, tx, tz) as u8);
            }
        }
        let roof_cached = |tx: i32, tz: i32| -> bool {
            if tx < mx0 || tx > mx1 || tz < my0 || tz > my1 {
                return roof_top(w, tx, tz);
            }
            mask[((tz - my0) as usize) * mw + (tx - mx0) as usize] != 0
        };
        let mut houses = self.house_buf.borrow_mut();
        houses.clear();
        for tz in y0..=y1 {
            for tx in x0..=x1 {
                if !roof_cached(tx, tz) {
                    continue;
                }
                // 左上角：左边和上边都没有屋顶
                if roof_cached(tx - 1, tz) || roof_cached(tx, tz - 1) {
                    continue;
                }
                let mut wd = 1;
                while wd < 9 && roof_cached(tx + wd, tz) {
                    wd += 1;
                }
                let mut hd = 1;
                while hd < 9 && roof_cached(tx, tz + hd) {
                    hd += 1;
                }
                houses.push((tx, tz, wd, hd));
            }
        }
        houses.sort_by_key(|(_, tz, _, hd)| *tz + *hd);
        for &(tx, tz, wd, hd) in houses.iter() {
            let p = cam.w2s(vec2(tx as f32 * TILE as f32, tz as f32 * TILE as f32));
            let idx = ((tx * 7 + tz * 13).unsigned_abs() as usize) % self.roof_tiles.len();
            let total_w = px * wd as f32;
            let total_h = px * hd as f32;
            // 屋檐投影
            draw_rectangle(p.x + px * 0.12, p.y + total_h, total_w - px * 0.24, px * 0.26,
                Color::new(0.0, 0.0, 0.0, 0.20));
            // 墙体（外圈 0.6 格厚）
            let wt = px * 0.6;
            draw_rectangle(p.x, p.y, total_w, total_h, art::PLANK);
            let hd_house = self.use_hd && cam.zoom >= 1.0;
            // 32 版：图集切片 8px 步进；HD 版：整张 64×64 纹理按 1 格步进（同世界尺寸，密度翻倍）
            let tile_w = if hd_house { px } else { 8.0 * cam.zoom };
            let mut wy = p.y;
            while wy < p.y + total_h - 0.5 {
                let mut wx = p.x;
                while wx < p.x + total_w - 0.5 {
                    let tw = tile_w.min(p.x + total_w - wx);
                    let th = tile_w.min(p.y + total_h - wy);
                    if tw > 1.0 && th > 1.0 {
                        if hd_house {
                            draw_texture_ex(
                                &self.house_wall_hd,
                                wx,
                                wy,
                                WHITE,
                                DrawTextureParams {
                                    dest_size: Some(vec2(tw, th)),
                                    ..Default::default()
                                },
                            );
                        } else {
                            draw_texture_ex(
                                &self.atlas.tex,
                                wx,
                                wy,
                                WHITE,
                                DrawTextureParams {
                                    dest_size: Some(vec2(tw, th)),
                                    source: Some(self.atlas.wall),
                                    ..Default::default()
                                },
                            );
                        }
                    }
                    wx += tile_w;
                }
                wy += tile_w;
            }
            // 屋顶平铺（内缩 0.6 格）
            let rx = p.x + wt;
            let ry = p.y + wt;
            let rw = total_w - wt * 2.0;
            let rh = total_h - wt * 2.0;
            if rw > 2.0 && rh > 2.0 {
                draw_rectangle(rx, ry, rw, rh, art::ROOF_RED);
                let mut y2 = ry;
                while y2 < ry + rh - 0.5 {
                    let mut x2 = rx;
                    while x2 < rx + rw - 0.5 {
                        let tw = tile_w.min(rx + rw - x2);
                        let th = tile_w.min(ry + rh - y2);
                        if tw > 1.0 && th > 1.0 {
                            if hd_house {
                                let t = &self.house_roof_hd[idx % self.house_roof_hd.len()];
                                draw_texture_ex(
                                    t,
                                    x2,
                                    y2,
                                    WHITE,
                                    DrawTextureParams {
                                        dest_size: Some(vec2(tw, th)),
                                        ..Default::default()
                                    },
                                );
                            } else {
                                draw_texture_ex(
                                    &self.atlas.tex,
                                    x2,
                                    y2,
                                    WHITE,
                                    DrawTextureParams {
                                        dest_size: Some(vec2(tw, th)),
                                        source: Some(self.atlas.roof[idx % self.atlas.roof.len()]),
                                        ..Default::default()
                                    },
                                );
                            }
                        }
                        x2 += tile_w;
                    }
                    y2 += tile_w;
                }
                // 屋脊
                draw_rectangle(rx, ry + rh * 0.5 - px * 0.08, rw, px * 0.16, Color::new(0.18, 0.13, 0.10, 0.85));
            }
            // 门（用 door_tile 贴在底边中央，宽度 1.4 格）
            let door_w = px * 1.4;
            let dw = self.door_tile.width() * cam.zoom;
            let dh = self.door_tile.height() * cam.zoom;
            let _ = (door_w, dw);
            let door_tex = if hd_house {
                &self.house_door_hd
            } else {
                &self.door_tile
            };
            draw_texture_ex(
                door_tex,
                p.x + total_w * 0.5 - px * 0.7,
                p.y + total_h - px * 1.5,
                WHITE,
                DrawTextureParams {
                    dest_size: Some(vec2(px * 1.4, px * 1.5)),
                    ..Default::default()
                },
            );
            let _ = dh;
            // 两扇窗（左右各一，位于墙面中上部）
            let win_size = px * 1.1;
            let wy2 = p.y + px * 1.9;
            // 夜里用"亮窗"素材（HD），32 版保持原样
            let night_lit = self.daylight < 0.45;
            let win_tex = if hd_house {
                if night_lit {
                    &self.house_window_lit_hd
                } else {
                    &self.house_window_hd
                }
            } else {
                &self.window_tile
            };
            for wx2 in [p.x + px * 0.55, p.x + total_w - px * 1.65] {
                draw_texture_ex(
                    win_tex,
                    wx2,
                    wy2,
                    WHITE,
                    DrawTextureParams {
                        dest_size: Some(vec2(win_size, win_size)),
                        ..Default::default()
                    },
                );
            }
        }
    }

    // ------------------------------------------------------------ 实体

    /// 云影：几片缓慢漂移的大暗斑，给地面加"天气"层次（画在世界之上、实体之下）
    pub fn draw_clouds(&self, cam: &Cam2D, t: f32) {
        let w = screen_width();
        let h = screen_height();
        let n_clouds = if self.quality >= 1.2 { 5 } else if self.quality >= 0.9 { 4 } else { 2 };
        for i in 0..n_clouds {
            let fi = i as f32;
            let speed = 9.0 + fi * 4.0;
            let cx = ((t * speed + fi * 620.0) % (w + 900.0)) - 450.0;
            let cy = h * (0.18 + 0.2 * fi) + (t * 0.6 + fi).sin() * 26.0;
            let rx = (170.0 + fi * 60.0) * cam.zoom * 0.7;
            let ry = rx * 0.52;
            // 用三层椭圆叠出柔边
            let layers = if self.quality < 0.8 { 1 } else { 3 };
            for k in 0..layers {
                let a = 0.055 - k as f32 * 0.015;
                draw_ellipse(cx, cy, rx * (1.0 - k as f32 * 0.18), ry * (1.0 - k as f32 * 0.18), 0.0,
                    Color::new(0.0, 0.0, 0.0, a));
            }
        }
    }

    pub fn draw_entities(&self, g: &Game, cam: &Cam2D, t: f32) {
        // 同上：实体层吸附也依赖本帧的渲染像素尺寸
        self.refresh_scale();
        let cam = &cam.temp_pin().aligned();
        let px = TILE as f32 * cam.zoom;

        // 传送门
        for po in g.portals.iter() {
            let p = cam.w2s_ent(vec2(po.pos.x * TILE as f32, po.pos.z * TILE as f32));
            // HD 传送门：源 64×96、枢轴 = 底边中心 (32,96)，dest 取旧版世界占位 32×48 × zoom，
            // 底边中点对齐该格地面中点 —— 与 32 版同一套贴地公式，占地与脚位逐像素一致。
            // 素材自带接地暗影，故 HD 路径不再叠额外光斑/阴影层；`use_hd=false` 整条回退 32 版。
            let hd_portal = self.use_hd && self.portal_hd.len() >= 3;
            let tex = if hd_portal {
                &self.portal_hd[(((t * 6.0) as i32).rem_euclid(3)) as usize]
            } else {
                match ((po.anim * 4.0) as u32) % 3 {
                    0 => &self.portal_a,
                    1 => &self.portal_b,
                    _ => &self.portal_c,
                }
            };
            let (w, h) = if hd_portal {
                (PORTAL_W_WORLD * cam.zoom, PORTAL_H_WORLD * cam.zoom)
            } else {
                (tex.width() * cam.zoom, tex.height() * cam.zoom)
            };
            if !hd_portal {
                let glow = 0.14 + 0.10 * (po.anim * 3.0).sin().abs();
                draw_circle(p.x, p.y, px * 1.1, Color::new(0.62, 0.36, 0.92, glow));
            }
            draw_texture_ex(
                tex,
                p.x - w * 0.5,
                p.y - h + px * 0.8,
                WHITE,
                DrawTextureParams { dest_size: Some(vec2(w, h)), ..Default::default() },
            );
        }

        // 宝箱
        for c in g.chests.iter() {
            let p = cam.w2s_ent(vec2(c.pos.x * TILE as f32, c.pos.z * TILE as f32));
            // HD 宝箱：源图 64×64，dest 尺寸一律 /2 —— 世界占位、贴地脚位与 32 版逐像素一致，
            // 只是源更密。`use_hd=false` 时整条路径回退到 32 版贴图。
            let hd_chest = self.use_hd && !self.chest_open_hd.is_empty();
            let (tex, div) = if hd_chest {
                if !c.opened {
                    (&self.chest_closed_hd, 2.0)
                } else if c.anim < 0.35 {
                    // 开盖瞬间：最强金光帧
                    (&self.chest_open_hd[2], 2.0)
                } else {
                    // 静置：最弱金光帧（对应 32 版 chest_open 无光柱）
                    (&self.chest_open_hd[0], 2.0)
                }
            } else if !c.opened {
                (&self.chest_closed, 1.0)
            } else if c.anim < 0.35 {
                (&self.chest_open_fx, 1.0)
            } else {
                (&self.chest_open, 1.0)
            };
            let w = tex.width() * cam.zoom / div;
            let h = tex.height() * cam.zoom / div;
            // 未开时轻微呼吸光
            if !c.opened {
                let glow = 0.10 + 0.08 * (c.anim * 2.2).sin().abs();
                draw_circle(p.x, p.y, px * 0.9, Color::new(1.0, 0.85, 0.3, glow));
            }
            draw_texture_ex(
                tex,
                p.x - w * 0.5,
                p.y - h + px * 0.62,
                WHITE,
                DrawTextureParams {
                    dest_size: Some(vec2(w, h)),
                    ..Default::default()
                },
            );
        }

        // 掉落物
        for d in g.drops.iter() {
            let p = cam.w2s_ent(vec2(d.pos.x * TILE as f32, d.pos.z * TILE as f32));
            let bob = (t * 3.0 + d.pos.x).sin() * 2.0 * cam.zoom;
            let s = 6.0 * cam.zoom;
            let c = if d.kind == crate::game::DropKind::Gear {
                match d.quality {
                    2 => Color::new(1.0, 0.72, 0.20, 1.0), // 传说·金
                    1 => Color::new(0.55, 0.72, 1.0, 1.0),  // 稀有·蓝
                    _ => Color::new(0.72, 0.64, 0.50, 1.0), // 普通·灰
                }
            } else {
                d.kind.color()
            };
            if d.quality == 2 {
                draw_circle(p.x, p.y + bob, s * 1.1, Color::new(1.0, 0.72, 0.20, 0.22));
            }
            draw_rectangle(p.x - s * 0.5, p.y - s * 0.5 + bob, s, s, c);
            draw_rectangle(p.x - s * 0.16, p.y - s * 0.9 + bob, s * 0.32, s * 0.32, Color::new(1.0, 1.0, 0.92, 0.9));
        }

        // 投射物
        // `XSJ_DBG_PROJ` 是调试开关：**在每帧绘制路径里**，wasm 上 `env::var` 恒 Err，
        // 所以以前每帧都空转一次 getenv（探针隔离台账里的 34 条遗留之一）。
        // 这里给它上 cfg + wasm 侧同值常量（`false`），行为完全不变、每帧少一次无谓调用。
        #[cfg(not(target_arch = "wasm32"))]
        let dbg_proj = std::env::var("XSJ_DBG_PROJ").is_ok();
        #[cfg(target_arch = "wasm32")]
        let dbg_proj = false;
        if dbg_proj && !g.projectiles.is_empty() {
            let v: Vec<String> = g.projectiles.iter().map(|pr| {
                let p = cam.w2s_ent(vec2(pr.pos.x * TILE as f32, pr.pos.z * TILE as f32));
                format!("k{}@({:.0},{:.0})", pr.kind, p.x, p.y)
            }).collect();
            eprintln!("[dbgproj] n={} {}", g.projectiles.len(), v.join(" "));
        }
        for pr in g.projectiles.iter() {
            let p = cam.w2s_ent(vec2(pr.pos.x * TILE as f32, pr.pos.z * TILE as f32));
            let r = 5.0 * cam.zoom;
            // HD 投射物：源 32×32、中心枢轴 (16,16)、朝 +X。旧版占位是半径 5×zoom 的圆，
            // 故 HD 用同一外接方框 (2r × 2r) 居中绘制 —— dest 尺寸与旧版逐像素一致，
            // 朝向仍按素材约定（+X，整条路径不旋转），只是源更密。
            // `use_hd=false`（XSJ_NO_HD=1）时整条路径回退到原来的双圆绘制。
            let hd = if self.use_hd && self.proj_hd.len() >= 8 {
                let f = if (t * 10.0) as u32 % 2 == 0 { 0 } else { 1 };
                Some(&self.proj_hd[Self::proj_hd_slot(pr.kind) + f])
            } else {
                None
            };
            match hd {
                Some(tex) => {
                    let d = r * 2.0;
                    draw_texture_ex(
                        tex,
                        p.x - d * 0.5,
                        p.y - d * 0.5,
                        WHITE,
                        DrawTextureParams { dest_size: Some(vec2(d, d)), ..Default::default() },
                    );
                }
                None => {
                    draw_circle(p.x, p.y, r, Color::new(1.0, 0.62, 0.24, 0.95));
                    draw_circle(p.x, p.y, r * 0.5, Color::new(1.0, 0.94, 0.75, 0.95));
                }
            }
        }

        // 怪物 + 玩家 + NPC，按 y 排序做前后遮挡（`DrawWho` 在模块级，见下方）
        // 「最近的活怪」只算一次（画循环里逐个算会 O(n²)）
        let mut nearest: Option<(usize, f32)> = None;
        for (i, m) in g.monsters.iter().enumerate() {
            if m.state == AiState::Dead {
                continue;
            }
            let d = crate::game::flat_dist(m.pos, g.player.pos);
            if nearest.map(|(_, bd)| d < bd).unwrap_or(true) {
                nearest = Some((i, d));
            }
        }
        let mut list = self.entity_buf.borrow_mut();
        list.clear();
        for (i, m) in g.monsters.iter().enumerate() {
            if m.state == AiState::Dead {
                continue;
            }
            list.push((m.pos.z, DrawWho::Monster(i)));
        }
        list.push((g.player.pos.z, DrawWho::Player));
        for (i, n) in g.npcs.iter().enumerate() {
            list.push((n.pos.z, DrawWho::Npc(i)));
        }
        list.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));

        for (_, who) in list.iter().copied() {
            match who {
                DrawWho::Monster(i) => {
                    let m = &g.monsters[i];
                    let p = cam.w2s_ent(vec2(m.pos.x * TILE as f32, m.pos.z * TILE as f32));
                    let frame = ((m.anim * 6.0) as u8) % 2;
                    let tex = self.monster_tex(m.kind, frame);
                    // 世界尺寸按旧版口径取值（HD 纹理像素翻倍，这里折算回去），站位/碰撞/遮挡不变
                    let ms = Self::monster_world_size(Self::monster_kind_u8(m.kind));
                    let w = ms * cam.zoom;
                    // 目标提示环：只给"最近的那只"，且只在攻击范围附近才画
                    if let Some(true_idx) = nearest.map(|(idx, _)| idx) {
                        if true_idx == i {
                            if let Some(in_range) = Self::target_hint(nearest.unwrap().1, 3.9, 6.5) {
                                let t = get_time() as f32;
                                let a = if in_range {
                                    0.34 + 0.20 * (t * 5.0).sin().abs()
                                } else {
                                    0.16
                                };
                                let col = if in_range {
                                    Color::new(1.0, 0.82, 0.25, a)
                                } else {
                                    Color::new(0.75, 0.75, 0.80, a)
                                };
                                Self::ground_ring(
                                    vec2(p.x, p.y + px * 0.55),
                                    w * 0.52,
                                    col,
                                    16,
                                );
                            }
                        }
                    }
                    let h = ms * cam.zoom;
                    // 受击白闪：**只提亮度、不改色相**（旧版是 (1.0,0.85,0.85) 的粉色偏移）。
                    // 顶点色 >1 会在光栅化后饱和到白，等效"叠白"；强度跟 `m.flash`（game 侧只读字段）。
                    let f = m.flash.clamp(0.0, 1.0);
                    let boost = 1.0 + 2.2 * f;
                    let col = if f > 0.0 {
                        Color::new(boost, boost, boost, 1.0)
                    } else if m.elite {
                        // 精英染色：整体偏金（R 不变、G 略降、B 明显降），受击白闪时照旧纯白
                        Color::new(1.0, 0.90, 0.55, 1.0)
                    } else if m.treasure {
                        // 宝箱怪：偏青金（和精英的金色区分开，避免"两种特殊怪长得一样"）
                        Color::new(0.72, 1.0, 0.72, 1.0)
                    } else {
                        WHITE
                    };
                    draw_texture_ex(
                        tex,
                        p.x - w * 0.5,
                        p.y - h + px * 0.75,
                        col,
                        DrawTextureParams {
                            dest_size: Some(vec2(w, h)),
                            flip_x: m.yaw.cos() < 0.0,
                            ..Default::default()
                        },
                    );
                    // 受击闪白（手感层）：紧跟本体精灵后叠一层同尺寸白色四边形，
                    // alpha = flash*0.85 随 1→0 衰减；只盖本体绘制矩形，不盖整格。
                    // 位置贴着精灵画、不插队，所以 z 排序与同纹理合批顺序都不动。
                    if m.flash > 0.0 && !NO_FLASH.with(|v| *v) {
                        let a = m.flash.clamp(0.0, 1.0) * 0.85;
                        draw_rectangle(
                            p.x - w * 0.5,
                            p.y - h + px * 0.75,
                            w,
                            h,
                            Color::new(1.0, 1.0, 1.0, a),
                        );
                    }
                    // 特殊怪标记：精英=金「精英」，宝箱怪=青「宝」（形状一样，颜色与字区分）
                    if (m.elite || m.treasure) && m.state != AiState::Dead {
                        let tag = if m.treasure { "宝" } else { "精英" };
                        let tag_col = if m.treasure {
                            Color::new(0.70, 1.0, 0.72, 0.95)
                        } else {
                            Color::new(1.0, 0.86, 0.35, 0.95)
                        };
                        let ts = (9.5 * cam.zoom).clamp(10.0, 16.0);   // 下限 10px：8px 的中文在手机上读不出
                        let tw = measure_text(tag, None, ts as u16, 1.0).width;
                        let tx = p.x - tw * 0.5;
                        let ty = p.y - h + px * 0.75 - 12.0 * cam.zoom;
                        draw_text(tag, tx + 1.0, ty + 1.0, ts, Color::new(0.0, 0.0, 0.0, 0.8));
                        draw_text(tag, tx, ty, ts, tag_col);
                        // 头顶再给一个小三角：文字在低缩放下可能读不清，形状一眼能认出
                        let cs = (5.0 * cam.zoom).clamp(4.0, 8.0);
                        let cx = p.x;
                        let cy = ty - cs * 1.4;
                        draw_triangle(
                            vec2(cx, cy),
                            vec2(cx - cs, cy - cs * 1.5),
                            vec2(cx + cs, cy - cs * 1.5),
                            tag_col,
                        );
                    }
                    // 血条
                    let frac = (m.hp / m.hp_max).clamp(0.0, 1.0);
                    if frac < 0.999 {
                        let bw = w * 0.7;
                        let bx = p.x - bw * 0.5;
                        let by = p.y - h + px * 0.75 - 6.0 * cam.zoom;
                        draw_rectangle(bx, by, bw, 3.0 * cam.zoom, Color::new(0.1, 0.08, 0.1, 0.8));
                        draw_rectangle(
                            bx,
                            by,
                            bw * frac,
                            3.0 * cam.zoom,
                            if frac > 0.4 {
                                Color::new(0.80, 0.22, 0.20, 1.0)
                            } else {
                                Color::new(0.92, 0.52, 0.22, 1.0)
                            },
                        );
                    }
                }
                DrawWho::Player => {
                    let pl = &g.player;
                    let p = cam.w2s_ent(vec2(pl.pos.x * TILE as f32, pl.pos.z * TILE as f32));
                    let dir = if pl.yaw.cos().abs() > pl.yaw.sin().abs() {
                        if pl.yaw.cos() > 0.0 { 3 } else { 2 }
                    } else if pl.yaw.sin() > 0.0 {
                        0
                    } else {
                        1
                    };
                    let frame = if pl.moving { ((pl.anim_t * 6.0) as u8) % 2 } else { 0 };
                    let tex = self.player_tex(dir, frame);
                    // 固定用旧版世界占位（32×44）；HD 是 64×88，绘制时按同一世界尺寸折算
                    let w = PLAYER_W_WORLD * cam.zoom;
                    let h = PLAYER_H_WORLD * cam.zoom;
                    let col = if pl.hurt > 0.0 {
                        Color::new(1.0, 0.8, 0.8, 1.0)
                    } else if pl.dead {
                        Color::new(0.7, 0.7, 0.7, 0.7)
                    } else {
                        WHITE
                    };
                    // 脚下光环（可读性）
                    draw_circle(p.x, p.y, px * 0.75, Color::new(0.95, 0.80, 0.25, 0.16));
                    draw_texture_ex(
                        tex,
                        p.x - w * 0.5,
                        p.y - h + px * 0.75,
                        col,
                        DrawTextureParams {
                            dest_size: Some(vec2(w, h)),
                            ..Default::default()
                        },
                    );
                    // HD 武器：源 64×64、透明底、刃朝上、握把枢轴 (32,52)。
                    // dest 固定取 WEAPON_W_WORLD × zoom（= 32 版武器精灵画布 32×32，只换密度），
                    // 枢轴对到角色右手握持点 —— 武器世界占位/大小与 32 版同口径，不会变大或漂移；
                    // 朝向按挥击角旋转（枢轴在手上，故挥动以角色为中心）。
                    // `use_hd=false`（XSJ_NO_HD=1）时这一层不画，画面与改动前逐像素一致。
                    let swing_t = if pl.swing > 0.0 {
                        1.0 - (pl.swing / crate::game::SWING_DUR).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let aim = if pl.swing > 0.0 { pl.yaw + (swing_t - 0.5) * 2.2 } else { pl.yaw };
                    let wframe = if pl.swing > 0.0 {
                        (swing_t * 2.0) as u32 % 2
                    } else {
                        (t * 1.6) as u32 % 2
                    };
                    if !pl.dead {
                        if let Some(wtex) = self.weapon_hd_tex(pl.class.index() as u8, wframe as u8) {
                            let d = WEAPON_W_WORLD * cam.zoom;
                            let s = d / 64.0;
                            let pivot = vec2(WEAPON_PIVOT_SRC.x * s, WEAPON_PIVOT_SRC.y * s);
                            let grip = vec2(
                                p.x + WEAPON_GRIP_WORLD.x * cam.zoom,
                                p.y + WEAPON_GRIP_WORLD.y * cam.zoom,
                            );
                            // macroquad 的 `pivot` 是**绝对屏幕坐标**（缺省 = dest 矩形中心），
                            // 所以把它设成握持点本身，旋转就严格绕握把枢轴进行。
                            draw_texture_ex(
                                wtex,
                                grip.x - pivot.x,
                                grip.y - pivot.y,
                                col,
                                DrawTextureParams {
                                    dest_size: Some(vec2(d, d)),
                                    rotation: aim + std::f32::consts::FRAC_PI_2,
                                    pivot: Some(grip),
                                    ..Default::default()
                                },
                            );
                        }
                    }
                    // 挥击弧形
                    if pl.swing > 0.0 {
                        let k = (pl.swing / crate::game::SWING_DUR).clamp(0.0, 1.0);
                        // 挥击进度 0→1（swing 从 SWING_DUR 递减到 0）
                        let prog =
                            (1.0 - k).clamp(0.0, 1.0);
                        // HD 挥击弧：源 96×96、弧心枢轴 (48,48)、素材朝上（-Y）向 +X 扫出、3 帧递进。
                        //  · 弧心对到**玩家精灵中心**（精灵矩形中心，不是脚点），按挥击方向旋转；
                        //  · 素材基准方向 = 正上方，故 rotation = yaw + π/2 让弧正对挥击方向；
                        //  · 拖尾 alpha 已烘进贴图 → 一律 WHITE 直画，不乘任何全局 alpha / 受击色，
                        //    否则半透明拖尾会被再压暗到看不见；
                        //  · frame 按挥击进度取 0/1/2（头角递进 + 末帧散开）。
                        // `use_hd=false`（XSJ_NO_HD=1）或非近战职业 → 整条回退到下面的 32 版光点弧，
                        // 画面与改动前逐像素一致。
                        let hd = slash_kind_for(pl.class).and_then(|kd| {
                            let f = (prog * 3.0).min(2.999) as u8;
                            self.slash_hd_tex(kd, f)
                        });
                        if let Some(tex) = hd {
                            let d = SLASH_W_WORLD * cam.zoom;
                            // 精灵绘制矩形 = (p.y - h + px*0.75) 起、高 h → 中心如下
                            let center = vec2(p.x, p.y - h * 0.5 + px * 0.75);
                            draw_texture_ex(
                                tex,
                                center.x - d * 0.5,
                                center.y - d * 0.5,
                                WHITE,
                                DrawTextureParams {
                                    dest_size: Some(vec2(d, d)),
                                    rotation: pl.yaw + std::f32::consts::FRAC_PI_2,
                                    pivot: Some(center),
                                    ..Default::default()
                                },
                            );
                        } else {
                            let r = px * 1.6;
                            let a0 = pl.yaw - 0.9;
                            let a1 = pl.yaw + 0.9;
                            let steps = 7;
                            for i in 0..steps {
                                let a = a0 + (a1 - a0) * (i as f32 / steps as f32);
                                let rr = r * (0.55 + 0.45 * k);
                                draw_circle(
                                    p.x + a.cos() * rr,
                                    p.y + a.sin() * rr,
                                    2.5 * cam.zoom,
                                    Color::new(1.0, 0.97, 0.85, 0.55 * k),
                                );
                            }
                        }
                    }
                }
                DrawWho::Npc(i) => {
                    let n = &g.npcs[i];
                    let p = cam.w2s_ent(vec2(n.pos.x * TILE as f32, n.pos.z * TILE as f32));
                    let bob = (n.bob * 2.0).sin() * 1.5 * cam.zoom;
                    let col = match n.kind {
                        crate::game::NpcKind::Smith => Color::new(0.44, 0.30, 0.22, 1.0),
                        crate::game::NpcKind::Merchant => Color::new(0.22, 0.40, 0.42, 1.0),
                    };
                    draw_rectangle(p.x - px * 0.28, p.y - px * 0.9 + bob, px * 0.56, px * 0.9, col);
                    draw_rectangle(p.x - px * 0.22, p.y - px * 1.25 + bob, px * 0.44, px * 0.4, art::SKIN);
                    draw_rectangle(p.x - px * 0.28, p.y - px * 1.35 + bob, px * 0.56, px * 0.16, Color::new(0.18, 0.15, 0.12, 1.0));
                    // 交互提示
                    let near = crate::game::npc::nearest(g).map(|(k, d)| k == i && d < 2.8).unwrap_or(false);
                    if near {
                        let pulse = 0.6 + 0.4 * (n.bob * 3.0).sin().abs();
                        draw_rectangle(
                            p.x - 2.0 * cam.zoom,
                            p.y - px * 1.55 + bob,
                            4.0 * cam.zoom,
                            4.0 * cam.zoom,
                            Color::new(0.98, 0.80, 0.22, pulse),
                        );
                    }
                }
            }
        }

        // 技能扩散环（世界单位 → 屏幕像素）
        for ring in g.rings.iter() {
            let k = 1.0 - (ring.life / ring.max_life).clamp(0.0, 1.0);
            let rr_world = ring.r0 + (ring.r1 - ring.r0) * k;
            let rr = rr_world * TILE as f32 * cam.zoom;
            let p = cam.w2s_ent(vec2(ring.pos.x * TILE as f32, ring.pos.z * TILE as f32));
            let a = (1.0 - k) * ring.color.a;
            let lw = (ring.width * cam.zoom).max(1.5);
            draw_circle_lines(p.x, p.y, rr, lw, Color::new(ring.color.r, ring.color.g, ring.color.b, a));
            draw_circle_lines(
                p.x,
                p.y,
                (rr - lw * 2.0).max(1.0),
                lw * 0.6,
                Color::new(1.0, 1.0, 1.0, a * 0.45),
            );
        }

        // 粒子（低档隔一个画一个，减半）
        let particle_step = if self.quality < 0.8 { 2 } else { 1 };
        for (pi, pt) in g.particles.iter().enumerate() {
            if particle_step > 1 && pi % particle_step != 0 {
                continue;
            }
            let p = cam.w2s_ent(vec2(pt.pos.x * TILE as f32, pt.pos.z * TILE as f32));
            let k = (pt.life / pt.max).clamp(0.0, 1.0);
            let s = (pt.size * 4.5 * cam.zoom * (0.5 + 0.5 * k)).max(2.5);
            draw_rectangle(
                p.x - s * 0.5,
                p.y - s * 0.5,
                s,
                s,
                Color::new(pt.color.r, pt.color.g, pt.color.b, k),
            );
        }

        // 飘字（世界空间，带描边）
        for ft in g.texts.iter() {
            let p = cam.w2s_ent(vec2(ft.pos.x * TILE as f32, ft.pos.z * TILE as f32));
            let a = (ft.life / 0.95).clamp(0.0, 1.0);
            let size = 13.0 * cam.zoom * (0.85 + 0.3 * a);
            let w = measure_text(&ft.text, None, size as u16, 1.0).width;
            let x = p.x - w * 0.5;
            let y = p.y - ft.pos.y * 6.0 - 10.0 * cam.zoom + (1.0 - a) * -12.0 * cam.zoom;
            for (ox, oy) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
                draw_text(&ft.text, x + ox, y + oy, size, Color::new(0.0, 0.0, 0.0, a * 0.85));
            }
            draw_text(&ft.text, x, y, size, Color::new(ft.color.r, ft.color.g, ft.color.b, a));
        }
    }
}

// ---------------------------------------------------------------- 远景 LOD
//
// 可见区（visible_tile_rect）之外的一圈"廉价远景"：只画纯色方块，不碰图集/纹理。
// 目的不是画得好看，而是消掉跑动时地形一块块长出来的空旷感——视口边缘始终有
// 已经着色的地形，新格进入内圈时只是从色块"升级"成贴图。

/// 远景调色板：草地绿 / 深草暗绿 / 沙黄 / 水蓝 / 石灰 / 雪白 / 泥褐 / 路米色 / 其它深灰。
#[allow(unreachable_patterns)]
fn far_color(b: Block) -> Color {
    match b {
        Block::Grass | Block::Flower | Block::FlowerWhite | Block::FlowerPink => {
            Color::new(0.36, 0.62, 0.28, 1.0)
        }
        Block::GrassDark | Block::Leaf | Block::Moss | Block::MushroomCap | Block::Pumpkin => {
            Color::new(0.20, 0.42, 0.20, 1.0)
        }
        Block::Sand => Color::new(0.84, 0.76, 0.48, 1.0),
        Block::Water => Color::new(0.22, 0.44, 0.68, 1.0),
        Block::Stone
        | Block::StoneBrick
        | Block::Pillar
        | Block::Rubble
        | Block::Grave
        | Block::Glow
        | Block::Crystal => Color::new(0.56, 0.56, 0.58, 1.0),
        Block::Snow => Color::new(0.92, 0.94, 0.97, 1.0),
        Block::Dirt | Block::Mud | Block::Stump | Block::MushroomStem => {
            Color::new(0.42, 0.32, 0.22, 1.0)
        }
        Block::Path
        | Block::PlankFloor
        | Block::Wood
        | Block::Plank
        | Block::Beam
        | Block::Fence
        | Block::Roof
        | Block::RoofGrey
        | Block::RoofBrown => Color::new(0.74, 0.66, 0.46, 1.0),
        Block::Air => Color::new(0.0, 0.0, 0.0, 0.0),
        _ => Color::new(0.30, 0.30, 0.32, 1.0),
    }
}

/// 向外对齐到 step 的倍数（格坐标，向下取整，允许负数）
#[inline]
fn align_lo(v: i32, step: i32) -> i32 {
    let d = v.div_euclid(step) * step;
    // 保证"向外"：v<0 时 div_euclid 已经向下取整，v>0 时也向下，故 d <= v
    if d > v {
        d - step
    } else {
        d
    }
}

/// 向上对齐到 step 的倍数（格坐标）
#[inline]
fn align_hi(v: i32, step: i32) -> i32 {
    let d = align_lo(v, step);
    if d < v {
        d + step
    } else {
        d
    }
}

/// 把 `cell` 的格矩形挖掉 `hole` 之后剩下的部分，最多 4 块（半开区间 [x0,x1) × [z0,z1)）。
/// 退化块用 x0>=x1 || z0>=z1 标记，调用方自行跳过。
#[inline]
fn far_clip(cell: (i32, i32, i32, i32), hole: (i32, i32, i32, i32)) -> [(i32, i32, i32, i32); 4] {
    let (cx0, cz0, cx1, cz1) = cell;
    let (hx0, hz0, hx1, hz1) = hole;
    let ix0 = cx0.max(hx0);
    let iz0 = cz0.max(hz0);
    let ix1 = cx1.min(hx1);
    let iz1 = cz1.min(hz1);
    if ix0 >= ix1 || iz0 >= iz1 {
        return [(cx0, cz0, cx1, cz1), (0, 0, 0, 0), (0, 0, 0, 0), (0, 0, 0, 0)];
    }
    [
        (cx0, cz0, cx1, iz0), // 上
        (cx0, iz1, cx1, cz1), // 下
        (cx0, iz0, ix0, iz1), // 左
        (ix1, iz0, cx1, iz1), // 右
    ]
}

impl Art {
    /// 可见区之外的一圈远景：内圈外扩 1~10 格走 step=2，第二圈外扩 11~28 格走 step=4。
    ///
    /// * 每格一次 `draw_rectangle`，颜色走 `far_color`（×0.72 压暗）；
    /// * alpha 由内圈 1.0 线性降到 28 格处的 0.35，避免硬边界；
    /// * 与可见区严格不重叠（重叠部分裁掉），所以放在 `draw_world` 末尾也不会糊住近景；
    /// * 总格数硬上限 3500，超了直接放弃最外圈剩余格。
    pub fn draw_far_lod(&self, w: &World, cam: &Cam2D) {
        const MAX_LOD_TILES: u32 = 3500;
        const LOD_EDGE: i32 = 28;

        let (vx0, vz0, vx1, vz1) = cam.visible_tile_rect();
        let px = TILE as f32 * cam.zoom;
        let mut n: u32 = 0;

        // 已经被更内层覆盖的半开矩形：起始 = 可见区（draw_world 逐格贴图那一块）
        let mut hole = (vx0, vz0, vx1 + 1, vz1 + 1);

        'bands: for (step, expand) in [(2i32, 10i32), (4i32, LOD_EDGE)] {
            let ox0 = align_lo(vx0 - expand, step);
            let oz0 = align_lo(vz0 - expand, step);
            let ox1 = align_hi(vx1 + 1 + expand, step);
            let oz1 = align_hi(vz1 + 1 + expand, step);
            let (hx0, hz0, hx1, hz1) = hole;

            let mut tz = oz0;
            while tz < oz1 {
                let mut tx = ox0;
                while tx < ox1 {
                    // 1) 与内圈覆盖区完全无交集 → 整格
                    // 2) 有交集 → 只画挖掉内圈后剩下的边条（保证无缝、不重叠）
                    let cell = (tx, tz, tx + step, tz + step);
                    let parts = far_clip(cell, (hx0, hz0, hx1, hz1));

                    // 先取地形（lod_sample 已带 lod_cache，命中极便宜）
                    let b = match w.lod_sample(tx, tz, step) {
                        Some(b) if !b.is_air() => b,
                        _ => {
                            tx += step;
                            continue;
                        }
                    };
                    let base = far_color(b);
                    // 与可见区的切比雪夫距离 → alpha
                    let dx = if cell.2 <= vx0 {
                        vx0 - cell.2
                    } else if cell.0 >= vx1 + 1 {
                        cell.0 - (vx1 + 1)
                    } else {
                        0
                    };
                    let dz = if cell.3 <= vz0 {
                        vz0 - cell.3
                    } else if cell.1 >= vz1 + 1 {
                        cell.1 - (vz1 + 1)
                    } else {
                        0
                    };
                    let dist = dx.max(dz).max(0) as f32;
                    let fade = (dist / LOD_EDGE as f32).clamp(0.0, 1.0);
                    let col = Color::new(
                        base.r * 0.72,
                        base.g * 0.72,
                        base.b * 0.72,
                        1.0 - 0.65 * fade,
                    );

                    for r in parts.iter() {
                        let (ax0, az0, ax1, az1) = *r;
                        if ax0 >= ax1 || az0 >= az1 {
                            continue;
                        }
                        if n >= MAX_LOD_TILES {
                            break 'bands;
                        }
                        let p = cam.w2s(vec2(ax0 as f32 * TILE as f32, az0 as f32 * TILE as f32));
                        draw_rectangle(
                            p.x,
                            p.y,
                            (ax1 - ax0) as f32 * px,
                            (az1 - az0) as f32 * px,
                            col,
                        );
                        n += 1;
                    }
                    tx += step;
                }
                tz += step;
            }

            // 本圈实际覆盖到的范围（对齐后的外框）成为下一圈要挖掉的洞
            hole = (ox0, oz0, ox1, oz1);
        }

        self.far_tiles.set(n);
    }
}

// ---------------------------------------------------------------- 地表取块的单测
//
// 这些测试是 `ground_tile_of` 的**行为契约**：两条绘制路径（chunk 网格 / 逐格 legacy）
// 都只从这一支取值，所以这里钉住的判据就是两条路径的判据 —— 改判据而不改测试 = 故意改观感，
// 必须同时更新 A/B 参照（`XSJ_NO_MESHCACHE=1`）。
#[cfg(test)]
mod ground_tile_tests {
    use super::*;

    /// 单测用的固定种子（`World::new` 是纯数据生成，不需要窗口/GPU）。
    const SEED: u64 = 12345;
    /// 搜索半径（格）。实测种子 12345 在 ±64 内三类列都有（Air 小凹 604 / 洞口 4 / 草沙水数千）。
    const R: i32 = 64;

    /// 在 ±`R` 格内找**字典序第一列**满足 `pred` 的坐标。找不到就带着诊断信息失败
    /// （说明世界生成变了 / 判据变了，测试必须跟着更新，不允许静默跳过）。
    fn find_col(w: &World, pred: impl Fn(&World, i32, i32) -> bool) -> (i32, i32) {
        for tz in -R..=R {
            for tx in -R..=R {
                if pred(w, tx, tz) {
                    return (tx, tz);
                }
            }
        }
        panic!("±{R} 格内找不到满足条件的列（seed={SEED}：世界生成或判据变了）");
    }

    /// 地表为 Air 且**不到 2 格深**（1 格小凹 / 池底）的列。
    fn is_shallow_air(w: &World, tx: i32, tz: i32) -> bool {
        let h = w.height_at(tx, tz);
        w.block(tx, h, tz) == Block::Air && !hole_deep(w, tx, tz, h)
    }

    /// 地表为 Air 且判为洞口（≥2 格深）的列。
    fn is_deep_hole(w: &World, tx: i32, tz: i32) -> bool {
        let h = w.height_at(tx, tz);
        w.block(tx, h, tz) == Block::Air && hole_deep(w, tx, tz, h)
    }

    /// `top == Air` 且非深坑 → 落回 `Grass`，且**不是**洞（历史观感：小凹看着还是草地）。
    #[test]
    fn ground_tile_air_falls_back_to_grass() {
        let w = World::new(SEED);
        let (tx, tz) = find_col(&w, is_shallow_air);
        // 前置条件（先证这一列真的是"地表 Air 且非深坑"，否则测的是别的东西）
        let h = w.height_at(tx, tz);
        assert_eq!(w.block(tx, h, tz), Block::Air, "({tx},{tz}) 地表应为 Air");
        assert!(!hole_deep(&w, tx, tz, h), "({tx},{tz}) 不该被判成洞口");
        assert_eq!(ground_tile_of(&w, tx, tz), (Block::Grass, false));
    }

    /// 深坑列 → `hole == true`，`tile` 无地表（`Air`，调用方据此跳过这块 tile）。
    #[test]
    fn ground_tile_flags_deep_holes() {
        let w = World::new(SEED);
        let (tx, tz) = find_col(&w, is_deep_hole);
        let (tile, hole) = ground_tile_of(&w, tx, tz);
        assert!(hole, "({tx},{tz}) 应判为洞口");
        assert_eq!(tile, Block::Air, "洞口列不铺地表 tile");
        // 同一洞口连通块里的邻居也必须一致（2×2 竖井不许只有一角判成洞）
        for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            if is_deep_hole(&w, tx + dx, tz + dz) {
                assert_eq!(ground_tile_of(&w, tx + dx, tz + dz), (Block::Air, true));
            }
        }
    }

    /// 普通草/沙/水列 → 原样返回该方块、`hole == false`（不改任何正经地表）。
    #[test]
    fn ground_tile_matches_world_for_normal_columns() {
        let w = World::new(SEED);
        for want in [Block::Grass, Block::Sand, Block::Water] {
            let (tx, tz) = find_col(&w, |w, tx, tz| {
                let h = w.height_at(tx, tz);
                w.block(tx, h, tz) == want
            });
            assert_eq!(
                ground_tile_of(&w, tx, tz),
                (want, false),
                "{want:?} 列 ({tx},{tz}) 应原样返回、且不是洞"
            );
            // 顺带钉住：这三种地表**不在**洞口判据的向下扫里（判据只对 Air 列生效）
            let h = w.height_at(tx, tz);
            assert!(!hole_deep(&w, tx, tz, h));
        }
    }

    /// 等价性 oracle：把一个区域里**每一列**的 `ground_tile_of` 与"改动前两处内联分支的
    /// 逐字副本"比对。这是这次重构的核心断言 —— 单点抽样可能漏掉边角（水面边坡、
    /// 深竖井、洞里带水的列），全区域铺一遍才等价。
    #[test]
    fn ground_tile_matches_pre_refactor_inline_oracle() {
        let w = World::new(SEED);
        // ⚠ 这是**改动前** `draw_ground_tiles` / `build_chunk_mesh` 里那四行的原样副本，
        // 故意保持"丑"的原形：它是参照，不是可复用的实现。
        fn oracle(w: &World, tx: i32, tz: i32) -> Option<Block> {
            let h = w.height_at(tx, tz);
            let top = w.block(tx, h, tz);
            if top == Block::Air && hole_deep(w, tx, tz, h) {
                return None;
            }
            Some(if top == Block::Air { Block::Grass } else { top })
        }
        let (mut cols, mut holes) = (0u32, 0u32);
        for tz in -R..=R {
            for tx in -R..=R {
                let (tile, hole) = ground_tile_of(&w, tx, tz);
                let expect = oracle(&w, tx, tz);
                cols += 1;
                match expect {
                    None => {
                        holes += 1;
                        assert!(hole, "({tx},{tz}) 改动前跳过 tile，现在必须 hole=true");
                    }
                    Some(b) => {
                        assert_eq!((tile, hole), (b, false), "({tx},{tz}) 取块与改动前不一致");
                    }
                }
            }
        }
        // 区域里确实存在洞口，否则这条断言等于没测洞分支
        assert!(holes > 0, "区域里没有洞口列，等价性没覆盖到坑分支");
        assert!(cols as usize == ((2 * R + 1) as usize).pow(2));
    }
}


// ---------------------------------------------------------------- 渲染不变量测试
//
// 这一组不是快照金图（那东西换台机器就红、还说不清红在哪），而是**逻辑不变量**：
// 把今晚踩的三个坑（空气墙 / 洞口被当成草地 / 一个洞口画一地标）写成"以后一写错就红"。
//
// 三个坑的对应关系：
//   · 空气墙 —— 地表 `Air` 的列被判"不可通行"，渲染却把它画成草地（看着平地走不动）
//     → `air_surface_is_never_drawn_as_nothing` / `ground_tile_matches_block_or_grass`
//   · 洞口 —— `Air` 地表两种（1 格小凹 / ≥2 格深坑）曾被一视同仁画成草地
//     → 同上 + `mesh_and_legacy_use_same_ground_tile`（防第 4 份抄本）
//   · 地标 —— 同一张图集，一个洞口只许画一个地标
//     → `hole_columns_have_a_mark_or_are_inside_block` / `prop_slot_count_is_stable`
//
// 全部纯数据（`World::new` 不碰窗口/GPU）→ 可以串行跑、可以在 CI 无显示器环境跑。
#[cfg(test)]
mod render_invariant_tests {
    use super::*;
    use std::collections::HashSet;

    /// 固定种子（与 `ground_tile_tests` 同一个世界，便于互相印证诊断数字）。
    const SEED: u64 = 12345;
    /// 扫描半径（格）。实测种子 12345 在 ±64 内：洞口 4 列（一个 2×2 竖井）、
    /// 1 格小凹 604 列、草/沙/水数千列 —— 三类分支都被覆盖到。
    const R: i32 = 64;

    /// 区域内所有列的地表绘制决定，一次性扫出来给各条不变量复用。
    fn scan_region(w: &World) -> Vec<(i32, i32, Block, bool)> {
        let mut out = Vec::with_capacity(((2 * R + 1) * (2 * R + 1)) as usize);
        for tz in -R..=R {
            for tx in -R..=R {
                let (tile, hole) = ground_tile_of(w, tx, tz);
                out.push((tx, tz, tile, hole));
            }
        }
        out
    }

    /// 某个洞口格的 4 邻连通块（与 `hole_mark_rep` 同一套连通口径：只看平面连通、不看高度）。
    fn hole_component(w: &World, holes: &HashSet<(i32, i32)>, start: (i32, i32)) -> Vec<(i32, i32)> {
        let mut seen = HashSet::new();
        let mut stack = vec![start];
        seen.insert(start);
        let mut comp = Vec::new();
        while let Some((x, z)) = stack.pop() {
            comp.push((x, z));
            for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let nb = (x + dx, z + dz);
                if holes.contains(&nb) && seen.insert(nb) {
                    stack.push(nb);
                }
            }
        }
        comp
    }

    /// 红条件：某列返回 `(Air, false)` —— 既不是洞、又没落回草地。
    ///
    /// 这就是**空气墙**的形状：`draw_ground_tiles` / `build_chunk_mesh` 拿到 `Air` 且
    /// `hole == false`，`tex_of(Air)` 要么画空、要么退化成透明，屏幕上留下一个洞；
    /// 而世界侧的碰撞只看"地表是不是实心"→ 看着是平的空地却走不动（或反过来陷下去）。
    #[test]
    fn air_surface_is_never_drawn_as_nothing() {
        let w = World::new(SEED);
        let cols = scan_region(&w);
        let mut holes = 0u32;
        let mut bad: Vec<(i32, i32)> = Vec::new();
        for &(tx, tz, tile, hole) in &cols {
            if hole {
                holes += 1;
                continue;
            }
            if tile == Block::Air && !hole {
                // (Air, false) 是唯一不可接受的三元组：判据说"能铺地表"，却给了个 Air
                if bad.len() < 8 {
                    bad.push((tx, tz));
                }
            }
        }
        assert!(
            bad.is_empty(),
            "Air 地表既不是洞也没落回草 → 会画成空洞/空气墙：{} 列（前若干 {:?}）；\
             唯一合法出口是 `ground_tile_of` 里的 `return (Block::Grass, false)`",
            bad.len(),
            bad
        );
        // 判据失效守卫：区域内必须真的有洞口列，否则上面那条循环等于没测洞分支
        assert!(
            holes > 0,
            "±{R} 格内没有任何 `hole==true` 的列（seed={SEED}）→ 洞口判据失效，\
             这条不变量已经不再覆盖深坑分支"
        );
    }

    /// 红条件：洞口列既不是代表格、又不在任何带代表格的连通块里（= 那个洞一个地标都没有），
    /// 或者代表格数 ≥ 洞口列数（= **每个洞格都画了一个地标**，2×2 竖井立 4 个）。
    ///
    /// 地标是"远看可辨"的唯一线索：一个洞口漏画地标 → 几十格外完全看不出来；
    /// 一个洞口画 4 个地标 → 屏幕上糊一片木桩，玩家以为那里是村庄。
    #[test]
    fn hole_columns_have_a_mark_or_are_inside_block() {
        let w = World::new(SEED);
        let cols = scan_region(&w);
        let holes: HashSet<(i32, i32)> = cols
            .iter()
            .filter(|c| c.3)
            .map(|c| (c.0, c.1))
            .collect();
        assert!(!holes.is_empty(), "±{R} 格内没有洞口列，这条不变量没被测到");

        // 代表格 = 该洞口连通块里唯一被允许排地标的那一格
        let reps: Vec<(i32, i32)> = holes
            .iter()
            .copied()
            .filter(|&(x, z)| hole_mark_rep(&w, x, z, w.height_at(x, z)))
            .collect();

        // ① 代表格数必须 > 0（否则洞口全瞎）且严格小于洞口列数（否则就是"每格一个地标"）
        assert!(
            !reps.is_empty(),
            "{} 个洞口列里一个代表格都没有 → 所有洞口都不会画地标",
            holes.len()
        );
        assert!(
            reps.len() <= holes.len(),
            "代表格数 {} 超过洞口列数 {}（数学上不该发生，说明扫描口径不一致）",
            reps.len(),
            holes.len()
        );
        assert!(
            reps.len() < holes.len(),
            "代表格数 {} == 洞口列数 {} → 判据退化成\"每个洞格都画一个地标\"\
             （`hole_mark_rep` 的前置快筛/BFS 最小值判据被改坏了）",
            reps.len(),
            holes.len()
        );

        // ② 每个洞口连通块里恰好一个代表格，且它必须是字典序最小那格
        //    （"同一个洞口只画一次"的正向陈述，比只数总数更早定位回归）
        let rep_set: HashSet<(i32, i32)> = reps.iter().copied().collect();
        let mut visited: HashSet<(i32, i32)> = HashSet::new();
        for &h0 in &holes {
            if !visited.insert(h0) {
                continue;
            }
            let comp = hole_component(&w, &holes, h0);
            for c in &comp {
                visited.insert(*c);
            }
            let in_comp: Vec<(i32, i32)> = comp.iter().copied().filter(|c| rep_set.contains(c)).collect();
            assert_eq!(
                in_comp.len(),
                1,
                "洞口块 {:?}（{} 格）里有 {} 个代表格 → 这个洞口会画 {} 个地标",
                comp,
                comp.len(),
                in_comp.len(),
                in_comp.len()
            );
            let want = comp.iter().copied().min_by_key(|&(x, z)| (z, x)).unwrap();
            assert_eq!(in_comp[0], want, "代表格必须是块内 (tz,tx) 字典序最小那格");
        }

        // ③ 每个洞口列要么自己带地标，要么"在块内部"（由块代表格代为出画）
        for &(x, z) in &holes {
            if rep_set.contains(&(x, z)) {
                assert!(
                    hole_mark_cell(&w, x, z, w.height_at(x, z)).is_some(),
                    "({x},{z}) 是洞口块代表格，却找不到可立地标的实地格 → 这个洞一个地标都没有"
                );
            }
        }
    }

    /// 红条件：非洞列的返回值 ≠ 该列真实地表块（`Air` 时应为 `Grass`）。
    ///
    /// 这条把"画什么"和"世界是什么"钉在一起：以后加新地表规则（沙滩/沼泽/雪地边框…）
    /// 必须落在 `ground_tile_of` 这**一个点**上，任一路径自己另算就会红。
    #[test]
    fn ground_tile_matches_block_or_grass() {
        let w = World::new(SEED);
        let mut shallow_air = 0u32;
        let mut holes = 0u32;
        let mut solid = 0u32;
        for tz in -R..=R {
            for tx in -R..=R {
                let h = w.height_at(tx, tz);
                let top = w.block(tx, h, tz);
                let (tile, hole) = ground_tile_of(&w, tx, tz);
                if hole {
                    holes += 1;
                    // 洞口列：不铺地表 tile（洞由 `draw_holes` 覆盖层画）
                    assert_eq!(tile, Block::Air, "({tx},{tz}) 洞口列不该铺 {:?} 地表", tile);
                    continue;
                }
                if top == Block::Air {
                    shallow_air += 1;
                } else {
                    solid += 1;
                }
                let want = if top == Block::Air { Block::Grass } else { top };
                assert_eq!(
                    tile, want,
                    "({tx},{tz}) 地表绘制决定与世界不一致：返回 {:?}，应为 {:?}\
                     （top={:?}, h={h}）",
                    tile, want, top
                );
            }
        }
        // 三类列都必须被扫到，否则断言等于只在草地上空转
        assert!(shallow_air > 0, "区域里没有 1 格小凹列（Air 落回 Grass 分支未覆盖）");
        assert!(holes > 0, "区域里没有洞口列（跳 tile 分支未覆盖）");
        assert!(solid > 0, "区域里没有实心地表列（原样返回分支未覆盖）");
    }

    /// 红条件：两个槽号相同（复制粘贴撞号）或槽号越出图集格数（画到图集外面）。
    ///
    /// `P_*` 全部是 `u8` 手工编号、同一张 4×5 图集：撞号 = 地标和碎石画同一张图
    /// （"洞口地标变成了石头堆"），越界 = 采到空槽/邻槽 texel（透明块/串色）。
    #[test]
    fn prop_slot_count_is_stable() {
        const SLOTS: [(&str, u8); 19] = [
            ("P_STONE_SHAFT", P_STONE_SHAFT),
            ("P_STONE_CAP", P_STONE_CAP),
            ("P_COL_FOOT", P_COL_FOOT),
            ("P_PILLAR_SHAFT", P_PILLAR_SHAFT),
            ("P_PILLAR_CAP", P_PILLAR_CAP),
            ("P_CRYSTAL", P_CRYSTAL),
            ("P_GRAVE_TALL", P_GRAVE_TALL),
            ("P_GRAVE_SHORT", P_GRAVE_SHORT),
            ("P_LEAF_A", P_LEAF_A),
            ("P_LEAF_B", P_LEAF_B),
            ("P_DIRT", P_DIRT),
            ("P_BRICK_SHAFT", P_BRICK_SHAFT),
            ("P_BRICK_CAP", P_BRICK_CAP),
            ("P_BRICK_FOOT", P_BRICK_FOOT),
            ("P_RUBBLE", P_RUBBLE),
            ("P_MOSS", P_MOSS),
            ("P_MUSH_STEM", P_MUSH_STEM),
            ("P_MUSH_CAP", P_MUSH_CAP),
            ("P_HOLE_MARK", P_HOLE_MARK),
        ];
        for i in 0..SLOTS.len() {
            let (name_a, a) = SLOTS[i];
            // ① 槽号必须落在图集里（4 列 × 5 行）
            assert!(
                (a as i32) < PROP_COLS * PROP_ROWS,
                "{name_a} = {a} 越出图集格数 {}（{}×{}）→ 会采到空槽/邻槽 texel",
                PROP_COLS * PROP_ROWS,
                PROP_COLS,
                PROP_ROWS
            );
            // ② 两两不等（撞号 = 两个道具画同一张图）
            for &(name_b, b) in &SLOTS[i + 1..] {
                assert_ne!(
                    a, b,
                    "{name_a} 与 {name_b} 撞槽号 {a} → 两者会画成同一个贴图"
                );
            }
        }
        // 洞口地标必须还在图集里，且与碎石/苔藓/蘑菇分开（`draw_layer_props` 同一张图集）
        for other in [P_RUBBLE, P_MOSS, P_MUSH_STEM, P_MUSH_CAP] {
            assert_ne!(P_HOLE_MARK, other, "洞口地标与装饰道具撞槽号");
        }
        // 槽位组织方式是 slot → (col,row) 的定长网格，越界槽位会静默取到第 0 列
        assert_eq!(prop_slot_org(P_HOLE_MARK).0 % PROP_SLOT_W, 0);
    }

    /// 红条件：源文件里又长出一份 `if top == Block::Air { Block::Grass }` 内联抄本，
    /// 或 `ground_tile_of(` 只剩定义/只剩一条路径。
    ///
    /// 这是**防第 4 份抄本**的守卫：今晚两次事故都是"一份改了、另一份没改"，
    /// 而编译器和行为测试都抓不住"三份里只改了两份"这种状态 —— 只有数文本能抓。
    /// 只扫 `#[cfg(test)]` 之前的**生产区**：测试模块里那份"改动前的逐字副本"是参照，
    /// 故意留着，不能算违规；注释行里的说明也一样剔除。
    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn mesh_and_legacy_use_same_ground_tile() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/render2d.rs");
        let src = std::fs::read_to_string(path).expect("读不到渲染器源文件（测试需要源码文本）");
        // 生产区 = 第一个 `#[cfg(test)]` 之前的一切
        let prod = match src.find("#[cfg(test)]") {
            Some(i) => &src[..i],
            None => &src[..],
        };
        // 剔掉整行注释（含函数头那段"两次事故"的说明，里面故意写着旧写法）
        let code: String = prod
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        // 折叠空白 → 换行/缩进不同的同一段写法也数得到
        let flat = code.split_whitespace().collect::<Vec<_>>().join(" ");
        let count = |needle: &str| flat.matches(needle).count();

        // ① 生产区不许有内联的 "Air → Grass" 三元组抄本
        assert_eq!(
            count("if top == Block::Air { Block::Grass }"),
            0,
            "生产区又长出一份 `if top == Block::Air {{ Block::Grass }}` 内联抄本 → \
             这条路径不会跟着 `ground_tile_of` 一起改（今晚两次事故的同一个起点）"
        );
        // ② 唯一来源必须存在且被两条路径各调一次（定义 + mesh + legacy ≥ 3）
        assert!(
            count("ground_tile_of(") >= 3,
            "`ground_tile_of(` 只出现 {} 次（需 ≥3：定义 + chunk 网格 + 逐格 legacy）\
             → 有一条绘制路径自己另算了地表取块",
            count("ground_tile_of(")
        );
        // ③ "Air 落回草地"这个出口只许有一处（多一处就是多一份判据）
        assert_eq!(
            count("return (Block::Grass, false)"),
            1,
            "`return (Block::Grass, false)` 出现 {} 次（应恰好 1 次，在 `ground_tile_of` 内）",
            count("return (Block::Grass, false)")
        );
        // ④ 被数的就是这个函数本体（防止有人把唯一来源改名/搬到别处后以上断言静默通过）
        assert!(
            flat.contains("fn ground_tile_of(w: &World, tx: i32, tz: i32) -> (Block, bool)"),
            "`ground_tile_of` 的签名变了：请同步更新本条不变量（它靠文本定位唯一来源）"
        );
    }
}

// ---------------------------------------------------------------- 坑内深度切片（纯几何）
//
// 这一组**只吃参数**，不建世界、不建相机、不读 env —— 上一批洞内渲染死在
// "没有可喂的确定性机位"，所以这批把几何从机位里彻底摘出来。
#[cfg(test)]
mod pit_band_tests {
    use super::*;

    fn lum(b: &PitBand) -> f32 {
        0.299 * b.rgba[0] + 0.587 * b.rgba[1] + 0.114 * b.rgba[2]
    }

    /// 光口层数（与 `pit_bands` 内同步：2 格 1 层 / 3~4 格 2 层 / 5 格以上 3 层）
    fn steps_of(d: i32) -> usize {
        match d.clamp(2, HOLE_SCAN_DEPTH) {
            2 => 1,
            3 | 4 => 2,
            _ => 3,
        }
    }

    /// **不新增暗区**的可测形式：每条带都落在坑列矩形内部（归一化 0..=1）。
    /// 坑的可见足迹一旦外扩，这条就红。
    #[test]
    fn pit_bands_stay_inside_the_pit_column() {
        for d in 0..=(HOLE_SCAN_DEPTH + 1) {
            for mask in 0u8..16 {
                let open = (
                    mask & 1 != 0,
                    mask & 2 != 0,
                    mask & 4 != 0,
                    mask & 8 != 0,
                );
                for wet in [false, true] {
                    for glow in [false, true] {
                        for b in pit_bands(d, open, wet, glow).iter() {
                            let eps = 1e-6;
                            assert!(
                                b.u >= -eps && b.v >= -eps,
                                "d={d} mask={mask}: 带越出左上 (u={} v={})",
                                b.u,
                                b.v
                            );
                            assert!(
                                b.u + b.w <= 1.0 + eps && b.v + b.h <= 1.0 + eps,
                                "d={d} mask={mask}: 带越出右下 (u+w={} v+h={})",
                                b.u + b.w,
                                b.v + b.h
                            );
                            assert!(b.w > 0.0 && b.h > 0.0, "d={d}: 零宽高的带");
                        }
                    }
                }
            }
        }
    }

    /// 确定性：同输入两次逐位相同（渲染路径不许有随机/时钟成分）
    #[test]
    fn pit_bands_are_deterministic() {
        for d in 2..=(HOLE_SCAN_DEPTH + 1) {
            for mask in 0u8..16 {
                let open = (
                    mask & 1 != 0,
                    mask & 2 != 0,
                    mask & 4 != 0,
                    mask & 8 != 0,
                );
                let a = pit_bands(d, open, true, true);
                let b = pit_bands(d, open, true, true);
                assert_eq!(a, b, "d={d} mask={mask} 两次结果不同");
            }
        }
    }

    /// 光口分层（同心正方形）：`u==v`、`w==h`、`w<1`
    fn terraces(bands: &[PitBand]) -> Vec<&PitBand> {
        bands
            .iter()
            .filter(|b| (b.u - b.v).abs() < 1e-6 && (b.w - b.h).abs() < 1e-6 && b.w < 1.0)
            .collect()
    }

    /// 深度方向单调：坑越深，最内层越暗（且层数不减）→ "看得到往下走"
    #[test]
    fn pit_bands_go_darker_with_depth() {
        let all_closed = (false, false, false, false);
        let mut prev: Option<(usize, f32)> = None;
        for d in 2..=HOLE_SCAN_DEPTH {
            let bands = pit_bands(d, all_closed, false, false);
            let t = terraces(&bands);
            assert_eq!(t.len(), steps_of(d), "d={d}: 光口层数应为 {}", steps_of(d));
            let inner = lum(t[t.len() - 1]);
            match prev {
                None => assert!(
                    inner < lum(&bands[0]),
                    "最内层（{inner}）必须比坑壁底色（{}）暗",
                    lum(&bands[0])
                ),
                Some((ps, pl)) => {
                    assert!(t.len() >= ps, "d={d}: 层数回退了（{ps} → {}）", t.len());
                    assert!(inner <= pl + 1e-6, "d={d}: 越深反而变亮了（{pl} → {inner}）");
                }
            }
            prev = Some((t.len(), inner));
        }
        // 必须有**严格**变暗（否则这条只是在测"相等"）
        let shallow = lum(terraces(&pit_bands(2, all_closed, false, false))[0]);
        let deep_bands = pit_bands(5, all_closed, false, false);
        let dt = terraces(&deep_bands);
        let deep = lum(dt[dt.len() - 1]);
        assert!(deep < shallow * 0.9, "深坑最内层 {deep} 没比浅坑 {shallow} 明显更暗");
    }

    /// **这条是这次改动的真正门槛**：改动必须在 8bit 上看得见。
    ///
    /// 第一版只做"在近黑（7/255）上乘系数"，实测同机位像素 A/B 的 max delta 只有
    /// **14/255** —— 改了等于没改（"文件写好了 ≠ 功能生效"的像素版）。所以钉住：
    /// 受光内壁带必须比坑壁底色亮出**至少 40/255**，肉眼能读出来。
    #[test]
    fn pit_bands_lit_wall_is_perceptibly_brighter() {
        let bands = pit_bands(4, (false, true, true, true), false, false);
        let lit = bands
            .iter()
            .find(|b| b.rgba[0] > 0.2 && b.w == 1.0)
            .expect("北侧闭合时必须有受光内壁带");
        let wall = Color::new(HOLE_WALL.r, HOLE_WALL.g, HOLE_WALL.b, 1.0);
        let delta = (lum(lit) - lum(&PitBand { u: 0.0, v: 0.0, w: 1.0, h: 1.0, rgba: [wall.r, wall.g, wall.b, 1.0] }))
            * 255.0;
        assert!(delta >= 40.0, "受光内壁带只比坑壁底色亮 {delta:.1}/255，肉眼读不出来");
        // 台阶边也要在近黑光口上分得开（≥ 20/255）
        let ledger = bands
            .iter()
            .filter(|b| b.w < 1.0 && b.h < b.w)
            .map(lum)
            .fold(0.0f32, f32::max);
        let floor = lum(terraces(&bands)[0]);
        assert!(
            (ledger - floor) * 255.0 >= 20.0,
            "台阶边与光口底色只差 {:.1}/255，层次读不出来",
            (ledger - floor) * 255.0
        );
    }

    /// 不是洞 → 一条都不画（1 格小凹/池底保持原观感，走的是 `ground_tile_of` 的草地分支）
    #[test]
    fn pit_bands_empty_for_non_holes() {
        for d in [-3, 0, 1] {
            assert!(pit_bands(d, (false, false, false, false), true, true).is_empty(), "d={d}");
        }
    }

    /// 受光内壁带 / 台阶边**只出现在闭合侧**：开口侧画亮带会让 2×2 竖井内部
    /// 冒出横向亮线（这正是老 bug 的形态）→ 竖井内部格必须一条都不出。
    #[test]
    fn pit_bands_light_bands_only_on_closed_sides() {
        // 四面全开（竖井内部格）：只有坑壁底 + 光口层，没有受光带、没有台阶边
        let open_all = pit_bands(4, (true, true, true, true), false, false);
        assert!(
            !open_all.iter().any(|b| b.w == 1.0 && b.rgba[0] > 0.2),
            "四面全开的格子里出现了受光内壁带"
        );
        assert!(
            !open_all.iter().any(|b| b.w < 1.0 && b.h < b.w),
            "四面全开的格子里出现了台阶边"
        );
        // 北侧闭合：受光带 1 条 + 每条光口层 1 条台阶边
        let north = pit_bands(4, (false, true, true, true), false, false);
        assert_eq!(
            north.iter().filter(|b| b.w == 1.0 && b.rgba[0] > 0.2).count(),
            1,
            "北侧闭合应恰好 1 条受光内壁带"
        );
        assert_eq!(
            north.iter().filter(|b| b.w < 1.0 && b.h < b.w).count(),
            steps_of(4),
            "北侧闭合时每条光口层应各压 1 条台阶边"
        );
        // 南侧闭合：只多 1 条背光带（更暗，不是亮点）
        let south = pit_bands(4, (true, false, true, true), false, false);
        assert!(
            !south.iter().any(|b| b.w == 1.0 && b.rgba[0] > 0.2),
            "只闭南侧时不该有受光内壁带"
        );
    }

    /// 腔体内的水/晶体只在真挖到 4 格以上才出（浅坑上凭空长亮点会被读成 bug）
    #[test]
    fn pit_bands_cave_facts_need_depth() {
        let open = (true, true, true, true);
        // 浅坑：带不带腔体事实都一样多（层数不同是深度决定的，不是事实决定的）
        assert_eq!(
            pit_bands(2, open, true, true).len(),
            pit_bands(2, open, false, false).len(),
            "2 格浅坑不该出水/微光点"
        );
        let deep_dry = pit_bands(5, open, false, false).len();
        let deep_wet = pit_bands(5, open, true, false).len();
        let deep_both = pit_bands(5, open, true, true).len();
        assert_eq!(deep_wet, deep_dry + 1, "有水的深坑应多一条反光带");
        assert_eq!(deep_both, deep_dry + 2, "既有水又有晶体应多两条");
    }
}

// ---------------------------------------------------------------- 暗腔足迹（纯几何）
#[cfg(test)]
mod chamber_tiles_tests {
    use super::*;

    /// 完整可见的 5×5 足迹：格数 / 环数 / 边界边数都要对得上
    #[test]
    fn chamber_tiles_cover_the_footprint() {
        let ch = (-6, -86, -2, -82); // 5×5
        let t = chamber_tiles(ch, (-40, -140, 40, -20));
        assert_eq!(t.len(), 25, "5×5 应有 25 格");
        // 环：外圈 ring=0、中心 ring=2
        let rings: Vec<i32> = t.iter().map(|c| c.2).collect();
        assert_eq!(*rings.iter().min().unwrap(), 0);
        assert_eq!(*rings.iter().max().unwrap(), 2);
        assert_eq!(t[0].3, 3, "5 格的足迹应有 3 环");
        // 边界边数 = 2w + 2h = 20（角 2 边、边中 1 边、内部 0 边）
        let sides: u32 = t.iter().map(|c| c.4.count_ones()).sum();
        assert_eq!(sides, 2 * 5 + 2 * 5, "边界边数应为周长 20");
        // 只有 ring=0 带边界位
        for c in t.iter() {
            if c.2 > 0 {
                assert_eq!(c.4, 0, "内圈格不该有边界位");
            }
        }
    }

    /// 裁到可见矩形；完全不相交 → 空
    #[test]
    fn chamber_tiles_clip_to_visible_rect() {
        let ch = (0, 0, 8, 8); // 9×9
        let t = chamber_tiles(ch, (0, 0, 3, 3));
        assert_eq!(t.len(), 16, "只应出可见的 4×4");
        for c in t.iter() {
            assert!((0..=3).contains(&c.0) && (0..=3).contains(&c.1), "越界格 ({},{})", c.0, c.1);
        }
        assert!(chamber_tiles(ch, (100, 100, 120, 120)).is_empty(), "不相交应为空");
        // 裁切后边界位按**足迹**算，不按可见区算（否则外沿会画在视野切开处）
        let edge = chamber_tiles((0, 0, 4, 4), (0, 0, 0, 0));
        assert_eq!(edge.len(), 1);
        assert_eq!(edge[0].4, 1 | 4, "足迹西北角应带北、西两条边界");
    }

    /// 确定性：同入参两次逐位相同
    #[test]
    fn chamber_tiles_are_deterministic() {
        let ch = (-3, 7, 4, 14);
        let vis = (-10, 0, 10, 20);
        assert_eq!(chamber_tiles(ch, vis), chamber_tiles(ch, vis));
    }

    /// 越往里越暗、只有外圈算外沿、alpha 在 (0,1) 内
    #[test]
    fn chamber_cell_goes_darker_inward() {
        let rings = 3;
        let mut prev = -1.0f32;
        for ring in 0..rings {
            let (a, rim) = chamber_cell(ring, rings);
            assert!(a > 0.0 && a < 1.0, "ring={ring} alpha {a} 越界");
            assert!(a > prev, "ring={ring}: 内圈必须更暗（alpha {a} 没大于 {prev}）");
            assert_eq!(rim, ring == 0, "ring={ring}: 只有外圈算外沿");
            prev = a;
        }
        // 外圈必须真的透（草纹/砖纹要透得出来），中心必须明显更暗
        let (outer, _) = chamber_cell(0, rings);
        let (inner, _) = chamber_cell(rings - 1, rings);
        assert!(outer <= 0.3, "外圈 alpha {outer} 太厚，纹理会被糊掉");
        assert!(inner >= 0.4, "中心 alpha {inner} 太薄，读不出凹陷");
        assert!(inner >= outer * 1.8, "内外明暗差不够（{outer} → {inner}），读不出下沉感");
        // 9×9 那种大足迹不许越界变全黑
        assert!(chamber_cell(8, 5).0 <= 0.62, "大足迹内圈 alpha 封顶失效");
    }
}

// ---------------------------------------------------------------- 暗腔逐格装饰（纯几何）
#[cfg(test)]
mod decor_mark_tests {
    use super::*;

    /// 每种装饰标记都必须在**自己那一格内部**（不许外扩到邻格 → 不会糊成一片花地板）
    #[test]
    fn decor_marks_stay_inside_their_cell() {
        for kind in [
            DecorKind::Stalactite,
            DecorKind::Puddle,
            DecorKind::Rubble,
            DecorKind::Moss,
        ] {
            let (pieces, rgba) = decor_mark(kind);
            let eps = 1e-6;
            assert!(!pieces.is_empty(), "{kind:?} 一块碎片都没有");
            let mut area = 0.0;
            for (u, v, w, h) in pieces {
                assert!(u >= -eps && v >= -eps, "{kind:?} 碎片越出左上");
                assert!(u + w <= 1.0 + eps && v + h <= 1.0 + eps, "{kind:?} 碎片越出右下");
                assert!(w > 0.0 && h > 0.0, "{kind:?} 零尺寸碎片");
                area += w * h;
            }
            // 只占格子的一部分：整格铺满就成了"花地板"而不是"洞底有东西"
            assert!(area <= 0.35, "{kind:?} 占格面积 {area} 太大");
            assert!(rgba[3] > 0.0, "{kind:?} 透明 = 等于没画");
        }
    }

    /// 四种标记互不相同（否则数据层分了四类、画出来一股样）
    #[test]
    fn decor_marks_are_distinct_and_deterministic() {
        let kinds = [
            DecorKind::Stalactite,
            DecorKind::Puddle,
            DecorKind::Rubble,
            DecorKind::Moss,
        ];
        for (i, a) in kinds.iter().enumerate() {
            assert_eq!(decor_mark(*a), decor_mark(*a), "同种两次结果不同");
            for b in kinds.iter().skip(i + 1) {
                assert_ne!(decor_mark(*a), decor_mark(*b), "{a:?} 与 {b:?} 画出来一样");
            }
        }
    }

    /// 收集函数：四种装饰格一条不漏、种类对得上
    #[test]
    fn cave_decor_cells_maps_every_kind() {
        let d = crate::world::gen::CaveDecor {
            stalactites: vec![(1, 30, 2)],
            puddles: vec![(3, 29, 4)],
            rubble: vec![(5, 29, 6)],
            moss: vec![(7, 29, 8)],
            clusters: Vec::new(),
        };
        let cells = cave_decor_cells(&d);
        assert_eq!(cells.len(), 4, "四类各一格应出 4 条");
        assert!(cells.contains(&(1, 2, DecorKind::Stalactite)));
        assert!(cells.contains(&(3, 4, DecorKind::Puddle)));
        assert!(cells.contains(&(5, 6, DecorKind::Rubble)));
        assert!(cells.contains(&(7, 8, DecorKind::Moss)));
    }
}

#[cfg(test)]
mod target_hint_tests {
    use super::*;

    /// 提示判定：范围内=金、差一步=灰、太远/脏值=不提示
    #[test]
    fn target_hint_thresholds() {
        // 贴着脸：可打
        assert_eq!(Art::target_hint(0.5, 3.9, 6.5), Some(true));
        // 正好在边界：可打（<=）
        assert_eq!(Art::target_hint(3.9, 3.9, 6.5), Some(true));
        // 差一步：灰
        assert_eq!(Art::target_hint(4.5, 3.9, 6.5), Some(false));
        // 太远：不提示
        assert_eq!(Art::target_hint(7.0, 3.9, 6.5), None);
        // 脏值不许画出环来
        assert_eq!(Art::target_hint(f32::NAN, 3.9, 6.5), None);
        assert_eq!(Art::target_hint(-1.0, 3.9, 6.5), None);
    }
}
