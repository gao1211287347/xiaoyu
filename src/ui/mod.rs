//! HUD：硬像素风格叠加层。只读 `&Game`，指令通过 `UiCmd` 返回。
//!
//! 布局（以 720p 为基准，按 `theme::ui_scale()` 等比缩放）：
//!   左上 角色面板（等级 + HP/MP/XP 条）  |  右上 小地图
//!   底部 技能栏（5 格 + 冷却）          |  左下 战斗日志
//!   左下 虚拟摇杆（触屏）               |  右下 FPS / 调试
//!   屏幕中央 伤害飘字（由相机矩阵投影）

use macroquad::prelude::*;

use crate::game::{Game, MonsterKind};
use crate::world::CHUNK;

pub mod bag;
pub mod levels_panel;
pub mod lobby;
/// 任务指引卡片（主线 8 步；几何/绘制都在 `ui/quest.rs`）
pub mod quest;
pub mod run;
pub mod siege_build;
pub mod siege_hud;
pub mod shop_panel;
pub mod skill_panel;
pub mod theme;
pub mod village_panel;
pub mod widgets;

// ═══════════════════════════════════════════════════════════════════════════
// HUD 绘制计数探针
//
// `XSJ_UI_PROBE=1` 时每 60 帧打印一行：
//   [ui] texts= rects= circles= lines= tex_switches= tris= glyphs= texdraws= measures= fill_kpx=
//
// 为什么用计数而不是 ft_ms：本机是 llvmpipe 软件光栅 + 多进程并行，同一配置
// 三次可以差 2 倍，比时间没有意义。计数是确定性的，与机器负载无关。
//
// 定义（都与实际 GPU 代价一一对应）：
//   texts        draw_text/draw_text_ex 调用次数（每次 = 一次字体纹理批）
//   glyphs       实际推出的字形四边形数（每个 2 tri）
//   rects/circles/lines  基本图元调用次数
//   tex_switches 纹理状态变化次数 —— macroquad 只在纹理/状态变化处断批，
//                所以它 ≈ 本帧 HUD 真正的 GPU draw call 数
//   tris         三角数估算（rect/line=2, circle=20, circle_lines=60, triangle=1）
//   fill_kpx     填充像素（含 overdraw，单位千像素）—— 这才是带宽/填充率的驱动量
//
// 默认关闭：每个绘制点多一次 relaxed 原子读，热路径无锁无分配。
// ═══════════════════════════════════════════════════════════════════════════
pub mod probe {
    use macroquad::prelude::*;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

    pub static ON: AtomicBool = AtomicBool::new(false);
    pub static TEXTS: AtomicU32 = AtomicU32::new(0);
    pub static GLYPHS: AtomicU32 = AtomicU32::new(0);
    pub static RECTS: AtomicU32 = AtomicU32::new(0);
    pub static CIRCLES: AtomicU32 = AtomicU32::new(0);
    pub static LINES: AtomicU32 = AtomicU32::new(0);
    pub static TEXDRAWS: AtomicU32 = AtomicU32::new(0);
    pub static MEASURES: AtomicU32 = AtomicU32::new(0);
    pub static TRIS: AtomicU32 = AtomicU32::new(0);
    pub static SWITCHES: AtomicU32 = AtomicU32::new(0);
    /// 填充像素（Σ 图元面积，含 overdraw）
    pub static FILL_PX: AtomicU32 = AtomicU32::new(0);
    static LAST_TEX: AtomicU32 = AtomicU32::new(u32::MAX);

    const K_WHITE: u32 = 0;
    const K_FONT: u32 = 1;

    #[inline(always)]
    pub fn on() -> bool {
        ON.load(Relaxed)
    }

    #[inline(always)]
    fn bump(c: &AtomicU32, n: u32) {
        c.fetch_add(n, Relaxed);
    }

    #[inline(always)]
    fn tex(k: u32) {
        if LAST_TEX.load(Relaxed) != k {
            LAST_TEX.store(k, Relaxed);
            bump(&SWITCHES, 1);
        }
    }

    #[inline(always)]
    fn tex_key(t: &Texture2D) -> u32 {
        0x8000_0000 | (t as *const Texture2D as usize as u32 & 0x7fff_ffff)
    }

    #[inline(always)]
    fn fill_px(a: f32) {
        if a >= 1.0 {
            bump(&FILL_PX, a as u32);
        }
    }

    fn add_glyphs(text: &str) {
        // macroquad 对每个能在图集里找到的字形推一个 quad；空白/未收录字形推 0 个。
        let n = text.chars().filter(|c| !c.is_whitespace()).count() as u32;
        bump(&GLYPHS, n);
        bump(&TRIS, n * 2);
    }

