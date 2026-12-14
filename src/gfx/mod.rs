//! GPU 光照 / 后处理管线（macroquad 内嵌自写 shader，零新依赖）。
//!
//! 三趟渲染：
//!   1. 场景 → `scene` RenderTarget（世界 tile / 云影 / 实体，原样批量绘制）
//!   2. 光照图 → `light` RenderTarget（先铺环境色，再逐光源加法混合径向衰减贴图）
//!   3. 合成 → 默认帧缓冲（scene × lightmap + 曝光/对比/饱和/暗角/夜间冷调）
//!
//! 为什么用「光照图 RT」而不是「在 fragment shader 里循环 N 个光源」：
//!   · miniquad 在 wasm 上只建 WebGL1 上下文（其源码注释：`always creates webgl1 context`），
//!     只有 GLSL ES 1.00 可用；ES2 规范里 `MAX_FRAGMENT_UNIFORM_VECTORS` 最低只有 16 个 vec4，
//!     装不下「位置+半径+颜色」×N 的光源数组。
//!   · 光照图方案只用 2 个 sampler + 1 个 vec4 uniform，光源数量只受 fill rate 限制，
//!     双线性放大天然平滑，是 2D 游戏业界标准做法。
//!   · 代价：多两趟绘制（一次写 lightmap、一次合成）。软件渲染下实测仍 < 1ms/帧。
//!
//! macroquad 的坑：`clear_background()` 会立刻开一个 pass 并 `clear_draw_calls()`，
//! 把本帧已记录的绘制**全部丢掉**，所以多趟渲染之间不能用它清屏，
//! 只能各趟自己画一张不透明全屏矩形当背景。

use macroquad::miniquad::{BlendFactor, BlendState, BlendValue, Equation};
use macroquad::prelude::*;

/// 一个动态光源（世界像素坐标）。
#[derive(Clone, Copy, Debug)]
pub struct LightSrc {
    /// 世界像素坐标（= tile 坐标 × art::TILE）
    pub pos: Vec2,
    /// 影响半径（世界像素）
    pub radius: f32,
    /// 颜色，alpha 视为强度
    pub color: Color,
}

impl LightSrc {
    pub fn new(pos: Vec2, radius: f32, color: Color) -> Self {
        Self { pos, radius, color }
    }
}

/// 画质档位（用户可在设置里切，也会被 FPS 自适应改写）
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Quality {
    Standard = 0,
    Hd = 1,
    Ultra = 2,
}



impl Quality {
    pub fn from_u32(v: u32) -> Self {
        match v {
            0 => Quality::Standard,
            1 => Quality::Hd,
            _ => Quality::Ultra,
        }
    }
    pub fn light_scale(self) -> f32 {
        match self {
            Quality::Standard => 0.30,
            Quality::Hd => 0.50,
            Quality::Ultra => 0.75,
        }
    }

    /// 画质档 → 分辨率档位**起点/上限**（相对"不做超采样的最高可用档"往下偏移几档）。
    ///
    /// 为什么用档位偏移而不是直接比较 `scene_scale()`：
    /// `K_STEPS` 相邻档相差 1.5~2 倍像素，画质的 0.55/0.70/0.80 落进同一个离散档时，
    /// 按 `K_STEPS[l]/zoom ≤ scene_scale()` 取档会把 **Ultra 也一起压低**
    /// （1242×2688 上 Ultra 会从 0.889 掉到 0.444 = 画质偷降，红线）。
    /// 偏移量保证：Ultra = 现分辨率不降（0 偏移）、三档依次差 1 档、可被 fps 继续往下推。
    pub fn lvl_offset(self) -> usize {
        match self {
            Quality::Ultra => 0,
            Quality::Hd => 1,
            Quality::Standard => 2,
        }
    }
    /// 场景 RT 分辨率缩放：手机 DPR 常为 3（414×896 → 1242×2688 ≈ 3.3M 像素），
    /// 场景 RT 与屏幕同尺寸会把 fillrate 吃满。像素风本来就要 Nearest 放大，
    /// 所以直接按缩放渲染再放大，观感几乎不掉、fillrate 省一半以上。
    /// 场景 RT 相对屏幕的缩放。
    ///
    /// 现在它只用来决定**起始档**（`Gfx::init_zoom` 把它吸附到最近的离散档），
    /// 运行时完全由 fps + 像素预算驱动（见 `K_STEPS` / `apply_zoom`）。
    /// 这些值不是随便取的：渲染侧的"整数纹素对齐"要求 `zoom × scene_scale`
    /// 落在 {4, 2, 1, 2/3, 1/2, 1/3} 这几档，而 `fit_zoom` 给出的 zoom≈1.25，
    /// 所以 Ultra 取 0.80 时 k=1.00 正好命中，画面比例与历史版本（zoom 1.25）完全一致。
    pub fn scene_scale(self) -> f32 {
        match self {
            Quality::Standard => 0.55,
            Quality::Hd => 0.70,
            Quality::Ultra => 0.80,
        }
    }

    /// 合成趟的逐段 LOD：x=天气(0 关 / 1 只雾 / 2 全开) y=暗角 z=饱和度 w=对比度。
    ///
    /// 合成是整条管线里**唯一的全屏逐像素趟**：scene RT 缩小后它反而成了最大固定成本
    /// （屏幕上 1242×2688 = 330 万像素每帧照写不误）。低档把"关掉几乎看不出、但每像素
    /// 都要算"的段关掉；Ultra 全开，走的是与旧版逐条相同的运算序列（逐像素一致）。
    /// 全部是 uniform 分支——不编译多套 shader（WebGL1 下多套材质=多一次 intersection/编译）。
    pub fn comp_lod(self) -> Vec4 {
        match self {
            Quality::Standard => vec4(0.0, 0.0, 0.0, 0.0),
            Quality::Hd => vec4(1.0, 0.0, 1.0, 0.0),
            Quality::Ultra => vec4(2.0, 1.0, 1.0, 1.0),
        }
    }

    pub fn exposure(self) -> f32 {
        match self {
            Quality::Standard => 1.24,
            Quality::Hd => 1.30,
            Quality::Ultra => 1.34,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Quality::Standard => "标准",
            Quality::Hd => "高清",
            Quality::Ultra => "极致",
        }
    }
}

// ---------------------------------------------------------------- 离散分辨率档
//
// 历史包袱（真机 ~30fps 回归的根因）：分辨率曾被**两套机制**同时抢：
//   ① `adapt_resolution` 按 fps 调一个独立乘子 `dyn_scale`（0.55~1.0）
//   ② `main::snap_cam` 每帧用 `k = quantize(zoom × scene_scale)` 反算 `scene_scale = k/zoom`
// ② 是无状态的、以"当前 scene_scale"为输入的量化：①刚把 scale 乘上 0.9，②立刻按最近
// 档位吸回去 → 降档被整步抹掉；而且档位只有 {4,2,1,2/3,1/2}，相邻两档像素量差 4 倍，
// 量化还会把 scale 吸到比画质基准**更高**的档（0.80×2.25=1.8 → k=2 → 0.889，像素反增 23%）。
//
// 现在只有**一套**状态：档位 index（`Gfx::lvl`）。`scene_scale = K_STEPS[lvl] / zoom`
// 由档位**导出**，不再是可被两个地方各写一次的独立变量。`zoom` 一律不动（画面比例红线）。
//
// k = 「世界纹素 → scene RT 像素」的缩放比。只有这些 k 能让每个 tile 落在整数纹素上
// （否则 Nearest 采样相位每帧漂移 → 用户看到的"地表小点乱跳"）。
// 1/3 是新增兜底档：像素量只有 1/2 档的 44%，给最弱的机器用。
/// 注意：**4.0 和 2.0 之间补了 3.0**。原因是 `phys=1` 真机口径（zeff=4）下，
/// 4.0→4.56M（1:1）与 2.0→1.14M（2× 放大）之间空了 4 倍，用户只剩"抖减半"或"真 1:1"两个极端；
/// k=3.0 = scale 0.75 = 2.56M = 1.33× 放大，是"不抖又不卡"的中间选项。
/// 整数纹素性：1 纹素 = 3 RT 像素（整数，合法），比既有的 2/3、1/3 档更"整"。
pub const K_STEPS: [f32; 7] = [4.0, 3.0, 2.0, 1.0, 2.0 / 3.0, 0.5, 1.0 / 3.0];
/// 最低档 index
pub const LVL_MIN: usize = K_STEPS.len() - 1;

/// 单张 RT（scene 或 light）的像素预算默认值。`XSJ_RT_BUDGET` 覆盖它。
///
/// **这是"不比现状更糊"的下限保护，不是画质目标**（Lead 2024-12 定：3.0M）。
/// 参考账（1440×2801 = 4.03M px，zoom 2.5，Ultra）：
///   · lvl1 = scene 0.8 → 2.58M px ≈ 4.03M×0.64，**正是老版本实际在跑的分辨率**，3.0M 允许它
///   · lvl2 = 0.4 → 645K（1.6M 预算会把人一上来就钉在这里 = 比现状糊 4 倍，违反画质红线）
///   · light 在 lvl1 = 0.75 → 2.27M px，同样落在 3.0M 内 → Ultra 光照不再被预算砍
/// 今天"33fps"的病根是每帧重建两张 RT（几十次 glTexImage2D），不是像素太多；
/// 该不该降由 fps 驱动的自适应决定，预算只兜"DPI 再高也拖不死"的底。
pub const RT_BUDGET_DEFAULT: f32 = 3_000_000.0;

/// 预算解析：**URL（>0）> 环境变量 XSJ_RT_BUDGET > 默认**。
/// `url_px` 是 `?budget=` 的值（缺席 = -1，非法 = 0/负）；`env` 是 `XSJ_RT_BUDGET` 的原始字符串。
/// 非法/过小一律回落（< 16384 px 视为非法：比一张最小 RT 还小的预算没有意义）。
pub fn resolve_budget(url_px: f32, env: Option<&str>) -> f32 {
    let ok = |v: f32| v.is_finite() && v >= 16_384.0;
    if ok(url_px) {
        return url_px;
    }
    if let Some(s) = env {
        if let Ok(v) = s.trim().parse::<f32>() {
            if ok(v) {
                return v;
            }
        }
    }
    RT_BUDGET_DEFAULT
}

#[cfg(test)]
mod hz_tests {
    use super::*;

    /// target = hz × 0.93（夹 [55,175]）：60→56 / 90→84 / 120→112 / 144→134 / 165→153
    #[test]
    fn target_follows_measured_hz() {
        assert_eq!(Gfx::target_for_hz(60.0), 56.0);
        assert_eq!(Gfx::target_for_hz(90.0), 84.0);
        assert_eq!(Gfx::target_for_hz(120.0), 112.0);
        assert_eq!(Gfx::target_for_hz(144.0), 134.0);
        assert_eq!(Gfx::target_for_hz(165.0), 153.0);
        // 非法 Hz → 按 60 处理，绝不能给出假高 Hz
        assert_eq!(Gfx::target_for_hz(f32::NAN), 56.0);
        assert_eq!(Gfx::target_for_hz(0.0), 56.0);
        // 下限兜底
        assert_eq!(Gfx::target_for_hz(20.0), 55.0);
    }
}

#[cfg(test)]
mod step_tests {
    use super::*;

    /// 7 档（k 递减）→ scene RT 像素必须严格**递减**，且 dyn_ratio ∈ (0,1]。
    /// 这两条是"档位阶梯语义"的护栏：以后再加/删档，这里会先炸。
    #[test]
    fn steps_monotonic_and_ratio_bounded() {
        assert_eq!(K_STEPS.len(), 7);
        assert_eq!(LVL_MIN, 6);
        // 降序且严格递减
        for i in 1..K_STEPS.len() {
            assert!(K_STEPS[i] < K_STEPS[i - 1], "K_STEPS 不是严格递减: {:?}", K_STEPS);
        }
        // px_at：在 zeff=4（真机口径）下逐档递减
        let mut prev = f32::INFINITY;
        for l in 0..=LVL_MIN {
            let s = (K_STEPS[l] / 4.0).min(1.0);
            let px = 1440.0 * 3168.0 * s * s;
            assert!(px < prev, "lvl{} 像素没有递减", l);
            prev = px;
        }
        // dyn_ratio 落在 (0,1]
        for l in 0..=LVL_MIN {
            let r = (K_STEPS[l] / K_STEPS[0]).min(1.0);
            assert!(r > 0.0 && r <= 1.0);
        }
        // k=3.0 是新中间档：1 纹素 = 整数个 RT 像素
        assert_eq!(K_STEPS[1], 3.0);
    }
}