    // ---- 分段统计：`probe::sec("name")` 记录上一段到现在的增量 ----
    thread_local! {
        static SECTIONS: std::cell::RefCell<Vec<(&'static str, [u32; 6])>> =
            std::cell::RefCell::new(Vec::new());
        static SEC_SNAP: std::cell::Cell<[u32; 6]> = const { std::cell::Cell::new([0; 6]) };
    }

    fn snap() -> [u32; 6] {
        let g = |c: &AtomicU32| c.load(Relaxed);
        [
            g(&RECTS),
            g(&CIRCLES) + g(&LINES) + g(&TEXDRAWS),
            g(&TEXTS),
            g(&SWITCHES),
            g(&TRIS),
            g(&FILL_PX),
        ]
    }

    thread_local! {
        static SEC_CUR: std::cell::Cell<&'static str> = const { std::cell::Cell::new("head") };
    }

    /// 标记分段边界：`sec(name)` = 到此处为止的增量记在上一次给的名字下，然后开始新一段。
    pub fn sec(name: &'static str) {
        if !on() {
            return;
        }
        let now = snap();
        let prev = SEC_SNAP.with(|c| c.replace(now));
        let d = [
            now[0] - prev[0],
            now[1] - prev[1],
            now[2] - prev[2],
            now[3] - prev[3],
            now[4] - prev[4],
            now[5] - prev[5],
        ];
        let cur = SEC_CUR.with(|c| c.replace(name));
        if d[0] + d[1] + d[2] + d[3] + d[4] + d[5] == 0 {
            return;
        }
        SECTIONS.with(|v| {
            let mut v = v.borrow_mut();
            if let Some(slot) = v.iter_mut().find(|e| e.0 == cur) {
                for k in 0..6 {
                    slot.1[k] += d[k];
                }
            } else {
                v.push((cur, d));
            }
        });
    }

    fn report_sections() {
        SECTIONS.with(|v| {
            let v = v.borrow();
            if v.is_empty() {
                return;
            }
            let mut line = String::from("[ui-sec]");
            for (name, d) in v.iter() {
                line.push_str(&format!(
                    " {}:r{}p{}t{}s{}k{}|",
                    name,
                    d[0],
                    d[1],
                    d[2],
                    d[3],
                    d[5] / 1000
                ));
            }
            println!("{}", line);
        });
        SECTIONS.with(|v| v.borrow_mut().clear());
    }

    // ---- 帧级挂钩 ----
    static FRAME: AtomicU32 = AtomicU32::new(0);
    static INIT: std::sync::Once = std::sync::Once::new();

    /// 文字转储：`XSJ_UI_PROBE=2` 时只在第 180 帧把每次文字调用逐条打出来
    /// （用来证明"有没有可以合并的同字号同色相邻文字"，不是估计）
    pub fn dump_now() -> bool {
        ON.load(Relaxed) && FRAME.load(Relaxed) == 179
    }

    /// 探针开关：`XSJ_UI_PROBE=1`（wasm 端恒为关，线上零影响）
    fn probe_env() -> bool {
        #[cfg(target_arch = "wasm32")]
        {
            false
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            std::env::var("XSJ_UI_PROBE")
                .map(|v| v != "0" && !v.is_empty())
                .unwrap_or(false)
        }
    }

    pub fn frame_start() {
        INIT.call_once(|| {
            ON.store(probe_env(), Relaxed);
            // 合批回退开关：XSJ_UI_BATCH=0 时退回逐图元提交（排查用，默认开）
            let off = std::env::var("XSJ_UI_BATCH").map(|v| v == "0").unwrap_or(false);
            BATCH_ON.store(!off, Relaxed);
        });
        if on() {
            reset();
            SEC_SNAP.with(|c| c.set([0; 6]));
        }
    }

    pub fn frame_end() {
        // HUD 画完必须提交最后一批（否则这一帧的图元会被推到下一帧）
        if BATCH_ON.load(Relaxed) {
            let tail = MESH.with(|m| !m.borrow().indices.is_empty());
            if tail {
                flush();
            }
        }
        if !on() {
            return;
        }
        let f = FRAME.fetch_add(1, Relaxed) + 1;
        if f % 60 == 0 {
            report(f as u64);
            report_sections();
        }
    }

    pub fn reset() {
        LAST_TEX.store(u32::MAX, Relaxed);
        for c in [
            &TEXTS, &GLYPHS, &RECTS, &CIRCLES, &LINES, &TEXDRAWS, &MEASURES, &TRIS, &SWITCHES,
            &FILL_PX, &SUBMITS,
        ] {
            c.store(0, Relaxed);
        }
    }

    pub fn report(frame: u64) {
        let g = |c: &AtomicU32| c.load(Relaxed);
        println!(
            "[ui] f={} texts={} rects={} circles={} lines={} tex_switches={} tris={} glyphs={} texdraws={} measures={} fill_px={} submits={}",
            frame,
            g(&TEXTS),
            g(&RECTS),
            g(&CIRCLES),
            g(&LINES),
            g(&SWITCHES),
            g(&TRIS),
            g(&GLYPHS),
            g(&TEXDRAWS),
            g(&MEASURES),
            g(&FILL_PX),
            g(&SUBMITS)
        );
    }

    // ══════════ 图元合批 ══════════
    // macroquad 只在**纹理/状态变化**处断批，所以连续同纹理图元本来就会并成一个 draw call；
    // 但每次 `draw_rectangle` 仍要各自走一遍 `geometry()`：11 个状态的逐项比较 + 管线 hash 查找
    // + 顶点缓冲 memcpy。HUD 一帧 200~300 个图元 = 200~300 次这套开销。
    // 这里把连续图元攒进一个 Mesh，只在遇到文字/纹理（真正的状态变化）时提交一次。
    // 顶点、索引、顺序与 macroquad 逐块提交完全一致 → 逐像素不变。
    thread_local! {
        static MESH: std::cell::RefCell<Mesh> = std::cell::RefCell::new(Mesh {
            vertices: Vec::with_capacity(8192),
            indices: Vec::with_capacity(12288),
            texture: None,
        });
    }

    /// 真正提交到 GPU 的几何批次数量（合批前 = 图元数）
    pub static SUBMITS: AtomicU32 = AtomicU32::new(0);
    static BATCH_ON: AtomicBool = AtomicBool::new(true);

    // macroquad 单次 geometry() 上限 10000 verts / 5000 idx，超了会**静默截断**（丢图元）→ 提前提交
    const MAX_V: usize = 6000;
    const MAX_I: usize = 4000;

    /// 把攒下的图元一次性提交。任何非合批绘制（文字/纹理）之前必须先 flush，否则顺序会错。
    pub fn flush() {
        if !BATCH_ON.load(Relaxed) {
            return;
        }
        MESH.with(|m| {
            let mut m = m.borrow_mut();
            if m.indices.is_empty() {
                return;
            }
            if on() {
                bump(&SUBMITS, 1);
            }
            macroquad::models::draw_mesh(&m);
            m.vertices.clear();
            m.indices.clear();
        });
    }

    /// 关闭合批时的"逐图元提交"计数（一个图元 = 一次 macroquad geometry()）
    #[inline(always)]
    fn direct() {
        if on() {
            bump(&SUBMITS, 1);
        }
    }

    #[inline]
    fn push_geom(v: &[Vertex], idx: &[u16]) {
        if !BATCH_ON.load(Relaxed) {
            return;
        }
        let full = MESH.with(|m| {
            let m = m.borrow();
            m.vertices.len() + v.len() > MAX_V || m.indices.len() + idx.len() > MAX_I
        });
        if full {
            flush();
        }
        MESH.with(|m| {
            let mut m = m.borrow_mut();
            let base = m.vertices.len() as u16;
            m.vertices.extend_from_slice(v);
            m.indices.extend(idx.iter().map(|k| k + base));
        });
    }

    // ---- 与 macroquad 同名同签名的包装器（调用点无需改动）----
    // 计数口径 = "HUD 要求画多少个图元"；合批后 SUBMITS 才是真正的几何提交次数。
    pub fn draw_rectangle(x: f32, y: f32, w: f32, h: f32, color: Color) {
        if on() {
            bump(&RECTS, 1);
            bump(&TRIS, 2);
            fill_px(w.max(0.0) * h.max(0.0));
            tex(K_WHITE);
        }
        if !BATCH_ON.load(Relaxed) {
            direct();
            macroquad::shapes::draw_rectangle(x, y, w, h, color);
            return;
        }
        // 顶点/uv 与 macroquad::shapes::draw_rectangle 逐字段一致
        #[rustfmt::skip]
        let v = [
            Vertex::new(x    , y    , 0., 0.0, 0.0, color),
            Vertex::new(x + w, y    , 0., 1.0, 0.0, color),
            Vertex::new(x + w, y + h, 0., 1.0, 1.0, color),
            Vertex::new(x    , y + h, 0., 0.0, 1.0, color),
        ];
        push_geom(&v, &[0, 1, 2, 0, 2, 3]);
    }

    pub fn draw_circle(x: f32, y: f32, r: f32, color: Color) {
        if on() {
            bump(&CIRCLES, 1);
            bump(&TRIS, 20);
            fill_px(r * r * std::f32::consts::PI);
            tex(K_WHITE);
        }
        if !BATCH_ON.load(Relaxed) {
            direct();
            macroquad::shapes::draw_circle(x, y, r, color);
            return;
        }
        // = macroquad::shapes::draw_poly(x, y, 20, r, 0., color)
        let sides: u8 = 20;
        let mut v = Vec::with_capacity(sides as usize + 2);
        let mut idx = Vec::with_capacity(sides as usize * 3);
        v.push(Vertex::new(x, y, 0., 0., 0., color));
        for i in 0..=sides {
            let rx = (i as f32 / sides as f32 * std::f32::consts::PI * 2.).cos();
            let ry = (i as f32 / sides as f32 * std::f32::consts::PI * 2.).sin();
            v.push(Vertex::new(x + r * rx, y + r * ry, 0., rx, ry, color));
            if i != sides {
                idx.extend_from_slice(&[0, i as u16 + 1, i as u16 + 2]);
            }
        }
        push_geom(&v, &idx);
    }

    pub fn draw_circle_lines(x: f32, y: f32, r: f32, thickness: f32, color: Color) {
        if on() {
            bump(&CIRCLES, 1);
            bump(&TRIS, 60);
            fill_px(r * thickness * std::f32::consts::TAU);
            tex(K_WHITE);
        }
        if !BATCH_ON.load(Relaxed) {
            direct();
            macroquad::shapes::draw_circle_lines(x, y, r, thickness, color);
            return;
        }
        // = draw_poly_lines(x, y, 30, r, 0., thickness) → draw_arc(..., 360.0)
        let part = std::f32::consts::TAU;
        let sides_f = (30.0 * part / std::f32::consts::TAU).ceil().max(1.0);
        let span = part / sides_f;
        let sides = sides_f as usize;
        let mut v = Vec::with_capacity(sides * 4);
        let mut idx = Vec::with_capacity(sides * 6);
        for i in 0..sides {
            let a0 = i as f32 * span;
            let a1 = a0 + span;
            idx.extend([0u16, 1, 2, 2, 1, 3].map(|k| k + v.len() as u16));
            for (angle, rad) in [(a0, r), (a0, r + thickness), (a1, r), (a1, r + thickness)] {
                let p = Vec2::new(x, y) + rad * Vec2::from_angle(angle);
                v.push(Vertex::new(p.x, p.y, 0., 0., 0., color));
            }
        }
        push_geom(&v, &idx);
    }

    pub fn draw_line(x1: f32, y1: f32, x2: f32, y2: f32, thickness: f32, color: Color) {
        let (dx, dy) = (x2 - x1, y2 - y1);
        let (nx, ny) = (-dy, dx);
        let tlen = (nx * nx + ny * ny).sqrt() / (thickness * 0.5);
        if on() {
            bump(&LINES, 1);
            if tlen >= f32::EPSILON {
                bump(&TRIS, 2);
                let l = (dx * dx + dy * dy).sqrt();
                fill_px(l * thickness);
            }
            tex(K_WHITE);
        }
        // 退化线段：macroquad 自己就 return，一致跳过
        if tlen < f32::EPSILON {
            return;
        }
        if !BATCH_ON.load(Relaxed) {
            direct();
            macroquad::shapes::draw_line(x1, y1, x2, y2, thickness, color);
            return;
        }
        let (tx, ty) = (nx / tlen, ny / tlen);
        let v = [
            Vertex::new(x1 + tx, y1 + ty, 0., 0., 0., color),
            Vertex::new(x1 - tx, y1 - ty, 0., 0., 0., color),
            Vertex::new(x2 + tx, y2 + ty, 0., 0., 0., color),
            Vertex::new(x2 - tx, y2 - ty, 0., 0., 0., color),
        ];
        push_geom(&v, &[0, 1, 2, 2, 1, 3]);
    }

    pub fn draw_triangle(p1: Vec2, p2: Vec2, p3: Vec2, color: Color) {
        if on() {
            bump(&RECTS, 1);
            bump(&TRIS, 1);
            let ux = p2.x - p1.x;
            let uy = p2.y - p1.y;
            let vx = p3.x - p1.x;
            let vy = p3.y - p1.y;
            fill_px((ux * vy - uy * vx).abs() * 0.5);
            tex(K_WHITE);
        }
        if !BATCH_ON.load(Relaxed) {
            direct();
            macroquad::shapes::draw_triangle(p1, p2, p3, color);
            return;
        }
        let v = [
            Vertex::new(p1.x, p1.y, 0., 0., 0., color),
            Vertex::new(p2.x, p2.y, 0., 0., 0., color),
            Vertex::new(p3.x, p3.y, 0., 0., 0., color),
        ];
        push_geom(&v, &[0, 1, 2]);
    }

    pub fn draw_text(text: &str, x: f32, y: f32, font_size: f32, color: Color) {
        flush();
        if on() {
            bump(&TEXTS, 1);
            add_glyphs(text);
            tex(K_FONT);
        }
        direct();
        macroquad::text::draw_text(text, x, y, font_size, color);
    }

    pub fn draw_text_ex(text: &str, x: f32, y: f32, params: TextParams) {
        flush();
        if on() {
            bump(&TEXTS, 1);
            add_glyphs(text);
            tex(K_FONT);
            if dump_now() {
                let c = params.color;
                let w = macroquad::text::measure_text(
                    text,
                    params.font,
                    params.font_size,
                    params.font_scale,
                )
                .width;
                println!(
                    "[uitext] x={:.2} y={:.2} w={:.2} s={} rgba={:.3},{:.3},{:.3},{:.3} n={} t={}",
                    x,
                    y,
                    w,
                    params.font_size,
                    c.r,
                    c.g,
                    c.b,
                    c.a,
                    text.chars().filter(|c| !c.is_whitespace()).count(),
                    text
                );
            }
        }
        direct();
        macroquad::text::draw_text_ex(text, x, y, params);
    }

    pub fn draw_texture_ex(
        texture: &Texture2D,
        x: f32,
        y: f32,
        color: Color,
        params: DrawTextureParams,
    ) {
        flush();
        if on() {
            bump(&TEXDRAWS, 1);
            bump(&TRIS, 2);
            match params.dest_size {
                Some(size) => fill_px(size.x * size.y),
                None => {
                    let s = texture.size();
                    fill_px(s.x * s.y);
                }
            }
            tex(tex_key(texture));
        }
        direct();
        macroquad::texture::draw_texture_ex(texture, x, y, color, params);
    }

    #[inline(always)]
    pub fn measure_text_probe() {
        if on() {
            bump(&MEASURES, 1);
        }
    }

    pub fn measure_text(
        text: &str,
        font: Option<&Font>,
        font_size: u16,
        font_scale: f32,
    ) -> TextDimensions {
        if on() {
            bump(&MEASURES, 1);
        }
        macroquad::text::measure_text(text, font, font_size, font_scale)
    }
}

// 用同名包装遮蔽 macroquad 的图元函数：调一次 = 记一次数（探针关闭时只多一次原子读）。
// 这保证计数是"真的发出去几次"，而不是我读代码数出来的估计值。
use self::probe::{
    draw_circle, draw_circle_lines, draw_line, draw_rectangle, draw_text, draw_text_ex,
    draw_texture_ex, draw_triangle, measure_text,
};

/// 声明 `UiCmd` 的**唯一清单**。枚举、`UiCmd::COUNT`、`ALL_UI_CMDS` 全从这一份列表生成，
/// 所以"加了变体却忘了同步清单"在语法上不可能发生 —— 这份列表就是清单本身。
///
/// 背景（2026-12-06 真实 bug）：`main.rs` 曾经写 `match cmd { … 5 个变体 …, _ => {} }`，
/// `StartRun`/`ToggleInventory` 直接落进 `_` → 按钮点了没反应，但**编译通过、测试全绿、不崩**。
/// 现在的门禁：`main.rs::ui_cmd_action` 对枚举穷尽（无 `_`，加变体编译失败），
/// 单测 `ui_cmd_gate_tests::every_ui_cmd_has_a_handler` 遍历这份清单逐个验证"有接收方"。
///
/// 加新变体时：只需在这个列表里加一行（带载荷的写成 `Name(Type = 代表值)`），
/// 编译器会依次逼你补 `main.rs::ui_cmd_action` 的分支与接收方。
macro_rules! define_ui_cmds {
    ($(
        $(#[$meta:meta])*
        $variant:ident $(($arg:ty = $sample:expr))?
    ),* $(,)?) => {
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub enum UiCmd {
            $($(#[$meta])* $variant $(($arg))?),*
        }

        impl UiCmd {
            /// 变体数（由上面的清单自动算出，没有任何手写常量会对不上）
            pub const COUNT: usize = <[()]>::len(&[$(define_ui_cmds!(@unit $variant)),*]);
        }

        /// 全部变体，顺序 = 声明顺序。单测/门禁用它遍历，**新增变体自动包含**。
        pub const ALL_UI_CMDS: [UiCmd; UiCmd::COUNT] = [
            $(UiCmd::$variant $(($sample))?),*
        ];
    };
    (@unit $variant:ident) => { () };
}

define_ui_cmds! {
    None,
    Attack,
    Talk,
    Skill(u8 = 0),
    ToggleInventory,
    /// 背包面板：点背包里第 idx 件 → 穿上（与该槽原有装备交换，旧的回背包）
    EquipBag(u8 = 0),
    /// 背包面板：卸下某槽（0=武器 1=护甲 2=饰品）回背包
    UnequipSlot(u8 = 0),
    Respawn,
    /// 结算面板「再来一局」：由 main 转成 `Game::start_run()`
    StartRun,
    /// 开/关村庄设施面板（HUD「村庄」按钮 / V 键）—— `Ui::toggle_village`
    ToggleVillage,
    /// 村庄面板：升级第 idx 个设施（0..3，顺序 = `Facility::ALL`）——
    /// 由 main 转成 `Game::upgrade_facility`，失败码回 UI 做 toast
    UpgradeFacility(u8 = 0),
    /// 开/关守村模式（HUD「守村」按钮 / `G` 键）—— `main::apply_cmd` 转成
    /// `ui::siege_hud::toggle_siege`（`Game::start_siege` / `end_siege`）。
    /// 守村是**会话内**玩法，不写存档；进之前会先把跑着的一局收掉（两边互斥）。
    ToggleSiege,
    /// 守村建塔/升级第 idx 个塔位（0..3，顺序 = `Siege::tower_slots`）——
    /// HUD 一排四个按钮 / 数字键 `1-4` / 世界里的塔位方块标记，三个入口共发这一条。
    /// 由 main 转成 `Game::siege_build`（空地）或 `Game::siege_upgrade`（已有塔），
    /// 失败码回 UI 翻成塔位旁那条提示（`ui::siege_build::reason_text`）。
    SiegeBuild(u8 = 0),
    /// 开/关关卡选择面板（HUD「关卡」按钮 / `L` 键）—— `Ui::levels_update_and_draw`
    ToggleLevels,
    /// 关卡面板：选第 n 关（1..=8）→ `main::apply_cmd` 里 `Game::set_level` + `Game::start_run`
    /// **未解锁的关不会发出这条指令**（`levels_panel::row_state` 判定）
    PickLevel(u8 = 1),
    /// 开/关技能换装面板（HUD「技能」按钮 / `K` 键）—— `Ui::skills_update_and_draw`
    ToggleSkills,
    /// 技能面板：把 id 装到它所属的槽 —— `Game::skills.equip`（槽位/解锁校验在数据层）
    /// **已装的那颗不会发这条指令**（`skill_panel::row_cmd` 判定）
    EquipSkill(u8 = 1),
    /// 技能面板：解锁 id —— `Game::skills.unlock_if(...)`；失败码翻人话挂 toast
    /// （`skill_panel::unlock_reason_text` 是唯一一处翻译）
    UnlockSkill(u8 = 1),
    /// 开/关魂晶商店面板（HUD「商店」按钮 / `O` 键）—— `Ui::shop_update_and_draw`。
    /// ⚠️ `B` 已被背包占用（`bag_update_and_draw` 里 `KeyCode::B || KeyCode::I`），
    /// 两颗面板共用一个键会在**同一帧双开**，所以商店改用 `O`（按钮文字也是 `O`）。
    ToggleShop,
    /// 商店面板：买第 id 条强化的下一级（0..3，顺序 = `shop::SHOP`）。
    /// **钱不够 / 已满级不会发这条**（`shop_panel::row_cmd` 判定，与 `shop::row_state` 同源）；
    /// main 侧只调 `Game::buy_shop(id)`（唯一入口，内部 `sync_shop_bonus`）。
    ShopBuy(u8 = 0),
    /// 商店面板**页签**：0 = 魂晶强化 / 1 = 装备铺（点页签或按 `Tab`）—— 纯 UI 状态，
    /// 只翻 `ui::shop_panel::ShopHud::set_tab`，**不动面板开合**（切页签不许把面板关掉，
    /// 单测 `tab_switch_keeps_state` 钉的就是这条）。
    ShopTab(u8 = 0),
    /// 装备铺：买第 slot 个装备位（0 武器 / 1 护甲 / 2 饰品，顺序 = `shop::GEAR_LABELS`）
    /// → `Game::buy_gear(slot)`（判定/扣费在 `shop::buy_gear`，造件走 `combat::roll_gear_item`，
    /// 入包走 `Game::acquire_item` —— 一条现成路径都没有被绕过）。
    /// **钱不够 / 坏货位不会发这条**（`shop_panel::point_action` 只看 `shop::gear_row_state`）。
    ShopBuyGear(u8 = 1),
    /// **局内补给**（E5 · `docs/PLAN-亡灵杀手.md` §4 第三类）：买第 id 条本局增益（0..2，
    /// 顺序 = `shop::BUFFS`）→ `Game::buy_buff(id)`（判定/扣**本关金币**在 `shop::buy_buff`，
    /// 「坚韧」的补满在 `Game::buy_buff` —— UI 一个字节都不写）。
    /// **金币不够 / 本局已购不会发这条**（`shop_panel::buff_point_action` 只看
    /// `shop::buff_row_state`，与 `buy_buff` 同源）。
    ShopBuyBuff(u8 = 0),
}

/// toast 存活秒数（读档截断这种"我少东西了"要看得清，又不该赖着不走）
const TOAST_LIFE: f32 = 4.5;
/// 同屏最多堆几条（多了反而是刷屏）
const TOAST_MAX: usize = 3;

/// toast 寿命推进（**唯一实现**，`Ui::tick_toasts` 与单测共用）。
///
/// 抽成自由函数的原因：`Ui` 里有纹理/字体字段，构造它需要 GL 上下文，
/// 单测里拿不到；而"寿命到点就出队"是纯逻辑，值得被钉住。
fn tick_toast_list(toasts: &mut Vec<(String, f32)>, dt: f32) {
    for t in toasts.iter_mut() {
        t.1 -= dt;
    }
    toasts.retain(|t| t.1 > 0.0);
}

#[cfg(test)]
mod toast_lifecycle_tests {
    use super::{tick_toast_list, TOAST_LIFE};

    #[test]
    fn toast_expires_after_its_life() {
        let mut v = vec![("买到 稀有 钢刃".to_string(), TOAST_LIFE)];
        tick_toast_list(&mut v, TOAST_LIFE - 0.1);
        assert_eq!(v.len(), 1, "还没到点不许消失");
        tick_toast_list(&mut v, 0.2);
        assert!(v.is_empty(), "过点必须出队（否则会永远占着同屏 3 条名额）");
    }

    #[test]
    fn expired_ones_go_first_and_others_survive() {
        let mut v = vec![
            ("旧的".to_string(), 0.05),
            ("新的".to_string(), 2.0),
        ];
        tick_toast_list(&mut v, 0.1);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].0, "新的");
    }
}

/// 大地图的分帧采样状态（120×120 覆盖 240 格，每帧采 6 行 ≈3ms）
struct BigMapBuild {
    res: i32,
    cells: i32,
    img: Image,
    next_row: i32,
    cx: i32,
    cz: i32,
}

pub struct Ui {
    scale: f32,
    font: Option<Font>,
    view_proj: Mat4,
    has_view: bool,
    // 小地图纹理（每 0.6s 重采样一次，避免每帧上千次 draw_rectangle）
    minimap: Option<Texture2D>,
    minimap_t: f32,
    minimap_tex_t: f32,
    // 触屏摇杆
    stick_active: bool,
    stick_origin: Vec2,
    stick_pos: Vec2,
    stick_out: Vec2,
    touch_id: Option<u64>,
    show_debug: bool,
    pulse: f32,
    combo_pop: f32,
    /// 技能图标纹理（0..4）
    skill_tex: Vec<Texture2D>,
    /// 大地图是否展开
    pub map_open: bool,
    /// 大厅（主页面）是否开着：开局默认 true，点「开始游戏」或「在村里逛逛」后关
    pub lobby: bool,
    /// 排行榜面板是否开着（大厅「排行榜」键打开；数据来自 `Game.board`）
    pub board_open: bool,
    /// 排行榜页签：0=本机 1=全区
    board_tab: u8,
    /// 全区榜缓存（服务端 TSV 原文）与上次拉取时刻（秒）
    board_remote: String,
    board_fetch_t: f64,
    /// 全区页签正在看第几关（1..=8；默认跟当前关卡）
    board_level: u8,
    /// UI 侧请求「整理背包」；`main` 每帧取走一次（与"自动前往"同一套轻量请求通道）。
    pub sort_req: bool,
    /// UI 侧请求"自动前往"的目标（世界格）；`main` 每帧取走一次。
    /// 用字段而不是新 `UiCmd`：不碰三处穷尽 match，也就不会出现"加了枚举没接线"。
    pub auto_go_req: Option<(f32, f32)>,
    /// 上一帧的 `RunState.phase`（0=Idle 1..3=Seg 4=Boss 5=Cleared）：
    /// 用来判断"这一帧刚打完一局" → 自动回大厅。**不新增存档字段**。
    last_run_phase: u8,
    /// 背包/商店是**从大厅打开**的吗？（是的话，关掉之后要回大厅，不能把玩家丢在草地上）
    from_lobby: bool,
    bigmap: Option<Texture2D>,
    /// 分帧采样中的大地图（每帧只采几行 → 不卡）
    bigmap_build: Option<BigMapBuild>,
    /// 属性面板是否展开
    pub stats_open: bool,
    /// 背包面板（`UiCmd::ToggleInventory` 的开合状态 + 命中矩形）
    pub bag: bag::BagHud,
    /// 村庄设施面板（`UiCmd::ToggleVillage` / `UpgradeFacility` 的开合状态 + 命中矩形）
    pub village: village_panel::VillageHud,
    /// 关卡选择面板（`UiCmd::ToggleLevels` 的开合状态）
    pub levels: levels_panel::LevelsHud,
    /// 技能换装面板（`UiCmd::ToggleSkills` / `EquipSkill` / `UnlockSkill` 的开合状态）
    pub skills_panel: skill_panel::SkillsHud,
    /// 魂晶商店面板（`UiCmd::ToggleShop` / `ShopBuy` 的开合状态）
    pub shop_panel: shop_panel::ShopHud,
    /// 守村建塔（4 个按钮的命中矩形 + 塔位旁那条短提示）
    pub build: siege_build::BuildHud,
    /// 本帧的 2D 世界相机（`set_world_cam` 每帧塞一次）：世界塔位标记要靠它投影到屏幕。
    /// 没有它（首帧之前）标记不画，但 HUD 按钮照常可用。
    wcam: Option<(Vec2, f32)>,
    /// 上次同步给 DOM 触控层的矩形（变化才回写，避免每帧操作 DOM）
    rects: [(f32, f32, f32, f32); 7],
    /// 通用 toast 队列：`(文案, 剩余秒)`。后端一次性事件（背包丢件 / 读档截断）经
    /// [`Ui::toast`] 落进来，画在技能栏正上方那条空带上（不压摇杆/技能键/战斗日志）。
    toasts: Vec<(String, f32)>,
    /// 一局 HUD（段进度条 / 段横幅 / 结算面板）的本地状态
    run: run::RunHud,
}

const MM_RES: u32 = 56; // 小地图采样分辨率（格）
const MM_CELLS: i32 = 34; // 覆盖 34×34 世界格

/// 小地图矩形（**唯一真源**）：`(x, y, size, _)`。绘制与 DOM 热区都用它，
/// 这样"点小地图开大地图"的热区永远和画出来的小地图一致（不再有固定 `30vw×16vh` 盖住按钮）。
pub fn minimap_rect(s: f32) -> (f32, f32, f32, f32) {
    let size = 132.0 * s;
    (screen_width() - size - 18.0 * s, 16.0 * s, size, size)
}

/// 「打完一局自动回大厅」的判据（**纯函数**，单测可喂）：
/// * 只有 `1..=4`（在打）→ `0`（Idle）才自动回大厅；
/// * **`5`（Cleared=通关）不触发** —— 先让玩家看「一局结算」面板，关掉面板后再回（另一条规则）；
/// * 守村模式不算（开守村会先把跑着那局收掉 → Idle，不能把守村画面盖住）。
fn should_auto_lobby(last_phase: u8, now: u8, siege_active: bool) -> bool {
    (1..=4).contains(&last_phase) && now == 0 && !siege_active
}

impl Ui {
    pub async fn new() -> Self {
        // 中文像素字体（zpix 子集，含 ASCII）：优先；退化到内置字体也不阻塞启动
        // 字体**内嵌**进 wasm：不走 miniquad 的 fs 层，彻底规避
        // "暖缓存刷新时 file_loaded 与 FILES 的 RefCell borrow 冲突 → panic!(Unknown file loaded!)"。
        // 代价是 wasm 变大（字体 2MB，gzip 后约 +390KB），换来刷新不再有概率崩溃。
        let font = load_ttf_font_from_bytes(include_bytes!("../../assets/font/cn.ttf")).ok();
        Self {
            scale: 1.0,
            font,
            view_proj: Mat4::IDENTITY,
            has_view: false,
            minimap: None,
            minimap_t: 0.0,
            minimap_tex_t: 0.0,
            stick_active: false,
            stick_origin: Vec2::ZERO,
            stick_pos: Vec2::ZERO,
            stick_out: Vec2::ZERO,
            touch_id: None,
            show_debug: false,
            pulse: 0.0,
            combo_pop: 0.0,
            skill_tex: (0..5u8).map(|k| crate::art::skill_icon(k, 32).tex()).collect(),
            map_open: false,
            lobby: true,
            board_open: false,
            board_tab: 0,
            board_remote: String::new(),
            board_fetch_t: -9.0,
            board_level: 1,
            auto_go_req: None,
            sort_req: false,
            last_run_phase: 0,
            from_lobby: false,
            bigmap: None,
            bigmap_build: None,
            stats_open: false,
            bag: bag::BagHud::default(),
            village: village_panel::VillageHud::default(),
            levels: levels_panel::LevelsHud::default(),
            skills_panel: skill_panel::SkillsHud::default(),
            shop_panel: shop_panel::ShopHud::default(),
            build: siege_build::BuildHud::default(),
            wcam: None,
            rects: [(0.0, 0.0, 0.0, 0.0); 7],
            toasts: Vec::new(),
            run: run::RunHud::default(),
        }
    }

    /// main.rs 每帧把相机矩阵传进来，用于把世界坐标飘字投影到屏幕
    pub fn set_view(&mut self, cam: &Camera3D) {
        self.view_proj = cam.matrix();
        self.has_view = true;
    }

    /// main.rs 每帧把**本帧真正用于绘制的 2D 相机**塞进来。
    ///
    /// 守村塔位标记必须跟地表/实体踩在同一套投影上（`Cam2D::w2s`，含像素吸附），
    /// 所以这里收的是 `Cam2D` 本身，不是自己再算一遍 `(p-center)*zoom`。
    pub fn set_world_cam(&mut self, cam: crate::render2d::Cam2D) {
        // `Cam2D` 没实现 `Copy`（也不该为了 UI 去改 render2d），这里只留两个数
        self.wcam = Some((cam.center, cam.zoom));
    }

    /// 本帧的 2D 世界相机（没有 = 还没出过帧）
    pub fn world_cam(&self) -> Option<crate::render2d::Cam2D> {
        self.wcam
            .map(|(center, zoom)| crate::render2d::Cam2D { center, zoom })
    }

    pub fn move_axis(&self) -> Vec2 {
        if self.stick_active {
            self.stick_out
        } else {
            Vec2::ZERO
        }
    }

    /// 缩放系数（）。自动化测试需要按它换算控件位置，所以是 pub。
    pub fn s(&self) -> f32 {
        self.scale
    }

    fn text(&self, txt: &str, x: f32, y: f32, size: f32, color: Color) {
        match &self.font {
            Some(f) => {
                draw_text_ex(
                    txt,
                    x,
                    y,
                    TextParams {
                        font: Some(f),
                        font_size: size as u16,
                        color,
                        ..Default::default()
                    },
                );
            }
            None => {
                draw_text(txt, x, y, size, color);
            }
        }
    }

    fn text_w(&self, txt: &str, size: f32) -> f32 {
        match &self.font {
            Some(f) => measure_text(txt, Some(f), size as u16, 1.0).width,
            None => measure_text(txt, None, size as u16, 1.0).width,
        }
    }

    /// 按面板内宽折行（优先在 `/` 分隔符处断开，单段超宽再逐字硬断）
    fn wrap_affix(&self, text: &str, size: f32, max_w: f32) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut cur = String::new();
        // 逐字试宽用的复用缓冲：原来每个字都 `format!` 一个新 String（长词条一帧几十次分配）
        let mut test = String::with_capacity(48);
        for seg in text.split('/') {
            let seg = seg.trim();
            if seg.is_empty() {
                continue;
            }
            let cand = if cur.is_empty() {
                seg.to_string()
            } else {
                format!("{cur} / {seg}")
            };
            if self.text_w(&cand, size) <= max_w {
                cur = cand;
                continue;
            }
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            if self.text_w(seg, size) <= max_w {
                cur = seg.to_string();
                continue;
            }
            for ch in seg.chars() {
                test.clear();
                test.push_str(&cur);
                test.push(ch);
                if self.text_w(&test, size) > max_w && !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                cur.push(ch);
            }
        }
        if !cur.is_empty() {
            out.push(cur);
        }
        out
    }

    // ------------------------------------------------------ 摇杆输入

    fn update_stick(&mut self) {
        let touches = touches();
        let (sw, sh) = (screen_width(), screen_height());
        // 触屏：屏幕左下 40% 区域内按下即出现摇杆
        for t in touches.iter() {
            let p = t.position;
            // 判据集中在 `village_panel::stick_start_allowed`（纯函数，单测覆盖）：
            // 左下热区 + 没被任何模态面板（结算/背包/村庄）吃掉 —— "点面板不顺带走路"。
            // 技能面板开着且这一下落在面板里 → 也不许起摇杆（"点面板不顺带走路"）。
            // 这里是**只读一次纯函数几何**，不改 `village_panel::stick_start_allowed`
            // 的签名（那个函数的单测不用跟着动）。
            let in_zone = village_panel::stick_start_allowed(p, sw, sh, &self.run, &self.bag, &self.village)
                && !self.skills_panel.covers(&skill_panel::layout(sw, sh, self.scale), p.x, p.y)
                && !self.shop_panel.covers(&shop_panel::layout(sw, sh, self.scale), p.x, p.y);
            match self.touch_id {
                None => {
                    if in_zone && t.phase == TouchPhase::Started {
                        self.touch_id = Some(t.id);
                        self.stick_active = true;
                        self.stick_origin = p;
                        self.stick_pos = p;
                        self.stick_out = Vec2::ZERO;
                    }
                }
                Some(id) if id == t.id => {
                    self.stick_pos = p;
                    let d = p - self.stick_origin;
                    let max = 74.0 * self.s();
                    let l = d.length();
                    self.stick_out = if l > 1.0 {
                        let cl = l.min(max);
                        d / l * (cl / max)
                    } else {
                        Vec2::ZERO
                    };
                    if t.phase == TouchPhase::Ended || t.phase == TouchPhase::Cancelled {
                        self.touch_id = None;
                        self.stick_active = false;
                        self.stick_out = Vec2::ZERO;
                    }
                }
                Some(_) => {}
            }
        }
        if self.touch_id.is_some() && touches.is_empty() {
            self.touch_id = None;
            self.stick_active = false;
            self.stick_out = Vec2::ZERO;
        }
    }

    /// 探针专用：把排行榜切到指定的页签（0=本机 1=全区）。**只在 native 验收里用**。
    pub fn set_board_tab_for_probe(&mut self, tab: u8) {
        self.board_tab = tab;
        self.board_fetch_t = -9.0;
    }

    /// 取走「整理背包」请求（取走即清）。
    pub fn take_sort_req(&mut self) -> bool {
        std::mem::take(&mut self.sort_req)
    }

    /// 取走一次"自动前往"请求（`main` 每帧调一次，取走即清）。
    pub fn take_auto_go(&mut self) -> Option<(f32, f32)> {
        self.auto_go_req.take()
    }

    /// 是否有**任何一个全屏/可读面板**开着 —— 决定"时停"。
    ///
    /// 用户 2026-12-11：「一进局发现怪太多根本没时间看背包地图和 npc 对话」。
    /// 只要这些面板开着，世界就暂停（怪不动、本局计时不走），玩家可以安心读。
    pub fn any_panel_open(&self) -> bool {
        self.bag.is_open()
            || self.village.is_open()
            || self.levels.is_open()
            || self.skills_panel.is_open()
            || self.shop_panel.is_open()
            || self.map_open
            || self.stats_open
            || quest::is_expanded()
            || self.lobby
            || self.board_open
    }

    // ------------------------------------------------------ 小地图

    fn refresh_minimap(&mut self, g: &Game) {
        self.minimap_t += get_frame_time();
        if self.minimap_t < 0.6 && self.minimap.is_some() {
            return;
        }
        self.minimap_t = 0.0;
        self.minimap_tex_t += 0.6;
        let res = MM_RES as i32;
        let cx = (g.player.pos.x / CHUNK as f32).floor() as i32 * CHUNK;
        let cz = (g.player.pos.z / CHUNK as f32).floor() as i32 * CHUNK;
        let step = (MM_CELLS / res).max(1);
        let mut img = Image::gen_image_color(res as u16, res as u16, theme::night_solid());
        for j in 0..res {
            for i in 0..res {
                let wx = cx + (i - res / 2) * step;
                let wz = cz + (j - res / 2) * step;
                let lvl = g.world.minimap_sample(wx, wz);
                img.set_pixel(i as u32, j as u32, theme::terrain_color(lvl));
            }
        }
        let tex = Texture2D::from_image(&img);
        tex.set_filter(FilterMode::Nearest);
        self.minimap = Some(tex);
    }

    // ------------------------------------------------------ 主绘制

    /// 气泡提示的寿命推进（**这是全项目唯一一处**）。
    ///
    /// 为什么补它：`Ui::toast` 从加入那天起**只有入队、没有出队也没有绘制点** ——
    /// 「建塔 -300 金」「买到 稀有 钢刃」「背包已满」这些玩家反馈全部静默消失
    /// （2026-12-08 E4 验收时发现，属"代码在但没效果"那一类）。
    fn tick_toasts(&mut self) {
        tick_toast_list(&mut self.toasts, get_frame_time());
    }

    /// 画气泡提示：屏幕下方居中、逐行上叠，最后 0.6 秒淡出。
    fn draw_toasts(&mut self) {
        if self.toasts.is_empty() {
            return;
        }
        let ps = self.s().max(0.95);
        let size = 9.0 * ps;
        let pad = 6.0 * ps;
        let sw = screen_width();
        let sh = screen_height();
        // 从技能栏上方起画，往上叠（最新的在最下面）
        let mut y = sh - 96.0 * ps;
        let msgs: Vec<(String, f32)> = self.toasts.iter().rev().cloned().collect();
        for (msg, life) in msgs {
            let a = (life / 0.6).clamp(0.0, 1.0);
            let w = self.text_w(&msg, size);
            let bx = (sw - (w + pad * 2.0)) * 0.5;
            draw_rectangle(
                bx,
                y - size,
                w + pad * 2.0,
                size + pad,
                Color::new(0.03, 0.02, 0.05, 0.72 * a),
            );
            self.text(&msg, bx + pad, y, size, Color::new(0.96, 0.93, 0.82, a));
            y -= size + 8.0 * ps;
        }
    }

    /// 一局从"在打"回到 Idle/Cleared 时，自动回大厅（打完一关就该看到结算/大厅，
    /// 而不是被丢在草地上）。用**上一帧的 phase**判断，不新增状态。
    fn maybe_return_to_lobby(&mut self, g: &Game) {
        let now = g.run_state().phase;
        // **通关（5）不在这里回大厅** —— 原来 `now == 0 || now == 5` 会让大厅在被打死 BOSS 的
        // 那一帧就盖上来，`if self.lobby { … return }` 提前返回 → 「一局结算」面板永远画不出来
        // （2026-12-19 用 `XSJ_SIM_CLEAR` 探针实测：frame60 phase=5 后 `lobby=true`）。
        // 现在：通关先看结算面板；面板一关（`!run.modal_open()`）再回大厅（见下面那条）。
        if should_auto_lobby(self.last_run_phase, now, g.siege.active()) {
            self.lobby = true;
        }
        // 从大厅开背包/商店 → 关掉就回大厅（否则玩家会莫名其妙被丢在草地上，
        // 既没在打也没有大厅入口）。
        // **不看 run 阶段**：从大厅进来的玩家按了"背包"看装备，关掉就该回大厅；
        // 早先要求 `now_idle`，于是后台还跑着一局时关掉面板会掉进战斗里（2026-12-14 e2e 抓到）。
        if self.from_lobby && !self.any_panel_open() && !self.lobby {
            self.lobby = true;
            self.from_lobby = false;
        }
        // 真的**新开一局**时才作废这个标记（`idle → active` 的跳变）。
        // 不能写成"只要在局内就清" —— 从大厅开背包时后台往往已经有一局在跑，
        // 那样标记每一帧都会被清掉，关掉面板就回不到大厅（2026-12-14 e2e 抓到）。
        let was_idle = !(1..=4).contains(&self.last_run_phase);
        if was_idle && (1..=4).contains(&now) {
            self.from_lobby = false;
        }
        self.last_run_phase = now;
    }

    pub fn update_and_draw(&mut self, g: &Game) -> UiCmd {
        probe::frame_start();
        self.tick_toasts();
        self.scale = theme::ui_scale();
        self.pulse += get_frame_time();
        if is_key_pressed(KeyCode::F1) {
            self.show_debug = !self.show_debug;
        }
        // Esc：任何时候回大厅（手机没有 Esc，但桌面/网页键盘有；手机上退回大厅靠"打完一局"）
        if is_key_pressed(KeyCode::Escape) && !self.lobby {
            self.lobby = true;
        }
        self.update_stick();
        self.maybe_return_to_lobby(g);
        self.refresh_minimap(g);

        let mut cmd = UiCmd::None;

        // 排行榜：盖在大厅之上（从大厅打开，关掉回大厅）
        if self.board_open {
            // 全区页签：每 2 秒拉一次（异步，JS 侧 fetch → `board_read` 取文本）
            if self.board_tab == 1 && get_time() - self.board_fetch_t > 2.0 {
                self.board_fetch_t = get_time();
                crate::input::board_fetch(self.board_level);
                self.board_remote = crate::input::board_read();
            }
            let blay = lobby::board_layout(screen_width(), screen_height(), self.s());
            // 先把只读数据取出来（`draw_board` 要 &mut self，不能同时借 self.board_remote）
            let tab_now = self.board_tab;
            let remote_now = std::mem::take(&mut self.board_remote);
            let lv_now = self.board_level;
            let hit = lobby::draw_board(self, g, &blay, tab_now, lv_now, &remote_now);
            self.board_remote = remote_now;
            match hit {
                lobby::BoardHit::Close => self.board_open = false,
                lobby::BoardHit::Tab(t) => {
                    self.board_tab = t;
                    if t == 1 {
                        // 切到全区：从"当前关卡"开始看，并立刻拉一次（别等 2 秒）
                        self.board_level = g.current_level().id;
                        self.board_fetch_t = -9.0;
                        crate::input::board_fetch(self.board_level);
                    }
                }
                lobby::BoardHit::Level(lv) => {
                    self.board_level = lv;
                    self.board_fetch_t = -9.0;   // 换关立刻拉
                    crate::input::board_fetch(lv);
                }
                lobby::BoardHit::None => {}
            }
            return cmd;
        }

        // 大厅（主页面）：**最优先**画与命中；开着时其它面板都不可达（世界也是时停的）
        if self.lobby {
            let lay = lobby::layout(screen_width(), screen_height(), self.s());
            let lh = lobby::draw(self, g, &lay);
            #[cfg(not(target_arch = "wasm32"))]
            if std::env::var("XSJ_LOBBY_DBG").is_ok() {
                if let Some(p) = run::click_point() {
                    println!("[lobby-hit] click=({:.1},{:.1}) -> {:?}", p.x, p.y, lh);
                }
            }
            match lh {
                lobby::LobbyHit::StartRun => {
                    self.lobby = false;
                    // 大厅按钮上写的是「开始 · 第 {current_level} 关」（= 解锁到的最远关），
                    // 所以必须先 `set_level` 再开打 —— 原来发 `StartRun` 直接吃旧的 `g.level`，
                    // 通关第 1 关后点它会**再打一遍第 1 关**（2026-12-18 实测抓到的真 bug）。
                    cmd = UiCmd::PickLevel(g.next_level());
                }
                lobby::LobbyHit::Bag => {
                    self.lobby = false;
                    self.from_lobby = true;
                    cmd = UiCmd::ToggleInventory;
                }
                lobby::LobbyHit::Forge => {
                    // 大厅的「武器强化」= 商店的**强化页**（tab 0），不是商店首页
                    self.lobby = false;
                    self.from_lobby = true;
                    self.shop_panel.set_tab(0);
                    cmd = UiCmd::ToggleShop;
                }
                lobby::LobbyHit::Skills => {
                    self.lobby = false;
                    self.from_lobby = true;
                    cmd = UiCmd::ToggleSkills;
                }
                lobby::LobbyHit::Roam => self.lobby = false,
                lobby::LobbyHit::Board => {
                    self.board_open = true;
                    // 打开排行榜时大厅不关（关掉榜就回大厅），世界仍是时停的
                }
                lobby::LobbyHit::None => {}
            }
            return cmd;
        }

        probe::sec("panel");
        self.draw_player_panel(g);
        probe::sec("skillbar");
        self.draw_skillbar(g, &mut cmd);
        probe::sec("minimap");
        self.draw_minimap(g);
        probe::sec("quest");
        // 主线任务卡：**几何与绘制都在 `ui::quest`**（这里只算 layout + 画 + 处理点开）
        let qlay = quest::layout(screen_width(), screen_height(), self.s());
        quest::draw(self, g, &qlay);
        if let Some(p) = run::click_point() {
            if qlay.card_hit(p.x, p.y) {
                quest::toggle_expanded();
            }
        }
        probe::sec("strip");
        self.draw_stats_strip(g);
        probe::sec("log");
        self.draw_log(g);
        // 飘字改由 render2d 在世界空间绘制（3D 投影在 2D 视角下无意义）
        probe::sec("stick");
        self.draw_stick();
        // 注意：`sync_touch_rects()` 挪到 `run_hud_update` 之后（见下）——它只写 DOM 不画东西，
        // 但必须读到**同一帧**的结算面板状态（面板刚开/刚关），否则摇杆热区会慢一帧才避让。
        probe::sec("touch");
        self.draw_touch_buttons(g, &mut cmd);
        probe::sec("npc");
        if self.draw_npc_hint(g) {
            cmd = UiCmd::Talk;
        }
        // 对话条：**只读** `g.talk`（推进在 `npc::update` 里做，UI 一个字都不写回）
        probe::sec("talk");
        self.draw_talk(g);

        probe::sec("bigmap");
        self.draw_bigmap(g);
        probe::sec("stats");
        self.draw_stats_panel(g);
        probe::sec("arrow");
        self.draw_guide_arrow(g);
        probe::sec("hurt");
        self.draw_hurt_flash(g);
        probe::sec("boss");
        self.draw_boss_bar(g);
        probe::sec("banner");
        self.draw_banner(g);
        probe::sec("run");
        self.run_hud_update(g, &mut cmd);
        // 通关的「一局结算」面板关掉（点「回大厅」/点面板外）→ 回大厅。
        // 这就是"打完自动回大厅"的承诺：先让玩家看完结算，再回大厅。
        // **`matches!(cmd, UiCmd::None)` 必要条件**：点「下一关」/「再来一局」也会把面板关掉，
        // 但它们发了命令（PickLevel / StartRun）—— 命令要等这一帧之后才被 main 处理，
        // 此时 phase 还是 5；不排除就会把玩家先弹回大厅（2026-12-19 实测：点下一关 → lobby=true）。
        if g.run_state().phase == 5
            && !self.lobby
            && !self.run.modal_open()
            && matches!(cmd, UiCmd::None)
        {
            self.lobby = true;
        }
        // 背包面板：按钮 + 模态（画在普通 HUD/一局面板之上，死亡遮罩仍压它）
        probe::sec("bag");
        self.bag_update_and_draw(g, &mut cmd);
        // 村庄面板：按钮 + 模态（画在背包之上；死亡遮罩仍压它）
        probe::sec("village");
        self.village_update_and_draw(g, &mut cmd);
        self.levels_update_and_draw(g, &mut cmd);
        // 技能换装面板：按钮在「关卡」正下方；模态层压在关卡面板之上（同一批 HUD 面板）
        probe::sec("skills");
        self.skills_update_and_draw(g, &mut cmd);
        // 魂晶商店面板：按钮在「技能」正下方（第七颗）；模态层压在技能面板之上
        probe::sec("shop");
        self.shop_update_and_draw(g, &mut cmd);
        // 守村入口 + 守村 HUD：按钮在「村庄」正下方；信息条占一局进度条那条空带
        // （守村期间 `run.phase == 0`，进度条本来就不画，两者永不重叠）
        probe::sec("siege");
        self.siege_update_and_draw(g, &mut cmd);
        // 最后同步 DOM 触控层几何：一局 HUD 刚算完 `open` / 面板矩形，
        // 摇杆热区（idx 3）要在这一帧就按"有没有模态"决定注册与否（见 sync_touch_rects 注释）。
        self.sync_touch_rects();
        probe::sec("death");
        self.draw_death(g, &mut cmd);
        probe::sec("tail");
        // 气泡提示**必须在最上层**（死亡卡/调试之后），否则会被面板压住
        self.draw_toasts();

        if self.show_debug {
            self.draw_debug(g);
        }

        probe::frame_end();
        cmd
    }

    fn draw_player_panel(&mut self, g: &Game) {
        let s = self.s();
        // 时停角标（玩家得知道"现在世界停着"，否则会以为是卡了）
        if g.ui_paused {
            let label = "⏸ 时停";
            let w = self.text_w(label, 11.0 * s) + 14.0 * s;
            let x = (screen_width() - w) * 0.5;
            let y = 10.0 * s;
            widgets::pixel_frame(x, y, w, 20.0 * s, theme::night(), theme::gold_dark(), 1.5 * s);
            self.text(label, x + 7.0 * s, y + 14.0 * s, 11.0 * s, theme::gold());
        }
        let (x, y) = (18.0 * s, 16.0 * s);
        let (w, h) = (286.0 * s, 96.0 * s);
        widgets::pixel_frame(x, y, w, h, theme::night(), theme::ink(), 2.0 * s);
        widgets::corner_marks(x, y, w, h, theme::gold_dark(), 12.0 * s);

        // 等级章几何
        let r = 24.0 * s;
        let (bx, by) = (x + r + 8.0 * s, y + r + 8.0 * s);
        let lv = format!("{}", g.player.level);
        let lw = self.text_w(&lv, 20.0 * s);

        // 名称 + 状态（名字来自角色存档；职业名走 `class_name()`）
        let nx = bx + r + 12.0 * s;
        let nm = if g.player.name.trim().is_empty() {
            "勇者".to_string()
        } else {
            g.player.name.clone()
        };
        let sub = if g.player.dead {
            "已倒下".to_string()
        } else {
            format!("Lv.{} {}", g.player.level, g.class_name())
        };

        // HP / MP / XP
        let bar_x = nx;
        let bar_w = w - (bar_x - x) - 14.0 * s;
        let (hp, hp_max, mp, mp_max, level, xp, xp_need) = g.player_hud();
        let by1 = y + 44.0 * s;
        let by2 = y + 61.0 * s;
        let xr = (xp / xp_need).clamp(0.0, 1.0);
        let hpt = format!("{:.0}/{:.0}", hp.max(0.0), hp_max);
        let mpt = format!("{:.0}/{:.0}", mp.max(0.0), mp_max);
        let _ = level;

        // 金币
        let gold = format!("{} G", g.player.gold);
        let gw = self.text_w(&gold, 11.0 * s);

        // --- 先画全部底图（同一白色纹理 → 一次批）---
        draw_circle(bx, by, r, theme::night_soft());
        draw_circle_lines(bx, by, r, 2.0 * s, theme::gold());
        widgets::chunk_bar(bar_x, by1, bar_w, 14.0 * s, (hp / hp_max).clamp(0.0, 1.0), theme::blood(), theme::blood_dark());
        widgets::chunk_bar(bar_x, by2, bar_w, 11.0 * s, (mp / mp_max).clamp(0.0, 1.0), theme::mana(), theme::mana_dark());
        widgets::chunk_bar(bar_x, y + 77.0 * s, bar_w, 7.0 * s, xr, theme::gold(), theme::gold_dark());

        // --- 再画全部文字（同一字体纹理 → 一次批）。顺序与原实现逐条一致，
        //     文字始终压在它自己的底图上（血条数字/条本身都不被后画的图元盖住）---
        self.text(&lv, bx - lw * 0.5, by + 8.0 * s, 20.0 * s, theme::gold());
        self.text(&nm, nx, y + 22.0 * s, 13.0 * s, theme::paper());
        self.text(&sub, nx, y + 36.0 * s, 10.0 * s, theme::paper_dim());
        self.text(&hpt, bar_x + 3.0 * s, by1 + 11.0 * s, 9.0 * s, Color::from_rgba(255, 240, 230, 235));
        self.text(&mpt, bar_x + 3.0 * s, by2 + 9.0 * s, 8.0 * s, Color::from_rgba(225, 235, 255, 220));
        self.text(&gold, x + w - gw - 10.0 * s, y + h - 6.0 * s, 11.0 * s, theme::gold());
    }

    fn draw_skillbar(&mut self, g: &Game, cmd: &mut UiCmd) {
        let s = self.s();
        let (x0, y0, cell, gap) = self.skillbar_geom();
        let n = 5;
        let total = cell * n as f32 + gap * (n - 1) as f32;

        // 点击判定：同一帧只取一次输入快照（`touches()` 每次返回一份新 Vec，
        // 原来在 5 次循环里各调一遍 = 每帧 5 次分配）。判定语义与逐格内联完全相同。
        // 与 HUD 按钮同一份输入口径（手机走 DOM 坐标桥）
        let click: Option<(f32, f32)> = run::click_point().map(|p| (p.x, p.y));
        if let Some((mx, my)) = click {
            for i in 0..n {
                let x = x0 + i as f32 * (cell + gap);
                if mx >= x && mx <= x + cell && my >= y0 && my <= y0 + cell {
                    *cmd = UiCmd::Skill(i as u8);
                }
            }
        }

        // --- 第一趟：格子底框（白色图元，合批）---
        for i in 0..n {
            let x = x0 + i as f32 * (cell + gap);
            widgets::pixel_frame(x, y0, cell, cell, theme::night(), theme::ink(), 2.0 * s);
        }
        // --- 第二趟：技能图标（每个是独立纹理，5 次切换是素材决定的，不是排版浪费）---
        for i in 0..n {
            let x = x0 + i as f32 * (cell + gap);
            let enabled = if i == 0 {
                g.player.atk_cd <= 0.0 && !g.player.dead
            } else {
                g.slot_ready(i as u8)
            };
            let dim = if enabled { 1.0 } else { 0.45 };
            let siz = cell * 0.62;
            draw_texture_ex(
                &self.skill_tex[i],
                x + (cell - siz) * 0.5,
                y0 + (cell - siz) * 0.5,
                Color::new(dim, dim, dim, 1.0),
                DrawTextureParams { dest_size: Some(vec2(siz, siz)), ..Default::default() },
            );
        }
        // --- 第三趟：冷却扇形（回到白色）---
        for i in 1..n {
            let cd = g.skill_cd_frac_at(i as u8);
            if cd > 0.0 {
                let x = x0 + i as f32 * (cell + gap);
                widgets::cooldown_fan(x + cell * 0.5, y0 + cell * 0.5, cell * 0.48, cd);
            }
        }
        // --- 第四趟：快捷键 / 蓝耗文字（一次字体批）---
        for i in 0..n {
            let x = x0 + i as f32 * (cell + gap);
            // 快捷键
            let key = match i {
                0 => "J",
                1 => "SPC",
                2 => "2",
                3 => "3",
                _ => "4",
            };
            self.text(key, x + 4.0 * s, y0 + cell - 5.0 * s, 8.0 * s, theme::paper_dim());
            // 蓝耗（职业相关）
            if i >= 1 {
                let cost = g.skill_cost_at(i as u8);
                let ct = format!("{:.0}", cost);
                let cw = self.text_w(&ct, 8.0 * s);
                self.text(&ct, x + cell - cw - 3.0 * s, y0 + cell - 5.0 * s, 8.0 * s, theme::mana());
            }
        }

        // 连击
        if g.player.combo > 1 {
            self.combo_pop = (self.combo_pop + 0.12).min(1.0);
            let t = format!("x{}", g.player.combo);
            let w = self.text_w(&t, 26.0 * s);
            self.text(&t, x0 + total * 0.5 - w * 0.5, y0 - 12.0 * s, 26.0 * s, theme::gold());
        } else {
            self.combo_pop = 0.0;
        }
    }

    fn draw_minimap(&mut self, g: &Game) {
        let s = self.s();
        let (x, y, size, _) = minimap_rect(s);
        // 把这块矩形告诉 JS：DOM 的 `#btn-map` 要精确盖在它上面（别盖住 HUD 按钮列）
        crate::input::push_map_zone(x, y, size, size);
        widgets::pixel_frame(x, y, size, size, theme::night(), theme::ink(), 2.0 * s);
        if let Some(tex) = &self.minimap {
            draw_texture_ex(
                tex,
                x + 3.0 * s,
                y + 3.0 * s,
                WHITE,
                DrawTextureParams {
                    dest_size: Some(vec2(size - 6.0 * s, size - 6.0 * s)),
                    ..Default::default()
                },
            );
        }
        // 玩家点（中心）
        let c = vec2(x + size * 0.5, y + size * 0.5);
        draw_rectangle(c.x - 2.0 * s, c.y - 2.0 * s, 4.0 * s, 4.0 * s, theme::gold());
        // 任务目标：小地图上给一个金点（和大地图同一份 `target_pos`）
        if let Some(step) = crate::game::quest::current(g) {
            if let Some((tx, tz)) = crate::game::quest::target_pos(g, step.target) {
                let yaw = g.camera_yaw();
                let (sy_, cy_) = yaw.sin_cos();
                let dx = (tx - g.player.pos.x) / MM_CELLS as f32;
                let dz = (tz - g.player.pos.z) / MM_CELLS as f32;
                let rx = dx * cy_ - dz * sy_;
                let up = -(dx * -sy_ + dz * -cy_);
                let px = c.x + rx * (size - 6.0 * s);
                let py = c.y + up * (size - 6.0 * s);
                if px > x + 3.0 * s && px < x + size - 3.0 * s && py > y + 3.0 * s && py < y + size - 3.0 * s {
                    draw_circle_lines(px, py, 4.0 * s, 1.5 * s, theme::gold());
                }
            }
        }

        // 怪物点（按相机朝向旋转，保证"地图上方 = 屏幕上方"）
        let yaw = g.camera_yaw();
        let (sy_, cy_) = yaw.sin_cos();
        for m in g.monsters.iter() {
            if m.state == crate::game::AiState::Dead {
                continue;
            }
            let dx = (m.pos.x - g.player.pos.x) / CHUNK as f32;
            let dz = (m.pos.z - g.player.pos.z) / CHUNK as f32;
            // 屏幕右 = (cos, -sin)，屏幕上方 = (-sin, -cos)
            let rx = dx * cy_ - dz * sy_;
            let up = -(dx * -sy_ + dz * -cy_);
            let px = c.x + rx / MM_CELLS as f32 * (size - 6.0 * s);
            let py = c.y + up / MM_CELLS as f32 * (size - 6.0 * s);
            if px < x + 3.0 * s || px > x + size - 3.0 * s || py < y + 3.0 * s || py > y + size - 3.0 * s {
                continue;
            }
            let col = if m.kind == MonsterKind::Boss {
                Color::from_rgba(255, 90, 60, 255)
            } else {
                Color::from_rgba(226, 150, 70, 210)
            };
            draw_rectangle(px - 1.5 * s, py - 1.5 * s, 3.0 * s, 3.0 * s, col);
        }
        // chest on minimap：未开宝箱标金点
        for ch in g.chests.iter() {
            if ch.opened {
                continue;
            }
            let dx = (ch.pos.x - g.player.pos.x) / CHUNK as f32;
            let dz = (ch.pos.z - g.player.pos.z) / CHUNK as f32;
            let px = c.x + dx / MM_CELLS as f32 * (size - 6.0 * s);
            let py = c.y + dz / MM_CELLS as f32 * (size - 6.0 * s);
            if px > x + 3.0 * s && px < x + size - 3.0 * s && py > y + 3.0 * s && py < y + size - 3.0 * s {
                draw_rectangle(px - 1.5 * s, py - 1.5 * s, 3.0 * s, 3.0 * s, theme::gold());
            }
        }
        // NPC 标青点
        for n in g.npcs.iter() {
            let dx = (n.pos.x - g.player.pos.x) / CHUNK as f32;
            let dz = (n.pos.z - g.player.pos.z) / CHUNK as f32;
            let px = c.x + dx / MM_CELLS as f32 * (size - 6.0 * s);
            let py = c.y + dz / MM_CELLS as f32 * (size - 6.0 * s);
            if px > x + 3.0 * s && px < x + size - 3.0 * s && py > y + 3.0 * s && py < y + size - 3.0 * s {
                draw_rectangle(px - 2.0 * s, py - 2.0 * s, 4.0 * s, 4.0 * s, theme::mint());
            }
        }

        // village marker：村庄固定在原点附近，标一个金色小屋
        {
            let dx = (0.0 - g.player.pos.x) / CHUNK as f32;
            let dz = (0.0 - g.player.pos.z) / CHUNK as f32;
            let px = c.x + dx / MM_CELLS as f32 * (size - 6.0 * s);
            let py = c.y + dz / MM_CELLS as f32 * (size - 6.0 * s);
            if px > x + 4.0 * s && px < x + size - 4.0 * s && py > y + 4.0 * s && py < y + size - 4.0 * s {
                draw_rectangle(px - 3.0 * s, py - 3.0 * s, 6.0 * s, 6.0 * s, theme::gold());
                draw_rectangle(px - 1.5 * s, py - 1.5 * s, 3.0 * s, 3.0 * s, theme::night_solid());
            }
        }
        widgets::corner_marks(x, y, size, size, theme::gold_dark(), 10.0 * s);
        self.text("MAP", x + 6.0 * s, y + size - 6.0 * s, 8.0 * s, theme::paper_dim());
    }

    /// 方位指引：屏幕边缘的箭头，指向最近的怪；没怪则指向村庄（原点）
    fn draw_guide_arrow(&mut self, g: &Game) {
        let pp = g.player.pos;
        let mut target: Option<(f32, f32)> = None;
        let mut best = f32::MAX;
        for m in g.monsters.iter() {
            if m.state == crate::game::AiState::Dead {
                continue;
            }
            let d = (m.pos.x - pp.x) * (m.pos.x - pp.x) + (m.pos.z - pp.z) * (m.pos.z - pp.z);
            if d < best {
                best = d;
                target = Some((m.pos.x, m.pos.z));
            }
        }
        let (tx, tz) = target.unwrap_or((0.0, 0.0));
        if best < 64.0 && target.is_some() {
            return; // 太近就不用指了
        }
        let s = self.s();
        let dir = vec2(tx - pp.x, tz - pp.z).normalize_or_zero();
        if dir.length_squared() < 0.0001 {
            return;
        }
        let c = vec2(screen_width() * 0.5, screen_height() * 0.5);
        let rad = screen_width().min(screen_height()) * 0.34;
        let pos = c + dir * rad;
        // 三角箭头
        let a = dir.y.atan2(dir.x);
        let (sa, ca) = a.sin_cos();
        let tip = pos + vec2(ca, sa) * 12.0 * s;
        let l = pos + vec2(ca, sa) * -8.0 * s + vec2(-sa, ca) * 9.0 * s;
        let r = pos + vec2(ca, sa) * -8.0 * s - vec2(-sa, ca) * 9.0 * s;
        let col = if target.is_some() {
            Color::new(0.95, 0.55, 0.30, 0.55 + 0.25 * (self.pulse * 3.0).sin().abs())
        } else {
            Color::new(0.90, 0.75, 0.25, 0.5 + 0.25 * (self.pulse * 2.0).sin().abs())
        };
        draw_triangle(tip, l, r, col);
    }

    /// 战斗数据小条：ATK / 魂晶 / 击杀 —— 让玩家看得到成长
    fn draw_stats_strip(&mut self, g: &Game) {
        let s = self.s();
        let x = 18.0 * s;
        let y = screen_height() - 212.0 * s;
        let mut items: Vec<(String, Color)> = vec![
            (format!("ATK {:.0}", g.player.atk_power()), theme::blood()),
            (format!("魂晶 {}", g.player.shards), theme::mint()),
            (
                format!("武+{} 甲+{}", g.player.weapon_lv, g.player.gear_lv),
                theme::paper_dim(),
            ),
            (format!("击杀 {}", g.kills), theme::gold()),
        ];
        // 当前连杀：≥2 才出现（连击本身带伤害加成 `combo_bonus`，原来只有 10/25/50/100 的门槛横幅，
        // 中间那些连击数玩家根本看不到 —— 2026-12-19 补）。
        if g.combo() >= 2 {
            items.push((format!("连杀 {}", g.combo()), theme::blood()));
        }
        // 祭坛给的「本局还剩几次复活」（>0 才显示）—— 原来只在用掉的那一秒的 log 里能看到。
        let rev = g.revives_left();
        if rev > 0 {
            items.push((format!("复活 {}", rev), theme::mint()));
        }
        // 夜里显示「夜 mm:ss」= 距天亮还剩多久（夜里怪更密更快，原来只能靠屏幕变黑猜）
        let nl = crate::game::Game::night_left_secs(g.day);
        if nl > 0.0 {
            items.push((format!("夜 {}", crate::ui::lobby::fmt_playtime(nl)), theme::mana()));
        }
        // 先算位置（measure_text 是纯计算），再一次画底、一次画字：
        // 原来 4 组"底-字"交替 = 每帧 8 次纹理切换，现在 2 次。
        let mut cx = x;
        let mut geo: Vec<(f32, f32)> = Vec::with_capacity(items.len());
        for (t, _) in items.iter() {
            let w = self.text_w(t, 10.0 * s) + 12.0 * s;
            geo.push((cx, w));
            cx += w + 6.0 * s;
        }
        for (i, (_, c)) in items.iter().enumerate() {
            let (bx, w) = geo[i];
            draw_rectangle(bx, y - 11.0 * s, w, 16.0 * s, Color::new(0.08, 0.07, 0.11, 0.72));
            draw_rectangle(bx, y - 11.0 * s, 2.0 * s, 16.0 * s, *c);
        }
        for (i, (t, _)) in items.iter().enumerate() {
            self.text(t, geo[i].0 + 6.0 * s, y, 10.0 * s, theme::paper());
        }
    }

    fn draw_log(&mut self, g: &Game) {
        let s = self.s();
        let x = 18.0 * s;
        // 一次算好 4 行的位置/透明度，再一次性画底、一次性画字（8 次纹理切换 → 2 次）
        let mut geo: [(f32, f32, f32); 4] = [(0.0, 0.0, 0.0); 4]; // (y, w, alpha)
        let mut y = screen_height() - 262.0 * s;
        let mut cnt = 0;
        for (msg, life) in g.log.iter().rev().take(4) {
            let a = (life / 2.0).clamp(0.0, 1.0);
            let w = self.text_w(msg, 10.0 * s);
            geo[cnt] = (y, w, a);
            cnt += 1;
            y -= 15.0 * s;
        }
        for g0 in geo[..cnt].iter() {
            draw_rectangle(x - 4.0 * s, g0.0 - 10.0 * s, g0.1 + 8.0 * s, 14.0 * s, Color::new(0.0, 0.0, 0.0, g0.2 * 0.45));
        }
        let mut k = 0;
        for (msg, _) in g.log.iter().rev().take(4) {
            let a = geo[k].2;
            let col = Color::new(theme::paper().r, theme::paper().g, theme::paper().b, a * 0.9);
            self.text(msg, x, geo[k].0, 10.0 * s, col);
            k += 1;
        }
    }


    fn draw_stick(&mut self) {
        if !self.stick_active {
            // 常驻摇杆底座：没有它玩家根本不知道"屏幕左下能拖动"
            let s = self.s();
            let c = vec2(112.0 * s, screen_height() - 112.0 * s);
            let r = 58.0 * s;
            draw_circle(c.x, c.y, r, Color::new(0.10, 0.09, 0.14, 0.30));
            draw_circle_lines(c.x, c.y, r, 2.0 * s, Color::new(0.92, 0.86, 0.70, 0.34));
            draw_circle(c.x, c.y, 23.0 * s, Color::new(0.90, 0.72, 0.13, 0.40));
            draw_circle_lines(c.x, c.y, 23.0 * s, 1.5 * s, Color::new(0.10, 0.09, 0.14, 0.5));
            // 四个方向刻度
            for (dx, dy) in [(0.0f32, -1.0f32), (0.0, 1.0), (-1.0, 0.0), (1.0, 0.0)] {
                let p0 = c + vec2(dx, dy) * (r - 8.0 * s);
                let p1 = c + vec2(dx, dy) * (r - 2.0 * s);
                draw_line(p0.x, p0.y, p1.x, p1.y, 2.0 * s, Color::new(0.92, 0.86, 0.70, 0.34));
            }
            return;
        }
        let s = self.s();
        let r = 62.0 * s;
        draw_circle(self.stick_origin.x, self.stick_origin.y, r, Color::new(0.1, 0.09, 0.14, 0.42));
        draw_circle_lines(self.stick_origin.x, self.stick_origin.y, r, 2.0 * s, Color::new(0.9, 0.85, 0.7, 0.5));
        let kp = self.stick_origin + self.stick_out * r * 0.62;
        draw_circle(kp.x, kp.y, 22.0 * s, Color::new(0.9, 0.72, 0.13, 0.85));
        draw_circle_lines(kp.x, kp.y, 22.0 * s, 2.0 * s, theme::ink());
    }

    /// 攻击/技能按钮的几何（绘制与 DOM 命中区共用，保证完全重合）
    fn atk_geom(&self) -> (f32, f32, f32) {
        let s = self.s();
        let r = 46.0 * s;
        (
            screen_width() - r - 26.0 * s,
            screen_height() - r - 34.0 * s,
            r,
        )
    }

    fn sk1_geom(&self) -> (f32, f32, f32) {
        let s = self.s();
        let (cx, cy, r) = self.atk_geom();
        let sr = 32.0 * s;
        (cx - r - sr - 14.0 * s, cy + 6.0 * s, sr)
    }

    /// 移动端最小触控边长（px）：视觉按钮可以小，命中区不能小
    const MIN_TOUCH: f32 = 44.0;

    /// 把一个矩形按最小触控尺寸外扩（保持中心不变）
    fn expand_touch(x: f32, y: f32, w: f32, h: f32) -> (f32, f32, f32, f32) {
        let min = Self::MIN_TOUCH;
        let (mut w, mut h) = (w, h);
        let (mut x, mut y) = (x, y);
        if w < min {
            x -= (min - w) * 0.5;
            w = min;
        }
        if h < min {
            y -= (min - h) * 0.5;
            h = min;
        }
        (x, y, w, h)
    }

    /// 把矩形同步给 DOM（只在变化时）
    fn sync_touch_rects(&mut self) {
        let (cx, cy, r) = self.atk_geom();
        let (kx, ky, kr) = self.sk1_geom();
        let (nx, ny, nw, nh) = self.npc_hint_rect();
        // ③ 摇杆热区：结算面板（模态）吃掉这块区域时**不注册**。
        //    移动端 DOM 触控层的 `#stick-zone` 是左下固定 46%×46% 的大块热区，
        //    结算面板的「再来一局」（414×896 下 x76~201 / y528~552）正好落在里面：
        //    不避让就会"点按钮顺带拖摇杆走路"。判据与原生触摸路径的 `covers()` 同源
        //    （同一个 `open` + 同一个面板矩形，见 `RunHud::zone_blocked`）。
        let (sw, sh) = (screen_width(), screen_height());
        let (zx, zy, zw, zh) = (0.0, sh * 0.54, sw * 0.46, sh * 0.46);
        let stick_zone = if self.run.zone_blocked(zx, zy, zw, zh)
            || self.bag.zone_blocked(zx, zy, zw, zh)
            || self.village.zone_blocked(zx, zy, zw, zh)
            || self.shop_panel.zone_blocked(sw, sh, self.scale, zx, zy, zw, zh)
        {
            (0.0, 0.0, 0.0, 0.0) // w/h = 0 → JS 侧把 #stick-zone 设成 display:none
        } else {
            (zx, zy, zw, zh)
        };
        let mut want = [
            (cx - r, cy - r, r * 2.0, r * 2.0),
            (kx - kr, ky - kr, kr * 2.0, kr * 2.0),
            (nx, ny, nw, nh),
            stick_zone,
            (0.0, 0.0, 0.0, 0.0),
            (0.0, 0.0, 0.0, 0.0),
            (0.0, 0.0, 0.0, 0.0),
        ];
        // 技能栏 5 格（跳过第 0 格普攻，它已由攻击按钮负责）
        let (sx0, sy0, cell, gap) = self.skillbar_geom();
        for k in 0..3 {
            let i = k + 1; // 技能槽 2/3/4 -> 索引 4/5/6
            let x = sx0 + i as f32 * (cell + gap);
            want[3 + i] = (x, sy0, cell, cell);
        }
        for i in 0..7 {
            let (a, b, c, d) = self.rects[i];
            let (x, y, w, h) = if want[i].2 > 0.0 {
                Self::expand_touch(want[i].0, want[i].1, want[i].2, want[i].3)
            } else {
                want[i]
            };
            if (a - x).abs() > 1.0 || (b - y).abs() > 1.0 || (c - w).abs() > 1.0 || (d - h).abs() > 1.0 {
                self.rects[i] = want[i];
                crate::input::set_rect(i as u32, x, y, w, h);
            }
        }
    }

    /// 技能栏几何：(x0, y0, cell, gap)
    fn skillbar_geom(&self) -> (f32, f32, f32, f32) {
        let s = self.s();
        let cell = 56.0 * s;
        let gap = 8.0 * s;
        let total = cell * 5.0 + gap * 4.0;
        ((screen_width() - total) * 0.5, screen_height() - cell - 22.0 * s, cell, gap)
    }

    /// 触屏按钮：右下角大「攻击」+ 小「技能」。桌面端也能点（半透明）。
    fn draw_touch_buttons(&mut self, g: &Game, cmd: &mut UiCmd) {
        let s = self.s();
        let (cx, cy, r) = self.atk_geom();
        let (sx, sy, sr) = self.sk1_geom();

        let atk_cd = g.attack_cd_frac();
        let ready = atk_cd <= 0.0 && !g.player.dead;
        let a = if ready { 0.55 } else { 0.28 };
        draw_circle(cx, cy, r, Color::new(0.72, 0.22, 0.18, a));
        draw_circle_lines(cx, cy, r, 2.5 * s, Color::new(0.92, 0.86, 0.70, 0.72));
        widgets::skill_glyph(0, cx, cy, r * 0.52, Color::new(1.0, 0.94, 0.84, if ready { 0.95 } else { 0.5 }));
        if atk_cd > 0.0 {
            // 普攻冷却环：触屏没有键盘手感，必须看得见还要等多久
            widgets::cooldown_fan(cx, cy, r * 0.98, atk_cd);
        }

        let skl_ok = g.skill_ready();
        draw_circle(sx, sy, sr, Color::new(0.20, 0.36, 0.60, if skl_ok { 0.55 } else { 0.3 }));
        draw_circle_lines(sx, sy, sr, 2.0 * s, Color::new(0.92, 0.86, 0.70, 0.66));
        widgets::skill_glyph(1, sx, sy, sr * 0.52, Color::new(0.88, 0.94, 1.0, if skl_ok { 0.95 } else { 0.5 }));
        let cd = g.skill_cd_frac();
        if cd > 0.0 {
            widgets::cooldown_fan(sx, sy, sr, cd);
        }

        // 命中：触屏 Start 或鼠标按下
        // 命中：统一走 `click_point()`（手机=DOM 坐标桥，桌面=鼠标，原生=注入探针）
        let mut hits: Vec<Vec2> = Vec::new();
        if let Some(p) = run::click_point() {
            hits.push(p);
        }
        for p in hits {
            if (p - vec2(cx, cy)).length() <= r {
                *cmd = UiCmd::Attack;
            } else if (p - vec2(sx, sy)).length() <= sr {
                *cmd = UiCmd::Skill(1);
            }
        }
    }


    /// 受伤时的屏幕边缘红闪（手机上唯一能感知"我被打到了"的反馈）
    fn draw_hurt_flash(&mut self, g: &Game) {
        let hurt = g.player.hurt;
        if hurt <= 0.0 {
            return;
        }
        let a = (hurt / 0.22).clamp(0.0, 1.0) * 0.55;
        let (w, h) = (screen_width(), screen_height());
        let band = 46.0 * self.s();
        let red = Color::new(0.72, 0.06, 0.08, a * 0.35);
        let red_d = Color::new(0.72, 0.06, 0.08, 0.0);
        draw_rectangle(0.0, 0.0, w, band, red);
        draw_rectangle(0.0, h - band, w, band, red);
        draw_rectangle(0.0, 0.0, band, h, red);
        draw_rectangle(w - band, 0.0, band, h, red);
        let _ = red_d;
    }

    /// BOSS 血条：场上有 BOSS 时在顶部常驻，血条+名字
    fn draw_boss_bar(&mut self, g: &Game) {
        let boss = g.monsters.iter().find(|m| {
            m.kind == crate::game::MonsterKind::Boss && m.state != crate::game::AiState::Dead
        });
        let Some(b) = boss else { return };
        let s = self.s().max(0.85);
        // 两侧给角色面板/小地图预留空间，避免血条撞 UI
        let side = 150.0 * s;
        let w = ((screen_width() - side * 2.0).min(520.0 * s)).max(140.0 * s);
        let h = 16.0 * s;
        let x = (screen_width() - w) * 0.5;
        let y = 10.0 * s;
        // 名字
        let name = "深渊领主";
        let tw = self.text_w(name, 12.0 * s);
        self.text(name, (screen_width() - tw) * 0.5, y + 12.0 * s, 12.0 * s, theme::blood());
        // 外框 + 血量
        draw_rectangle(x - 2.0 * s, y + 18.0 * s - 2.0 * s, w + 4.0 * s, h + 4.0 * s, theme::ink());
        draw_rectangle(x, y + 18.0 * s, w, h, Color::new(0.10, 0.07, 0.09, 0.92));
        let frac = (b.hp / b.hp_max).clamp(0.0, 1.0);
        // 三阶段变色：普通=暗红 / 狂暴=亮红 / 狂乱=金红并脉冲
        let phase = g.boss_phase();
        let (bar, hi) = match phase {
            3 => {
                let p = ((get_time() as f32) * 6.0).sin() * 0.5 + 0.5;
                (
                    Color::new(0.98, 0.52 + 0.22 * p, 0.10, 1.0),
                    Color::new(1.0, 0.86, 0.42, 0.95),
                )
            }
            2 => (Color::new(0.95, 0.22, 0.16, 1.0), Color::new(0.98, 0.50, 0.34, 0.95)),
            _ => (theme::blood(), Color::new(0.86, 0.30, 0.26, 0.95)),
        };
        draw_rectangle(x, y + 18.0 * s, w * frac, h, bar);
        draw_rectangle(x, y + 18.0 * s, w * frac, h * 0.35, hi);
        // 阶段标注
        if phase >= 2 {
            let tag = if phase == 3 { "狂乱" } else { "狂暴" };
            let tww = self.text_w(tag, 10.0 * s);
            self.text(tag, x + w - tww - 5.0 * s, y + 18.0 * s + h - 4.0 * s, 10.0 * s, hi);
        }
        // 刻度
        for i in 1..10 {
            let tx = x + w * (i as f32 / 10.0);
            draw_rectangle(tx, y + 18.0 * s, 1.0 * s, h, Color::new(0.0, 0.0, 0.0, 0.45));
        }
        let txt = format!("{:.0} / {:.0}", b.hp.max(0.0), b.hp_max);
        let tw2 = self.text_w(&txt, 9.0 * s);
        self.text(&txt, (screen_width() - tw2) * 0.5, y + 18.0 * s + h - 4.0 * s, 9.0 * s, Color::new(0.96, 0.92, 0.86, 0.95));
    }

    /// 大地图：覆盖 160×160 格，标出村庄/怪物/宝箱/传送门/NPC
    // ------------------------------------------------------ 大地图（几何 + 增量采样）

    /// 大地图几何（**纯函数**）：居中正方形。单测喂 (414,896)/(896,414) 验证不出界。
    fn bigmap_rect(sw: f32, sh: f32, s: f32) -> (f32, f32, f32, f32) {
        let size = (sw.min(sh) * 0.86).min(600.0 * s);
        ((sw - size) * 0.5, (sh - size) * 0.5, size, size)
    }

    /// 关闭按钮矩形（**纯函数**）：地图右上角内侧，边长 34×s 但**不小于 30px** ——
    /// 手机上小按钮点不到（用户 2026-12-11 反馈"不知道怎么关掉"）。
    fn bigmap_close_rect(map: (f32, f32, f32, f32), s: f32) -> (f32, f32, f32, f32) {
        let (mx, my, size, _) = map;
        let b = (34.0 * s).max(30.0);
        (mx + size - b - 6.0 * s.max(0.9), my + 6.0 * s.max(0.9), b, b)
    }

    /// 世界格 → 地图屏幕坐标（**纯函数**，玩家恒在地图正中）
    fn world_to_bigmap(
        map: (f32, f32, f32, f32),
        cells: f32,
        player: (f32, f32),
        wx: f32,
        wz: f32,
    ) -> Vec2 {
        let (mx, my, size, _) = map;
        let scale = size / cells;
        vec2(
            mx + size * 0.5 + (wx - player.0) * scale,
            my + size * 0.5 + (wz - player.1) * scale,
        )
    }

    fn draw_bigmap(&mut self, g: &Game) {
        if !self.map_open {
            return;
        }
        let s = self.s();
        let (sw, sh) = (screen_width(), screen_height());
        let map = Self::bigmap_rect(sw, sh, s);
        let (mx, my, size, _) = map;

        // ---- 采样：**分帧摊开**。旧版 80×80 一次性重建（约 49ms）→ 既卡又糊；
        //      现在 120×120 覆盖 240 格（视野更大），每帧只采 6 行（≈3ms），十几帧完成。
        const RES: i32 = 120;
        const CELLS: i32 = 240;
        let pcx = g.player.pos.x.floor() as i32;
        let pcz = g.player.pos.z.floor() as i32;
        let rebuild = match &self.bigmap_build {
            None => true,
            Some(b) => (pcx - b.cx).abs() > CELLS / 4 || (pcz - b.cz).abs() > CELLS / 4,
        };
        if rebuild {
            self.bigmap_build = Some(BigMapBuild {
                res: RES,
                cells: CELLS,
                img: Image::gen_image_color(RES as u16, RES as u16, theme::night_solid()),
                next_row: 0,
                cx: pcx,
                cz: pcz,
            });
        }
        if let Some(mut b) = self.bigmap_build.take() {
            let step = (b.cells / b.res).max(1);
            let mut rows = 0;
            while b.next_row < b.res && rows < 6 {
                let j = b.next_row;
                for i in 0..b.res {
                    let wx = b.cx + (i - b.res / 2) * step;
                    let wz = b.cz + (j - b.res / 2) * step;
                    b.img.set_pixel(
                        i as u32,
                        j as u32,
                        theme::terrain_color(g.world.minimap_sample(wx, wz)),
                    );
                }
                b.next_row += 1;
                rows += 1;
            }
            if b.next_row >= b.res {
                let tex = Texture2D::from_image(&b.img);
                tex.set_filter(FilterMode::Nearest);
                self.bigmap = Some(tex);
            } else {
                self.bigmap_build = Some(b);
            }
        }

        // ---- 遮罩 + 地图底
        draw_rectangle(0.0, 0.0, sw, sh, Color::new(0.02, 0.02, 0.05, 0.86));
        widgets::pixel_frame(mx - 3.0, my - 3.0, size + 6.0, size + 6.0, theme::ink(), theme::gold_dark(), 2.0 * s);
        if let Some(tex) = &self.bigmap {
            draw_texture_ex(
                tex,
                mx,
                my,
                WHITE,
                DrawTextureParams { dest_size: Some(vec2(size, size)), ..Default::default() },
            );
        }
        // 网格：每 32 格一条暗线（给"距离感"，否则还是糊成一片）
        let scale = size / CELLS as f32;
        let gstep = 32.0 * scale;
        let mut gx = mx + size * 0.5;
        while gx <= mx + size {
            draw_rectangle(gx, my, 1.0, size, Color::new(0.0, 0.0, 0.0, 0.18));
            gx += gstep;
        }
        let mut gx = mx + size * 0.5 - gstep;
        while gx >= mx {
            draw_rectangle(gx, my, 1.0, size, Color::new(0.0, 0.0, 0.0, 0.18));
            gx -= gstep;
        }
        let mut gy = my + size * 0.5;
        while gy <= my + size {
            draw_rectangle(mx, gy, size, 1.0, Color::new(0.0, 0.0, 0.0, 0.18));
            gy += gstep;
        }
        let mut gy = my + size * 0.5 - gstep;
        while gy >= my {
            draw_rectangle(mx, gy, size, 1.0, Color::new(0.0, 0.0, 0.0, 0.18));
            gy -= gstep;
        }

        let conv = |wx: f32, wz: f32| Self::world_to_bigmap(map, CELLS as f32, (g.player.pos.x, g.player.pos.z), wx, wz);
        let inside = |p: Vec2| p.x > mx && p.x < mx + size && p.y > my && p.y < my + size;

        // ---- 标记
        for m in g.monsters.iter() {
            if m.state == crate::game::AiState::Dead {
                continue;
            }
            let p = conv(m.pos.x, m.pos.z);
            if !inside(p) {
                continue;
            }
            let c = if m.kind == crate::game::MonsterKind::Boss {
                Color::new(1.0, 0.25, 0.2, 1.0)
            } else {
                Color::new(0.95, 0.55, 0.3, 0.9)
            };
            draw_rectangle(p.x - 1.5, p.y - 1.5, 3.0, 3.0, c);
        }
        for ch in g.chests.iter() {
            if ch.opened {
                continue;
            }
            let p = conv(ch.pos.x, ch.pos.z);
            if inside(p) {
                draw_rectangle(p.x - 2.0, p.y - 2.0, 4.0, 4.0, theme::gold());
            }
        }
        for po in g.portals.iter() {
            let p = conv(po.pos.x, po.pos.z);
            if inside(p) {
                draw_rectangle(p.x - 2.5, p.y - 2.5, 5.0, 5.0, Color::new(0.68, 0.42, 0.95, 1.0));
            }
        }
        // NPC：绿点 + 名字（离得最近的 4 个才标字，多了更看不清）
        let mut npcs: Vec<(f32, usize)> = g
            .npcs
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let d = (n.pos.x - g.player.pos.x).powi(2) + (n.pos.z - g.player.pos.z).powi(2);
                (d, i)
            })
            .collect();
        npcs.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        let labelled: Vec<usize> = npcs.iter().take(4).map(|(_, i)| *i).collect();
        for (i, n) in g.npcs.iter().enumerate() {
            let p = conv(n.pos.x, n.pos.z);
            if !inside(p) {
                continue;
            }
            draw_rectangle(p.x - 2.0, p.y - 2.0, 4.0, 4.0, theme::mint());
            if labelled.contains(&i) {
                self.text(n.name(), p.x + 4.0 * s, p.y + 3.0 * s, 8.0 * s, theme::mint());
            }
        }
        // 村庄（世界原点）：金色方块 + 文字
        let vp = conv(0.0, 0.0);
        if inside(vp) {
            draw_rectangle(vp.x - 4.0, vp.y - 4.0, 8.0, 8.0, theme::gold());
            draw_rectangle(vp.x - 2.0, vp.y - 2.0, 4.0, 4.0, theme::night_solid());
            self.text("村庄", vp.x + 6.0 * s, vp.y + 3.0 * s, 8.0 * s, theme::gold());
        }
        // 洞口（标记 + "洞"字）
        let (acx, acz) = (pcx.div_euclid(CHUNK), pcz.div_euclid(CHUNK));
        for c in g.world.caves_in_range(acx - 4, acz - 4, acx + 4, acz + 4).iter() {
            let p = conv(c.mouth.0 as f32, c.mouth.1 as f32);
            if inside(p) {
                draw_rectangle(p.x - 3.0, p.y - 3.0, 6.0, 6.0, Color::new(0.09, 0.08, 0.08, 1.0));
                draw_rectangle_lines(p.x - 3.0, p.y - 3.0, 6.0, 6.0, 1.0, theme::paper_dim());
                self.text("洞", p.x + 5.0 * s, p.y + 3.0 * s, 8.0 * s, theme::paper_dim());
            }
        }
        // 任务目标（当前主线那一步指向的地方）：金色圆环 + 名字，和别的标记区分开
        if let Some(step) = crate::game::quest::current(g) {
            if let Some((tx, tz)) = crate::game::quest::target_pos(g, step.target) {
                let p = conv(tx, tz);
                if inside(p) {
                    draw_circle_lines(p.x, p.y, 9.0 * s, 2.0 * s, theme::gold());
                    draw_circle_lines(p.x, p.y, 4.0 * s, 1.0 * s, theme::gold());
                    self.text("目标", p.x + 10.0 * s, p.y + 3.0 * s, 8.0 * s, theme::gold());
                }
            }
        }

        // 玩家：中心 + 朝向箭头
        let cxm = mx + size * 0.5;
        let cym = my + size * 0.5;
        draw_rectangle(cxm - 3.0, cym - 3.0, 6.0, 6.0, Color::new(0.98, 0.96, 0.86, 1.0));
        draw_circle_lines(cxm, cym, 9.0, 1.5, Color::new(1.0, 1.0, 0.9, 0.65));
        let yaw = g.camera_yaw();
        draw_line(
            cxm,
            cym,
            cxm + yaw.cos() * 14.0,
            cym + yaw.sin() * 14.0,
            2.0,
            Color::new(1.0, 0.95, 0.7, 0.9),
        );

        // ---- 标题 / 指北 / 坐标
        let title = "大地图 · WORLD MAP";
        let tw = self.text_w(title, 13.0 * s);
        self.text(title, (sw - tw) * 0.5, my - 14.0 * s, 13.0 * s, theme::gold());
        let north = "N";
        self.text(north, cxm - 4.0 * s, my + 14.0 * s, 10.0 * s, Color::new(1.0, 0.95, 0.7, 0.9));
        let coord = format!("({:.0}, {:.0})  {:.0}格视野", g.player.pos.x, g.player.pos.z, CELLS as f32);
        let cw = self.text_w(&coord, 8.0 * s);
        self.text(&coord, (sw - cw) * 0.5, my + size + 14.0 * s, 8.0 * s, theme::paper_dim());