#[cfg(test)]
mod budget_tests {
    use super::*;

    #[test]
    fn budget_priority_url_env_default() {
        // URL 有效 → 用 URL（压过 env）
        assert_eq!(resolve_budget(4_800_000.0, Some("1600000")), 4_800_000.0);
        // URL 缺席(-1) → 用 env
        assert_eq!(resolve_budget(-1.0, Some("2200000")), 2_200_000.0);
        // URL 与 env 都非法 → 默认
        assert_eq!(resolve_budget(0.0, Some("abc")), RT_BUDGET_DEFAULT);
        assert_eq!(resolve_budget(0.0, None), RT_BUDGET_DEFAULT);
        assert_eq!(resolve_budget(-1.0, Some("100")), RT_BUDGET_DEFAULT);
        // NaN 不 panic、不生效
        assert_eq!(resolve_budget(f32::NAN, None), RT_BUDGET_DEFAULT);
    }
}

// ---------------------------------------------------------------- 着色器

const VS: &str = r#"#version 100
attribute vec3 position;
attribute vec2 texcoord;
attribute vec4 color0;
uniform mat4 Projection;
uniform mat4 Model;
varying vec2 v_uv;
varying vec4 v_col;
varying vec2 v_world;
void main() {
    v_uv = texcoord;
    v_col = color0;
    v_world = position.xy;
    gl_Position = Projection * Model * vec4(position, 1.0);
}
"#;

/// 加法混合通道（把光源叠进光照图）。rgb 累加，alpha 保持目标值。
const FS_ADD: &str = r#"#version 100
precision mediump float;
uniform sampler2D Texture;
varying vec2 v_uv;
varying vec4 v_col;
void main() {
    vec4 t = texture2D(Texture, v_uv);
    gl_FragColor = vec4(t.rgb * v_col.rgb * v_col.a, 1.0);
}
"#;

/// 水面通道：在世界像素坐标上算滚动的扰动波纹 + 沿太阳方向的高光闪点。
///
/// 用 v_world 而不是 uv，所以同一材质可以盖在任何水格上，波纹在世界上连续，
/// 不会出现"每格各自重复"的接缝。混合用加法（只加亮，不改底色），
/// 因此水面底色仍是 art.rs 的水 tile，高清化由美术层负责。
const FS_WATER: &str = r#"#version 100
precision mediump float;
uniform sampler2D Texture;
uniform vec4 u_time;   // x=时间(秒) yz=太阳方向 xy w=夜色强度
uniform vec4 u_k;      // x=波纹强度 y=高光强度 z=泡沫强度 w=保留
uniform vec4 u_cam;    // xy=相机中心(世界像素) z=1/zoom w=屏幕高
uniform vec2 u_res;    // 场景 RT 像素尺寸
varying vec2 v_uv;
varying vec4 v_col;
varying vec2 v_world;

void main() {
    float t = u_time.x;
    // 注意：macroquad 的 sprite 批处理是延迟提交的，逐格改 uniform 不生效
    // （所有格子都会用最后一次的值，画面变成一块块死色），v_uv/v_world 也不是
    // 逐像素世界坐标。所以世界坐标一律用 gl_FragCoord 反推：
    //   world = cam_center + (frag - res/2) / zoom
    vec2 frag = vec2(gl_FragCoord.x, u_cam.w - gl_FragCoord.y);
    vec2 w = u_cam.xy + (frag - u_res * 0.5) * u_cam.z;
    // 两层不同方向的慢波 + 一层快速细纹，叠加成"水面扰动"
    float a = sin(w.x * 0.085 + w.y * 0.031 + t * 1.7);
    float b = sin(w.y * 0.062 - w.x * 0.024 - t * 1.25);
    float c = sin((w.x - w.y) * 0.150 + t * 3.1);
    float ripple = (a * 0.45 + b * 0.35 + c * 0.20);
    // 波峰当作受光的亮纹（只保留正向部分，避免整片发白）
    float crest = max(ripple, 0.0);
    crest = crest * crest;
    vec3 col = vec3(0.52, 0.80, 0.92) * crest * u_k.x;

    // 高光：沿太阳方向推进的窄亮带，夜晚几乎消失
    float sp = max(0.0, sin(dot(w, u_time.yz) * 0.075 - t * 2.6));
    sp = pow(sp, 26.0);
    float day = 1.0 - clamp(u_time.w, 0.0, 1.0);
    col += vec3(1.0, 0.99, 0.92) * sp * u_k.y * (0.15 + 0.85 * day);

    // 泡沫：只在格子的四条边附近出现，靠 u_k.z 由采集层按"邻格是否陆地"开
    vec2 f = fract(w / 32.0);
    float edge = min(min(f.x, 1.0 - f.x), min(f.y, 1.0 - f.y));
    // 泡沫：只留极细一圈（窄于 1/20 格），且夜间大幅减弱——否则会在黑底上
    // 变成一条条惨白竖条（QA 报过"花屏条纹"就是这个）
    float foam = (1.0 - smoothstep(0.0, 0.045, edge)) * u_k.z;
    foam *= 0.55 + 0.45 * sin(t * 2.3 + w.x * 0.11 + w.y * 0.07);
    float foam_k = 0.30 * (0.22 + 0.78 * day);
    col += vec3(0.78, 0.90, 0.96) * max(foam, 0.0) * foam_k;

    // 夜间水体几乎只留极淡的月光波纹，避免黑底上出现刺眼的亮斑
    float lum = 0.10 + 0.90 * day;
    gl_FragColor = vec4(col * v_col.a * lum, 1.0);
}
"#;

/// 合成通道：场景 × 光照图 → 曝光 / 对比 / 饱和 / 暗角 / 夜间冷调 / 天气。
///
/// 天气全部在**屏幕空间**用 GPU 程序化生成（零素材、零上传）：雨丝三层视差斜落、
/// 雪片正弦飘移、雾用双层 value noise 漂移再抬暗部。闪电是一次全屏提亮。
/// 注意 WebGL1/GLSL ES 1.00 限制：循环上界必须是常量，所以层数写死。
const FS_COMPOSITE: &str = r#"#version 100
precision mediump float;
uniform sampler2D Texture;
uniform sampler2D LightMap;
uniform vec4 u_params;   // x=曝光 y=暗角 z=饱和 w=对比
uniform vec4 u_night;    // rgb=夜色 tint, a=强度
uniform vec4 u_weather;  // x=雨 y=雪 z=雾 w=时间(秒)
uniform vec4 u_fx;       // x=闪电 y=风 z=雨密度 w=天气开关(0/1)
uniform vec2 u_screen;   // 屏幕像素尺寸
uniform vec4 u_lod;      // x=天气(0 关/1 只雾/2 全开) y=暗角 z=饱和度 w=对比度
uniform vec4 u_glow;     // x=强度(0=关) y=阈值 z=半径(像素) w=保留
varying vec2 v_uv;
varying vec4 v_col;

float hash21(vec2 p) {
    p = fract(p * vec2(123.34, 456.21));
    p += dot(p, p + 45.32);
    return fract(p.x * p.y);
}

float vnoise(vec2 p) {
    vec2 i = floor(p);
    vec2 f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    float a = hash21(i);
    float b = hash21(i + vec2(1.0, 0.0));
    float c = hash21(i + vec2(0.0, 1.0));
    float d = hash21(i + vec2(1.0, 1.0));
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

void main() {
    vec3 scene = texture2D(Texture, v_uv).rgb;
    vec3 light = texture2D(LightMap, v_uv).rgb;

    // 暗部保底：纯黑会让夜景丢失地形轮廓
    light = max(light, vec3(0.12, 0.14, 0.21));
    vec3 c = scene * light;
    c = mix(c, c * u_night.rgb, u_night.a);
    c *= u_params.x;
    // 以下三段都是 uniform 分支：同一档内所有像素走同一侧，GPU 可整段跳过指令。
    // Ultra 档 mask 全 1，运算序列与旧版逐条一致（逐像素相同）。
    if (u_lod.w > 0.5) {
        c = (c - 0.5) * u_params.w + 0.5;
    }
    if (u_lod.z > 0.5) {
        float g = dot(c, vec3(0.299, 0.587, 0.114));
        c = mix(vec3(g), c, u_params.z);
    }
    if (u_lod.y > 0.5) {
        vec2 d = v_uv - vec2(0.5);
        c *= 1.0 - u_params.y * dot(d, d) * 2.2;
    }

    // ---------------- 光晕（bloom 的便宜版：8 抽样亮部外溢，零额外 pass / 零额外 RT） ----------------
    // 为什么不用"下采样+可分离高斯"：那要两张额外 RT 与一次 blend 状态切换，WebGL1 下
    // 还得自己管 batch；而这里 8 次额外采样就能得到"亮的东西向外渗一圈"的观感，
    // 且强度为 0 时整段被 uniform 分支跳过，零成本。
    // 采样值用 `scene * light` 复算一遍（不能直接读已经算好的 c，那是本像素的）。
    if (u_glow.x > 0.001) {
        vec2 px = u_glow.z / u_screen;      // 一个像素对应的 uv
        vec3 acc = vec3(0.0);
        // 半径 1 的 4 个正方向 + 半径 1.8 的 4 个斜方向（手写常量，避免每次采样算 cos/sin）
        vec2 o0 = vec2( 1.0,  0.0) * px;
        vec2 o1 = vec2(-1.0,  0.0) * px;
        vec2 o2 = vec2( 0.0,  1.0) * px;
        vec2 o3 = vec2( 0.0, -1.0) * px;
        vec2 o4 = vec2( 0.72,  0.72) * px * 1.8;
        vec2 o5 = vec2(-0.72,  0.72) * px * 1.8;
        vec2 o6 = vec2( 0.72, -0.72) * px * 1.8;
        vec2 o7 = vec2(-0.72, -0.72) * px * 1.8;
        for (int i = 0; i < 8; i++) {
            vec2 o = (i == 0) ? o0 : (i == 1) ? o1 : (i == 2) ? o2 : (i == 3) ? o3
                   : (i == 4) ? o4 : (i == 5) ? o5 : (i == 6) ? o6 : o7;
            vec2 uv2 = v_uv + o;
            vec3 sc = texture2D(Texture, uv2).rgb;
            vec3 lg = max(texture2D(LightMap, uv2).rgb, vec3(0.12, 0.14, 0.21));
            // 采样值必须走**和主像素 epilogue 同一条管线**（夜色 tint → 曝光）再比阈值。
            // 少了这一步，u_glow.y=0.60 是在"未乘曝光"的原始空间里剪枝，而显示时 `c` 又乘了
            // u_params.x(1.24~1.34) → 阈值实际等价于显示亮度 0.80 以上，夜里除了纯白像素
            // 没有东西能过阈，bloom 等于被静默关掉（这才是"加多少都不亮"的第二层原因）。
            vec3 s = mix(sc * lg, sc * lg * u_night.rgb, u_night.a) * u_params.x;
            acc += max(s - vec3(u_glow.y), vec3(0.0));
        }
        c += acc * (u_glow.x * 0.125);
    }

    // ---------------- 天气（屏幕空间，画质档位无关，成本恒定为几次噪声采样） ----------------
    float t = u_weather.w;
    vec2 p = v_uv * u_screen;

    // 雾：双层 value noise 横向漂移，底部更浓
    if (u_fx.w > 0.5 && u_weather.z > 0.001) {
        float n = vnoise(vec2(p.x * 0.012 + t * 0.06, p.y * 0.016 - t * 0.02));
        n = n * 0.65 + 0.35 * vnoise(vec2(p.x * 0.035 - t * 0.11, p.y * 0.045 + t * 0.03));
        float low = smoothstep(0.0, 1.0, v_uv.y);           // 越靠下越浓（俯视角的"地面雾"）
        float fog = u_weather.z * (0.42 + 0.58 * low) * (0.55 + 0.45 * n);
        c = mix(c, vec3(0.70, 0.76, 0.84), clamp(fog * 0.62, 0.0, 0.72));
    }

    // 雨：三层不同尺度/速度的斜线，层越远越淡
    if (u_fx.w > 0.5 && u_weather.x > 0.001) {
        float rain = 0.0;
        for (int i = 0; i < 3; i++) {
            float fi = float(i);
            vec2 q = p + vec2(-0.42, 1.0) * t * (260.0 + 170.0 * fi) * u_fx.y;
            vec2 g = q / vec2(7.0 + 6.0 * fi, 30.0 + 26.0 * fi);
            vec2 id = floor(g);
            vec2 fr = fract(g);
            float h = hash21(id + vec2(fi * 17.3, 3.1));
            float has = step(0.55 - 0.12 * u_fx.z, h);
            float line = 1.0 - smoothstep(0.0, 0.10, abs(fr.x - 0.5));
            float along = smoothstep(0.0, 0.30, fr.y) * (1.0 - smoothstep(0.62, 1.0, fr.y));
            rain += has * line * along * (0.55 - 0.14 * fi);
        }
        c += vec3(0.62, 0.70, 0.86) * rain * u_weather.x * 0.95;
    }

    // 雪：两档大小的软圆点，横向正弦飘移
    if (u_fx.w > 0.5 && u_weather.y > 0.001) {
        float snow = 0.0;
        for (int i = 0; i < 2; i++) {
            float fi = float(i);
            float cell = 14.0 - 5.0 * fi;
            vec2 q = p;
            q.x += sin(t * (0.7 + 0.5 * fi) + hash21(vec2(floor((p.y + t * (36.0 + 26.0 * fi)) / cell), fi)) * 6.28) * (5.0 + 3.0 * fi);
            q.y += t * (36.0 + 26.0 * fi);
            vec2 g = q / cell;
            vec2 id = floor(g);
            vec2 fr = fract(g);
            float h = hash21(id + vec2(fi * 7.7, 11.3));
            float has = step(0.72 - 0.10 * fi, h);
            float r = length(fr - 0.5);
            snow += has * (1.0 - smoothstep(0.06 + 0.05 * fi, 0.16 + 0.08 * fi, r));
        }
        c += vec3(0.95, 0.97, 1.0) * min(snow, 1.0) * u_weather.y * 0.85;
    }
    // 闪电：一次全屏提亮（偏冷白），由采集层做衰减
    if (u_fx.w > 0.5) {
        c += vec3(0.72, 0.78, 1.0) * u_fx.x;
    }

    gl_FragColor = vec4(clamp(c, 0.0, 1.0), 1.0);
}
"#;

/// 天气强度（0..1），采集层（main）负责状态机与平滑过渡，渲染层只消费。
#[derive(Clone, Copy, Debug, Default)]
pub struct Weather {
    pub rain: f32,
    pub snow: f32,
    pub fog: f32,
    /// 闪电提亮量（一次瞬闪后衰减）
    pub flash: f32,
    /// 风（影响雨丝倾角/速度）
    pub wind: f32,
}

impl Weather {
    /// 环境光衰减系数：下雨/下雪/起雾都会压暗环境（阴天感），并让冷色偏蓝。
    pub fn ambient_k(&self) -> f32 {
        let k = 1.0 - 0.30 * self.rain - 0.20 * self.snow - 0.16 * self.fog;
        k.clamp(0.45, 1.0)
    }
    pub fn is_calm(&self) -> bool {
        self.rain < 0.02 && self.snow < 0.02 && self.fog < 0.02
    }
    pub fn label(&self) -> &'static str {
        if self.rain > 0.25 {
            "雨"
        } else if self.snow > 0.25 {
            "雪"
        } else if self.fog > 0.25 {
            "雾"
        } else {
            "晴"
        }
    }
}

/// 降档收益测量的状态机（P0-e）。`Skip` 段用来跳过降档刚发生时的过渡帧。
#[derive(Clone, Copy, PartialEq, Debug)]
enum GainState {
    /// 没在测量
    Idle,
    /// 跳过前 `SKIP_T` 秒（RT 刚换、命令批次重排，帧时间会抖）
    Skip(f32),
    /// 累计 `MEAS_T` 秒的 fps 求均值
    Measure(f32, f32, u32),
}

/// 判定"这次降档有效"所需的最小 fps 增益（8%）。低于它 → 立刻退回原档并冷却 10s。
const GAIN_MIN: f32 = 0.08;
/// 降档收益测量的总窗口（秒）与其中要跳过的前段
const GAIN_MEAS_T: f32 = 1.5;
const GAIN_SKIP_T: f32 = 0.3;
/// 被判定"降了没用"之后，多久内不再尝试降到该档或更低（秒）
const NO_GAIN_HOLD_T: f32 = 10.0;

// ---------------------------------------------------------------- 渲染目标池（B 方案）

/// 一个档位在池里的两张 RT（长期持有，档位切换只换句柄，不再 `render_target()`）。
struct RtSlot {
    scene: RenderTarget,
    light: RenderTarget,
    /// 本档 light RT 用的有效缩放（画质系数 × 档位联动 × 预算上限，见 `light_scale_for`）
    light_scale: f32,
    /// 建档时的两张尺寸：zoom/屏幕/画质变了要按需重建（尺寸对不上绝不复用）
    sc_w: u32,
    sc_h: u32,
    lt_w: u32,
    lt_h: u32,
}

// ---------------------------------------------------------------- 管线

pub struct Gfx {
    /// 材质创建失败时自动降级为「直出」，游戏照常可玩
    pub enabled: bool,
    pub quality: Quality,
    /// **当前生效**的光照图缩放（= 当前池档位的 `light_scale`，begin_frame/light_pass 都读它）
    light_scale: f32,
    /// 场景 RT 相对屏幕的最终分辨率缩放。**由档位导出**：`K_STEPS[lvl] / zoom`，
    /// 任何地方都不许自己写它（两处各写一次就是 30fps 回归的成因）。
    pub scene_scale: f32,
    /// 当前离散分辨率档 index（0 = 最高分辨率 … 5 = 1/3 档）。
    /// 这是运行时分辨率的**唯一**状态：`adapt_resolution` 只升/降它。
    pub lvl: usize,
    /// scene RT 像素预算上限（`XSJ_RT_BUDGET`，默认 3.0M px = `RT_BUDGET_DEFAULT`）。
    /// 为什么是 3.0M 而不是更小的 1.6M：实测把 scene RT 从 645K 砍到 161K，帧时间反而
    /// 从 120.57ms 涨到 139.28ms（本机交错复跑区间还重叠）——**收预算 = 纯掉画质、帧率不回来**。
    /// 3.0M 刚好让 1440×2801 真机起手停在 2.58M（= 老版本分辨率），守住"不比现状更糊"的底线。
    /// 绝对兜底：无论档位怎么算，像素总量超了就必须再降一档 —— 保证 DPI 再高也拖不死帧率。
    budget: f32,
    /// `XSJ_RT_LVL=n` 钉死档位（Some 时自动升降档与预算兜底都停手，纯 A/B 仪器）
    pin_lvl: Option<usize>,
    /// 最近一次由 main 告知的相机 zoom（`fit_zoom` 真值）。档位 → `scene_scale` 的唯一换算依据。
    /// 只在真正变化时才重算并重建 RT（见 `set_cam_zoom`），不会每帧 realloc。
    zoom: f32,
    /// 最近一帧喂给状态机的 fps（探针行 `[dyn]` 用）
    last_fps: f32,
    /// `XSJ_PROBE=1`：除改档时必打之外，每 ~1s 也打一行 `[dyn]`
    probe: bool,
    /// `[dyn]` 心跳计时
    probe_t: f32,
    /// 有效设备像素比：**RT 尺寸 = 逻辑屏幕 × dpi × scale**。
    /// 为什么必须乘：macroquad `high_dpi:true` 下 `screen_width()` 返回的是**逻辑**尺寸
    /// （真机 360×792，dpr=4），而屏幕上真实是 1440×3168 = 4.56M px。旧代码把 scene RT
    /// 建在逻辑口径（360×792 = 0.285M），等于**每个 RT 像素被放大 4 倍铺出去**：
    ///   · 用户看到的"移动时抖"就是这个量化放大（lvl=0 抖得轻、lvl=5 抖得厉害，完全对得上）；
    ///   · 降档也就白降 —— 0.285M 本来就不是成本大头。
    /// `?phys=0` 可退回旧口径做 A/B。
    dpi: f32,
    /// `XSJ_DPR_CAP`（把 dpi 压到上限，便于真机做 4.56M→1.14M 的对照）
    dpr_cap: f32,
    /// 是否用物理像素口径（`?phys=0` → false = 旧行为）
    phys: bool,
    /// 屏幕刷新率（Hz）。来自网页 `requestAnimationFrame` 探测（`xsj_hz_x10`），
    /// 探测失败统一回落 60 —— 60Hz 设备不能因为探测不到就被当成高刷设备。
    pub screen_hz: f32,
    /// 目标帧率 = min(Hz, 上限)：120Hz→110 / 90Hz→85 / 60Hz→58（见 `target_for_hz`）
    pub target_fps: f32,
    /// 特效降级档 0~3（顺序固定：先把分辨率降到 0.55，再逐档降特效，最后才动光照采样）
    pub fx_level: u8,
    /// `XSJ_FX_LEVEL=n` 强制特效档（探针/对比用）：置位后自动升降档全部停手
    fx_forced: bool,
    /// 低帧累计计时（fps < target×0.90）
    low_t: f32,
    /// 上一次改档（dyn_scale 或 fx_level）之后的"冷静期"（防止在阈值附近来回改 → RT 反复重建）
    hold_t: f32,
    /// 高帧累计计时（fps > target×0.97）
    high_t: f32,
    /// 降档后的"收益测量"窗口状态（P0-e：降档必须证明自己有用，没用就退回）
    gain: GainState,
    /// 最近一次测得的 fps 增益（0.05 = +5%）。探针 `gain=`
    gain_last: f32,
    /// 这段时间内禁止降到 `no_gain_lvl` 或更低（秒）
    no_gain_until: f32,
    /// 被判"降了也没用"的那一档（None = 无限制）
    no_gain_lvl: Option<usize>,
    /// 参考 fps（慢速 EMA，≈20 帧）：降档前用它当基线，避免用瞬时值
    fps_ref: f32,
    /// 降档那一刻的基线 fps（收益判定的分母）
    fps_before: f32,
    /// 自动降档总开关。**默认关**（用户明确要求"要一直清晰"）：档位钉在 `cap_lvl`（画质档允许
    /// 的最高档）。依据：实测"降档换不来帧率"（同一台机器 idx=5 → 43.1fps、idx=4 → 49.3fps，
    /// 差在噪声里），所以降档是纯亏。`?dyn=1` / `XSJ_DYN=1` 可恢复自适应（实验用）。
    dyn_on: bool,
    /// Hz 自洽性：`|1000/hz_min_ms − screen_hz| > 5` 时置位（面板与 dyn 行对不上就是这里）
    hz_bad: bool,
    /// 待打印的探针原因（改档发生在 apply_zoom 之前，必须等 RT 切完再打，
    /// 否则探针会打出"idx 已变但 scale 还是旧的"这种误导行）
    pending_why: Option<&'static str>,
    /// 上一帧 fps 是否落在**死区**（target×0.90 … target×0.97）。
    /// 死区里 `low_t` 会被清零（这是**故意**的滞回：降分辨率不保证提速，
    /// 为 6% 的差距去降档 = 画质掉了帧率没回来），探针用 `why=deadzone` 把这件事说出来，
    /// 免得以后又有人问"fps 明明低于目标为什么不降档"。
    deadzone: bool,
    /// 光晕强度（0 = 关）。`XSJ_NO_GLOW=1` 或 `?glow=0` 置 0。
    pub glow: f32,
    /// 「连放技能」的额外光晕（0..=1，由 `main` 每帧写入：最近 0.25 秒内的施放次数 → 强度）。
    /// 与基础 `glow` 相加后夹在 0..=1，所以连放两个技能不会闪成白屏。
    pub glow_boost: f32,
    /// 光晕亮部阈值（先减去它再累加，只有足够亮的东西才外溢）
    pub glow_threshold: f32,
    /// 光晕采样半径（屏幕像素）
    pub glow_radius: f32,
    pub exposure: f32,
    pub vignette: f32,
    pub saturation: f32,
    pub contrast: f32,
    /// 当前 scene RT（None = 还没建档，`init_zoom` 之前不许绘制）
    scene: Option<RenderTarget>,
    /// 当前 light RT（同上）
    light: Option<RenderTarget>,
    /// 档位 index → 该档的 RT 对。**惰性建档**：第一次用到某档才建，之后长期持有。
    /// 档位切换 = 从这里换两个句柄（`RenderTarget::clone` 只是 Arc/纹理句柄拷贝），
    /// 全程 0 次 `glTexImage2D` —— 这是"真机 33fps"（每帧重建两张 RT）的根治点。
    slots: Vec<Option<RtSlot>>,
    /// 当前 scene/light 句柄取自哪一档
    cur: usize,
    /// `XSJ_RT_POOL=0` → 退回"档位真变才重建"的旧路径（A/B 对照与线上救急）
    pool_on: bool,
    /// 本帧是否新建过 RT（探针 `alloc=`）
    alloc_frame: bool,
    /// 进程累计新建 RT 张数（探针 `total=`；= 2 × 建档档位数 + 2 × resize 次数）
    alloc_total: u32,
    /// `init_zoom` 跑过之后才允许按画质/档位重新定档（构造期 zoom 还是假的）
    inited: bool,
    /// 合成目标 RT 的缩放（`XSJ_COMP_SCALE` / `?comp=`，默认 **1.0 = 直出后备缓冲，逐像素不变**）。
    /// <1.0 时合成写进一张小 RT，最后用**一次纹理采样**放大到屏幕上 ——
    /// 合成趟的每像素成本（曝光/对比/饱和/暗角/夜色/雨雪雾多采样）按 cs² 下降，
    /// 而 HUD 在 blit 之后用默认相机画 → 文字仍是全分辨率、不糊。
    comp_scale: f32,
    /// 合成目标 RT（`comp_scale >= 1.0` 时恒为 None = 走原来的直出路径）
    comp: Option<RenderTarget>,
    /// 本帧我们主动造成的批次边界数（相机/RT/材质切换）。macroquad 的真实 flush 数拿不到
    /// （`QuadGl::draw_calls_count` 是私有字段，0.4.16 也没导出 `get_internal_gl`），
    /// 所以探针 `calls=` 汇报的是**下界**：它涨得离谱就说明材质/RT 切得太碎。
    batch_switches: std::cell::Cell<u32>,
    add_mat: Option<Material>,
    comp_mat: Option<Material>,
    falloff: Texture2D,
    w: f32,
    h: f32,
    /// 上一帧参与的光源数（诊断用）
    pub lights_drawn: u32,
    /// 光源半径全局缩放（采集层给的是"设计半径"，这里按观感收敛）
    pub light_radius_k: f32,
    /// 光源强度全局增益（避免加法混合把画面叠到全屏过曝）
    pub light_gain: f32,
    /// 水面材质（None 时水面退化为原样，不影响可玩性）
    water_mat: Option<Material>,
    /// 1×1 白纹理：水面通道用它当"载体画布"，波纹由 shader 全部算出来
    white: Texture2D,
    /// 测速开关：XSJ_NO_COMPOSITE=1 不跑合成 shader，直接把 scene 放大出屏
    no_comp: bool,
    /// 测速开关：XSJ_NO_LIGHT=1 跳过光照图趟（合成时 LightMap 绑全白 → 光照不生效）
    no_light: bool,
    /// 合成趟逐段 LOD（x=天气 y=暗角 z=饱和 w=对比），由画质档决定，XSJ_COMP_LOD 可覆盖天气段
    comp_lod: Vec4,
    /// 压测仪器：XSJ_COMPOSITE_BLIT=1 合成只做纯 blit（把合成趟的 fill 带宽与 shader ALU 分开量）
    comp_blit: bool,
}