        // ---- 图例：颜色小方块 + 名字（**这才是"哪是哪"的关键**）
        let legend: [(u8, &str); 6] = [(0, "水"), (1, "沙/路"), (2, "草地"), (3, "岩石"), (4, "林/建筑"), (5, "地标")];
        let mut lx = mx;
        let ly = my + size + 26.0 * s;
        for (lvl, name) in legend.iter() {
            draw_rectangle(lx, ly, 9.0 * s, 9.0 * s, theme::terrain_color(*lvl));
            draw_rectangle_lines(lx, ly, 9.0 * s, 9.0 * s, 1.0, theme::ink());
            let w = self.text_w(name, 8.0 * s);
            self.text(name, lx + 12.0 * s, ly + 8.0 * s, 8.0 * s, theme::paper_dim());
            lx += 12.0 * s + w + 10.0 * s;
        }

        // ---- 关闭按钮（明显的 ✕，手机也点得到）+ 点地图外关闭
        let cb = Self::bigmap_close_rect(map, s);
        widgets::pixel_frame(cb.0, cb.1, cb.2, cb.3, theme::night(), theme::blood(), 1.5 * s);
        let xs = 14.0 * s;
        let xc = vec2(cb.0 + cb.2 * 0.5, cb.1 + cb.3 * 0.5);
        draw_line(xc.x - xs * 0.5, xc.y - xs * 0.5, xc.x + xs * 0.5, xc.y + xs * 0.5, 2.0 * s, theme::paper());
        draw_line(xc.x - xs * 0.5, xc.y + xs * 0.5, xc.x + xs * 0.5, xc.y - xs * 0.5, 2.0 * s, theme::paper());
        let tip = "点 ✕ 或地图外关闭";
        let tw2 = self.text_w(tip, 8.0 * s);
        self.text(tip, (sw - tw2) * 0.5, ly + 16.0 * s, 8.0 * s, theme::paper_dim());

        if let Some(p) = run::click_point() {
            let in_close = p.x >= cb.0 && p.x <= cb.0 + cb.2 && p.y >= cb.1 && p.y <= cb.1 + cb.3;
            let in_map = p.x >= mx && p.x <= mx + size && p.y >= my && p.y <= my + size;
            if in_close || !in_map {
                self.map_open = false;
            }
        }
    }

    // ------------------------------------------------------ 背包面板

    /// `UiCmd::ToggleInventory` 的唯一效果：翻转背包面板
    pub fn toggle_bag(&mut self) {
        self.bag.toggle();
    }

    /// 背包按钮（画在右侧信息栏「任务面板」正下方，避开摇杆/技能栏/攻击键）
    fn bag_button_rect(&self) -> (f32, f32, f32, f32) {
        // 几何真源在 `siege_hud::bag_rect`（背包/村庄/守村三颗按钮同一套堆叠，单测可算）
        siege_hud::bag_rect(self.s(), screen_width())
    }

    /// 一帧：按钮（画 + 命中）→ 面板输入（开合/穿脱/翻页/点外面关）→ 面板绘制。
    ///
    /// `mem::take` 绕开 "&mut self.bag + &mut self" 的双借用（`run_hud_update` 同款手法），
    /// 面板出字要 `&mut Ui` 的量字接口。
    fn bag_update_and_draw(&mut self, g: &Game, cmd: &mut UiCmd) {
        let s = self.s();
        let (bx, by, bw, bh) = self.bag_button_rect();
        // 诊断用：`XSJ_BAG_DBG=1` 打按钮矩形 + 本帧点击（我查"背包点不开"时加的一次性探针，
        // 结论是"链路是通的、是注入探针的一次性语义不靠谱"，留着方便下次看几何）
        #[cfg(not(target_arch = "wasm32"))]
        if std::env::var("XSJ_BAG_DBG").is_ok() {
            println!("[bag-dbg] rect=({:.1},{:.1},{:.1},{:.1}) open={} click={:?}",
                bx, by, bw, bh, self.bag.is_open(), run::click_point());
        }
        // 按钮本身：像素框 + 一行字（开着的反色，一眼看出状态）
        let open = self.bag.is_open();
        let (fill, edge, fg) = if open {
            (theme::gold_dark(), theme::gold(), theme::paper())
        } else {
            (theme::night(), theme::gold_dark(), theme::paper_dim())
        };
        widgets::pixel_frame(bx, by, bw, bh, fill, edge, 1.5 * s);
        let label = format!("背包 B · {}/20", g.player.items.len());
        let lw = self.text_w(&label, 9.0 * s.max(0.95));
        self.text(&label, bx + (bw - lw) * 0.5, by + bh - 7.0 * s.max(0.95), 9.0 * s.max(0.95), fg);

        // 键盘：B / I 开合（面板开着时也走同一条翻转）
        let key = is_key_pressed(KeyCode::B) || is_key_pressed(KeyCode::I);
        // 点按钮：只在面板关着时算（开着的时候这一下交给"点面板外关"，否则一按两翻）
        let btn_hit = !open
            && run::click_point()
                .map(|p| p.x >= bx && p.x <= bx + bw && p.y >= by && p.y <= by + bh)
                .unwrap_or(false);
        if key || btn_hit {
            *cmd = UiCmd::ToggleInventory;
        }

        let lay = bag::layout(
            screen_width(),
            screen_height(),
            s,
            g.player.items.len(),
        );
        let mut hud = std::mem::take(&mut self.bag);
        hud.input(g, &lay, cmd);
        bag::draw(self, &mut hud, g, &lay);
        if hud.sort_req {
            hud.sort_req = false;
            self.sort_req = true;
        }
        self.bag = hud;
    }

    // ------------------------------------------------------ 村庄设施面板

    /// `UiCmd::ToggleVillage` 的唯一效果：翻转村庄面板
    pub fn toggle_village(&mut self) {
        self.village.toggle();
    }

    /// 升级失败的 toast（`main::apply_cmd` 把引擎的失败码文本转发进来）
    pub fn village_toast(&mut self, msg: &str) {
        self.village.set_toast(msg);
    }

    /// 守村建塔的塔位提示（`main::apply_cmd` 把 `siege_build`/`siege_upgrade` 的结果
    /// 翻成一句话后转发进来）。文案来源只有一处：`ui::siege_build::flash_text`。
    pub fn siege_build_toast(&mut self, slot: usize, msg: &str) {
        self.build.set(slot, msg);
    }

    /// 弹一条 HUD toast（**不弹模态、不写日志**的一句"玩家该知道"）。
    ///
    /// 用途：后端的一次性事件 —— `BagDrop`（背包满丢旧件 / 读档截断）。
    /// 以前这些只有 `log()` 一行滚过去，玩家在打怪时根本不会看左下角。
    /// 同文案重复到达时只**刷新计时**（不叠三条一样的）。
    /// 最近一条 toast 文案（给 native 验收探针取证用；**不参与绘制**）。
    /// 探针要证明的是"按钮 → UiCmd → apply_cmd → 引擎 → 提示"整条链路真的走到了。
    pub fn toasts_last(&self) -> Option<&str> {
        self.toasts.last().map(|t| t.0.as_str())
    }

    pub fn toast(&mut self, msg: impl Into<String>) {
        let msg = msg.into();
        if msg.trim().is_empty() {
            return;
        }
        if let Some(t) = self.toasts.iter_mut().find(|t| t.0 == msg) {
            t.1 = TOAST_LIFE;
            return;
        }
        self.toasts.push((msg, TOAST_LIFE));
        if self.toasts.len() > TOAST_MAX {
            self.toasts.remove(0);
        }
    }

    /// 「本局结束」事件 → 死亡/超时卡片（`main::drain_events` 每帧转发一次）。
    /// `RunEnd` 的字段全 pub，UI 只做投影，判定（该不该弹）在 [`run::RunHud::note_run_end`]。
    pub fn note_run_end(&mut self, ev: &crate::game::RunEnd) {
        self.run.note_run_end(ev);
    }

    /// 「本局结束」卡片是否开着（Esc 优先级 / 单测用）
    pub fn run_end_open(&self) -> bool {
        self.run.end_open()
    }

    /// toast 队列（单测读它证明"取走即清 / 不叠重复"）
    #[cfg(test)]
    fn toast_texts(&self) -> Vec<String> {
        self.toasts.iter().map(|t| t.0.clone()).collect()
    }

    /// 单测用：直接推进 toast 寿命（不依赖 `get_frame_time`）。
    #[cfg(test)]
    fn toast_tick_for_test(&mut self, dt: f32) {
        for t in self.toasts.iter_mut() {
            t.1 -= dt;
        }
        self.toasts.retain(|t| t.1 > 0.0);
    }

    /// 「村庄」按钮：画在「背包」按钮正下方（右侧信息栏，避开摇杆/技能栏/攻击键）
    fn village_button_rect(&self) -> (f32, f32, f32, f32) {
        siege_hud::village_rect(self.s(), screen_width())
    }

    /// 一帧：按钮（画 + 命中）→ 面板输入（开合/升级/点外面关/关门键）→ 面板绘制。
    ///
    /// `mem::take` 绕开 "&mut self.village + &mut self" 的双借用（背包/结算面板同款手法）。
    fn village_update_and_draw(&mut self, g: &Game, cmd: &mut UiCmd) {
        let s = self.s();
        let (bx, by, bw, bh) = self.village_button_rect();
        let open = self.village.is_open();
        let (fill, edge, fg) = if open {
            (theme::gold_dark(), theme::gold(), theme::paper())
        } else {
            (theme::night(), theme::gold_dark(), theme::paper_dim())
        };
        widgets::pixel_frame(bx, by, bw, bh, fill, edge, 1.5 * s);
        let view = g.village_view();
        let upg: u32 = view.iter().map(|v| v.level as u32).sum();
        let label = format!("村庄 V · {}/{}", upg, view.len() as u32 * 3);
        let lw = self.text_w(&label, 9.0 * s.max(0.95));
        self.text(
            &label,
            bx + (bw - lw) * 0.5,
            by + bh - 7.0 * s.max(0.95),
            9.0 * s.max(0.95),
            fg,
        );

        // 键盘 V 开合；点按钮只在面板关着时算（开着这一下交给"点面板外关"，否则一按两翻）
        let key = is_key_pressed(KeyCode::V);
        let btn_hit = !open
            && run::click_point()
                .map(|p| p.x >= bx && p.x <= bx + bw && p.y >= by && p.y <= by + bh)
                .unwrap_or(false);
        if key || btn_hit {
            *cmd = UiCmd::ToggleVillage;
        }

        let lay = village_panel::layout(screen_width(), screen_height(), s);
        let mut hud = std::mem::take(&mut self.village);
        hud.tick(get_frame_time());
        hud.input(&lay, cmd);
        if hud.is_open() {
            village_panel::draw(self, &hud, &view, g, &lay);
        }
        self.village = hud;
    }

    /// 关卡选择面板：按钮/`L` 开合 + 8 行点击 + 绘制。
    ///
    /// 与村庄面板同款：`mem::take` 绕开双借用；点"可打的关"发 [`UiCmd::PickLevel`]，
    /// 点"锁着的关"**什么都不发**（`levels_panel::row_state` 判定，单测覆盖）。
    fn levels_update_and_draw(&mut self, g: &Game, cmd: &mut UiCmd) {
        let s = self.s();
        let sw = screen_width();
        let was_open = self.levels.is_open();
        let (bx, by, bw, bh) = levels_panel::levels_button_rect(s, sw);
        let open = self.levels.is_open();
        let ps = s.max(0.95);
        let (fill, edge, fg) = if open {
            (theme::gold_dark(), theme::gold(), theme::paper())
        } else {
            (theme::night(), theme::gold_dark(), theme::paper_dim())
        };
        widgets::pixel_frame(bx, by, bw, bh, fill, edge, 1.5 * s);
        let label = format!("关卡 L · {}", g.next_level());
        let lw = self.text_w(&label, 9.0 * ps);
        self.text(&label, bx + (bw - lw) * 0.5, by + bh - 7.0 * ps, 9.0 * ps, fg);

        let key = is_key_pressed(KeyCode::L);
        let btn_hit = !open
            && run::click_point()
                .map(|p| p.x >= bx && p.x <= bx + bw && p.y >= by && p.y <= by + bh)
                .unwrap_or(false);
        if key || btn_hit {
            *cmd = UiCmd::ToggleLevels;
        }

        let lay = levels_panel::layout(sw, screen_height(), s);
        let mut hud = std::mem::take(&mut self.levels);
        // **只有"上一帧就已经开着"才处理面板内的点击**：
        // 否则"点按钮开面板"的同一次点击会被面板当成"选中第一关"（一键开+开打，实测踩到）。
        if was_open {
            hud.input(&lay, &g.stars, cmd);
        }
        if hud.is_open() {
            levels_panel::draw(self, &hud, g, &lay);
        }
        self.levels = hud;
    }

    /// 技能换装面板：按钮/`K` 开合 + 12 行点击 + 绘制。
    ///
    /// 与关卡面板逐条同款（那里的三个坑这里都抄了补丁）：
    ///   · `mem::take` 绕开 "&mut self.skills_panel + &mut self" 的双借用
    ///   · `was_open` —— **只有"上一帧就已经开着"才处理面板内点击**，否则点按钮开面板的
    ///     同一次点击会被面板当成"点了第一行"（一键开+装/解锁，关卡面板实测踩过）
    ///   · 面板内 `CLICK_THROUGH_GUARD` 0.15s 再兜一道
    fn skills_update_and_draw(&mut self, g: &Game, cmd: &mut UiCmd) {
        let s = self.s();
        let sw = screen_width();
        let was_open = self.skills_panel.is_open();
        let (bx, by, bw, bh) = skill_panel::skills_button_rect(s, sw);
        let open = self.skills_panel.is_open();
        let ps = s.max(0.95);
        let (fill, edge, fg) = if open {
            (theme::gold_dark(), theme::gold(), theme::paper())
        } else {
            (theme::night(), theme::gold_dark(), theme::paper_dim())
        };
        widgets::pixel_frame(bx, by, bw, bh, fill, edge, 1.5 * s);
        let label = format!("技能 K · {}/{}", g.skills.unlocked_count(), crate::game::skills::SKILLS.len());
        let lw = self.text_w(&label, 9.0 * ps);
        self.text(&label, bx + (bw - lw) * 0.5, by + bh - 7.0 * ps, 9.0 * ps, fg);

        let key = is_key_pressed(KeyCode::K);
        let btn_hit = !open
            && run::click_point()
                .map(|p| p.x >= bx && p.x <= bx + bw && p.y >= by && p.y <= by + bh)
                .unwrap_or(false);
        if key || btn_hit {
            *cmd = UiCmd::ToggleSkills;
        }

        let lay = skill_panel::layout(sw, screen_height(), s);
        let mut hud = std::mem::take(&mut self.skills_panel);
        if was_open {
            hud.input(&lay, &g.skills, cmd);
        }
        if hud.is_open() {
            skill_panel::draw(self, &hud, g, &lay);
        }
        self.skills_panel = hud;
    }

    /// 魂晶商店面板：按钮/`O` 开合 + 4 行购买 + 绘制。
    ///
    /// 与技能面板逐条同款（那里的三个坑这里都抄了补丁）：
    ///   · `mem::take` 绕开 "&mut self.shop_panel + &mut self" 的双借用
    ///   · `was_open` —— **只有"上一帧就已经开着"才处理面板内点击**，否则点按钮开面板的
    ///     同一次点击会被面板当成"点了第一行"（一键开面板+直接花魂晶，关卡/技能面板都踩过）
    ///   · 面板内 `CLICK_THROUGH_GUARD` 0.15s 再兜一道
    ///   · 判定只读 `g.shop`（镜像）+ `g.player.shards`，**绝不写 `g.shop`**（唯一写入口是
    ///     `Game::buy_shop`，它内部才调 `sync_shop_bonus`）
    fn shop_update_and_draw(&mut self, g: &Game, cmd: &mut UiCmd) {
        let s = self.s();
        let sw = screen_width();
        let was_open = self.shop_panel.is_open();
        let (bx, by, bw, bh) = shop_panel::shop_button_rect(s, sw);
        let open = self.shop_panel.is_open();
        let ps = s.max(0.95);
        let (fill, edge, fg) = if open {
            (theme::gold_dark(), theme::gold(), theme::paper())
        } else {
            (theme::night(), theme::gold_dark(), theme::paper_dim())
        };
        widgets::pixel_frame(bx, by, bw, bh, fill, edge, 1.5 * s);
        // 按钮自带魂晶余额：不点面板也知道"现在买不买得起"
        let label = format!("商店 O · {}", g.player.shards);
        let lw = self.text_w(&label, 9.0 * ps);
        self.text(&label, bx + (bw - lw) * 0.5, by + bh - 7.0 * ps, 9.0 * ps, fg);

        let key = is_key_pressed(KeyCode::O);
        let btn_hit = !open
            && run::click_point()
                .map(|p| p.x >= bx && p.x <= bx + bw && p.y >= by && p.y <= by + bh)
                .unwrap_or(false);
        if key || btn_hit {
            *cmd = UiCmd::ToggleShop;
        }
        // `Tab` 在「强化 / 装备铺」两页之间切（页签按钮是触屏入口，这条是键盘入口）。
        // **只在面板开着时**吃这个键：否则 Tab 会在别处被当成"下一个控件"。
        if open && was_open && is_key_pressed(KeyCode::Tab) {
            // 三个页签循环（强化 → 装备铺 → 补给 → 强化）；循环规则只有 `next_tab` 一份
            *cmd = UiCmd::ShopTab(shop_panel::next_tab(self.shop_panel.tab()));
        }

        let lay = shop_panel::layout(sw, screen_height(), s);
        let mut hud = std::mem::take(&mut self.shop_panel);
        if was_open {
            // 玩家等级只给装备铺报价用（`shop::gear_row_state`），面板不写任何存档字段
            let lv8 = g.player.level.min(u8::MAX as u32) as u8;
            // 补给页要多两样：本关金币 + 局内位图（都是只读，面板不写任何存档字段）
            hud.input(&lay, g.player.shards, &g.shop, lv8, g.player.gold, &g.run_buffs, cmd);
        }
        if hud.is_open() {
            shop_panel::draw(self, &hud, g, &lay);
        }
        self.shop_panel = hud;
    }

    /// 角色属性面板（点左上角头像开/关）
    fn draw_stats_panel(&mut self, g: &Game) {
        if !self.stats_open {
            return;
        }
        let s = self.s();
        let (sw, sh) = (screen_width(), screen_height());
        draw_rectangle(0.0, 0.0, sw, sh, Color::new(0.03, 0.02, 0.05, 0.62));
        // 面板尺寸/字号设下限：手机短边缩放后不能缩成看不清
        let ps = s.max(0.95);
        let pw = (300.0 * ps).min(sw - 24.0);
        let ph = (446.0 * ps).min(sh - 26.0);
        let x = (sw - pw) * 0.5;
        let y = (sh - ph) * 0.5;
        widgets::pixel_frame(x, y, pw, ph, theme::night_solid(), theme::ink(), 2.0 * s);
        widgets::corner_marks(x, y, pw, ph, theme::gold(), 12.0 * ps);

        let p = &g.player;
        let title = format!("{} · Lv.{}", g.class_name(), p.level);
        let tw = self.text_w(&title, 14.0 * ps);
        self.text(&title, x + (pw - tw) * 0.5, y + 24.0 * ps, 14.0 * ps, theme::gold());
        draw_line(x + 12.0 * ps, y + 32.0 * ps, x + pw - 12.0 * ps, y + 32.0 * ps, 1.5 * ps, theme::gold_dark());

        let rows: [(&str, String); 8] = [
            // 上限读**真实上限**（含商店坚韧/灵泉与补给）—— 读基础 hp_max 时买了坚韧会显示「252 / 180」
            ("气血", format!("{:.0} / {:.0}", p.hp.max(0.0), p.hp_max_eff())),
            ("法力", format!("{:.0} / {:.0}", p.mp.max(0.0), p.mp_max_eff())),
            ("攻击", format!("{:.0}", p.atk_power())),
            ("武器", format!("+{}", p.weapon_lv)),
            ("护甲", format!("+{}", p.gear_lv)),
            ("金币", format!("{}", p.gold)),
            ("魂晶", format!("{}", p.shards)),
            ("击杀", format!("{}", g.kills)),
        ];
        let mut ry = y + 52.0 * ps;
        for (k, v) in rows.iter() {
            self.text(k, x + 20.0 * ps, ry, 11.0 * ps, theme::paper_dim());
            let vw = self.text_w(v, 11.0 * ps);
            self.text(v, x + pw - 20.0 * ps - vw, ry, 11.0 * ps, theme::paper());
            ry += 20.0 * ps;
        }
        // 装备三槽
        draw_line(x + 12.0 * ps, ry - 6.0 * ps, x + pw - 12.0 * ps, ry - 6.0 * ps, 1.0 * ps, theme::night_soft());
        let slots = [
            ("武器", p.eq_weapon.as_ref()),
            ("护甲", p.eq_armor.as_ref()),
            ("饰品", p.eq_trinket.as_ref()),
        ];
        let mut sy = ry + 10.0 * ps;
        for (label, item) in slots.iter() {
            self.text(label, x + 20.0 * ps, sy, 10.0 * ps, theme::paper_dim());
            match item {
                Some(it) => {
                    let t = format!("{} +{:.0}", it.name, it.power);
                    let tw2 = self.text_w(&t, 10.0 * ps);
                    self.text(&t, x + pw - 20.0 * ps - tw2, sy, 10.0 * ps, it.color());
                }
                None => {
                    let t = "—";
                    let tw2 = self.text_w(t, 10.0 * ps);
                    self.text(t, x + pw - 20.0 * ps - tw2, sy, 10.0 * ps, theme::paper_dim());
                }
            }
            sy += 15.0 * ps;
        }
        // 背包格数
        let bag = format!("背包 {}/20", p.items.len());
        self.text(&bag, x + 20.0 * ps, sy + 2.0 * ps, 9.0 * ps, theme::paper_dim());
        // 装备总加成
        let total = format!("装备加成 攻+{:.0} 生+{:.0}", p.gear_atk(), p.gear_hp());
        let tw3 = self.text_w(&total, 9.0 * ps);
        self.text(&total, x + pw - 20.0 * ps - tw3, sy + 2.0 * ps, 9.0 * ps, theme::mint());

        // 装备词条（装备区下方，按面板内宽折行，`/` 处优先断）
        let affix = g.gear_affix_text();
        let ax = x + 20.0 * ps;
        let aw = pw - 40.0 * ps;
        let asz = 9.0 * ps;
        let limit_y = y + ph - 24.0 * ps;
        let mut ay = sy + 18.0 * ps;
        self.text("词条", ax, ay, asz, theme::paper_dim());
        ay += asz + 3.0 * ps;
        if affix.trim().is_empty() {
            self.text("无", ax, ay, asz, theme::paper_dim());
        } else {
            for line in self.wrap_affix(&affix, asz, aw) {
                if ay > limit_y {
                    break;
                }
                self.text(&line, ax, ay, asz, theme::paper());
                ay += asz + 3.0 * ps;
            }
        }
        let by = ay.max(sy + 34.0 * ps);

        // 成就：左边进度，右边给**下一个还没拿到的**（名字 + 条件）
        // —— 原来右边只显示"最后解锁的那一个"，对还没拿到的玩家等于没信息。
        let all = crate::game::Achievement::all();
        let ach = format!("成就 {}/{}", g.achievements.len(), all.len());
        self.text(&ach, x + 20.0 * ps, by, 10.0 * ps, theme::gold());
        let next = crate::game::Achievement::next(&g.achievements);
        let right = match next {
            Some(a) => format!("下一个 {}：{}", a.title(), a.desc()),
            None => "全部达成".to_string(),
        };
        let right = run::fit_text(self, &right, 9.0 * ps, pw - 20.0 * ps - 90.0 * ps);
        let tw4 = self.text_w(&right, 9.0 * ps);
        self.text(&right, x + pw - 20.0 * ps - tw4, by, 9.0 * ps, theme::mint());

        // 任务
        let (qt, qd) = g.quest_text();
        self.text(&qt, x + 20.0 * ps, by + 16.0 * ps, 10.0 * ps, theme::gold());
        self.text(&qd, x + 20.0 * ps, by + 30.0 * ps, 9.0 * ps, theme::paper_dim());

        // 成就一览（2 列 × 6 行，小字）：拿到了 = 金色，没拿到 = 灰。
        // 面板下半截原来一直空着（2026-12-18 补的）；越到面板底就停，绝不顶出边框。
        {
            // 3 列（16 条 → 6 行）；2 列会变 8 行撞到面板底被 break 截断
            let cols_n = 3usize;
            let rows_n = all.len().div_ceil(cols_n);
            let col_w = (pw - 40.0 * ps) / cols_n as f32;
            let ly0 = by + 30.0 * ps + 16.0 * ps;
            let bottom = y + ph - 24.0 * ps;
            for (i, a) in all.iter().enumerate() {
                let col = i / rows_n.max(1);
                let row = i % rows_n.max(1);
                let lx = x + 20.0 * ps + col_w * col as f32;
                let ly = ly0 + 12.0 * ps * row as f32;
                if ly > bottom {
                    break;
                }
                let got = g.achievements.contains(a);
                let c = if got { theme::gold() } else { theme::paper_dim() };
                self.text(a.title(), lx, ly, 9.0 * ps, c);
            }
        }

        let tip = "点左上角头像关闭";
        let tw2 = self.text_w(tip, 9.0 * ps);
        self.text(tip, x + (pw - tw2) * 0.5, y + ph - 10.0 * ps, 9.0 * ps, theme::paper_dim());
    }

    /// 居中横幅（BOSS 出现 / 击杀结算）
    fn draw_banner(&mut self, g: &Game) {
        let Some((title, sub, life)) = &g.banner else { return };
        if *life <= 0.0 {
            return;
        }
        self.draw_banner_strip(title, sub, *life, run::banner_min_top(self.s()));
    }

    /// 横幅本体：`Game::banner` 与一局段完成横幅共用同一套几何/淡出（别新造第二套动画）
    ///
    /// `min_top`：顶边下限。横屏 896×414 时 0.24h-46s 会把横幅压到 y76~114，
    /// 正好盖住 y61~83 的一局进度条；调用方传 `run::banner_min_top(s)` 把横幅压到进度条下方。
    fn draw_banner_strip(&mut self, title: &str, sub: &str, life: f32, min_top: f32) {
        let s = self.s();
        let t = life.min(1.0);
        let a = if t > 0.4 { 1.0 } else { t / 0.4 };
        let w = screen_width();
        let cy_natural = screen_height() * 0.24;
        // 整条横幅（底 + 两条横线 + 两行字）整体下移的量
        let shift = (min_top - (cy_natural - 46.0 * s)).max(0.0);
        let cy = cy_natural + shift;
        // 两侧横线 + 渐变底
        draw_rectangle(0.0, cy - 46.0 * s, w, 76.0 * s, Color::new(0.06, 0.05, 0.09, 0.55 * a));
        draw_line(0.0, cy - 46.0 * s, w, cy - 46.0 * s, 2.0 * s, Color::new(0.90, 0.72, 0.13, 0.8 * a));
        draw_line(0.0, cy + 30.0 * s, w, cy + 30.0 * s, 2.0 * s, Color::new(0.90, 0.72, 0.13, 0.8 * a));
        // 窄屏兜底：字号按屏宽收，别把"第 1 关完成 · 获得 铁剑（攻+3）"顶出屏幕；
        // 同时取整数像素字号（414 宽竖屏 s=0.5 时 30*0.5=15 还行，副标题 6px 会糊成一片）
        let mut size = (30.0 * s).round().max(15.0);
        let max_w = w - 24.0 * s;
        let mut tw = self.text_w(title, size);
        while tw > max_w && size > 15.0 {
            size -= 1.0;
            tw = self.text_w(title, size);
        }
        let sub_sz = (12.0 * s).round().max(10.0);
        self.text(title, ((w - tw) * 0.5).round(), (cy - 8.0 * s).round(), size, Color::new(0.95, 0.82, 0.30, a));
        let sw2 = self.text_w(sub, sub_sz);
        self.text(sub, ((w - sw2) * 0.5).round(), (cy + 18.0 * s).round(), sub_sz, Color::new(0.90, 0.87, 0.78, a * 0.9));
    }

    fn draw_death(&mut self, g: &Game, cmd: &mut UiCmd) {
        if !g.player.dead {
            return;
        }
        let s = self.s();
        let w = screen_width();
        let h = screen_height();
        draw_rectangle(0.0, 0.0, w, h, Color::new(0.35, 0.03, 0.03, 0.42));
        let t = "你倒下了";
        let tw = self.text_w(t, 40.0 * s);
        self.text(t, (w - tw) * 0.5, h * 0.42, 40.0 * s, theme::blood());
        let sub = format!("{:.1}s 后复活", g.player.respawn_t.max(0.0));
        let sw2 = self.text_w(&sub, 14.0 * s);
        self.text(&sub, (w - sw2) * 0.5, h * 0.42 + 30.0 * s, 14.0 * s, theme::paper());
        // 点击立即复活
        if run::click_point().is_some() {
            *cmd = UiCmd::Respawn;
        }
    }

    /// 靠近 NPC 时的交互提示（触屏点一下也能对话）
    /// 靠近 NPC 的交互面板；返回 true 表示玩家点了面板（触屏交互入口）
    /// 对话条几何：`(x, y, w, h)`。
    ///
    /// 位置取两个约束里**更严**的那个，保证「不压摇杆 / 不压技能栏」：
    /// ① 与其它面板同口径的底边预留 `47.0 * ps.max(1.0)`（`shop_panel` / `bag` 同款）；
    /// ② 常驻摇杆的顶边（`draw_stick`：圆心距底 `112*s`、半径 `58*s`，再留 6px 间隙）——
    ///    414×896 竖屏（`s=0.6`）下 ② 更严：底边 = 896 − 102 − 6 ≈ 788，
    ///    离技能栏顶（849）还有 61px、离摇杆顶（794）还有 6px。
    ///
    /// 高度按 **2 行** 留（`46.0 * ps`：行高 `15*ps` × 2 + 上下留白）。
    fn talk_rect(&self) -> (f32, f32, f32, f32) {
        let s = self.s();
        let ps = s.max(0.85);
        let h = 46.0 * ps;
        let reserve = 47.0 * ps.max(1.0);
        let joystick_top = (112.0 + 58.0) * s + 6.0;
        let bottom = screen_height() - reserve.max(joystick_top);
        let w = screen_width() - 36.0 * s;
        (18.0 * s, bottom - h, w, h)
    }

    /// NPC 对话条（打字机）。文案/名字/音高全部来自 `dialogue`，这里**没有**任何一个字符串常量。
    fn draw_talk(&mut self, g: &Game) {
        let Some(t) = g.talk.as_ref() else { return };
        let s = self.s();
        let ps = s.max(0.85);
        let (x, y, w, h) = self.talk_rect();
        let pad = 10.0 * ps;
        let size = 12.0 * ps;
        let lead = 15.0 * ps;

        widgets::pixel_frame(x, y, w, h, theme::night(), theme::ink(), 2.0 * s);
        widgets::corner_marks(x, y, w, h, theme::gold(), 10.0 * s);

        // 【名字】不参与打字（整块立刻出现），只有台词逐字露出
        let head = format!("【{}】", t.name());
        let head_w = self.text_w(&head, size);
        let shown = format!("{}{}", head, t.visible_text());
        let lines = self.wrap_affix(&shown, size, w - pad * 2.0);
        // 2 行是上限；实际只有 1 行时**整块垂直居中**（否则下面空一片，看着像没画完）
        let n = lines.len().clamp(1, 2) as f32;
        let base = y + (h - lead * n) * 0.5 + size;
        if let Some(l0) = lines.first() {
            if l0.starts_with(&head) {
                self.text(&head, x + pad, base, size, theme::gold());
                self.text(&l0[head.len()..], x + pad + head_w, base, size, theme::paper());
            } else {
                self.text(l0, x + pad, base, size, theme::paper());
            }
        }
        if let Some(l1) = lines.get(1) {
            // 第 2 行超出部分直接截掉：条高只留 2 行，宁可少露也不糊成一团
            self.text(l1, x + pad, base + lead, size, theme::paper());
        }
        // 看完 → 右下角一个呼吸的 ▼（告诉玩家"再点一次"）。
        // **不用字形**：像素字体里没有 ▼/▽，画成文字会静默消失；这里用三个顶点现画。
        if t.done {
            let pulse = (get_time() as f32 * 3.0).sin() * 0.5 + 0.5;
            let c = Color::new(0.98, 0.82, 0.25, 0.30 + 0.60 * pulse);
            let r = 4.0 * ps;
            let (ax, ay) = (x + w - pad - r, y + h - 8.0 * ps);
            draw_triangle(
                vec2(ax - r, ay - r * 0.7),
                vec2(ax + r, ay - r * 0.7),
                vec2(ax, ay + r * 0.7),
                c,
            );
        }
    }

    fn npc_hint_rect(&self) -> (f32, f32, f32, f32) {
        let s = self.s();
        let w = 300.0 * s;
        // 54s → 68s：多出的一行是「村庄面板」入口提示（村长脚下就能看到怎么开面板，
        // 玩家不必先知道右上角有个按钮）。面板仍在中部，不碰摇杆/技能栏/攻击键。
        let h = 68.0 * s;
        ((screen_width() - w) * 0.5, screen_height() * 0.60, w, h)
    }

    fn draw_npc_hint(&mut self, g: &Game) -> bool {
        let Some((idx, dist)) = crate::game::npc::nearest(g) else { return false };
        if dist > 2.8 || g.player.dead {
            return false;
        }
        let s = self.s();
        let npc = &g.npcs[idx];
        // 说话中：这张卡片改成"对话操作提示"，否则玩家会以为按 F 直接买
        let talking = g.talk.is_some();
        let typing = g.talk.as_ref().map(|t| !t.done).unwrap_or(false);
        let (title, sub) = if talking {
            let sub = if typing {
                "F / 再点一次：跳过打字 · Esc 关掉"
            } else {
                "F / 再点一次：接着办事 · Esc 关掉"
            };
            (format!("{} · {}", npc.title(), npc.name()), sub.to_string())
        } else {
            match npc.kind {
                crate::game::NpcKind::Smith => (
                    format!("{} · 强化武器", npc.title()),
                    format!("{} 魂晶（你有 {}）→ 按 F", 8, g.player.shards),
                ),
                crate::game::NpcKind::Merchant => (
                    format!("{} · 补满状态", npc.title()),
                    format!("{} 金币（你有 {}）→ 按 F", 25, g.player.gold),
                ),
            }
        };
        let (x, y, w, h) = self.npc_hint_rect();
        widgets::pixel_frame(x, y, w, h, theme::night(), theme::ink(), 2.0 * s);
        widgets::corner_marks(x, y, w, h, theme::gold(), 10.0 * s);
        let tw = self.text_w(&title, 13.0 * s);
        self.text(&title, x + (w - tw) * 0.5, y + 22.0 * s, 13.0 * s, theme::gold());
        let sw2 = self.text_w(&sub, 10.0 * s);
        self.text(&sub, x + (w - sw2) * 0.5, y + 40.0 * s, 10.0 * s, theme::paper_dim());
        // 村庄入口提示：站在村里（近 NPC）就能看到"设施可以升"，不用先发现右上角按钮
        if !talking {
            let vtip = "V / 右下「村庄」：升级村庄设施";
            let vw = self.text_w(vtip, 9.0 * s);
            self.text(&vtip, x + (w - vw) * 0.5, y + 55.0 * s, 9.0 * s, theme::mint());
        }
        self.text("点击此面板 / 按 F", x + 10.0 * s, y + h - 6.0 * s, 8.0 * s, theme::paper_dim());

        // 面板可点击（手机没有 F 键）
        let tapped: Option<(f32, f32)> = run::click_point().map(|p| (p.x, p.y));
        if let Some((mx, my)) = tapped {
            if mx >= x && mx <= x + w && my >= y && my <= y + h {
                return true;
            }
        }
        false
    }

    fn draw_debug(&mut self, g: &Game) {
        let s = self.s();
        let (chunks, tris) = g.world.stats();
        let lines = [
            format!("FPS {:.0}", get_fps()),
            format!("chunk {} / tri {}", chunks, tris),
            format!("mob {} / drop {}", g.monsters.len(), g.drops.len()),
            format!("particle {}", g.particles.len()),
            format!("day {:.2}", g.day),
            format!("pos {:.1},{:.1},{:.1}", g.player.pos.x, g.player.pos.y, g.player.pos.z),
        ];
        let mut y = 140.0 * s;
        for l in lines.iter() {
            self.text(l, 20.0 * s, y, 10.0 * s, theme::mint());
            y += 13.0 * s;
        }
    }
}