/// 与默认 2D 相机等价的像素坐标映射（原点左上、y 向下），可指向 RenderTarget。
fn pixel_cam(w: f32, h: f32, rt: Option<RenderTarget>) -> Camera2D {
    Camera2D {
        target: vec2(w * 0.5, h * 0.5),
        zoom: vec2(2.0 / w.max(1.0), -2.0 / h.max(1.0)),
        render_target: rt,
        ..Default::default()
    }
}

fn radial_falloff(size: u16) -> Texture2D {
    let mut img = Image::gen_image_color(size, size, Color::new(0.0, 0.0, 0.0, 1.0));
    let c = size as f32 * 0.5;
    for y in 0..size {
        for x in 0..size {
            let dx = (x as f32 + 0.5 - c) / c;
            let dy = (y as f32 + 0.5 - c) / c;
            let d = (dx * dx + dy * dy).sqrt().min(1.0);
            let t = 1.0 - d;
            let v = t * t * (0.45 + 0.55 * t.powf(3.0));
            img.set_pixel(x as u32, y as u32, Color::new(v, v, v, 1.0));
        }
    }
    let t = Texture2D::from_image(&img);
    t.set_filter(FilterMode::Linear);
    t
}

fn make_add_mat() -> Option<Material> {
    load_material(
        ShaderSource::Glsl { vertex: VS, fragment: FS_ADD },
        MaterialParams {
            pipeline_params: PipelineParams {
                color_blend: Some(BlendState::new(
                    Equation::Add,
                    BlendFactor::One,
                    BlendFactor::One,
                )),
                alpha_blend: Some(BlendState::new(
                    Equation::Add,
                    BlendFactor::Zero,
                    BlendFactor::One,
                )),
                ..Default::default()
            },
            uniforms: vec![],
            textures: vec![],
        },
    )
    .ok()
}

fn make_water_mat() -> Option<Material> {
    load_material(
        ShaderSource::Glsl { vertex: VS, fragment: FS_WATER },
        MaterialParams {
            pipeline_params: PipelineParams {
                // 加法混合：只往水面加光，不改 art.rs 画的底色
                color_blend: Some(BlendState::new(
                    Equation::Add,
                    BlendFactor::Value(BlendValue::SourceAlpha),
                    BlendFactor::One,
                )),
                alpha_blend: Some(BlendState::new(
                    Equation::Add,
                    BlendFactor::Zero,
                    BlendFactor::One,
                )),
                ..Default::default()
            },
            uniforms: vec![
                UniformDesc::new("u_time", UniformType::Float4),
                UniformDesc::new("u_k", UniformType::Float4),
                UniformDesc::new("u_cam", UniformType::Float4),
                UniformDesc::new("u_res", UniformType::Float2),
            ],
            textures: vec![],
        },
    )
    .ok()
}

fn make_comp_mat() -> Option<Material> {
    // 合成趟的输出恒为不透明：fragment 里 `gl_FragColor = vec4(clamp(c), 1.0)`，
    // 顶点色也是 WHITE（alpha=1）→ `src*1 + dst*(1-1)` 与「直接覆盖」在数学上逐位相同。
    // 但 alpha 混合在软渲/移动 GPU 上要额外**读一遍整帧 framebuffer**（1242×2688 = 13MB/帧），
    // 而合成本来就是全屏直写——把混合关成 (One, Zero) 纯省这一次读，画面不变
    // （已用锁定相机的确定性帧做过 0 像素差验证）。
    let blend = Some(BlendState::new(Equation::Add, BlendFactor::One, BlendFactor::Zero));
    load_material(
        ShaderSource::Glsl { vertex: VS, fragment: FS_COMPOSITE },
        MaterialParams {
            pipeline_params: PipelineParams {
                color_blend: blend,
                ..Default::default()
            },
            uniforms: vec![
                UniformDesc::new("u_params", UniformType::Float4),
                UniformDesc::new("u_night", UniformType::Float4),
                UniformDesc::new("u_weather", UniformType::Float4),
                UniformDesc::new("u_fx", UniformType::Float4),
                // 注意：这里每个 uniform 只能出现一次——macroquad 的 uniform 值是按本表顺序
                // 整块上传的，同名重复槽位会被后一个（默认 0）覆盖，等于该 uniform 永远读 0。
                UniformDesc::new("u_lod", UniformType::Float4),
                UniformDesc::new("u_screen", UniformType::Float2),
                // 光晕：**必须在表里**，否则 `set_uniform("u_glow", …)` 会被 macroquad 判成
                // "non-existing uniform" 直接吞掉（每帧一条 warn，画面零变化）——着色器里的
                // `u_glow` 于是恒为 GL 默认 0，`if (u_glow.x > 0.001)` 永不成立，整段 bloom 静默失效。
                UniformDesc::new("u_glow", UniformType::Float4),
            ],
            textures: vec!["LightMap".to_string()],
        },
    )
    .ok()
}