#[cfg(test)]
mod bigmap_geometry_tests {
    use super::*;

    /// 地图矩形：居中、不出界、正方形（竖屏/横屏都成立）
    #[test]
    fn bigmap_rect_is_centered_and_inside_screen() {
        for (sw, sh, s) in [(414.0f32, 896.0f32, 0.6f32), (896.0, 414.0, 0.6), (1440.0, 3200.0, 2.0)] {
            let (mx, my, w, h) = Ui::bigmap_rect(sw, sh, s);
            assert!((w - h).abs() < 1e-3, "必须是正方形");
            assert!(mx >= 0.0 && my >= 0.0, "左上不能出界");
            assert!(mx + w <= sw + 1e-3 && my + h <= sh + 1e-3, "右下不能出界");
            assert!((mx - (sw - w) * 0.5).abs() < 1e-3, "必须水平居中");
            assert!((my - (sh - h) * 0.5).abs() < 1e-3, "必须垂直居中");
        }
    }

    /// 关闭按钮：在地图内、离边不远、**边长不小于 30px**（手机要能点到）
    #[test]
    fn bigmap_close_button_is_big_enough_and_inside() {
        for (sw, sh, s) in [(414.0f32, 896.0f32, 0.6f32), (896.0, 414.0, 0.6)] {
            let map = Ui::bigmap_rect(sw, sh, s);
            let (bx, by, bw, bh) = Ui::bigmap_close_rect(map, s);
            let (mx, my, mw, mh) = map;
            assert!(bw >= 30.0 && bh >= 30.0, "按钮太小（{bw}×{bh}），手机上点不到");
            assert!(bx >= mx && by >= my, "按钮越出地图左上");
            assert!(bx + bw <= mx + mw && by + bh <= my + mh, "按钮越出地图右下");
        }
    }

    /// 世界格 → 地图：玩家在正中；±cells/2 落在边缘（这是"离我多远"可读的前提）
    #[test]
    fn world_to_bigmap_keeps_player_centered() {
        let map = (100.0f32, 50.0f32, 400.0f32, 400.0f32);
        let cells = 240.0f32;
        let player = (10.0f32, -20.0f32);
        let c = Ui::world_to_bigmap(map, cells, player, player.0, player.1);
        assert!((c.x - 300.0).abs() < 1e-3 && (c.y - 250.0).abs() < 1e-3, "玩家必须在地图正中");
        let right = Ui::world_to_bigmap(map, cells, player, player.0 + cells * 0.5, player.1);
        assert!((right.x - (100.0 + 400.0)).abs() < 1e-3, "+半视野应正好落到右边缘");
        let up = Ui::world_to_bigmap(map, cells, player, player.0, player.1 - cells * 0.5);
        assert!((up.y - 50.0).abs() < 1e-3, "-半视野应正好落到上边缘");
    }

    /// 地形配色：六档**两两不同**，且"石头/洞"和"草地"的色差足以用肉眼区分
    /// （用户原话"一大团马赛克根本不知道哪是哪"，根因就是这两档几乎同色）
    #[test]
    fn terrain_palette_is_distinguishable() {
        let cols: Vec<[f32; 4]> = (0..6u8)
            .map(|l| {
                let c = theme::terrain_color(l);
                [c.r, c.g, c.b, c.a]
            })
            .collect();
        for i in 0..cols.len() {
            for j in (i + 1)..cols.len() {
                let d: f32 = (0..3).map(|k| (cols[i][k] - cols[j][k]).abs()).sum();
                assert!(d > 0.06, "第 {i} 档与第 {j} 档色差只有 {d:.3}，地图上分不开");
            }
        }
        // 每一档都有名字（图例直接读它）
        for l in 0..6u8 {
            assert!(!theme::terrain_name(l).is_empty());
        }
    }
}

#[cfg(test)]
mod auto_lobby_rule_tests {
    use super::should_auto_lobby;

    /// 打完一局回大厅：只认 1..=4 → 0；**通关（5）不触发**（要先看结算面板）
    #[test]
    fn auto_lobby_rule() {
        assert!(should_auto_lobby(2, 0, false), "在打 → Idle 应回大厅");
        assert!(!should_auto_lobby(4, 5, false), "通关(5)不自动回大厅（先看结算面板）");
        assert!(!should_auto_lobby(2, 1, false), "还在打不回大厅");
        assert!(!should_auto_lobby(2, 0, true), "守村时不许盖住守村画面");
        assert!(!should_auto_lobby(0, 0, false), "本来就不在打");
    }
}