impl Gfx {
    pub fn new(quality: Quality) -> Self {
        // 物理像素口径：RT 尺寸 = 逻辑屏幕 × dpi × scale。
        // `?phys=0`（env XSJ_PHYS=0）退回旧口径（逻辑像素）做 A/B；XSJ_DPR_CAP 可把 dpi 压到上限。
        // **默认 false = 旧口径（逻辑像素）**：`phys=1` 会把 scene RT 从 0.285M 抬到 4.56M（16×），
        // 真机是"抖动消失帧率略降"还是"腰斩"目前无数据 → 用户 `?phys=1` 亲手试过再由 Lead 翻默认。
        // 环境变量 `XSJ_PHYS=1` 给本机/脚本，URL `?phys=1` 给真机。
        let phys = std::env::var("XSJ_PHYS").map(|v| v != "0").unwrap_or(false);
        let dpr_cap = std::env::var("XSJ_DPR_CAP")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| *v >= 1.0)
            .unwrap_or(8.0);
        let dpi = std::env::var("XSJ_DPR")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| *v >= 1.0)
            .unwrap_or_else(screen_dpi_scale)
            .clamp(1.0, dpr_cap);
        let dpi = if phys { dpi } else { 1.0 };
        let (sw, sh) = (
            (screen_width().max(16.0) * dpi),
            (screen_height().max(16.0) * dpi),
        );
        let light_scale = quality.light_scale();
        // 起始 scale 只是占位：真档位在 `init_zoom`（那时才知道 zoom）由池建档，
        // 这里**不建 RT**（少两次 glTexImage2D，也让 `total=` 从 0 起算）。
        let scene_scale = quality.scene_scale().clamp(0.20, 1.0);

        let add_mat = make_add_mat();
        let comp_mat = make_comp_mat();
        let water_mat = make_water_mat();
        let white = {
            let img = Image::gen_image_color(4, 4, WHITE);
            let t = Texture2D::from_image(&img);
            t.set_filter(FilterMode::Nearest);
            t
        };
        let enabled = match (&add_mat, &comp_mat) {
            (Some(_), Some(_)) => true,
            _ => {
                warn!("gfx: shader 材质创建失败，降级为直出渲染");
                false
            }
        };

        let comp_lod = Self::lod_for(quality);
        // 合成目标缩放：XSJ_COMP_SCALE（默认 1.0 = 不变）。main 可用 URL `?comp=` 覆盖。
        let comp_scale = std::env::var("XSJ_COMP_SCALE")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| *v >= 0.2 && *v <= 1.0)
            .unwrap_or(1.0);
        // 预算兜底：XSJ_RT_BUDGET（默认见 RT_BUDGET_DEFAULT）。非法值一律用默认值。
        let budget_env = std::env::var("XSJ_RT_BUDGET").ok();
        let budget = resolve_budget(-1.0, budget_env.as_deref());
        // XSJ_RT_LVL=n 钉死档位（A/B 与截图对比用：中途自动升降档会污染逐像素对比）
        let pin_lvl = std::env::var("XSJ_RT_LVL")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .map(|v| v.min(LVL_MIN));
        let mut g = Self {
            enabled,
            quality,
            light_scale,
            scene_scale,
            lvl: pin_lvl.unwrap_or(1),
            budget,
            pin_lvl,
            zoom: 1.0,
            dpi,
            dpr_cap,
            phys,
            last_fps: 0.0,
            probe: std::env::var("XSJ_PROBE").is_ok(),
            probe_t: 0.0,
            screen_hz: 60.0,
            target_fps: Self::target_for_hz(60.0),
            fx_level: 0,
            fx_forced: std::env::var("XSJ_FX_LEVEL").is_ok(),
            low_t: 0.0,
            hold_t: 0.0,
            high_t: 0.0,
            deadzone: false,
            gain: GainState::Idle,
            gain_last: 0.0,
            no_gain_until: 0.0,
            no_gain_lvl: None,
            fps_ref: 0.0,
            fps_before: 0.0,
            pending_why: None,
            hz_bad: false,
            dyn_on: std::env::var("XSJ_DYN").map(|v| v != "0").unwrap_or(false),
            // 光晕默认值：阈值 0.60 只让"很亮的东西"（火把芯/魂晶/爆炸）外溢；
            // 半径 3px 是屏幕空间常量 —— 4× 缩放下也只是一圈薄雾，不会糊成一片；
            // 强度 0.75 在夜景里明显、白天几乎看不出（阈值本身已经把白天普通地表滤掉）。
            glow_boost: 0.0,
            glow: {
                #[cfg(not(target_arch = "wasm32"))]
                let off = std::env::var("XSJ_NO_GLOW").is_ok();
                #[cfg(target_arch = "wasm32")]
                let off = false;
                if off { 0.0 } else { 0.60 }
            },
            // 阈值定在"接近纯白"：像素画的草皮在白天也能到 0.8+，阈值低一点整屏就糊了。
            // 0.85 只放过火芯/魂晶/爆闪这类真高光（实测野外 +2.6、村庄 +1.9，观感"有光但不糊"）。
            glow_threshold: 0.85,
            glow_radius: 3.0,
            exposure: quality.exposure(),
            vignette: match quality {
                Quality::Standard => 0.10,
                Quality::Hd => 0.18,
                Quality::Ultra => 0.22,
            },
            saturation: 1.12,
            contrast: 1.06,
            scene: None,
            light: None,
            slots: (0..K_STEPS.len()).map(|_| None).collect(),
            cur: usize::MAX,
            pool_on: std::env::var("XSJ_RT_POOL").map(|v| v != "0").unwrap_or(true),
            alloc_frame: false,
            alloc_total: 0,
            inited: false,
            comp_scale,
            comp: None,
            batch_switches: std::cell::Cell::new(0),
            add_mat,
            comp_mat,
            falloff: radial_falloff(96),
            w: sw,
            h: sh,
            lights_drawn: 0,
            light_radius_k: 0.62,
            light_gain: 0.50,
            water_mat,
            white,
            no_comp: std::env::var("XSJ_NO_COMPOSITE").is_ok(),
            no_light: std::env::var("XSJ_NO_LIGHT").is_ok(),
            comp_blit: std::env::var("XSJ_COMPOSITE_BLIT").is_ok(),
            comp_lod,
        };
        // XSJ_FX_LEVEL=n 强制特效档（探针/截图对比用）：构造时先落一次真实效果
        if let Ok(v) = std::env::var("XSJ_FX_LEVEL") {
            if let Ok(n) = v.parse::<u32>() {
                g.set_fx_level(n.min(3) as u8);
            }
        }
        g
    }

    /// 由屏幕刷新率推目标帧率：120Hz→110 / 90Hz→85 / 60Hz→58，并夹在 Hz 以内。
    /// Hz 非法（探测失败/0/NaN）一律按 60 处理 → 60Hz 设备行为与旧版一致。
    /// **按实测刷新率线性推**，不再分段写死：
    /// `target = hz × 0.93`，夹在 [55, 175]。
    /// 期望：60→56 / 90→84 / 120→112 / 144→134 / 165→153。
    /// 为什么不再写死：旧版 120Hz→110 是低估（手机其实常见 144/165Hz），
    /// 而且写死档位会让"同一台机器换个屏"就要改代码。
    pub fn target_for_hz(hz: f32) -> f32 {
        let hz = if hz.is_finite() && (20.0..=400.0).contains(&hz) {
            hz
        } else {
            60.0
        };
        (hz * 0.93).clamp(55.0, 175.0).round()
    }

    /// 写入探测到的刷新率（Rust 启动时读网页桥，只调一次）。非法值回落 60。
    pub fn set_screen_hz(&mut self, hz: f32) {
        let hz = if hz.is_finite() && (20.0..=400.0).contains(&hz) {
            hz
        } else {
            60.0
        };
        self.screen_hz = hz;
        self.target_fps = Self::target_for_hz(hz);
    }

    /// 当前特效档（0 全开 / 1 无云影与水面高光条 / 2 再关其余装饰特效 / 3 光照图最近邻采样）
    pub fn fx_level(&self) -> u8 {
        self.fx_level
    }

    /// 设定特效档：唯一会改光照图采样滤波的地方（第 3 档才动，顺序不可颠倒）
    fn set_fx_level(&mut self, lvl: u8) {
        let lvl = lvl.min(3);
        if lvl == self.fx_level {
            return;
        }
        self.fx_level = lvl;
        // 第 ③ 档：光照图从双线性改最近邻（省一次各向插值，观感更硬但几乎看不出）
        // 池里每张 light RT 都要跟着改，否则切档后又变回双线性（那是"档位偷偷回退"）
        self.apply_light_filter();
        self.probe_dyn(if lvl > 0 { "fx-down" } else { "fx-up" });
    }

    /// 开关 `[dyn]` 心跳打印（原生走 `XSJ_PROBE`；wasm 没有环境变量，
    /// 由 main 读 `?scale=1` 标志位后调这里打开 —— 否则手机上只有"改档那一帧"有输出）。
    pub fn set_probe(&mut self, on: bool) {
        self.probe = on;
    }

    /// 当前特效档对应的光照图采样滤波
    fn light_filter(&self) -> FilterMode {
        if self.fx_level >= 3 {
            FilterMode::Nearest
        } else {
            FilterMode::Linear
        }
    }

    /// 把当前特效档的滤波应用到池里所有 light RT + 当前 light
    fn apply_light_filter(&mut self) {
        let f = self.light_filter();
        for s in self.slots.iter_mut().flatten() {
            s.light.texture.set_filter(f);
        }
        if let Some(l) = &self.light {
            l.texture.set_filter(f);
        }
    }

    /// 新建一张 RT 并记账（探针 `alloc=` / `total=`）
    fn rt_alloc(&mut self, w: u32, h: u32) -> RenderTarget {
        self.alloc_frame = true;
        self.alloc_total += 1;
        render_target(w.max(16), h.max(8))
    }

    /// 档位对应的 k（世界纹素 → RT 像素）
    pub fn lvl_k(&self) -> f32 {
        K_STEPS[self.lvl.min(LVL_MIN)]
    }

    /// 探针/验收用：当前档位相对"最高档"的分辨率比例（1.00 = 满档，0.50 = 半档…）。
    /// 只是把离散档位换算回旧 `dyn_scale` 的口径，让 perf-guard.sh 的 `dyn=` 列继续有值、
    /// 让"目标帧率驱动降档"能在探针里一眼看出降到第几档。只读，不参与任何渲染决策。
    pub fn dyn_ratio(&self, zoom: f32) -> f32 {
        let top = Self::top_lvl(self.zeff(zoom));
        (K_STEPS[self.lvl.min(LVL_MIN)] / K_STEPS[top.min(LVL_MIN)].max(0.05)).min(1.0)
    }

    /// 当前档位对应 scene RT 的像素总量（探针/验收用）
    pub fn rt_px(&self) -> f32 {
        self.w * self.h * (self.scene_scale * self.scene_scale)
    }

    /// 当前光照图的像素总量（探针 `light_px=`）。它曾是整条管线里**最大**的一张
    /// （Ultra 0.75 × 4.03M = 2.27M px > 同预算内的 scene），现在随档位联动下降。
    pub fn light_px(&self) -> f32 {
        self.w * self.h * (self.light_scale * self.light_scale)
    }

    /// 进程累计新建 RT 张数（探针 `total=`）
    pub fn alloc_total(&self) -> u32 {
        self.alloc_total
    }

    /// 本帧是否新建过 RT（探针 `alloc=`）
    pub fn alloc_frame(&self) -> bool {
        self.alloc_frame
    }

    /// 池里已建档（真的分配过 RT）的档位数（探针 `pool=`）
    pub fn pool_slots(&self) -> usize {
        self.slots.iter().filter(|s| s.is_some()).count()
    }

    /// 当前 scene RT（未建档时 None —— 绘制前必须已 `init_zoom`）
    fn scene_rt(&self) -> Option<&RenderTarget> {
        self.scene.as_ref()
    }

    /// 当前 light RT
    fn light_rt(&self) -> Option<&RenderTarget> {
        self.light.as_ref()
    }

    /// 画质允许的**最高分辨率档**（index 越小越清晰）：`top_lvl` 之上再按画质档下移
    /// （Ultra 0 偏移 = 不做超采样的最高档，Hd +1，Standard +2）。
    /// 画质档是"起点/上限"：自动降档可以在 fps 不足时继续往下走，但不许越过它往上升。
    fn cap_lvl(zeff: f32, q: Quality) -> usize {
        (Self::top_lvl(zeff) + q.lvl_offset()).min(LVL_MIN)
    }

    /// 光照图有效缩放 = 画质系数 × 档位联动（以画质上限档为基准），
    /// 再受「单张 RT ≤ budget」与 1/32 网格（纹素边界友好）约束。
    ///
    /// 为什么要联动：光照明暗是**低频信号**，降采样几乎不掉观感（双线性放大天然平滑），
    /// 而它是 48 个光源加法混合的目标缓冲 —— 2.27M px 的那张比场景还贵。
    fn light_scale_for(&self, lvl: usize, cap: usize) -> f32 {
        let f = (K_STEPS[lvl.min(LVL_MIN)] / K_STEPS[cap.min(LVL_MIN)].max(0.05)).min(1.0);
        let mut ls = (self.quality.light_scale() * f).max(0.08);
        let max_ls = (self.budget / (self.w * self.h).max(1.0)).sqrt();
        if ls > max_ls {
            ls = max_ls;
        }
        ((ls * 32.0).floor() / 32.0).max(0.0625)
    }

    /// 确保池里第 `lvl` 档有两张**尺寸正确**的 RT，并把它们设为当前句柄。
    /// 尺寸/画质对不上就重建该档（旋转、DPR、画质切换走这里），对得上就纯换句柄。
    fn ensure_slot(&mut self, lvl: usize) {
        let lvl = lvl.min(LVL_MIN);
        let sc_w = (self.w * self.scene_scale).max(16.0) as u32;
        let sc_h = (self.h * self.scene_scale).max(16.0) as u32;
        let ls = self.light_scale;
        let lt_w = (self.w * ls).max(8.0) as u32;
        let lt_h = (self.h * ls).max(8.0) as u32;
        let stale = match &self.slots[lvl] {
            None => true,
            Some(s) => {
                s.sc_w != sc_w
                    || s.sc_h != sc_h
                    || s.lt_w != lt_w
                    || s.lt_h != lt_h
                    || (s.light_scale - ls).abs() > 1e-4
            }
        };
        if stale {
            let scene = self.rt_alloc(sc_w, sc_h);
            scene.texture.set_filter(FilterMode::Nearest);
            let light = self.rt_alloc(lt_w, lt_h);
            light.texture.set_filter(self.light_filter());
            self.slots[lvl] = Some(RtSlot {
                scene,
                light,
                light_scale: ls,
                sc_w,
                sc_h,
                lt_w,
                lt_h,
            });
        }
        let s = self.slots[lvl].as_ref().expect("slot 刚建档");
        self.scene = Some(s.scene.clone());
        self.light = Some(s.light.clone());
        self.cur = lvl;
    }

    /// 切到第 `lvl` 档：只算有效 light 缩放 + 换句柄（池化），**不调用 render_target()**。
    /// `XSJ_RT_POOL=0` 时退化为"每档都重建、只留一张"的旧路径（A/B 对照与救急）。
    fn use_slot(&mut self, lvl: usize) {
        let lvl = lvl.min(LVL_MIN);
        let cap = Self::cap_lvl(self.zeff(self.zoom), self.quality);
        self.light_scale = self.light_scale_for(lvl, cap);
        if !self.pool_on {
            for (i, s) in self.slots.iter_mut().enumerate() {
                if i != lvl {
                    *s = None;
                }
            }
            self.slots[lvl] = None;
        }
        self.ensure_slot(lvl);
    }

    /// 分辨率/特效档变更探针：**只在档位真变了时**打一行（另外 `XSJ_PROBE=1` 时每秒打一次心跳）。
    /// 列名固定：`[dyn] idx= lvl= fps= target= k= scale= rt_px= fx= light_px= alloc= total= pool=`
    fn probe_dyn(&self, why: &str) {
        println!(
            "[dyn] idx={} lvl={} fps={:.1} target={:.0} k={:.3} scale={:.3} rt_px={} fx={} light_px={} \
             alloc={} total={} pool={} low_t={:.2} hold_t={:.2} gain={:.2} why={}",
            self.lvl,
            self.lvl,
            self.last_fps,
            self.target_fps,
            self.lvl_k(),
            self.scene_scale,
            self.rt_px() as u32,
            self.fx_level,
            self.light_px() as u32,
            self.alloc_frame as u8,
            self.alloc_total,
            self.pool_slots(),
            self.low_t,
            self.hold_t,
            self.gain_last,
            why
        );
    }

    /// main 每帧告知相机 zoom（`fit_zoom` 真值）。**只有 zoom 真变化时才重建 RT**
    /// （旋转/改窗口/DPR 变化），普通帧是一次比较就返回，不做 realloc。
    pub fn set_cam_zoom(&mut self, zoom: f32) {
        let z = if zoom.is_finite() && zoom > 0.02 {
            zoom
        } else {
            self.zoom.max(0.05)
        };
        if (z - self.zoom).abs() < 1e-4 {
            return;
        }
        self.zoom = z;
        let before = self.lvl;
        let had_rt = self.w >= 16.0;
        self.apply_zoom(z);
        if self.lvl != before {
            self.probe_dyn("zoom");
        } else if had_rt {
            // 档位没变但 zoom 变了 → scale/RT 尺寸必须跟着变（否则画面比例会错）
            self.probe_dyn("zoom-rescale");
        }
    }

    /// 有效缩放：世界像素 → **物理**像素 = 逻辑 zoom × dpi。
    /// 档位阶梯（K_STEPS）就是按这个比例定义"整数纹素对齐"的，所以凡是拿 zoom 去比 K_STEPS
    /// 的地方都必须先乘 dpi（否则 dpi=4 时 1 个 RT 像素被放大 4 倍铺屏 = 用户看到的抖动）。
    /// 有效 dpi：`XSJ_DPR` 可伪造（本机 dpi=1，用它验证 dpi>1 的代码路径）；
    /// 否则取 macroquad 的 `screen_dpi_scale()`（= 物理后备 / 逻辑窗口），再受 `XSJ_DPR_CAP` 压制。
    fn resolve_dpi(&self) -> f32 {
        if !self.phys {
            return 1.0;
        }
        let base = std::env::var("XSJ_DPR")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| *v >= 1.0)
            .unwrap_or_else(screen_dpi_scale);
        base.clamp(1.0, self.dpr_cap)
    }

    fn zeff(&self, zoom: f32) -> f32 {
        (zoom.max(0.05) * self.dpi).max(0.02)
    }

    /// 不做超采样的最高可用档：`scene_scale = k / zeff ≤ 1` 即 `k ≤ zeff`。
    /// 让 RT 比屏幕还大（scene_scale > 1）只会白烧填充率，还会让 Nearest 下采样产生相位抖动。
    fn top_lvl(zeff: f32) -> usize {
        let z = zeff.max(0.05);
        let mut l = 0usize;
        while l < LVL_MIN && K_STEPS[l] > z * 1.0001 {
            l += 1;
        }
        l
    }

    /// 某档位在给定 zoom 下的 scene RT 像素总量
    fn px_at(&self, lvl: usize, zeff: f32) -> f32 {
        let s = (K_STEPS[lvl.min(LVL_MIN)] / zeff.max(0.05)).min(1.0);
        self.w * self.h * s * s
    }

    /// 起始定档：`zoom` 在第一次 `update` 之后才是真值，所以定档单独一步。
    ///
    /// 起始取**画质允许的最高可用档**（`cap_lvl`：Ultra 最清晰，Hd/Std 依次低一档），
    /// 之后只在掉帧时才逐档降 —— 顺序与旧版一致：先试着全速跑，跑不动才降。
    /// `XSJ_SCENE_SCALE=v` 是历史 A/B 开关（连续值），这里吸附成离散档并作为**上限**
    /// （只许更低）；`XSJ_RT_LVL=n` 则直接钉死。**池建档就发生在这一步之后**。
    pub fn init_zoom(&mut self, zoom: f32) {
        let z = zoom.max(0.05);
        self.zoom = z;
        self.lvl = self
            .pin_lvl
            .unwrap_or_else(|| Self::cap_lvl(self.zeff(z), self.quality));
        if self.pin_lvl.is_none() {
            if let Some(v) = std::env::var("XSJ_SCENE_SCALE")
                .ok()
                .and_then(|v| v.parse::<f32>().ok())
            {
                self.lvl = self.lvl.max(Self::lvl_for_scale(v, self.zeff(z)));
            }
        }
        self.inited = true;
        self.apply_zoom(z);
    }

    /// 把连续缩放值吸附到最近的离散档（0 = 最高分辨率）
    fn lvl_for_scale(scale: f32, zoom: f32) -> usize {
        let want_k = (scale.clamp(0.10, 1.0) * zoom.max(0.05)).max(0.01);
        let mut best = 0usize;
        for (i, k) in K_STEPS.iter().enumerate() {
            if (*k - want_k).abs() < (K_STEPS[best] - want_k).abs() {
                best = i;
            }
        }
        best
    }

    /// 把「档位 index + zoom」换算成 `scene_scale` 并切到池里对应那张 RT。
    ///
    /// 三条硬约束，顺序不可换：
    ///   ① `k ≤ zoom`：scene_scale ≤ 1，不做超采样；
    ///   ② **画质上限** `cap_lvl`：档位 index 不许小于它（Ultra 最清晰、Std 最省）；
    ///   ③ **像素预算**：`budget` 超了就再降一档，直到装得下（最低档不再降）——
    ///      这是"再烂的机器也能跑到目标附近"的绝对兜底，DPI 再高也拖不死。
    /// 档位是唯一状态：这里只会把 index 往上抬（降分辨率），绝不擅自升档（升档归 adapt）。
    /// 切档只换句柄：`use_slot()` 命中已建档的档位时 **0 次 `glTexImage2D`**。
    pub fn apply_zoom(&mut self, zoom: f32) {
        let z = zoom.max(0.05);
        self.zoom = z;
        let ze = self.zeff(z); // 世界像素 → 物理像素
        let before = self.lvl;
        if self.pin_lvl.is_none() {
            let cap = Self::cap_lvl(ze, self.quality);
            if self.lvl < cap {
                self.lvl = cap;
            }
            // 预算兜底只允许 **idx 变大**（更省），绝不回档 —— 回档永远只看 fps 高帧计时，
            // 两条机制因此不会互相抢（这正是旧版"两套机制抢 scene_scale"的病根）。
            while self.lvl < LVL_MIN && self.px_at(self.lvl, ze) > self.budget {
                self.lvl += 1;
            }
        }
        let want = (K_STEPS[self.lvl.min(LVL_MIN)] / ze).clamp(0.02, 1.0);
        let scale_changed = (want - self.scene_scale).abs() > 1e-3;
        self.scene_scale = want;
        // 档位变了 / 尺寸变了 / 还没建档 → 切池（同一帧内完成，绝不让"档位变了但 RT 没跟上"）
        if scale_changed || self.cur != self.lvl || self.scene.is_none() {
            self.use_slot(self.lvl);
        }
        if self.lvl > before {
            let cap = Self::cap_lvl(ze, self.quality);
            self.probe_dyn(if self.lvl == cap { "clamp-qual" } else { "budget" });
        }
    }

    /// 运行时自适应：**只升降档位 index**（+ 到最低档后再按序降特效），带滞回。
    ///
    ///   fps < 目标×0.90 持续 1.2s → 降一档（index+1）；已在最低档 → 降一级特效
    ///   fps > 目标×0.97 持续 3.0s → 先还一级特效，再升一档（且不许超过预算/画质上限）
    ///   中间死区（lo..hi）→ 两个计时清零（防"阈值上抖一下就来回切"）
    /// 目标帧率由屏幕刷新率推（120Hz→110 / 90Hz→85 / 其它→58），不是写死的 60Hz 阈值。
    ///
    /// zoom 由 `set_cam_zoom` 提供（main 每帧告知），这里只读不写 —— 分辨率只有一个状态机。
    /// `fps` 就是 main 探针打印的**同一个量**（`App::fps_smooth`）；死区的清零行为见
    /// `low_t`/`high_t` 与 `probe_dyn` 的 `low_t=` 列（真机"掉帧不降档"就是在这里查出来的）。
    pub fn adapt_resolution(&mut self, fps: f32, dt: f32) {
        // 测速/验收开关：XSJ_NO_DYN=1 冻结自动升降档（否则 RT 中途变化会污染 A/B 与截图对比）
        // XSJ_FX_LEVEL=n 强制特效档时同样停手（否则"强制"就不成立），XSJ_RT_LVL=n 钉死档位。
        let frozen = self.pin_lvl.is_some()
            || self.fx_forced
            || !self.dyn_on
            || std::env::var("XSJ_NO_DYN").is_ok();
        let dt = dt.clamp(0.0, 0.25);
        let zoom = self.zoom;
        self.last_fps = fps;
        // 改档 = 重建 RT（本身几个 ms），改完给一段冷静期
        const DOWN_T: f32 = 1.2; // 低帧累计多久才降一档
        const UP_T: f32 = 3.0; // 高帧累计多久才升一档（比降慢，防"刚升档又掉"）
        // 改档后的冷静期。必须 ≥ GAIN_SKIP_T+GAIN_MEAS_T（0.3+1.5=1.8），
        // 否则"下一次降档"会在上一次的收益窗口结束前发生，把测量打断 →
        // 只有最后一档才知道自己有没有用（真机就会一路降到底才发现没用）。
        const HOLD_T: f32 = 2.0;
        let target = self.target_fps.max(20.0);
        let lo = target * 0.90;
        let hi = target * 0.97;
        self.hold_t = (self.hold_t - dt).max(0.0);
        self.no_gain_until = (self.no_gain_until - dt).max(0.0);
        if self.no_gain_until <= 0.0 {
            self.no_gain_lvl = None;
        }
        self.fps_ref = if self.fps_ref <= 0.0 {
            fps
        } else {
            self.fps_ref + (fps - self.fps_ref) * 0.05
        };
        // ---- 降档收益判定（P0-e）：降档必须证明自己有用，没用就退回 ----
        if !frozen {
            self.gain = match self.gain {
                GainState::Skip(t) => {
                    let t = t - dt;
                    if t <= 0.0 {
                        GainState::Measure(0.0, 0.0, 0)
                    } else {
                        GainState::Skip(t)
                    }
                }
                GainState::Measure(t, sum, n) => {
                    let (t, sum, n) = (t + dt, sum + fps, n + 1);
                    if t >= GAIN_MEAS_T {
                        let mean = sum / n.max(1) as f32;
                        let base = if self.fps_before > 1.0 { self.fps_before } else { 1.0 };
                        let gain = mean / base - 1.0;
                        self.gain_last = gain;
                        if gain < GAIN_MIN && self.pin_lvl.is_none() {
                            // 降了没收益 → 退回，并在 10s 内不再尝试这一档或更低
                            let bad = self.lvl;
                            self.lvl = self.lvl.saturating_sub(1);
                            self.no_gain_lvl = Some(bad);
                            self.no_gain_until = NO_GAIN_HOLD_T;
                            self.hold_t = HOLD_T;
                            self.pending_why = Some("no-gain-revert");
                        }
                        GainState::Idle
                    } else {
                        GainState::Measure(t, sum, n)
                    }
                }
                GainState::Idle => GainState::Idle,
            };
        }
        // 探针心跳：XSJ_PROBE=1 时每 ~1s 一行（改档时另有一行，见 probe_dyn）
        self.probe_t += dt;
        if self.probe && self.probe_t >= 1.0 {
            self.probe_t = 0.0;
            self.probe_dyn(if self.hz_bad {
                "hz_inconsistent"
            } else if !self.dyn_on {
                "frozen-user"
            } else if frozen {
                "frozen"
            } else if !matches!(self.gain, GainState::Idle) {
                "gaining"
            } else if self.no_gain_until > 0.0 {
                "no-gain-hold"
            } else if self.deadzone {
                "deadzone"
            } else {
                "tick"
            });
        }

        if !frozen {
            if fps < lo {
                self.deadzone = false;
                self.high_t = 0.0;
                self.low_t += dt;
                if self.low_t >= DOWN_T && self.hold_t <= 0.0 {
                    self.low_t = 0.0;
                    // 降档前先看这条"降了也没用"的冷却：10s 内不许再降到那一档或更低
                    let blocked = match self.no_gain_lvl {
                        Some(nl) => self.no_gain_until > 0.0 && self.lvl + 1 >= nl,
                        None => false,
                    };
                    if self.lvl < LVL_MIN && !blocked {
                        // ① 先降分辨率：档位 +1（scene_scale 由档位导出，单一路径）
                        //    降完立刻进收益测量：1.5s 后 fps 没涨够 8% 就退回（P0-e）
                        self.gain = GainState::Skip(GAIN_SKIP_T);
                        self.fps_before = self.fps_ref.max(fps.max(1.0));
                        self.gain_last = 0.0;
                        self.lvl += 1;
                        self.hold_t = HOLD_T;
                    } else if !self.fx_forced && self.fx_level < 3 && self.lvl >= LVL_MIN {
                        // ② 分辨率见底了才降特效（顺序：云影/高光 → 其余特效 → 光照采样）
                        self.set_fx_level(self.fx_level + 1);
                        self.hold_t = HOLD_T;
                    }
                    // 都见底：什么都不做，保持
                }
            } else if fps > hi {
                self.deadzone = false;
                self.low_t = 0.0;
                self.high_t += dt;
                if self.high_t >= UP_T && self.hold_t <= 0.0 {
                    self.high_t = 0.0;
                    if !self.fx_forced && self.fx_level > 0 {
                        // 恢复：先还特效（倒序），最后才回分辨率
                        self.set_fx_level(self.fx_level - 1);
                        self.hold_t = HOLD_T;
                    } else if self.lvl > Self::cap_lvl(self.zeff(zoom), self.quality) {
                        // 升档也要过预算：升上去装不下就等于没升（否则会立刻被 apply_zoom 打回来）
                        let up = self.lvl - 1;
                        if self.px_at(up, self.zeff(zoom)) <= self.budget {
                            self.lvl = up;
                            self.hold_t = HOLD_T;
                            self.probe_dyn("fps-up");
                        }
                    }
                }
            } else {
                // 中间区间（死区）：两个计时都清零，避免抖动。
                // 这是**故意**的：实测"降分辨率不保证提速"（1440×2801 上 rt 645K→161K 反而慢 15%），
                // 为目标×0.90~0.97 这点差距去降档 = 画质掉了、帧率没回来。探针 why=deadzone 记录。
                self.deadzone = true;
                self.low_t = 0.0;
                self.high_t = 0.0;
            }
        }
        // 档位可能变了 → 同步 scale/RT（唯一写 scene_scale 的地方）
        self.apply_zoom(zoom);
        // 改档事件等 RT 切完再打探针（避免 idx/scale 短暂不一致的误导行）
        if let Some(w) = self.pending_why.take() {
            self.probe_dyn(w);
        }
    }

    pub fn set_quality(&mut self, q: Quality) {
        if self.quality == q {
            return;
        }
        // 画质档 = **档位起点/上限** + 光照系数 + 合成 LOD + 曝光（三档必须真的不一样）
        self.quality = q;
        self.exposure = q.exposure();
        self.comp_lod = Self::lod_for(q);
        // 光照图有效缩放含画质系数 → 池里每张 light RT 都作废（scene RT 与画质无关，尺寸
        // 校验不过才重建，见 `ensure_slot`）。画质切换是用户动作，不是每帧事件。
        for s in self.slots.iter_mut() {
            *s = None;
        }
        self.cur = usize::MAX;
        if self.inited {
            // 立刻重算档位并在池里切换（不能只改光照/曝光就完事）
            self.apply_zoom(self.zoom);
        }
    }

    /// 屏幕尺寸变化时重建 RT（手机旋转 / 地址栏收起）。
    pub fn resize_if_needed(&mut self) {
        // 本帧分配记账清零：init_zoom 的建档要能被第一帧探针看到，所以清在这里
        // （它在 update 链路里、任何 adapt/apply 之前）。
        self.alloc_frame = false;
        self.batch_switches.set(0);
        let (sw, sh) = (
            (screen_width().max(16.0) * self.dpi),
            (screen_height().max(16.0) * self.dpi),
        );
        if (sw - self.w).abs() < 1.0 && (sh - self.h).abs() < 1.0 {
            return;
        }
        self.resize(sw, sh);
    }

    /// 屏幕尺寸变了 → 池里所有档位的尺寸都失效，整池作废（一次性事件：旋转/地址栏收起）。
    /// 之后按当前档位惰性重建，`total=` 只涨这一次的 2 张。
    pub fn resize(&mut self, sw: f32, sh: f32) {
        self.w = sw.max(16.0);
        self.h = sh.max(16.0);
        for s in self.slots.iter_mut() {
            *s = None;
        }
        self.cur = usize::MAX;
        self.use_slot(self.lvl);
        self.comp = None;
        self.ensure_comp();
    }

    /// 帧首：用**真实 glClear** 给两张 RT 铺底，取代原先的两张全屏矩形。
    ///
    /// 为什么等价：旧路径在各自 RT 上画一张 alpha=1 的矩形，覆盖范围正好是整个 RT，
    /// 混合结果就是纯色；`clear_background` 走的 `PassAction::clear_color` 直接清整个
    /// 附件，写出的颜色与矩形逐位相同，但省掉「读 8MB + 混合 + 写 8MB」的逐像素 fill
    /// （llvmpipe/软化下这是纯带宽）。裁剪/视口无关：glClear 忽略 viewport，清的正是 RT 全幅。
    ///
    /// 必须在**本帧还没有任何待提交绘制**时调用（`quad_gl::clear` 会 `clear_draw_calls`），
    /// 所以它在 `draw()` 最前面、`begin_scene` 之前。顺序：先 light（环境色），后 scene（天空色）。
    /// 把颜色量化到 macroquad 顶点色用的同一 8bit 网格（`(v*255.) as u8`，即**截断**）。
    /// 旧路径是全屏矩形：颜色先被截断成 Byte4 再进 shader；glClear 侧是 float→unorm8
    /// （四舍五入）。不先量化就会和旧路径差 1 个 LSB（实测 71% 像素差 ≤2），
    /// 量化后两边写入的字节完全相同 → 逐像素一致。
    fn q8(c: f32) -> f32 {
        ((c * 255.0).clamp(0.0, 255.0) as u8) as f32 / 255.0
    }

    pub fn begin_frame(&self, sky: Color, ambient: Color) {
        self.bc(2);
        if !self.enabled {
            set_default_camera();
            clear_background(sky);
            return;
        }
        let (Some(light), Some(scene)) = (self.light_rt(), self.scene_rt()) else {
            // 池还没建档（init_zoom 之前）：直接出屏，绝不 panic
            set_default_camera();
            clear_background(sky);
            return;
        };
        let ls = self.light_scale;
        let (lw, lh) = ((self.w * ls).max(16.0), (self.h * ls).max(8.0));
        set_camera(&pixel_cam(lw, lh, Some(light.clone())));
        clear_background(Color::new(
            Self::q8(ambient.r),
            Self::q8(ambient.g),
            Self::q8(ambient.b),
            1.0,
        ));
        set_camera(&pixel_cam(self.w, self.h, Some(scene.clone())));
        clear_background(Color::new(Self::q8(sky.r), Self::q8(sky.g), Self::q8(sky.b), 1.0));
    }

    /// 第一趟：把后续绘制导向场景 RT（天空色铺底已在 `begin_frame` 用 glClear 做过，
    /// 这里只切相机；`enabled=false` 时相机已在 `begin_frame` 退回默认帧缓冲）。
    pub fn begin_scene(&self) {
        self.bc(1);
        if !self.enabled {
            return;
        }
        let Some(scene) = self.scene_rt() else { return };
        let cam = pixel_cam(self.w, self.h, Some(scene.clone()));
        set_camera(&cam);
    }

    /// 第二趟：光照图（环境色 + 加法累加各光源）。
    /// `ambient` 已由 `begin_frame` 用 glClear 铺进光照图，这里只做加法叠光源。
    pub fn light_pass(&mut self, lights: &[LightSrc], cam_center: Vec2, cam_zoom: f32) {
        self.bc(2);
        self.lights_drawn = 0;
        if !self.enabled || self.no_light {
            return;
        }
        let ls = self.light_scale;
        let (lw, lh) = ((self.w * ls).max(16.0), (self.h * ls).max(8.0));
        let Some(light) = self.light_rt() else { return };
        let cam = pixel_cam(lw, lh, Some(light.clone()));
        set_camera(&cam);

        let Some(add) = &self.add_mat else { return };
        let ds = cam_zoom * self.dpi; // 世界像素 → 物理像素
        let half = vec2(self.w * 0.5, self.h * 0.5);
        gl_use_material(add);
        for l in lights {
            let s = (l.pos - cam_center) * ds + half;
            let r = l.radius * self.light_radius_k * ds;
            if s.x + r < 0.0 || s.y + r < 0.0 || s.x - r > self.w || s.y - r > self.h {
                continue;
            }
            let d = r * 2.0 * ls;
            draw_texture_ex(
                &self.falloff,
                (s.x - r) * ls,
                (s.y - r) * ls,
                Color::new(
                    l.color.r,
                    l.color.g,
                    l.color.b,
                    l.color.a * self.light_gain,
                ),
                DrawTextureParams {
                    dest_size: Some(vec2(d, d)),
                    ..Default::default()
                },
            );
            self.lights_drawn += 1;
        }
        gl_use_default_material();
    }

    /// 水面通道：`begin` 之后用 `white_tex()` 当载体，在每格水面上画一次，
    /// shader 用世界坐标算波纹/高光/泡沫，所以整片水面波纹连续。
    pub fn water_begin(&self, time: f32, sun: Vec2, night: f32, k: Vec4, cam_center: Vec2, cam_zoom: f32) {
        if !self.enabled {
            return;
        }
        let Some(m) = &self.water_mat else { return };
        m.set_uniform("u_time", vec4(time, sun.x, sun.y, night));
        m.set_uniform("u_k", k);
        m.set_uniform(
            "u_cam",
            vec4(cam_center.x, cam_center.y, 1.0 / cam_zoom.max(0.01), self.h),
        );
        m.set_uniform("u_res", vec2(self.w, self.h));
        gl_use_material(m);
    }

    pub fn water_end(&self) {
        if !self.enabled {
            return;
        }
        gl_use_default_material();
    }

    /// 水面通道的载体纹理（1×1 白，未着色；颜色完全由 shader 决定）
    pub fn white_tex(&self) -> Texture2D {
        self.white.clone()
    }

    /// 合成趟当前生效的 LOD（诊断/探针用）
    pub fn comp_lod(&self) -> Vec4 {
        self.comp_lod
    }

    /// 本帧批次边界累计（探针 `calls=`；每帧由 `resize_if_needed` 清零）
    fn bc(&self, n: u32) {
        self.batch_switches.set(self.batch_switches.get() + n);
    }

    /// 本帧批次边界数（下界，见字段注释）
    pub fn batch_switches(&self) -> u32 {
        self.batch_switches.get()
    }

    /// 画质档 → 合成 LOD；XSJ_COMP_LOD=n 可只覆盖天气段（0 关 / 1 只雾 / 2 全开）用于对比
    fn lod_for(q: Quality) -> Vec4 {
        let mut l = q.comp_lod();
        if let Ok(v) = std::env::var("XSJ_COMP_LOD") {
            if let Ok(v) = v.parse::<f32>() {
                l.x = v.clamp(0.0, 2.0);
            }
        }
        l
    }

    /// 直接把 scene RT 放大铺满屏幕（Nearest 像素风放大，无任何逐像素数学）
    fn blit_scene(&self) {
        set_default_camera();
        let Some(scene) = self.scene_rt() else { return };
        draw_texture_ex(
            &scene.texture,
            0.0,
            0.0,
            WHITE,
            DrawTextureParams {
                dest_size: Some(vec2(screen_width(), screen_height())),
                flip_y: true,
                ..Default::default()
            },
        );
    }

    /// 第三趟：合成到屏幕。`night` 为夜色 tint 与强度。
    pub fn composite(&self, night: Color, wx: &Weather, time: f32) {
        self.bc(2);
        if !self.enabled {
            return;
        }
        let Some(c) = &self.comp_mat else { return };
        // 测速旁路：不跑合成 shader，直接把 scene 放大出屏
        // （曝光/夜色/天气等逐像素数学全部消失，只剩一次全屏贴图 fill）
        if self.no_comp || self.comp_blit {
            self.blit_scene();
            return;
        }
        // 目标：comp_scale >= 1 → 直接写后备缓冲（原路径，逐像素不变）；
        // < 1 → 写进一张小 RT，之后 comp_blit() 一次采样放大（blit 是廉价段，单独计时）
        let cs = self.comp_scale;
        // (tw,th) = 目标缓冲的**像素**尺寸（RT 口径）；直出路径的目标是帧缓冲，
        // 它的绘制坐标仍是**逻辑**屏幕尺寸（macroquad 默认相机做 dpi 换算）。
        let (tw, th) = if cs < 0.999 {
            ((self.w * cs).max(16.0), (self.h * cs).max(8.0))
        } else {
            (self.w.max(1.0), self.h.max(1.0))
        };
        let (dw, dh) = if cs < 0.999 {
            (tw, th)
        } else {
            (screen_width().max(1.0), screen_height().max(1.0))
        };
        match (cs < 0.999, self.comp.clone()) {
            (true, Some(rt)) => set_camera(&pixel_cam(tw, th, Some(rt))),
            _ => set_default_camera(),
        }
        c.set_uniform(
            "u_params",
            vec4(self.exposure, self.vignette, self.saturation, self.contrast),
        );
        c.set_uniform("u_lod", self.comp_lod);
        c.set_uniform("u_night", vec4(night.r, night.g, night.b, night.a));
        // 低档位不画天气（三次噪声采样 + 三层雨丝是 Standard 档最贵的一段）
        // Standard 档默认不画天气粒子（雨雪雾的三次噪声采样是该档最贵的一段）；
        // XSJ_WEATHER_FORCE=1 可强制开启（验收/截图用）
        // 特效降级第 ② 档也关掉天气（粒子/飘字以外的装饰特效），闪电保留（它是一次全屏提亮，几乎免费）
        let force = std::env::var("XSJ_WEATHER_FORCE").is_ok();
        let weather_on = force
            || ((!matches!(self.quality, Quality::Standard) || wx.flash > 0.01)
                && self.fx_level < 2);
        c.set_uniform(
            "u_weather",
            vec4(
                if weather_on { wx.rain } else { 0.0 },
                if weather_on { wx.snow } else { 0.0 },
                if weather_on { wx.fog } else { 0.0 },
                time,
            ),
        );
        // 雨密度随雨量提高（u_fx.z），风默认 1.0 由 main 调整
        c.set_uniform(
            "u_fx",
            vec4(
                wx.flash,
                if wx.wind > 0.0 { wx.wind } else { 1.0 },
                wx.rain,
                if weather_on { 1.0 } else { 0.0 },
            ),
        );
        c.set_uniform("u_screen", vec2(tw, th));
        // 档位开关：x=天气档(0 关/1 只雾/2 全开) y=暗角 z=饱和 w=对比
        // Ultra 全开（与旧版逐条一致），Hd 关对比，Standard 只留曝光与夜色
        let lod = match self.quality {
            Quality::Standard => vec4(0.0, 0.0, 0.0, 0.0),
            Quality::Hd => vec4(1.0, 1.0, 1.0, 0.0),
            Quality::Ultra => vec4(2.0, 1.0, 1.0, 1.0),
        };
        c.set_uniform("u_lod", lod);
        // 光晕：x=强度 y=阈值 z=半径(像素) w=保留。强度 0 时着色器整段跳过。
        //
        // 强度按"夜色深浅"缩放：夜里要"光影拉满"，白天只留一点点，否则整片白天画面
        // 被一层雾罩住（实测白天 +4.8 亮度，像素画的对比全糊）。
        // 夜里 night.a≈0.62（见 main 的合成调用），所以 `0.35 + 0.65*night.a` 在夜里≈0.75、
        // 白天（night.a≈0）≈0.35 —— 一个常量控制"夜昼比"，别在着色器里再分叉。
        let glow_night = (0.35 + 0.65 * night.a.clamp(0.0, 1.0)).clamp(0.0, 1.0);
        // 基础光晕按昼夜缩放；`glow_boost`（技能连放）**不按昼夜缩**、只给 35% 权重 ——
        // 白天也要能看见"我刚放了个大招"，但不能把整屏糊白。
        let glow_total = (self.glow * glow_night + self.glow_boost * 0.35).clamp(0.0, 1.0);
        c.set_uniform(
            "u_glow",
            vec4(glow_total, self.glow_threshold, self.glow_radius, 0.0),
        );
        // 每帧重绑：resize() 会重建 light RT，这里统一取当前纹理，绑定不会失效。
        // XSJ_NO_LIGHT 时绑 4×4 全白，光照图不参与，便于单独量 light_pass 的成本。
        // 每帧重绑：档位切换会在池里换 light RT，这里统一取当前句柄，绑定永不失效。
        let light_tex = match (self.no_light, self.light_rt()) {
            (false, Some(l)) => l.texture.clone(),
            _ => self.white.clone(),
        };
        c.set_texture("LightMap", light_tex);
        gl_use_material(c);
        let Some(scene) = self.scene_rt() else {
            gl_use_default_material();
            return;
        };
        draw_texture_ex(
            &scene.texture,
            0.0,
            0.0,
            WHITE,
            DrawTextureParams {
                dest_size: Some(vec2(dw, dh)),
                flip_y: true,
                ..Default::default()
            },
        );
        gl_use_default_material();
    }

    /// 钉死分辨率档（`?lvl=` / `XSJ_RT_LVL=`）：停掉自动升降档与预算兜底，纯 A/B 仪器。
    pub fn set_pin_lvl(&mut self, lvl: usize) {
        let lvl = lvl.min(LVL_MIN);
        self.pin_lvl = Some(lvl);
        self.lvl = lvl;
        if self.inited {
            self.apply_zoom(self.zoom);
        }
    }

    /// 强制特效档（`?fx=` / `XSJ_FX_LEVEL=`）：1..3 生效，0 也接受（= 全开但停掉自适应）
    pub fn force_fx(&mut self, n: u8) {
        self.fx_forced = true;
        self.set_fx_level(n.min(3));
    }

    /// 合成目标缩放（1.0 = 直出；<1 = 小 RT + blit）。尺寸变了才重建，其余情况只改值。
    pub fn set_comp_scale(&mut self, cs: f32) {
        let cs = if cs.is_finite() { cs.clamp(0.2, 1.0) } else { 1.0 };
        if (cs - self.comp_scale).abs() < 1e-4 {
            return;
        }
        self.comp_scale = cs;
        self.comp = None; // 尺寸变了 → 作废，下次 ensure_comp 重建
        self.ensure_comp();
    }

    /// 运行时改像素预算（`?budget=`，URL > env > 默认）。改完立刻重算档位：
    /// 放宽预算 → `phys=1` 才能拿到真正的 1:1（真机 1440×3168 = 4.56M > 默认 3.0M）。
    pub fn set_budget(&mut self, px: f32) {
        let b = resolve_budget(px, None);
        if (b - self.budget).abs() < 1.0 {
            return;
        }
        self.budget = b;
        // 预算只影响"降档收敛"，不会自动升档：升档仍归 fps 高帧计时（这里只重算 clamp）
        self.apply_zoom(self.zoom);
        self.pending_why = Some("budget");
    }

    /// 当前预算（面板 `budget=`，按 K 显示）
    pub fn budget(&self) -> f32 {
        self.budget
    }

    /// 由 main 每秒喂入 Hz 自洽性判定（面板 `hz=` 与 `hz_min_ms=` 是否一致）。
    pub fn set_hz_consistency(&mut self, ok: bool) {
        self.hz_bad = !ok;
    }

    /// 自动降档总开关（`?dyn=0/1`，**默认 0 = 钉在画质最高档**）。
    /// 关掉时会立刻把档位与特效档拉回最高（用户要求"开局清晰就一路清晰"）。
    pub fn set_dyn(&mut self, on: bool) {
        self.dyn_on = on;
        if !on {
            let cap = Self::cap_lvl(self.zeff(self.zoom), self.quality);
            if self.lvl != cap {
                self.lvl = cap;
            }
            if !self.fx_forced && self.fx_level != 0 {
                self.set_fx_level(0);
            }
            self.apply_zoom(self.zoom);
            self.pending_why = Some("frozen-user");
        }
    }

    /// 自动降档是否开着（面板 `frozen=` = !dyn_on）
    pub fn dyn_on(&self) -> bool {
        self.dyn_on
    }

    /// 切换物理像素口径（`?phys=0/1`）。会重算 dpi、作废池与合成 RT（尺寸全变了）。
    /// 注意 `XSJ_RT_BUDGET` 的语义随口径变：`phys=0` 时像素数按**逻辑**口径算（旧行为，
    /// 真机上永不触发）；`phys=1` 时才是**物理**口径，预算才真正生效。
    pub fn set_phys(&mut self, on: bool) {
        if self.phys == on {
            return;
        }
        self.phys = on;
        self.dpi = self.resolve_dpi();
        self.w = (screen_width().max(16.0) * self.dpi).max(16.0);
        self.h = (screen_height().max(16.0) * self.dpi).max(16.0);
        for slot in self.slots.iter_mut() {
            *slot = None;
        }
        self.cur = usize::MAX;
        self.comp = None;
        if self.inited {
            self.apply_zoom(self.zoom);
        }
        self.ensure_comp();
        self.probe_dyn("phys");
    }

    /// 有效 dpi（`phys=0` 时恒 1.0）
    pub fn dpi(&self) -> f32 {
        self.dpi
    }

    /// scene RT 的真实像素尺寸（探针 `phys=`）
    pub fn rt_dims(&self) -> (u32, u32) {
        (
            (self.w * self.scene_scale).max(16.0) as u32,
            (self.h * self.scene_scale).max(16.0) as u32,
        )
    }

    /// 合成目标缩放（面板/探针用）
    pub fn comp_scale(&self) -> f32 {
        self.comp_scale
    }

    /// 最近一次降档收益（0.05 = +5%；探针 `gain=`）
    pub fn gain_last(&self) -> f32 {
        self.gain_last
    }

    /// 合成 RT 的像素总量（`comp_scale=1` 时就是后备缓冲像素量）
    pub fn comp_px(&self) -> f32 {
        self.w * self.h * self.comp_scale * self.comp_scale
    }

    /// 确保合成 RT 存在且尺寸正确（`comp_scale >= 1` 时恒为 None，不多一层 RT）
    fn ensure_comp(&mut self) {
        if self.comp_scale >= 0.999 {
            self.comp = None;
            return;
        }
        let cw = (self.w * self.comp_scale).max(16.0) as u32;
        let ch = (self.h * self.comp_scale).max(8.0) as u32;
        let stale = match &self.comp {
            None => true,
            Some(rt) => rt.texture.width() as u32 != cw || rt.texture.height() as u32 != ch,
        };
        if stale {
            let rt = self.rt_alloc(cw, ch);
            // 放大用双线性：像素风世界本身已经是 Nearest 的，blit 再 Nearest 会出现硬块感
            rt.texture.set_filter(FilterMode::Linear);
            self.comp = Some(rt);
        }
    }

    /// 把合成结果从 comp RT 放大到后备缓冲（`comp_scale >= 1` 时是空操作）。
    /// **必须在 HUD 之前调用** —— HUD 走默认相机 = 全分辨率，这也是本方案能不掉字清晰度的前提。
    pub fn comp_blit(&mut self) {
        if self.comp_scale >= 0.999 {
            return;
        }
        self.ensure_comp();
        let Some(rt) = self.comp.clone() else { return };
        set_default_camera();
        draw_texture_ex(
            &rt.texture,
            0.0,
            0.0,
            WHITE,
            DrawTextureParams {
                dest_size: Some(vec2(screen_width(), screen_height())),
                flip_y: true,
                ..Default::default()
            },
        );
    }
}
