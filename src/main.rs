// 小雨世界 / xsj —— 俯视角 2D 像素 ARPG（Rust + macroquad → wasm）
// 装配层：2D 相机跟随、输入桥接（键盘 + DOM 触控层）、UI 指令。

pub mod art;
pub mod game;
pub mod gfx;
pub mod input;
pub mod render2d;
pub mod save;
pub mod ui;
pub mod world;

/// 探针开关门禁：`XSJ_*` 调试开关只许存在 native（只含测试，不改运行时行为）
#[cfg(all(test, not(target_arch = "wasm32")))]
mod probe_gate;

use macroquad::prelude::*;

use art::TILE;
use game::Game;
use gfx::{Gfx, Quality};
use render2d::{Art, Cam2D, ZOOM};
use ui::{Ui, UiCmd};

// ---------------------------------------------------------------- 屏幕刷新率桥
//
// 目标帧率必须按屏幕刷新率推：120Hz 屏要 110，60Hz 屏要 58。
// 刷新率由网页在**加载 wasm 之前**用 requestAnimationFrame 采 20 帧取中位间隔估出来，
// 存 `window.__xsjHzX10`（Hz×10 整数，避免 f32 跨语言约定）；Rust 启动时读一次。
// 另有一条反方向的 `xsj_push_hz`：Rust 把最终采用的 Hz 推回网页，?diag=1 面板显示 `hz=`。
#[cfg(target_arch = "wasm32")]
#[link(wasm_import_module = "env")]
extern "C" {
    /// 网页探测到的刷新率 ×10（0 = 探测失败）
    fn xsj_hz_x10() -> u32;
    /// Rust → JS：把最终采用的刷新率推回去（诊断面板）
    fn xsj_push_hz(hz_x10: u32);
    /// GPU 分段计时（JS 侧 `xsj_gpu_timer`，EXT_disjoint_timer_query_webgl2）
    /// id: 0=scene 1=light 2=comp 3=hud；phase: 0=begin 1=end 2=read
    /// 返回毫秒；扩展/上下文不可用时 JS 返回 -1（**永不 throw**，不会打崩游戏）
    fn xsj_gpu_timer(id: u32, phase: u32) -> f32;
    /// 诊断标志位：bit0=?diag=1 bit1=?gpu=1 bit2=?scale=1（异常返回 0，JS 侧 try/catch 兜底）
    fn xsj_diag_flags() -> u32;
    /// URL 参数读取：id 0=comp(×1000) 1=fx 2=lvl；**缺席返回 -1**（读不到=用默认，永不 throw）
    fn xsj_url_num(id: u32) -> i32;
    /// 采样到的最小 rAF 间隔（毫秒×10，0 = 还没测到）—— **Hz 的唯一权威量**
    fn xsj_hz_min_ms() -> u32;
    /// Hz 来源：0=init 1=browser 2=app（浏览器标签页 rAF 常被锁 60，装的 App 才 120）
    fn xsj_hz_src() -> u32;
    /// 分段计时推面板：CPU scene/light/comp/blit/hud/rest + GPU g_scene/g_light/g_comp/g_hud（全是 ms×10）
    #[allow(clippy::too_many_arguments)]
    fn xsj_push_gpu(a: i32, b: i32, c: i32, d: i32, e: i32, f: i32, g: i32, h: i32, i: i32, j: i32);
    /// 分辨率档/RT 池打点（一次 12 个 i32，面板按固定列名显示）
    #[allow(clippy::too_many_arguments)]
    fn xsj_push_dyn(
        idx: i32,
        lvl: i32,
        k: i32,
        scale: i32,
        rt_px: i32,
        fx: i32,
        hz: i32,
        target: i32,
        alloc: i32,
        total: i32,
        light_px: i32,
        pool: i32,
        comp: i32,
        hz_min: i32,
        dpi100: i32,
        rt_w: i32,
        rt_h: i32,
        frozen: i32,
        budget_k: i32,
    );
}

/// 读取网页探测到的屏幕刷新率（Hz）。探测失败/非法 → None（调用方回落 60）
/// GPU 分段计时：0=begin 1=end 2=read（毫秒；-1 = 不可用）
/// 真机上走 WebGL 的 EXT_disjoint_timer_query_webgl2；native（llvmpipe/Xvfb）没有这条桥，
/// 一律返回 -1 → 探针打印 `gpu_timer=unavailable`，CPU 四段照常输出。
fn gpu_timer(id: u32, phase: u32) -> f32 {
    #[cfg(target_arch = "wasm32")]
    unsafe {
        xsj_gpu_timer(id, phase)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = (id, phase);
        -1.0
    }
}

/// 诊断标志位（wasm 有桥；native 用环境变量，见 `App::refresh_diag_flags`）
fn diag_flags() -> u32 {
    #[cfg(target_arch = "wasm32")]
    unsafe {
        xsj_diag_flags()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        0
    }
}

/// 面板推送：分辨率档/ RT 池（`?diag=1` 或 `?scale=1` 时每秒一次）
#[allow(clippy::too_many_arguments)]
fn push_dyn_bridge(
    idx: i32,
    lvl: i32,
    k: i32,
    scale: i32,
    rt_px: i32,
    fx: i32,
    hz: i32,
    target: i32,
    alloc: i32,
    total: i32,
    light_px: i32,
    pool: i32,
    comp: i32,
    hz_min: i32,
    dpi100: i32,
    rt_w: i32,
    rt_h: i32,
    frozen: i32,
    budget_k: i32,
) {
    #[cfg(target_arch = "wasm32")]
    unsafe {
        xsj_push_dyn(
            idx, lvl, k, scale, rt_px, fx, hz, target, alloc, total, light_px, pool, comp,
            hz_min, dpi100, rt_w, rt_h, frozen, budget_k,
        );
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = (
            idx, lvl, k, scale, rt_px, fx, hz, target, alloc, total, light_px, pool, comp,
            hz_min, dpi100, rt_w, rt_h, frozen, budget_k,
        );
    }
}

/// URL 数值参数（wasm 走桥；native 返回 -1 = 未设置）
fn url_num(id: u32) -> i32 {
    #[cfg(target_arch = "wasm32")]
    unsafe {
        xsj_url_num(id)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = id;
        -1
    }
}

/// 采样到的最小 rAF 间隔（毫秒；0 = 没测到）。
/// native 下可用 `XSJ_HZ_MIN_MS=6.9` 伪造（验收"144Hz/60Hz 两档"走同一条真代码路径）。
fn hz_min_ms() -> f32 {
    #[cfg(not(target_arch = "wasm32"))]
    if let Ok(v) = std::env::var("XSJ_HZ_MIN_MS") {
        if let Ok(f) = v.parse::<f32>() {
            if f >= 0.0 {
                return f;
            }
        }
    }
    #[cfg(target_arch = "wasm32")]
    unsafe {
        xsj_hz_min_ms() as f32 / 10.0
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        0.0
    }
}

/// Hz 来源（0=init 1=browser 2=app）：浏览器标签页的 rAF 常被锁 60，装的 App 才跑 120
fn hz_src() -> &'static str {
    #[cfg(target_arch = "wasm32")]
    let v = unsafe { xsj_hz_src() };
    #[cfg(not(target_arch = "wasm32"))]
    let v = if std::env::var("XSJ_HZ_MIN_MS").is_ok() { 1 } else { 0 };
    match v {
        1 => "max5s",
        _ => "init",
    }
}

/// 分段计时推面板（CPU 六段 + GPU 四段，全部 ms×10）
#[allow(clippy::too_many_arguments)]
fn push_gpu_bridge(
    sc: f32,
    li: f32,
    co: f32,
    bl: f32,
    hu: f32,
    re: f32,
    gs: f32,
    gl: f32,
    gc: f32,
    gh: f32,
) {
    let x = |v: f32| (v * 10.0) as i32;
    #[cfg(target_arch = "wasm32")]
    unsafe {
        xsj_push_gpu(x(sc), x(li), x(co), x(bl), x(hu), x(re), x(gs), x(gl), x(gc), x(gh));
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = (x(sc), x(li), x(co), x(bl), x(hu), x(re), x(gs), x(gl), x(gc), x(gh));
    }
}

fn read_screen_hz() -> Option<f32> {
    #[cfg(target_arch = "wasm32")]
    unsafe {
        let v = xsj_hz_x10();
        if v >= 200 && v <= 4000 {
            Some(v as f32 / 10.0)
        } else {
            None
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        None
    }
}

/// 把最终采用的刷新率推回网页（?diag=1 面板显示 hz=）
fn push_screen_hz(hz: f32) {
    #[cfg(target_arch = "wasm32")]
    unsafe {
        xsj_push_hz((hz.clamp(0.0, 400.0) * 10.0) as u32);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = hz;
    }
}

pub struct App {
    game: Game,
    ui: Ui,
    art: Art,
    cam: Cam2D,
    started: bool,
    title_t: f32,
    sky: Color,
    target_sky: Color,
    save_t: f32,
    touch_seen: bool,
    talk_visible: bool,
    dev_tier: u32,
    fps_smooth: f32,
    /// 验收探针：XSJ_FAKE_FPS 注入一个恒定帧率（只读，不改任何逻辑分支，只喂给自适应状态机）
    fake_fps: Option<f32>,
    /// 验收探针：XSJ_FAKE_HZ 注入屏幕刷新率（真机才有 120Hz，xvfb 上只能靠它验状态机）
    fake_hz: Option<f32>,
    /// 向网页推送帧率的节流计时
    fps_push_t: f32,
    /// 已推给网页的画质档（变化时才过 wasm 边界）
    q_push: u32,
    q_timer: f32,
    low_q: bool,
    stats_prev: bool,
    map_prev: bool,
    t: f32,
    /// GPU 光照/后处理管线
    gfx: Gfx,
    /// 每帧采集的动态光源
    lights: game::lights::Lights,
    /// 上一帧光源数（诊断）
    dbg_lights: u32,
    /// 上一帧水面格数（诊断）
    dbg_water: u32,
    /// 上一帧水面高光条数（诊断）
    dbg_water_stripes: u32,
    /// `XSJ_GPU_PROBE=1`：分段计时（scene / light / comp / hud，毫秒，滑动均值）
    gpu_probe: bool,
    gp_scene: f32,
    gp_light: f32,
    gp_comp: f32,
    gp_blit: f32,
    gp_hud: f32,
    /// 分段计时的采样帧数（均值用）
    gp_n: u32,
    /// 诊断标志位（bit0=?diag=1 bit1=?gpu=1 bit2=?scale=1）。启动读一次，之后每秒重读
    /// （面板可以在运行时开关，`?gpu=1` 也可能在热重载后变）—— 浏览器没有环境变量，
    /// 所以 wasm 侧的探针开关全靠这条桥。
    diag_flags: u32,
    /// 面板推送节流（每秒一次）
    diag_t: f32,
    // ---- 战斗手感：命中顿帧（hitstop）----
    /// 剩余顿帧时长（秒）。>0 时游戏时间按 `HITSTOP_SLOW` 慢放，**渲染帧率不受影响**
    /// （只改喂给 `game.update` 的 dt，不改 requestAnimationFrame / 绘制）。
    hitstop_t: f32,
    /// 当前 1 秒窗口内已消耗的顿帧毫秒（硬上限 `HITSTOP_BUDGET_MS`，防抽帧）
    hitstop_used_ms: f32,
    /// 窗口计时（满 1s 清零预算）
    hitstop_win: f32,
    /// 上一帧各怪的 hp（按 monster.id），用来在 main 侧**只读**地识别"这一帧打中了谁"
    prev_hp: Vec<(u32, f32)>,
    /// 最近一秒的命中计数（探针）
    hit_count: u32,
    /// `XSJ_NO_HITSTOP=1` 完全禁用（确定性测试/对比用）
    no_hitstop: bool,
    /// 屏抖分级系数（1.0 = 原强度；普通命中明显更轻）
    shake_scale: f32,
    /// `XSJ_HITSTOP_TEST=1` 的合成命中节拍（无真实战斗时的运行时取证）
    hit_synth_t: f32,
    /// 复用缓冲：game::lights::Light → gfx::LightSrc（避免每帧分配）
    light_buf: Vec<gfx::LightSrc>,
    /// 天气（渲染在 gfx 合成趟，环境光衰减在 draw 里生效）
    wx: gfx::Weather,
    /// 天气目标强度 + 下次切换计时
    wx_target: Vec3,
    wx_timer: f32,
    /// 天气状态机用的轻量 RNG（xorshift，避免引入依赖）
    wx_rng: u64,
}

thread_local! {
    /// XSJ_NO_FX=1 关闭云影/水面高光/粒子（用于抖动归因：剥离动画分量后复测指标）
    /// native only：wasm 上 `env::var` 恒 `Err` → 恒 false（与加 cfg 前的实际取值一致）
    #[cfg(not(target_arch = "wasm32"))]
    static NO_FX: bool = std::env::var("XSJ_NO_FX").is_ok();
    #[cfg(target_arch = "wasm32")]
    static NO_FX: bool = false;

    /// XSJ_WATER_K="波纹,高光,泡沫" 覆盖水面强度（排查/调参用）
    #[cfg(not(target_arch = "wasm32"))]
    static WATER_K: [f32; 3] = {
        let mut k = [0.28f32, 0.62, 0.36];
        if let Ok(v) = std::env::var("XSJ_WATER_K") {
            let p: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
            for i in 0..3.min(p.len()) {
                k[i] = p[i];
            }
        }
        k
    };
    /// wasm 上 `env::var` 恒 `Err` → 用默认系数（与加 cfg 前的实际取值一致）
    #[cfg(target_arch = "wasm32")]
    static WATER_K: [f32; 3] = [0.28, 0.62, 0.36];

    #[cfg(not(target_arch = "wasm32"))]
    static NO_WATER: bool = std::env::var("XSJ_NO_WATER").is_ok();
    #[cfg(target_arch = "wasm32")]
    static NO_WATER: bool = false;

    /// 回退开关：XSJ_NO_SHAKE=1 关屏抖（受击手感抖动只作用于绘制层）
    #[cfg(not(target_arch = "wasm32"))]
    static NO_SHAKE: bool = std::env::var("XSJ_NO_SHAKE").is_ok();
    #[cfg(target_arch = "wasm32")]
    static NO_SHAKE: bool = false;

    /// 压测仪器：XSJ_FIXED_DT=0.0166667 用固定步长跑（截图逐像素 A/B 需要确定性模拟时间）
    #[cfg(not(target_arch = "wasm32"))]
    static FIXED_DT: Option<f32> = std::env::var("XSJ_FIXED_DT")
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
        .filter(|v| *v > 0.0);
    #[cfg(target_arch = "wasm32")]
    static FIXED_DT: Option<f32> = None;

    /// 压测仪器：XSJ_NO_ADAPT=1 冻结运行时自适应降档（否则测量中途降档会污染 A/B 数据）
    #[cfg(not(target_arch = "wasm32"))]
    static NO_ADAPT: bool = std::env::var("XSJ_NO_ADAPT").is_ok();
    #[cfg(target_arch = "wasm32")]
    static NO_ADAPT: bool = false;

    /// 测速开关：XSJ_NO_CLOUDS=1 跳过云影趟（地表装饰在 art.draw_world 内部，不可单独跳）
    #[cfg(not(target_arch = "wasm32"))]
    static NO_CLOUDS: bool = std::env::var("XSJ_NO_CLOUDS").is_ok();
    #[cfg(target_arch = "wasm32")]
    static NO_CLOUDS: bool = false;
}

/// 屏抖振幅（世界像素）：shake_k=1 时的最大偏移
const SHAKE_AMP_PX: f32 = 7.0;
/// 命中顿帧：普通命中 40ms / 暴击与大伤害 60ms；每秒累计上限 80ms（防抽帧）。
/// 只缩放喂给 `game.update` 的 dt —— 渲染帧率完全不受影响。
const HITSTOP_MS_NORMAL: f32 = 40.0;
const HITSTOP_MS_BIG: f32 = 60.0;
const HITSTOP_BUDGET_MS: f32 = 80.0;
/// 顿帧期间游戏时间流速（0.12 = 慢放 8 倍，仍保留一点连续性，不会"卡住"）
const HITSTOP_SLOW: f32 = 0.12;

/// 相机死区半径（占屏幕**高**的比例，再除以 zoom 折算成世界像素 ——
/// `dead = CAM_DEAD_SCREEN * screen_height() / cam.zoom`）。
///
/// 为什么按屏幕空间定义：竖屏 18 格 / 横屏 24 格，同一个"世界像素"在两种屏上占的
/// 视觉份额完全不同；写死世界像素会让手机和桌面手感分裂。这里钉住的是"屏幕上多少比例
/// 的画面允许玩家自己晃"。
///
/// 为什么是矩形而不是圆：割草游戏以横向（左右拉怪）为主，横纵分开判 → 横向小幅位移
/// 不推相机、纵向的上下坡小抖动也不推，比圆死区更贴手（圆会在对角方向提前触发）。
///
/// 0.06 ≈ 竖屏 896px / zoom≈2 时约 27 世界像素（不到 1 格）：玩家在角色附近微调站位
/// 时画面**一动不动**，越过这条线相机才跟上。
const CAM_DEAD_SCREEN: f32 = 0.06;

/// 相机跟随速率（1/s）：`k = 1 - exp(-CAM_FOLLOW_RATE * dt)`，时间常数 ≈ 1/5.25 ≈ 190ms。
///
/// 调的边界（两个方向都验证过手感）：
///   * 再紧（旧值 9.0 ≈ 111ms）→ 相机等于**锁死**在玩家身上：任何一点位移都 1:1 灌进相机，
///     走路时整幅画面跟着角色抖/顿，这就是用户报的"移动抖动"。
///   * 再松（< 4.0，> 250ms）→ **跟不上走路**：玩家早就跑出死区，相机还在后面拖，
///     转身/冲刺时角色贴边甚至出画。
/// 5.25 配 0.06 屏高的死区：静止绝对不抖，走起来有轻微"跟拍"的缓冲感。
const CAM_FOLLOW_RATE: f32 = 5.25;

// ---------------------------------------------------------------- UiCmd 分发

/// `UiCmd` 语义化之后"要做的那一件事"。
///
/// 这层存在的唯一目的：把 **枚举 → 动作** 变成**纯函数**（`ui_cmd_action`），
/// 这样单测可以在没有 `App`（需要 GPU/窗口）的情况下遍历全部变体验证"有接收方"。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CmdAction {
    /// `UiCmd::None`：这一帧没有点任何东西，什么都不做（**唯一合法的空动作**）
    Nothing,
    Attack,
    Talk,
    Skill(u8),
    /// 开/关背包面板（`Ui::toggle_bag`）
    ToggleInventory,
    /// 背包第 idx 件 → 穿上（与槽位交换，旧的回背包）
    EquipBag(u8),
    /// 卸下槽位（0=武器 1=护甲 2=饰品）回背包
    UnequipSlot(u8),
    Respawn,
    StartRun,
    /// 开/关村庄设施面板（`Ui::toggle_village`）
    ToggleVillage,
    /// 村庄面板：升第 idx 个设施（0..3）→ `Game::upgrade_facility`
    UpgradeFacility(u8),
    /// 开/关守村模式 → `ui::siege_hud::toggle_siege`（`Game::start_siege` / `end_siege`）
    ToggleSiege,
    /// 开/关关卡选择面板（纯 UI 状态）
    ToggleLevels,
    /// 选关开打：`Game::set_level(n)` + `Game::start_run()`
    PickLevel(u8),
    /// 守村：建/升第 idx 个塔位（0..3）→ `Game::siege_build`
    SiegeBuild(u8),
    /// 开/关技能换装面板（纯 UI 状态）
    ToggleSkills,
    /// 技能面板：把 id 装到它所属的槽 → `Game::skills.equip`
    EquipSkill(u8),
    /// 技能面板：解锁 id → `Game::skills.unlock_if`（失败码翻人话 toast）
    UnlockSkill(u8),
    /// 开/关魂晶商店面板（纯 UI 状态）
    ToggleShop,
    /// 商店面板：买第 id 条强化的下一级 → `Game::buy_shop(id)`（唯一入口）
    /// 失败码翻人话挂 toast（`ui::shop_panel` 那边只负责集合与显示，翻译在 `shop::reason_text`）
    ShopBuy(u8),
    /// 商店面板页签：0 强化 / 1 装备铺 → `Ui::shop_panel.set_tab`（纯 UI 状态）
    ShopTab(u8),
    /// 装备铺：买第 slot 个装备位的一件 → `Game::buy_gear(slot)`
    ShopBuyGear(u8),
    /// 商店「补给」页签：买第 id 条本局增益 → `Game::buy_buff(id)`
    ShopBuyBuff(u8),
}

/// **穷尽映射**：`UiCmd` → `CmdAction`。
///
/// ⚠️ 这里**不许出现 `_ =>`**。它是"点了没反应"的唯一防线：
/// 新增 `UiCmd` 变体而忘了接接收方 → 这个函数编译失败（而不是静默落进 `_ => {}`）。
fn ui_cmd_action(cmd: UiCmd) -> CmdAction {
    match cmd {
        UiCmd::None => CmdAction::Nothing,
        UiCmd::Attack => CmdAction::Attack,
        UiCmd::Talk => CmdAction::Talk,
        // 槽位 0 = 普攻（沿用旧行为：主手/普攻按钮走 Skill(0)）
        UiCmd::Skill(0) => CmdAction::Attack,
        UiCmd::Skill(slot) => CmdAction::Skill(slot),
        // 背包面板：`Ui::toggle_bag` 开合；穿/脱各自一条动作，副作用只在 `apply_cmd` 里发生
        UiCmd::ToggleInventory => CmdAction::ToggleInventory,
        UiCmd::EquipBag(idx) => CmdAction::EquipBag(idx),
        UiCmd::UnequipSlot(slot) => CmdAction::UnequipSlot(slot),
        UiCmd::Respawn => CmdAction::Respawn,
        // ① 结算面板「再来一局」/ 进度条位置那行「点这里再来一局」→ 真开局。
        //    之前这里没有这个分支，`UiCmd::StartRun` 直接落进 `_ => {}`：
        //    点按钮只关面板不开局（进度条永远回不来）。
        //    面板本身由 `RunHud` 在收到这条指令时关闭（`input()` 里 `self.open = false`），
        //    下一帧 `observe()` 看到 run_t 回退 / phase 5→1 会再 `reset_run()` 兜底。
        UiCmd::StartRun => CmdAction::StartRun,
        // ② 村庄设施面板：开合只是翻转 UI 状态；升级走引擎（判定/扣资源/失败码全在 game 里）
        UiCmd::ToggleVillage => CmdAction::ToggleVillage,
        UiCmd::UpgradeFacility(k) => CmdAction::UpgradeFacility(k),
        // ③ 守村模式：开合的唯一入口（HUD 按钮 / G 键都落到这一条）。
        //    副作用在 `apply_cmd`：进之前先收掉跑着的一局（两边互斥），退出清塔/波次。
        UiCmd::ToggleSiege => CmdAction::ToggleSiege,
        UiCmd::ToggleLevels => CmdAction::ToggleLevels,
        UiCmd::PickLevel(n) => CmdAction::PickLevel(n),
        UiCmd::SiegeBuild(k) => CmdAction::SiegeBuild(k),
        // ④ 技能换装面板：开合只是翻转 UI 状态；装/解锁走引擎数据层
        //    （`game::skills` 是唯一判定的地方，UI 只发 id）
        UiCmd::ToggleSkills => CmdAction::ToggleSkills,
        UiCmd::EquipSkill(id) => CmdAction::EquipSkill(id),
        UiCmd::UnlockSkill(id) => CmdAction::UnlockSkill(id),
        // ⑤ 魂晶商店面板：开合只是翻转 UI 状态；购买走引擎（`shop::buy` 是唯一扣费处，
        //    `Game::buy_shop` 内部再 `sync_shop_bonus` —— UI **绝不**直接写 `g.shop`）
        UiCmd::ToggleShop => CmdAction::ToggleShop,
        UiCmd::ShopBuy(id) => CmdAction::ShopBuy(id),
        // ⑥ 商店页签 + 装备铺（E4）：页签是纯 UI 状态；买装备走 `Game::buy_gear`，
        //    里面的扣费/造件/入包全是现成路径（`shop::buy_gear` + `combat::roll_gear_item`
        //    + `Game::acquire_item`），这里不重新实现任何一条
        UiCmd::ShopTab(t) => CmdAction::ShopTab(t),
        UiCmd::ShopBuyGear(slot) => CmdAction::ShopBuyGear(slot),
        // ⑦ 商店「补给」页签（E5）：买本局增益，钱是本关金币
        UiCmd::ShopBuyBuff(id) => CmdAction::ShopBuyBuff(id),
    }
}

/// 动作的接收方（"谁真的处理它"）。同样是**穷尽 match、无 `_`**。
///
/// 返回 `"TODO…"` 表示**当前没有接收方**——这类动作必须逐条登记在单测的
/// `UNWIRED_UI_CMDS` 里；新增/减少都会让 `every_ui_cmd_has_a_handler` 变红。
#[cfg(test)]
fn cmd_receiver(action: CmdAction) -> &'static str {
    match action {
        CmdAction::Nothing => "noop",
        CmdAction::Attack => "Game::request_attack",
        CmdAction::Talk => "Game::npc_interact",
        CmdAction::Skill(_) => "Game::request_skill",
        CmdAction::ToggleInventory => "Ui::toggle_bag",
        CmdAction::EquipBag(_) => "Game::equip_from_bag",
        CmdAction::UnequipSlot(_) => "Game::unequip",
        CmdAction::Respawn => "Game::respawn",
        CmdAction::StartRun => "Game::start_run",
        CmdAction::ToggleVillage => "Ui::toggle_village",
        CmdAction::UpgradeFacility(_) => "Game::upgrade_facility",
        CmdAction::ToggleSiege => "Game::start_siege/end_siege",
        CmdAction::ToggleLevels => "Ui::levels.toggle",
        CmdAction::PickLevel(_) => "Game::set_level + Game::start_run",
        CmdAction::SiegeBuild(_) => "Game::siege_build/siege_upgrade",
        CmdAction::ToggleSkills => "Ui::skills_panel.toggle",
        CmdAction::EquipSkill(_) => "Game::skills.equip",
        CmdAction::UnlockSkill(_) => "Game::skills.unlock_if",
        CmdAction::ToggleShop => "Ui::shop_panel.toggle",
        CmdAction::ShopBuy(_) => "Game::buy_shop",
        CmdAction::ShopTab(_) => "Ui::shop_panel.set_tab",
        CmdAction::ShopBuyGear(_) => "Game::buy_gear",
        CmdAction::ShopBuyBuff(_) => "Game::buy_buff",
    }
}

/// 顿帧预算判定（纯函数，单测覆盖）：本秒已用 `used_ms`，这一击想要 `want_ms`，
/// 只有 `used + want <= 80` 才放行 —— **绝不叠加超限**，这是"防抽帧"的硬保证。
pub fn hitstop_allowed(used_ms: f32, want_ms: f32) -> bool {
    used_ms + want_ms <= HITSTOP_BUDGET_MS + 0.001
}

/// 相机死区半径（世界像素）：屏幕高的 `CAM_DEAD_SCREEN` 折算到世界空间。
///
/// 纯函数（不读全局屏幕/相机），单测直接喂数验形状。
#[inline]
pub fn cam_dead_zone(screen_h: f32, zoom: f32) -> f32 {
    let z = if zoom.is_finite() && zoom > 1e-4 { zoom } else { 1.0 };
    let h = if screen_h.is_finite() && screen_h > 0.0 { screen_h } else { 1.0 };
    CAM_DEAD_SCREEN * h / z
}

/// 单轴超出量：在 `±dead` 之内（含正好贴边）返回 0，超出则返回"越过边界的那一段"。
///
/// 贴边返回 0 是刻意的：玩家正好站在死区边界上时相机**不该被推**（边界是相机的驻留范围，
/// 不是触发线）；这样"目标点"随玩家位置连续变化，没有 1 像素的跳变。
#[inline]
fn cam_dead_axis(d: f32, dead: f32) -> f32 {
    if d > dead {
        d - dead
    } else if d < -dead {
        d + dead
    } else {
        0.0
    }
}

/// 死区目标点（纯函数）：把"玩家位置"夹到"以相机中心为心、半宽/半高 = `dead` 的矩形"边界上。
///
/// * 玩家在死区内 → 目标 == 相机中心 → 相机**一动不动**（这是用户要的"缓冲量"）。
/// * 玩家越过死区 → 目标只跟到**刚好贴住边界**的那一点，不追到玩家中心
///   （等价于 `want = player - clamp(player - center, ±dead)`，逐轴判 = 矩形死区）。
/// * `dead <= 0` → 退化成"无死区、1:1 追中心"（A/B 对照用）。
#[inline]
pub fn cam_dead_target(center: Vec2, player: Vec2, dead: f32) -> Vec2 {
    if !(dead > 0.0) || !dead.is_finite() {
        return player;
    }
    let d = player - center;
    center + vec2(cam_dead_axis(d.x, dead), cam_dead_axis(d.y, dead))
}

/// 相机跟进一步（纯函数，单测覆盖）：先按死区求目标，再做指数平滑。
///
/// 死区内 `want == center` 时**直接返回 center**（不做 lerp）——保证位移是**精确 0**，
/// 而不是 `center*(1-k)+center*k` 残留的 1e-5 噪声；这样 `step == 0` 的帧是干净的静止帧。
#[inline]
pub fn cam_follow_step(center: Vec2, player: Vec2, dead: f32, rate: f32, dt: f32) -> Vec2 {
    let want = cam_dead_target(center, player, dead);
    if want.x == center.x && want.y == center.y {
        return center;
    }
    let k = 1.0 - (-rate * dt).exp();
    center.lerp(want, k)
}

#[cfg(test)]
mod hitstop_tests {
    use super::*;

    #[test]
    fn budget_never_exceeds_80ms_per_second() {
        // 第一击 40 放行；第二击 40 也放行（正好 80）；第三击必须拒绝
        assert!(hitstop_allowed(0.0, HITSTOP_MS_NORMAL));
        assert!(hitstop_allowed(HITSTOP_MS_NORMAL, HITSTOP_MS_NORMAL));
        assert!(!hitstop_allowed(80.0, HITSTOP_MS_NORMAL));
        // 重击 60：先 60 放行，再 40 拒绝（100 > 80）
        assert!(hitstop_allowed(0.0, HITSTOP_MS_BIG));
        assert!(!hitstop_allowed(HITSTOP_MS_BIG, HITSTOP_MS_NORMAL));
        // 极端：疯狂命中也只能拿到 80ms/秒
        let mut used = 0.0f32;
        let mut granted = 0.0f32;
        for _ in 0..50 {
            if hitstop_allowed(used, HITSTOP_MS_NORMAL) {
                used += HITSTOP_MS_NORMAL;
                granted += HITSTOP_MS_NORMAL;
            }
        }
        assert_eq!(granted, 80.0);
    }
}

/// 相机死区（"缓冲量"）的纯逻辑单测：不需要 App / 窗口 / GPU，只验算法形状。
///
/// 这三条防的是手感回归：① 死区内相机必须**完全不动**（用户要的缓冲量）；
/// ② 越界后只跟到死区边界（不是追玩家中心，否则等于没死区）；③ ±x/±z 对称（矩形死区）。
#[cfg(test)]
mod cam_dead_zone_tests {
    use super::*;

    /// 死区半径（世界像素）。真实值随屏幕/zoom 变，测试里钉住一个代表值。
    const DEAD: f32 = 24.0;
    const DT: f32 = 1.0 / 60.0;

    fn still(a: Vec2, b: Vec2) -> bool {
        (a.x - b.x).abs() < 1e-4 && (a.y - b.y).abs() < 1e-4
    }

    #[test]
    fn dead_zone_keeps_camera_still_within_margin() {
        let c = vec2(1000.0, 500.0);
        // 死区内任意微动（含正好贴边）→ 相机位移必须**精确 0**（不是 1e-5 的噪声）
        for &(dx, dz) in &[
            (0.0, 0.0),
            (DEAD, 0.0),
            (-DEAD, 0.0),
            (0.0, DEAD),
            (0.0, -DEAD),
            (DEAD * 0.999, -DEAD * 0.999),
            (3.0, -7.0),
        ] {
            let n = cam_follow_step(c, c + vec2(dx, dz), DEAD, CAM_FOLLOW_RATE, DT);
            assert_eq!(
                (n.x, n.y),
                (c.x, c.y),
                "死区内位移 ({dx},{dz}) 不该推动相机"
            );
        }
        // 连续 60 帧在死区里边走边绕：中心一步都不动（这是"移动时不抖"的机制本身）
        let mut cam = c;
        for i in 0..60 {
            let a = i as f32 * 0.31;
            let p = c + vec2(a.cos() * DEAD * 0.9, a.sin() * DEAD * 0.9);
            let n = cam_follow_step(cam, p, DEAD, CAM_FOLLOW_RATE, DT);
            assert!(still(n, cam), "第 {i} 帧死区内微动推动了相机");
            cam = n;
        }
    }

    #[test]
    fn dead_zone_follows_when_exceeding_margin() {
        let c = vec2(0.0, 0.0);
        // 玩家在 (100,40)，死区 24：目标 = 玩家 - clamp(位移, ±dead) = (76,16)，
        // 即"相机停在死区边界上"，**不是**玩家中心 (100,40)，也不是边界偏移 (24,24)。
        let want = cam_dead_target(c, vec2(100.0, 40.0), DEAD);
        assert_eq!((want.x, want.y), (100.0 - DEAD, 40.0 - DEAD));
        assert!(want.x < 100.0 && want.y < 40.0, "目标不该追到玩家身上");
        // 只超了一个轴：另一轴仍钉在相机中心（逐轴判 = 矩形死区）
        let want2 = cam_dead_target(c, vec2(100.0, 5.0), DEAD);
        assert_eq!((want2.x, want2.y), (100.0 - DEAD, 0.0));
        // 跟进一步：相机只走了 k*dead 那么多（一帧远到不了边界，更到不了玩家）
        let n = cam_follow_step(c, vec2(100.0, 40.0), DEAD, CAM_FOLLOW_RATE, DT);
        assert!(n.x > 0.0 && n.x < DEAD, "一帧就贴到边界说明跟太快: {}", n.x);
        assert!(n.x < 100.0 * 0.25 && n.y < 40.0 * 0.25, "还在追玩家中心: {n:?}");
        // 反复追同一目标会**收敛到边界**（贴住就不再往玩家身上挤）
        let mut cam = c;
        for _ in 0..120 {
            cam = cam_follow_step(cam, vec2(100.0, 40.0), DEAD, CAM_FOLLOW_RATE, DT);
        }
        assert!(
            (cam.x - (100.0 - DEAD)).abs() < 0.5 && (cam.y - (40.0 - DEAD)).abs() < 0.5,
            "应收敛到死区边界 (76,16)，实际 {cam:?}"
        );
        // 收敛后 gap 的逐轴分量 == dead（"常驻在 dead 附近"的解析依据）
        let gap = vec2(100.0, 40.0) - cam;
        assert!((gap.x - DEAD).abs() < 0.5 && (gap.y - DEAD).abs() < 0.5, "gap={gap:?}");
    }

    #[test]
    fn dead_zone_is_symmetric_horizontal_and_vertical() {
        let c = vec2(-300.0, 120.0);
        for &d in &[0.5f32, 5.0, 30.0, 400.0] {
            let right = cam_dead_target(c, c + vec2(d, 0.0), DEAD);
            let left = cam_dead_target(c, c + vec2(-d, 0.0), DEAD);
            assert!((right.x - c.x + (left.x - c.x)).abs() < 1e-4, "+x/-x 不对称");
            assert_eq!((right.y, left.y), (c.y, c.y), "横向越界不该动纵向");
            let down = cam_dead_target(c, c + vec2(0.0, d), DEAD);
            let up = cam_dead_target(c, c + vec2(0.0, -d), DEAD);
            assert!((down.y - c.y + (up.y - c.y)).abs() < 1e-4, "+z/-z 不对称");
            assert_eq!((down.x, up.x), (c.x, c.x), "纵向越界不该动横向");
            // 横纵上限同尺寸（矩形/正方形，不是椭圆）
            assert!((right.x - c.x).abs() == (down.y - c.y).abs());
        }
    }

    #[test]
    fn dead_zone_scales_with_screen_space_not_world_pixels() {
        // 屏幕越高 / zoom 越小 → 死区世界像素越大；zoom 翻倍则死区减半（屏幕上比例不变）
        let a = cam_dead_zone(896.0, 2.0);
        let b = cam_dead_zone(448.0, 2.0);
        let c = cam_dead_zone(896.0, 4.0);
        assert!((a - 2.0 * b).abs() < 1e-3);
        assert!((a - 2.0 * c).abs() < 1e-3);
        assert!((a - CAM_DEAD_SCREEN * 896.0 / 2.0).abs() < 1e-3);
        // 非法输入（0 屏幕 / 0 zoom）不许给出 NaN/Inf
        assert!(cam_dead_zone(0.0, 0.0).is_finite());
        assert!(cam_dead_zone(f32::NAN, 3.0).is_finite());
    }
}

#[cfg(test)]
mod ui_cmd_gate_tests {
    use super::*;
    use ui::{ALL_UI_CMDS, UiCmd};

    /// **当前确实没有接收方**的变体登记表（逐条写清原因）。
    ///
    /// **当前为空**：背包面板接上后 `ToggleInventory` 已经真做事了（2026-12 补齐）。
    /// 空表不是"取消门禁"：`unwired` 每多一条就与空表对不上 → 红。
    ///
    /// 这张表是"点了没反应"的白名单，同时也是棘轮：
    ///   · 接上线了却忘了把它删掉 → 下面 `unwired` 数量对不上 → 红；
    ///   · 新增一个没人处理的变体 → 数量对不上 → 红；
    ///   · 偷偷把一个变体映射成 `CmdAction::Nothing`（假装处理） → 也被这里抓住（见 noop 检查）。
    const UNWIRED_UI_CMDS: [UiCmd; 0] = [];

    /// 核心门禁：**每一条 `UiCmd` 都必须有接收方，或者被显式登记为 TODO**。
    ///
    /// 防的是"加变体忘同步"：`define_ui_cmds!` 生成的 `ALL_UI_CMDS` 就是枚举本身
    /// （同一份列表展开），所以新变体**自动**出现在这里；而 `ui_cmd_action` 没有 `_`，
    /// 不给它写分支就编译不过。两道闸门加起来 = 不可能再有静默落进 `_ => {}` 的按钮。
    #[test]
    fn every_ui_cmd_has_a_handler() {
        // 清单完整性（宏生成，二者恒等；写出来是为了让"有人改成手写常量"时有个锚点）
        assert_eq!(ALL_UI_CMDS.len(), UiCmd::COUNT, "ALL_UI_CMDS 与变体数不一致");

        // 每个变体 → 动作 → 接收方，接收方不许是空串
        let mut unwired: Vec<UiCmd> = Vec::new();
        let mut noop: Vec<UiCmd> = Vec::new();
        for &c in ALL_UI_CMDS.iter() {
            let recv = cmd_receiver(ui_cmd_action(c));
            assert!(!recv.is_empty(), "{c:?} 的动作没有接收方描述");
            if recv.starts_with("TODO") {
                unwired.push(c);
            }
            if recv == "noop" {
                noop.push(c);
            }
        }

        // ① 未接集合必须与登记表逐项相等（多一个/少一个都红）
        assert_eq!(
            unwired, UNWIRED_UI_CMDS.to_vec(),
            "未接变体集合与 UNWIRED_UI_CMDS 登记表不一致：接了新的就删登记，加了没接的就登记"
        );

        // ② 只有 `UiCmd::None`（本帧无输入）可以什么都不做。
        //    防止有人用"映射成 Nothing"来假装接了 —— 那正是 `_ => {}` 的变种。
        assert_eq!(noop, vec![UiCmd::None], "只有 UiCmd::None 允许落空，其它变体必须真做事");

        // ③ 关键语义抽查：Skill(0) 仍是普攻（旧行为），其它槽位真转到技能系统
        assert_eq!(cmd_receiver(ui_cmd_action(UiCmd::Skill(0))), "Game::request_attack");
        assert_eq!(cmd_receiver(ui_cmd_action(UiCmd::Skill(3))), "Game::request_skill");
        assert_eq!(cmd_receiver(ui_cmd_action(UiCmd::StartRun)), "Game::start_run");
        assert_eq!(cmd_receiver(ui_cmd_action(UiCmd::Respawn)), "Game::respawn");
        assert_eq!(cmd_receiver(ui_cmd_action(UiCmd::Talk)), "Game::npc_interact");
        assert_eq!(cmd_receiver(ui_cmd_action(UiCmd::Attack)), "Game::request_attack");
    }

    /// 清单里不能有重复变体（防止用 `ALL_UI_CMDS = [A, A, A]` 冒充"全覆盖"）
    #[test]
    fn all_ui_cmds_are_distinct() {
        for i in 0..ALL_UI_CMDS.len() {
            for j in (i + 1)..ALL_UI_CMDS.len() {
                assert_ne!(
                    std::mem::discriminant(&ALL_UI_CMDS[i]),
                    std::mem::discriminant(&ALL_UI_CMDS[j]),
                    "ALL_UI_CMDS[{i}] 与 [{j}] 是同一个变体"
                );
            }
        }
    }
}

/// 从 localStorage 的角色 JSON 里取一个整数字段
fn jnum(json: &str, key: &str, default: u8) -> u8 {
    let pat = format!("\"{}\":", key);
    if let Some(i) = json.find(&pat) {
        let rest = &json[i + pat.len()..];
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        return digits.parse().unwrap_or(default);
    }
    default
}


/// 把角色创建的选择转成渲染用的外观
fn char_look_from_json(json: Option<String>) -> art::CharLook {
    let mut look = art::CharLook::default();
    let Some(j) = json else { return look };
    const SKINS: [(f32, f32, f32); 4] = [
        (0.910, 0.784, 0.627),
        (0.847, 0.690, 0.533),
        (0.725, 0.541, 0.384),
        (0.553, 0.392, 0.275),
    ];
    const HAIRS: [(f32, f32, f32); 6] = [
        (0.141, 0.110, 0.094),
        (0.290, 0.180, 0.110),
        (0.478, 0.290, 0.133),
        (0.784, 0.627, 0.314),
        (0.227, 0.227, 0.267),
        (0.541, 0.541, 0.604),
    ];
    const OUTFITS: [(f32, f32, f32); 6] = [
        (0.227, 0.361, 0.588),
        (0.557, 0.169, 0.125),
        (0.184, 0.420, 0.290),
        (0.420, 0.247, 0.557),
        (0.541, 0.478, 0.353),
        (0.165, 0.165, 0.200),
    ];
    let sk = jnum(&j, "skin", 0) as usize % SKINS.len();
    let hc = jnum(&j, "hair", 0) as usize % HAIRS.len();
    let of = jnum(&j, "outfit", 0) as usize % OUTFITS.len();
    look.skin = Color::new(SKINS[sk].0, SKINS[sk].1, SKINS[sk].2, 1.0);
    look.hair_color = Color::new(HAIRS[hc].0, HAIRS[hc].1, HAIRS[hc].2, 1.0);
    look.outfit = Color::new(OUTFITS[of].0, OUTFITS[of].1, OUTFITS[of].2, 1.0);
    look.hair = jnum(&j, "hair_style", jnum(&j, "cls", 0)) % 4;
    look.body = jnum(&j, "body", 1) % 3;
    look
}

impl App {
    pub async fn new() -> Self {
        // 预加载计时（XSJ_ASSET_TIMING=1）：素材生成必须全在加载页阶段做完
        let timing = std::env::var("XSJ_ASSET_TIMING").is_ok();
        let t_total = get_time();
        input::stage(2); // 加载页文案：正在生成高清素材…
        let t_world = get_time();
        let game = Game::new(0x5EED_2026);
        let world_ms = (get_time() - t_world) * 1000.0;
        let ui = Ui::new().await;
        let look = char_look_from_json(input::read_char_json());
        // 高清 tile 图集（OnceLock 首次生成）：这里显式提前生成并入计时，
        // 否则第一次绘制才现场生成，进游戏第一帧必卡。
        let t_hd = get_time();
        let _ = art::hd::tile_atlas();
        let hd_ms = (get_time() - t_hd) * 1000.0;
        input::stage(3); // 加载页文案：正在准备角色…
        let t_art = get_time();
        let mut art = Art::new_with_look(&look);
        let art_ms = (get_time() - t_art) * 1000.0;
        input::stage(4); // 加载页文案：正在生成世界…
        // 验收/回退开关：XSJ_NO_HD=1 用回 32 版图集
        if std::env::var("XSJ_NO_HD").is_ok() {
            art.use_hd = false;
        }
        let sp = game.player.pos;
        let cam = Cam2D {
            center: vec2(sp.x, sp.z) * TILE as f32,
            zoom: ZOOM,
        };
        let mut app = App {
            game,
            ui,
            art,
            cam,
            started: false,
            title_t: 0.0,
            sky: Color::new(0.30, 0.42, 0.55, 1.0),
            target_sky: Color::new(0.30, 0.42, 0.55, 1.0),
            save_t: 0.0,
            touch_seen: false,
            talk_visible: false,
            stats_prev: false,
            map_prev: false,
            dev_tier: 1,
            fps_smooth: 60.0,
            fake_fps: None,
            fake_hz: None,
            fps_push_t: 0.0,
            q_push: u32::MAX,
            q_timer: 0.0,
            low_q: false,
            t: 0.0,
            gfx: Gfx::new(Quality::Hd),
            lights: game::lights::Lights::new(),
            dbg_lights: 0,
            dbg_water: 0,
            dbg_water_stripes: 0,
            gpu_probe: std::env::var("XSJ_GPU_PROBE").is_ok() || (diag_flags() & 2) != 0,
            gp_scene: 0.0,
            gp_light: 0.0,
            gp_comp: 0.0,
            gp_blit: 0.0,
            gp_hud: 0.0,
            gp_n: 0,
            diag_flags: 0,
            diag_t: 0.0,
            hitstop_t: 0.0,
            hitstop_used_ms: 0.0,
            hitstop_win: 0.0,
            prev_hp: Vec::with_capacity(64),
            hit_count: 0,
            no_hitstop: std::env::var("XSJ_NO_HITSTOP").is_ok(),
            shake_scale: 1.0,
            hit_synth_t: 0.0,
            light_buf: Vec::with_capacity(game::lights::MAX_LIGHTS),
            wx: gfx::Weather::default(),
            wx_target: Vec3::ZERO,
            wx_timer: 8.0,
            wx_rng: 0x9E37_79B9_7F4A_7C15,
        };
        // 调试/验收：XSJ_WEATHER=rain|snow|fog|storm|clear 直接锁死天气（跳过状态机过渡）
        if let Ok(w) = std::env::var("XSJ_WEATHER") {
            let v = match w.as_str() {
                "rain" => Vec3::new(0.85, 0.0, 0.0),
                "snow" => Vec3::new(0.0, 0.9, 0.0),
                "fog" => Vec3::new(0.0, 0.0, 0.85),
                "storm" => Vec3::new(1.0, 0.0, 0.55),
                _ => Vec3::ZERO,
            };
            app.wx_target = v;
            app.wx.rain = v.x;
            app.wx.snow = v.y;
            app.wx.fog = v.z;
            app.wx.wind = 1.15;
            app.wx_timer = 1e9;
        }
        // 应用槽位选择（load:N 继续 / new:N 新建）
        if let Some(choice) = input::read_choice() {
            let parts: Vec<&str> = choice.trim().split(':').collect();
            if parts.len() == 2 {
                let slot = parts[1].parse::<u8>().unwrap_or(1).clamp(1, 3);
                match parts[0] {
                    "load" => {
                        app.game.load_from_slot(slot);
                    }
                    "new" => {
                        let prof = game::Profile::from_char_json();
                        app.game.new_game_in_slot(slot, prof);
                    }
                    _ => {}
                }
            }
        } else if let Some(d) = save::load() {
            app.game.apply_save(&d);
            // 内存状态来自磁盘上的 active 槽 → 允许写盘（否则 autosave 会被闸门永久挡住）
            app.game.state_from_slot = Some(app.game.current_slot());
        }
        // 按设备能力初始化画质档（0 低 / 1 中 / 2 高）；native 可用 XSJ_TIER 强制
        #[cfg(not(target_arch = "wasm32"))]
        let tier = std::env::var("XSJ_TIER").ok().and_then(|v| v.parse().ok()).unwrap_or_else(input::device_tier);
        #[cfg(target_arch = "wasm32")]
        let tier = input::device_tier();
        app.dev_tier = tier;
        match tier {
            0 => {
                app.game.monster_target = 14;
                app.game.view_radius = 1;
                app.art.quality = 0.55; // 低档：少云影/少水面高光/粒子减半/无树影
            }
            2 => {
                app.game.monster_target = 30;
                app.game.view_radius = 3;
                app.art.quality = 1.4; // 高档：更多云影与水面高光
            }
            _ => {
                app.game.monster_target = 22;
                app.game.view_radius = 2;
                app.art.quality = 1.0;
            }
        }
        let q = Quality::from_u32(app.dev_tier);
        app.gfx = Gfx::new(q);
        // native 强制画质档（XSJ_QUALITY=0/1/2）用于截图对比
        #[cfg(not(target_arch = "wasm32"))]
        if let Ok(v) = std::env::var("XSJ_QUALITY") {
            if let Ok(v) = v.parse::<u32>() {
                app.gfx.set_quality(Quality::from_u32(v));
            }
        }
        input::push_quality(app.gfx.quality as u32);
        // ---- 屏幕刷新率 → 目标帧率（必须在 adapt_resolution 第一次跑之前定好）----
        app.fake_hz = std::env::var("XSJ_FAKE_HZ").ok().and_then(|v| v.parse::<f32>().ok());
        app.fake_fps = std::env::var("XSJ_FAKE_FPS").ok().and_then(|v| v.parse::<f32>().ok());
        // ---- URL 旋钮（真机同一个包做 A/B，不用重发包）：?comp= ?fx= ?lvl= ----
        // 读不到（-1）= 用默认；环境变量仍然可用（native 验收用）。
        let u_comp = url_num(0);
        let u_fx = url_num(1);
        let u_lvl = url_num(2);
        let u_phys = url_num(3);
        let u_dyn = url_num(4);
        let u_budget = url_num(5); // id 4 已被 ?dyn 占用，预算用 5
        if u_comp > 0 {
            app.gfx.set_comp_scale(u_comp as f32 / 1000.0);
        }
        if u_lvl >= 0 {
            app.gfx.set_pin_lvl(u_lvl as usize);
        }
        if u_fx >= 0 {
            app.gfx.force_fx(u_fx as u8);
        }
        if u_phys >= 0 {
            app.gfx.set_phys(u_phys != 0);
        }
        if u_dyn >= 0 {
            app.gfx.set_dyn(u_dyn != 0);
        }
        if u_budget > 0 {
            // URL > env > 默认（env 已在 Gfx::new 里读过，这里 URL 覆盖）
            app.gfx.set_budget(u_budget as f32);
        }
        if u_comp > 0 || u_fx >= 0 || u_lvl >= 0 {
            println!(
                "[probe] url comp={} fx={} lvl={} -> comp_scale={:.2} fx={} lvl={}",
                u_comp,
                u_fx,
                u_lvl,
                app.gfx.comp_scale(),
                app.gfx.fx_level(),
                app.gfx.lvl
            );
        }
        // Hz 唯一权威量 = 最小间隔（`hz_min_ms`）；`xsj_hz_x10` 只作启动初值。
        let hz = app
            .fake_hz
            .or_else(|| {
                let m = hz_min_ms();
                if m >= 1.0 {
                    Some((1000.0 / m).clamp(20.0, 400.0).round())
                } else {
                    None
                }
            })
            .or_else(read_screen_hz)
            .unwrap_or(60.0);
        app.gfx.set_screen_hz(hz);
        push_screen_hz(app.gfx.screen_hz);
        // 起始分辨率档：zoom 要先算出来（档位 ↔ scene_scale = k/zoom）
        let z0 = Self::fit_zoom();
        app.cam.zoom = z0;
        app.gfx.init_zoom(z0);
        if app.fake_hz.is_some() || app.fake_fps.is_some() {
            println!(
                "[probe] fake_hz={:?} fake_fps={:?} -> hz={} target={}",
                app.fake_hz, app.fake_fps, app.gfx.screen_hz, app.gfx.target_fps
            );
        }
        if timing {
            println!(
                "[asset] art={:.1}ms hd={:.1}ms world={:.1}ms total={:.1}ms",
                art_ms,
                hd_ms,
                world_ms,
                (get_time() - t_total) * 1000.0
            );
        }
        app
    }

    /// 让屏幕横向大约显示 15 格（竖屏也不会太挤），并保持整数缩放以免像素模糊
    fn fit_zoom() -> f32 {
        // 竖屏 15 格宽；横屏放到 22 格宽（视野更开阔，适合双手横握）
        let (w, h) = (screen_width(), screen_height());
        // 用户反馈"角色太大/视野太窄" → 竖屏 15→18 格、横屏 22→24 格（视野更宽、角色更小）。
        // 注意：这里只改"目标格数"，不动任何渲染缩放策略；比例最终由 zoom 决定。
        let target_cols = if w > h * 1.15 { 24.0 } else { 18.0 };
        let want = w / (TILE as f32 * target_cols);
        let z = want.clamp(1.1, 3.0);
        (z * 4.0).round() / 4.0
    }

    /// 0..1 伪随机（xorshift64*，够用且零依赖）
    fn rand01(&mut self) -> f32 {
        let mut x = self.wx_rng;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.wx_rng = x;
        ((x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 40) as f32) / 16_777_216.0
    }

    /// 天气状态机：40~120 秒换一次，过渡约 6 秒；雨天随机闪电。
    fn update_weather(&mut self, dt: f32) {
        self.wx_timer -= dt;
        if self.wx_timer <= 0.0 {
            self.wx_timer = 40.0 + self.rand01() * 80.0;
            let r = self.rand01();
            let clear = self.rand01() < 0.05;
            // 5% 强制放晴 + 40% 晴：两个分支结果相同，合并成一条
            self.wx_target = if clear || r < 0.40 {
                Vec3::ZERO // 晴
            } else if r < 0.66 {
                Vec3::new(0.55 + 0.45 * self.rand01(), 0.0, 0.0) // 雨
            } else if r < 0.80 {
                Vec3::new(0.0, 0.55 + 0.45 * self.rand01(), 0.0) // 雪
            } else if r < 0.93 {
                Vec3::new(0.0, 0.0, 0.5 + 0.5 * self.rand01()) // 雾
            } else {
                Vec3::new(0.75, 0.0, 0.45) // 雨+雾
            };
        }
        // 平滑过渡（60Hz 下约 6 秒到位）
        let k = (dt * 0.17).clamp(0.0, 1.0);
        self.wx.rain += (self.wx_target.x - self.wx.rain) * k;
        self.wx.snow += (self.wx_target.y - self.wx.snow) * k;
        self.wx.fog += (self.wx_target.z - self.wx.fog) * k;
        // 风缓慢起伏，影响雨丝倾角与速度
        self.wx.wind = 0.85 + 0.30 * (self.t * 0.13).sin();
        // 闪电：雨越大越频繁，一次闪完 0.4 秒内衰减
        if self.wx.rain > 0.45 && self.rand01() < dt * 0.12 {
            self.wx.flash = 0.85 + 0.15 * self.rand01();
        }
        self.wx.flash = (self.wx.flash - dt * 2.6).max(0.0);
    }

    /// 每帧把 game 侧的一次性事件排空并转给 UI（**取走即清**，天然幂等）。
    fn drain_events(&mut self) {
        if let Some(ev) = self.game.take_run_end() {
            self.ui.note_run_end(&ev);
        }
        while let Some(d) = self.game.take_bag_drop() {
            let line = crate::ui::run::bag_drop_toast_text(&d);
            self.ui.toast(line);
        }
    }

    fn update(&mut self, dt: f32) {
        self.t += dt;
        if !self.started {
            self.title_t += dt;
            if is_key_pressed(KeyCode::Space)
                || is_mouse_button_pressed(MouseButton::Left)
                || input::poll().is_touch
            {
                self.started = true;
            }
            return;
        }

        self.update_weather(dt);

        // ---- DOM 触控层（手机唯一可靠输入）----
        let ti = input::poll();
        if ti.is_touch {
            self.touch_seen = true;
        }
        if self.game.touch_mode != self.touch_seen {
            self.game.touch_mode = self.touch_seen;
        }
        if ti.atk {
            self.game.request_attack();
        }
        if ti.skill1 {
            self.game.request_skill(1);
        }
        if ti.skill2 {
            self.game.request_skill(2);
        }
        if ti.skill3 {
            self.game.request_skill(3);
        }
        if ti.skill4 {
            self.game.request_skill(4);
        }
        if ti.talk {
            self.game.npc_interact();
        }
        // 属性面板：按下沿切换（避免按住反复切换）
        if ti.stats && !self.stats_prev {
            self.ui.stats_open = !self.ui.stats_open;
        }
        self.stats_prev = ti.stats;
        if (ti.map && !self.map_prev) || is_key_pressed(KeyCode::M) {
            self.ui.map_open = !self.ui.map_open;
        }
        self.map_prev = ti.map;
        if ti.axis.length_squared() > 0.0001 {
            // 手动一推摇杆就接管：自动前往立刻取消（否则会跟玩家抢方向）
            self.game.cancel_auto_walk();
            self.game.set_move_input(ti.axis);
        }

        // 靠近 NPC 时显示 DOM 交互按钮
        let near = game::npc::nearest(&self.game)
            .map(|(_, d)| d <= 2.8)
            .unwrap_or(false)
            && !self.game.player.dead;
        if near != self.talk_visible {
            self.talk_visible = near;
            input::set_talk_visible(near);
        }

        // 2D：相机固定北向，layar = 世界坐标，不需要相机 yaw
        // ---- 命中顿帧：只改喂给逻辑层的 dt，渲染帧率不受影响 ----
        // 预算：每秒累计 ≤80ms（超了忽略这一下，绝不叠加抽帧）；XSJ_NO_HITSTOP=1 完全禁用。
        self.hitstop_win += dt;
        if self.hitstop_win >= 1.0 {
            self.hitstop_win -= 1.0;
            self.hitstop_used_ms = 0.0;
            self.hit_count = 0;
        }
        let dt_game = if !self.no_hitstop && self.hitstop_t > 0.0 {
            self.hitstop_t = (self.hitstop_t - dt).max(0.0);
            dt * HITSTOP_SLOW
        } else {
            dt
        };
        // 取证用：没有真实战斗也能压满预算（走与真实命中完全相同的下发路径）
        if !self.no_hitstop && std::env::var("XSJ_HITSTOP_TEST").is_ok() {
            self.hitstop_win += 0.0; // 保持窗口逻辑不变
            self.hit_synth_t += dt;
            if self.hit_synth_t >= 0.1 {
                self.hit_synth_t -= 0.1;
                self.hit_count += 1;
                let want = HITSTOP_MS_BIG;
                if hitstop_allowed(self.hitstop_used_ms, want) {
                    self.hitstop_used_ms += want;
                    self.hitstop_t = self.hitstop_t.max(want / 1000.0);
                }
            }
        }
        // native 验收探针：XSJ_FX_DEMO=1 时按固定节奏自动放技能（走真实释放路径），
        // 让"技能特效"可以用同一机位同一帧号拍 before/after。
        #[cfg(not(target_arch = "wasm32"))]
        self.game.fx_demo_tick();
        // **时停接线（唯一入口）**：有面板开着就冻结世界。放在 update 之前，
        // 保证同一帧内"开了面板"就立刻停，不会再多走一帧（否则怪会偷一下）。
        self.game.ui_paused = self.ui.any_panel_open();
        self.game.update(dt_game);
        // 命中识别（**只读** game 状态：对比上一帧 hp 掉了多少）——
        // 不碰 src/game/**，也不依赖 combat-ai 的 HitFx 契约（那套符号还不存在）。
        if !self.no_hitstop {
            self.apply_hit_feel(dt);
        }

        // 相机缩放随屏幕尺寸自适应（**画面比例红线：这里只算，绝不为了清晰度改它**）
        self.cam.zoom = Self::fit_zoom();
        // 档位 → scene_scale 的唯一换算依据是 zoom；gfx 只在 zoom 真变化时重建 RT。
        // 分辨率档位归 gfx 所有，main 不再反算/回写 scale（那正是 30fps 回归的另一半）。
        self.gfx.set_cam_zoom(self.cam.zoom);

        // 相机平滑跟随（手感三段：死区挡抖 → 夹到边界 → 指数平滑）。
        // 死区按屏幕空间折算，缩放一变半径跟着变，手机/桌面一致。
        let player_w = vec2(self.game.player.pos.x, self.game.player.pos.z) * TILE as f32;
        let dead = cam_dead_zone(screen_height(), self.cam.zoom);
        self.cam.center = cam_follow_step(self.cam.center, player_w, dead, CAM_FOLLOW_RATE, dt);

        // 每帧重建光源表（内部零分配）
        self.lights.collect(&self.game);
        self.gfx.resize_if_needed();

        // ---- 运行时自适应画质（每 2 秒评估）----
        self.fps_smooth = self.fps_smooth * 0.94 + (get_fps() as f32) * 0.06;
        // 验收探针：XSJ_FAKE_FPS=90 让自适应状态机看到"真机就是 90fps"（xvfb 软渲染跑不出真值）
        if let Some(f) = self.fake_fps {
            self.fps_smooth = f;
        }
        // 运行时动态分辨率（每帧最多调整一次，内部自带上下限与计时去抖）
        self.gfx.adapt_resolution(self.fps_smooth, dt);
        // 每约 0.5s 把平滑帧率推给网页（?diag=1 面板与真机验收都读它）
        self.fps_push_t += dt;
        if self.fps_push_t > 0.5 {
            self.fps_push_t = 0.0;
            input::push_fps(self.fps_smooth);
        }
        // ---- 诊断通道（真机唯一可读通道：wasm 上 println 只进 console）----
        // 每秒重读标志位（面板可在运行时开关）+ 推一行 `dyn ...` 给面板。
        self.diag_t += dt;
        if self.diag_t >= 1.0 {
            self.diag_t = 0.0;
            self.refresh_diag_flags();
            // 分段计时推面板（P0-a：CPU 六段永远推，GPU 四段有就并列显示 —— 手机唯一仪器）
            let ft = if self.fps_smooth > 1.0 { 1000.0 / self.fps_smooth } else { 0.0 };
            let cpu_sum = self.gp_scene + self.gp_light + self.gp_comp + self.gp_blit + self.gp_hud;
            let g = [gpu_timer(0, 2), gpu_timer(1, 2), gpu_timer(2, 2), gpu_timer(3, 2)];
            push_gpu_bridge(
                self.gp_scene,
                self.gp_light,
                self.gp_comp,
                self.gp_blit,
                self.gp_hud,
                (ft - cpu_sum).max(0.0),
                g[0].max(0.0),
                g[1].max(0.0),
                g[2].max(0.0),
                g[3].max(0.0),
            );
            if (self.diag_flags & 5) != 0 {
                // bit0=?diag=1  bit2=?scale=1 → 都推（bit1 只开 GPU 计时，不需要推档位）
                push_dyn_bridge(
                    self.gfx.lvl as i32,
                    self.gfx.lvl as i32,
                    (self.gfx.lvl_k() * 1000.0) as i32,
                    (self.gfx.scene_scale * 1000.0) as i32,
                    (self.gfx.rt_px() / 1000.0) as i32,
                    self.gfx.fx_level() as i32,
                    self.gfx.screen_hz as i32,
                    self.gfx.target_fps as i32,
                    self.gfx.alloc_frame() as i32,
                    self.gfx.alloc_total() as i32,
                    (self.gfx.light_px() / 1000.0) as i32,
                    self.gfx.pool_slots() as i32,
                    (self.gfx.comp_scale() * 100.0) as i32,
                    (hz_min_ms() * 10.0) as i32,
                    (self.gfx.dpi() * 100.0) as i32,
                    self.gfx.rt_dims().0 as i32,
                    self.gfx.rt_dims().1 as i32,
                    (!self.gfx.dyn_on()) as i32,
                    (self.gfx.budget() / 1000.0) as i32,
                );
            }
        }
        // 画质档变化时同步给网页（诊断面板 quality=0/1/2；设置里改档也会走到这里）
        let q_now = self.gfx.quality as u32;
        if q_now != self.q_push {
            self.q_push = q_now;
            input::push_quality(q_now);
        }
        self.q_timer += dt;
        if self.q_timer >= 2.0 && !NO_ADAPT.with(|v| *v) {
            self.q_timer = 0.0;
            if !self.low_q && self.fps_smooth < 38.0 {
                self.low_q = true;
                self.game.view_radius = (self.game.view_radius - 1).max(1);
                self.game.monster_target = self.game.monster_target.saturating_sub(8).max(12);
                self.art.quality = 0.55;
            } else if self.low_q && self.fps_smooth > 56.0 {
                self.low_q = false;
                match self.dev_tier {
                    0 => {
                        self.game.view_radius = 1;
                        self.game.monster_target = 14;
                    }
                    2 => {
                        self.game.view_radius = 3;
                        self.game.monster_target = 30;
                    }
                    _ => {
                        self.game.view_radius = 2;
                        self.game.monster_target = 22;
                    }
                }
                self.art.quality = match self.dev_tier {
                    0 => 0.55,
                    2 => 1.4,
                    _ => 1.0,
                };
            }
        }

        // 自动存档
        self.save_t += dt;
        if self.save_t >= 10.0 {
            self.save_t = 0.0;
            // 走 Game::autosave（带闸门：本会话还没载入过存档时是 no-op）
            self.game.autosave();
        }

        // 昼夜天色
        // 注意：插值系数**沿用原来的 9.0**，与相机解耦 —— 相机这轮降到 `CAM_FOLLOW_RATE`
        // 是为了手感，昼夜过渡的快慢是另一件事，不跟着变（原来两者共用同一个 `k`）。
        let k_sky = 1.0 - (-9.0 * dt).exp();
        let d = self.game.daylight();
        self.target_sky = Color::new(
            0.16 + 0.28 * d,
            0.20 + 0.34 * d,
            0.32 + 0.40 * d,
            1.0,
        );
        self.sky = Color::new(
            self.sky.r + (self.target_sky.r - self.sky.r) * k_sky,
            self.sky.g + (self.target_sky.g - self.sky.g) * k_sky,
            self.sky.b + (self.target_sky.b - self.sky.b) * k_sky,
            1.0,
        );
    }

    /// 命中手感：**只读** `game.monsters` 的 hp 变化来识别命中/击杀，再驱动顿帧与屏抖。
    ///
    /// 为什么在 main 侧做：`src/game/**` 归 combat-ai，我不能在里面加计数器；
    /// 而 hp 每帧变化是公开可见的，用它反推"这帧打中了谁、掉多少血"零侵入、也不会和他的
    /// 结算逻辑打架（我只读，不写 monster 的任何字段）。
    ///
    /// 分级：掉血 ≥ 12 → 重击（60ms）；≥ 1 → 普通（40ms）；hp 归零 → 击杀（屏抖满档）。
    fn apply_hit_feel(&mut self, _dt: f32) {
        let mut hits = 0u32;
        let mut big = false;
        let mut killed = false;
        for m in self.game.monsters.iter() {
            let before = self
                .prev_hp
                .iter()
                .find(|(id, _)| *id == m.id)
                .map(|(_, hp)| *hp);
            if let Some(hp0) = before {
                let dmg = hp0 - m.hp;
                if dmg > 0.0 {
                    hits += 1;
                    if dmg >= 12.0 {
                        big = true;
                    }
                    if m.hp <= 0.0 {
                        killed = true;
                    }
                }
            }
        }
        // 记录本帧 hp 快照（容量复用，零分配热路径）
        self.prev_hp.clear();
        self.prev_hp
            .extend(self.game.monsters.iter().map(|m| (m.id, m.hp)));
        if hits == 0 {
            // 屏抖系数回落
            self.shake_scale += (1.0 - self.shake_scale) * 0.25;
            return;
        }
        self.hit_count += hits;
        // ---- 顿帧：按预算下发 ----
        let want = if big || killed {
            HITSTOP_MS_BIG
        } else {
            HITSTOP_MS_NORMAL
        };
        if hitstop_allowed(self.hitstop_used_ms, want) {
            self.hitstop_used_ms += want;
            let dur = want / 1000.0;
            self.hitstop_t = self.hitstop_t.max(dur); // 不叠加，只取较长的一次
        }
        // ---- 屏抖分级：普通命中明显弱于旧版（旧版每下都满档 → 晕）----
        let target = if killed {
            1.0
        } else if big {
            0.7
        } else {
            0.35
        };
        self.shake_scale = self.shake_scale.max(target);
    }

    /// 重读诊断标志位：`?gpu=1` 打开 GPU 分段计时，`?scale=1`/`?diag=1` 打开面板打点。
    /// native 走环境变量（XSJ_GPU_PROBE / XSJ_PROBE），行为与旧版一致。
    fn refresh_diag_flags(&mut self) {
        #[cfg(target_arch = "wasm32")]
        {
            self.diag_flags = diag_flags();
            // ---- P0-d：Hz 滚动重测（JS 每秒更新 __xsjHz / __xsjHzMinMs）----
            // 这里只做**二次确认**：与当前值差 >20Hz 时不立刻改目标，必须连续两次读到同一个新值
            // （否则 60/120 来回横跳会把自适应状态机带乱）。
            // **唯一数据源 = 最小间隔**（`hz_min_ms`）。`xsj_hz_x10` 只作启动初值，
            // 一旦采到最小间隔就立刻覆盖 —— 旧版两条路径各写各的，真机面板 hz=60 而
            // dyn 行 hz=120、target 照着假的 120 推，就是这里没统一。
            let hz_from_min = {
                let m = hz_min_ms();
                if m >= 1.0 {
                    let hz = (1000.0 / m).clamp(20.0, 400.0).round();
                    // 自洽性判据**放宽**：hz 取自"最近 5s 最好的那个值"，与当前 hz_min_ms
                    // 不一致是**正常**的（设备降频）。只有 target 与 0.93×hz 对不上才告警。
                    let want_target = (hz * 0.93).clamp(55.0, 175.0).round();
                    self.gfx
                        .set_hz_consistency((self.gfx.target_fps - want_target).abs() <= 5.0);
                    Some(hz)
                } else {
                    self.gfx.set_hz_consistency(true);
                    None
                }
            };
            // 直接采纳：hz 取的是"最近 5s 最好的那个值"，本身就是抗抖动的；
            // 再叠一层二次确认反而会把设备升频/降频的真实变化延迟掉（旧版两个字段不同步的病根之一）。
            if let Some(hz) = hz_from_min.or_else(read_screen_hz) {
                if (hz - self.gfx.screen_hz).abs() > 0.5 {
                    self.gfx.set_screen_hz(hz);
                    push_screen_hz(self.gfx.screen_hz);
                }
            }
            if (self.diag_flags & 2) != 0 {
                self.gpu_probe = true;
            }
            // ?scale=1 → 打开 [dyn] 每秒心跳（wasm 下 println 走 console.log）
            self.gfx.set_probe((self.diag_flags & 4) != 0);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut f = 0u32;
            if std::env::var("XSJ_PROBE").is_ok() {
                f |= 1 | 4;
            }
            if std::env::var("XSJ_GPU_PROBE").is_ok() {
                f |= 2;
            }
            self.diag_flags = f;
        }
    }

    /// 像素完美吸附（整数纹素对齐）：消除角色移动时地表小点"乱跳"（texture shimmer）。
    ///
    /// 成因：绘制坐标是小数 + Nearest 采样，且 scene RT 有缩放，于是每帧采样落到的
    /// 纹素格子都在变，1~2px 的高对比细节就会在相邻帧间跳动。
    ///
    /// **吸附已并入 `gfx` 的离散档位表**（`gfx::K_STEPS`：`k = zoom × scene_scale` 只能是
    /// 4 / 2 / 1 / 2⁄3 / 1⁄2 / 1⁄3 这几档）。以前这里每帧用 `k = quantize(zoom × scene_scale)`
    /// 反算 `scene_scale = k/zoom` 再写回 gfx —— 那正是"两套机制抢 scene_scale"的一半：
    /// 它无状态、以当前 scale 当输入，会把 `adapt_resolution` 刚做的降档整步吸回高档。
    /// 现在分辨率只有一个状态（档位 index），zoom 依旧一律不动（画面比例是红线）。

    fn draw_cam(&self) -> Cam2D {
        let mut cam = Cam2D { center: self.cam.center, zoom: self.cam.zoom };
        if NO_SHAKE.with(|v| *v) {
            return cam;
        }
        let k = self.game.shake_k().clamp(0.0, 1.0);
        if k <= 0.0 {
            return cam;
        }
        // 分级：普通命中 0.35 / 重击 0.7 / 击杀满档（旧版每一下都是满档，容易晕）
        let a = k * SHAKE_AMP_PX * self.shake_scale;
        let ox = ((self.t * 97.0).sin() * a).round();
        let oy = ((self.t * 61.3).cos() * a * 0.7).round();
        // 世界像素 → 屏幕像素要 ×zoom，这里先除回去：取整后的偏移正好落在整数屏幕像素上
        cam.center += vec2(ox, oy) / cam.zoom.max(0.0001);
        cam
    }

    /// 水面 GPU 通道：两遍——开阔水面（无泡沫）+ 岸边水面（带泡沫）。
    /// 只有可见格参与，每格一次 quad，macroquad 会合批，成本与"多画 200 个小方块"同级。
    /// BOSS 狂乱阶段的地面预警圈：0.8s 内由大收小，落地瞬间交给 push_ring 画冲击环。
    fn draw_boss_telegraph(&mut self, cam: &Cam2D) {
        let Some((pos, remain, radius)) = self.game.boss_telegraph() else {
            return;
        };
        let sp = cam.w2s(vec2(pos.x, pos.z));
        let t = (remain / 0.8).clamp(0.0, 1.0); // 1→0
        let r = radius * cam.zoom;
        let pulse = 0.5 + 0.5 * ((self.t * 14.0).sin());
        // 外圈固定 + 内圈随倒计时收缩，玩家能直观看出"什么时候落地"
        draw_circle_lines(sp.x, sp.y, r, 2.0, Color::new(1.0, 0.42, 0.28, 0.55));
        draw_circle_lines(
            sp.x,
            sp.y,
            (r * t).max(2.0),
            2.0 + pulse * 1.5,
            Color::new(1.0, 0.62 * t + 0.2, 0.25, 0.35 + 0.55 * (1.0 - t)),
        );
        draw_circle(sp.x, sp.y, 3.0, Color::new(1.0, 0.35, 0.2, 0.75));
    }

    fn draw_water_fx(&mut self, cam: &Cam2D, fx_level: u8) {
        if !self.gfx.enabled || NO_WATER.with(|v| *v) {
            return;
        }
        use crate::world::Block;
        let (x0, z0, x1, z1) = cam.visible_tile_rect();
        let ts = TILE as f32;
        let (cc, cz) = (cam.center, cam.zoom);

        // 先收集：开阔水面 / 岸边水面分开画，泡沫只给岸边
        let mut open: Vec<(f32, f32)> = Vec::new();
        let mut shore: Vec<(f32, f32)> = Vec::new();
        for z in z0..=z1 {
            for x in x0..=x1 {
                let top_at = |xx: i32, zz: i32| {
                    let h = self.game.world.height_at(xx, zz);
                    self.game.world.block(xx, h, zz)
                };
                if top_at(x, z) != Block::Water {
                    continue;
                }
                let wet = |xx: i32, zz: i32| top_at(xx, zz) == Block::Water;
                let is_shore = !wet(x + 1, z) || !wet(x - 1, z) || !wet(x, z + 1) || !wet(x, z - 1);
                let p = (vec2(x as f32 * ts, z as f32 * ts) - cc) * cz
                    + vec2(screen_width() * 0.5, screen_height() * 0.5);
                if p.x < -ts || p.y < -ts || p.x > screen_width() || p.y > screen_height() {
                    continue;
                }
                if is_shore {
                    shore.push((p.x, p.y));
                } else {
                    open.push((p.x, p.y));
                }
            }
        }
        self.dbg_water = (open.len() + shore.len()) as u32;
        if open.is_empty() && shore.is_empty() {
            return;
        }
        // 水面动画用基本图元实现：之前用 GPU 材质在世界坐标上算波纹，但 macroquad 的
        // sprite 批处理是延迟提交的（逐格 uniform 不生效、v_uv/v_world 不是逐像素世界坐标），
        // 实测会把每格染成一块死色——QA 报的"右下角花屏条纹"就是它。基本图元合批后
        // 同样只有 1~2 个 draw call，观感达标且完全可控。
        let ts_px = ts * cz;
        let mut stripes = 0u32;
        // ① 水面高光条（每格 2 条滚动亮条，是这趟里唯一的逐格动画）：fx_level≥1 直接不画
        let highlight: &[(f32, f32)] = if fx_level >= 1 { &[] } else { &open };
        let highlight_shore: &[(f32, f32)] = if fx_level >= 1 { &[] } else { &shore };
        for (px, py) in highlight.iter().chain(highlight_shore.iter()).copied() {
            let ph = px * 0.013 + py * 0.021;
            for k in 0..2 {
                let f = ((self.t * 1.5 + ph + k as f32 * 1.7).sin() * 0.5 + 0.5) * 0.72 + 0.14;
                let y = py + ts_px * f;
                let a = 0.06 + 0.10 * f;
                draw_rectangle(
                    px + 2.0,
                    y,
                    (ts_px - 4.0).max(1.0),
                    1.6,
                    Color::new(0.62, 0.84, 0.96, a),
                );
                stripes += 1;
            }
        }
        // ② 岸边白色细浪：fx_level≥2 才砍（它比高光条淡得多，留到第二档）
        let foam: &[(f32, f32)] = if fx_level >= 2 { &[] } else { &shore };
        for (px, py) in foam.iter().copied() {
            let ph = px * 0.02 + py * 0.03;
            let a = 0.16 + 0.12 * ((self.t * 2.1 + ph).sin() * 0.5 + 0.5);
            draw_rectangle(px, py, ts_px, 2.0, Color::new(0.86, 0.94, 1.0, a));
            draw_rectangle(px, py + ts_px - 2.0, ts_px, 2.0, Color::new(0.86, 0.94, 1.0, a * 0.8));
        }
        self.dbg_water_stripes = stripes;
    }


    fn draw(&mut self) {
        if !self.started {
            self.draw_title();
            return;
        }

        // ---- 第一趟：世界 → 场景 RT（像素风原样批量绘制）----
        // 屏抖偏移只进绘制相机；self.cam 仍是逻辑相机，下一帧平滑跟随不受污染。
        // 分辨率档已由 gfx 决定（档位 index → scene_scale = k/zoom），这里不再算缩放
        let mut cam = self.draw_cam();
        // 调试：XSJ_CAM_OFF=0.25 让绘制相机偏移亚像素，用于量化"采样相位敏感度"（抖动指标）
        if let Ok(v) = std::env::var("XSJ_CAM_OFF") {
            if let Ok(f) = v.parse::<f32>() {
                cam.center += vec2(f, f * 0.5);
            }
        }
        // 环境光（阴天衰减）在帧首就要用：它作为光照图的清屏色（原先是全屏矩形）
        let ak = self.wx.ambient_k();
        let amb = self.lights.ambient;
        let ambient_pre = Color::new(amb.r * ak, amb.g * ak, (amb.b * ak * 1.06).min(1.0), 1.0);
        // ---- 分段计时（XSJ_GPU_PROBE=1）：scene / light / comp / hud 各多少毫秒 ----
        // 注意：macroquad 是"记录命令→帧末提交"，这三段量的是**命令记录**的 CPU 时间；
        // 真正的 GPU 执行落在帧末，会被 `[gpu]` 行的 `rest=` 吃掉（rest 大 = GPU/提交瓶颈）。
        let gp_on = self.gpu_probe;
        if gp_on {
            gpu_timer(0, 0);
        }
        let t_scene0 = if gp_on { get_time() } else { 0.0 };
        self.gfx.begin_frame(self.sky, ambient_pre);
        self.gfx.begin_scene();
        self.art.daylight = self.game.daylight();
        self.art.draw_world(&self.game.world, &cam, self.t);
        // 特效档（0 全开 → 3 最省）：只在"分辨率已降到 0.55 仍不达标"时才被
        // adapt_resolution 往上推，顺序固定 ①云影+水面高光条 ②其余装饰特效 ③光照最近邻。
        let fxl = self.gfx.fx_level();
        if !NO_FX.with(|v| *v) {
            self.draw_water_fx(&cam, fxl);
        }
        // ① 云影：几片大暗斑，最便宜也最不影响可读性的装饰，第一个砍
        if !NO_CLOUDS.with(|v| *v) && fxl < 1 && !NO_FX.with(|v| *v) {
            self.art.draw_clouds(&cam, self.t);
        }
        self.art.draw_entities(&self.game, &cam, self.t);
        self.draw_boss_telegraph(&cam);

        if gp_on {
            gpu_timer(0, 1);
        }
        let t_scene1 = if gp_on { get_time() } else { 0.0 };
        if gp_on {
            gpu_timer(1, 0);
        }
        // ---- 第二趟：光照图（环境色 + 多光源加法累加）----
        self.light_buf.clear();
        for l in &self.lights.items {
            self.light_buf.push(gfx::LightSrc::new(l.pos, l.radius, l.color));
        }
        // 阴天感：雨/雪/雾压暗环境光（已作为光照图清屏色在 begin_frame 生效）
        self.gfx.light_pass(&self.light_buf, cam.center, cam.zoom);
        self.dbg_lights = self.gfx.lights_drawn;
        if gp_on {
            gpu_timer(1, 1);
        }
        let t_light1 = if gp_on { get_time() } else { 0.0 };
        if gp_on {
            gpu_timer(2, 0);
        }

        // ---- 第三趟：合成（曝光/饱和/暗角/夜间冷调，取代原来的平面夜色遮罩）----
        let night = (1.0 - self.game.daylight()).clamp(0.0, 1.0);
        self.gfx
            .composite(Color::new(0.66, 0.74, 1.06, night * 0.62), &self.wx, self.t);
        if gp_on {
            gpu_timer(2, 1);
        }
        let t_comp1 = if gp_on { get_time() } else { 0.0 };
        // ---- 合成目标放大（comp_scale<1 才有；1.0 时是空操作，逐像素不变）----
        // 必须在 HUD 之前：HUD 走默认相机 = 全分辨率，文字不跟着糊。
        self.gfx.comp_blit();
        if gp_on {
            gpu_timer(3, 0);
        }
        let t_blit1 = if gp_on { get_time() } else { 0.0 };

        // HUD
        // ---- 事件排空（每帧一次）：把 game 侧"玩家该知道"的一次性事件转成 UI ----
        // 之前这两条链路是断的：`RunEnd`（死亡/超时结束一局）与 `BagDrop`（背包满丢件 /
        // 读档截断）都已经在 game 侧生成，但没人取走 → 玩家吃亏了却看不到任何提示。
        self.drain_events();

        // 守村塔位标记要跟地表/实体同一套投影 → 把本帧的绘制相机交给 UI
        self.ui.set_world_cam(cam);
        // 背包「整理」：UI 只记一个布尔请求，这里落到 Game 上
        if self.ui.take_sort_req() {
            self.game.sort_bag();
        }
        // 任务卡上的「自动前往」：UI 只记一个请求，这里落到 Game 上。
        if let Some((tx, tz)) = self.ui.take_auto_go() {
            self.game.auto_walk_to(tx, tz);
        }
        // 让 JS 知道引擎的屏幕空间（手机点击换算按它走，不靠 dpr 猜）
        crate::input::push_screen(screen_width(), screen_height());
        // 有面板/大厅时让 DOM 长按热区让位（否则摇杆热区会盖住大厅按钮）
        crate::input::push_ui_blocking(self.game.ui_paused || self.ui.lobby);
        // 自动化测试（`scripts/e2e-touch.mjs`）靠这串状态断言"点了之后到底开了哪个面板"，
        // 不依赖像素（headless 软件渲染截不到 WebGL 画面）。
        let (sw_, sh_) = (screen_width(), screen_height());
        let lb = crate::ui::lobby::layout(sw_, sh_, self.ui.s());
        let lbc: Vec<String> = lb
            .buttons
            .iter()
            .map(|b| format!("{:.0},{:.0}", b.0 + b.2 * 0.5, b.1 + b.3 * 0.5))
            .collect();
        crate::input::push_state(&format!(
            "lobby={} bag={} shop={} levels={} skills={} village={} board={} paused={} taps={} seqseen={} s={:.2} lb={}",
            self.ui.lobby as u8,
            self.ui.bag.is_open() as u8,
            self.ui.shop_panel.is_open() as u8,
            self.ui.levels.is_open() as u8,
            self.ui.skills_panel.is_open() as u8,
            self.ui.village.is_open() as u8,
            self.ui.board_open as u8,
            self.game.ui_paused as u8,
            crate::input::taps_consumed(),
            crate::input::seq_seen(),
            self.ui.s(),
            lbc.join(";"),
        ));
        // 「连放技能」的光晕：最近 0.25 秒施放了几次 → 0/0.5/1.0
        let recent_casts = self.game.recent_skill_casts(0.25);
        self.gfx.glow_boost = crate::game::fx::glow_boost_from_shots(recent_casts);
        let cmd = self.ui.update_and_draw(&self.game);
        #[cfg(not(target_arch = "wasm32"))]
        if std::env::var("XSJ_LOBBY_DBG").is_ok() && crate::input::frame_no() % 60 == 0 {
            println!("[state] frame={} lobby={} board={} bag={} shop={} levels={} skills={} village={} paused={}",
                crate::input::frame_no(),
                self.ui.lobby,
                self.ui.board_open,
                self.ui.bag.is_open(),
                self.ui.shop_panel.is_open(),
                self.ui.levels.is_open(),
                self.ui.skills_panel.is_open(),
                self.ui.village.is_open(),
                self.game.ui_paused);
        }
        // 穷尽分发（`ui_cmd_action` 里没有 `_`）：新增 `UiCmd` 变体 → 编译失败，
        // 不可能再出现"按钮点了没反应"却编译通过、测试全绿的情况。
        self.apply_cmd(cmd);
        // 验收探针（native only）：`XSJ_SKILLS_TEST=<id>` 走一遍"解锁 → 装到槽"真实链路
        #[cfg(not(target_arch = "wasm32"))]
        self.skills_probe();
        if gp_on {
            gpu_timer(3, 1);
            // 滑动均值（每帧 0.1 权重），避免单帧噪声让读数乱跳
            let t_hud1 = get_time();
            let a = 0.1;
            let ms = |a: f64, b: f64| ((a - b) * 1000.0) as f32;
            self.gp_scene += (ms(t_scene1, t_scene0) - self.gp_scene) * a;
            self.gp_light += (ms(t_light1, t_scene1) - self.gp_light) * a;
            self.gp_comp += (ms(t_comp1, t_light1) - self.gp_comp) * a;
            self.gp_blit += (ms(t_blit1, t_comp1) - self.gp_blit) * a;
            self.gp_hud += (ms(t_hud1, t_blit1) - self.gp_hud) * a;
            self.gp_n = self.gp_n.saturating_add(1);
        }
    }

    /// 验收探针：`XSJ_SKILLS_TEST=<id>`（native only）在开局后按**真实链路**跑一遍
    /// 「解锁 → 装到槽」：先把星/魂晶/等级垫到该技能的解锁条件上（探针专有，只改内存，
    /// 不进存档格式），再发 `UiCmd::UnlockSkill` / `UiCmd::EquipSkill` ——
    /// 与面板点击走的是同一个 `apply_cmd`（省掉的只有"鼠标命中矩形"那一步，
    /// 那一步由 `ui::skill_panel` 的纯函数单测覆盖）。
    #[cfg(not(target_arch = "wasm32"))]
    fn skills_probe(&mut self) {
        use std::sync::atomic::{AtomicBool, Ordering};
        static DONE: AtomicBool = AtomicBool::new(false);
        if DONE.load(Ordering::Relaxed) {
            return;
        }
        let Ok(spec) = std::env::var("XSJ_SKILLS_TEST") else { return };
        let Ok(id) = spec.trim().parse::<u8>() else { return };
        // 让读档/开局先跑完（否则 star/shards 被覆盖、toast 被清）
        if get_time() < 0.4 {
            return;
        }
        DONE.store(true, Ordering::Relaxed);
        let Some(d) = game::skills::def(id) else {
            println!("[skills-probe] BAD id={id}");
            return;
        };
        println!(
            "[skills-probe] before id={} unlocked={}/{} equipped={:?} stars={} shards={} lv={}",
            id,
            self.game.skills.unlocked_count(),
            game::skills::SKILLS.len(),
            self.game.skills.equipped,
            self.game.stars.iter().map(|v| *v as u32).sum::<u32>(),
            self.game.player.shards,
            self.game.player.level
        );
        // 垫资源：三条门槛都满足才能验"成功解锁"那条分支
        self.game.stars = [3u8; crate::game::levels::LEVEL_COUNT];
        self.game.player.shards = self.game.player.shards.max(d.unlock.shards);
        self.game.player.level = self.game.player.level.max(d.unlock.level as u32);
        self.apply_cmd(UiCmd::UnlockSkill(id));
        self.apply_cmd(UiCmd::EquipSkill(id));
        println!(
            "[skills-probe] after id={} unlocked={}/{} equipped={:?} bar={:?} toast={:?}",
            id,
            self.game.skills.unlocked_count(),
            game::skills::SKILLS.len(),
            self.game.skills.equipped,
            [
                self.game.equipped_id_at(1),
                self.game.equipped_id_at(2),
                self.game.equipped_id_at(3),
                self.game.equipped_id_at(4)
            ],
            self.ui.toasts_last()
        );
    }

    fn draw_title(&self) {
        clear_background(Color::from_rgba(20, 18, 28, 255));
        let (w, h) = (screen_width(), screen_height());
        let pulse = 0.55 + 0.45 * (self.title_t * 2.2).sin().abs();
        let t1 = "XIAOYU WORLD";
        let tw = measure_text(t1, None, 46, 1.0).width;
        draw_text(t1, (w - tw) * 0.5, h * 0.40, 46.0, Color::from_rgba(230, 180, 34, 255));
        let t2 = "a pixel action RPG";
        let sw = measure_text(t2, None, 16, 1.0).width;
        draw_text(t2, (w - sw) * 0.5, h * 0.40 + 26.0, 16.0, Color::from_rgba(180, 170, 150, 220));
        let hint = "CLICK / SPACE TO START";
        let hw = measure_text(hint, None, 15, 1.0).width;
        draw_text(hint, (w - hw) * 0.5, h * 0.60, 15.0, Color::new(0.9, 0.84, 0.72, pulse));
        let c = "Rust + macroquad / WASM";
        let cw = measure_text(c, None, 12, 1.0).width;
        draw_text(c, (w - cw) * 0.5, h - 20.0, 12.0, Color::from_rgba(110, 105, 130, 255));
    }

    /// `UiCmd` 的唯一副作用入口：先 `ui_cmd_action`（纯、穷尽）再按 `CmdAction` 分派（穷尽）。
    /// 两道 match 都没有 `_`，所以"枚举有变体、main 没接"在编译期就被拦住。
    fn apply_cmd(&mut self, cmd: UiCmd) {
        // `XSJ_CMD_LOG=1`：把每条真正到达 main 的指令打出来（native only）。
        // 起因：2026-12-08 用户报"背包/技能点不开"，而探针注入的点击会被**更早的消费者**
        // 吃掉（`click_point` 的注入是"一次性"的），光看截图分不清"没点到"和"没接线"。
        #[cfg(not(target_arch = "wasm32"))]
        if std::env::var("XSJ_CMD_LOG").is_ok() {
            println!("[cmd] {:?}", cmd);
        }
        match ui_cmd_action(cmd) {
            CmdAction::Nothing => {}
            CmdAction::Attack => self.game.request_attack(),
            CmdAction::Talk => self.game.npc_interact(),
            CmdAction::Skill(slot) => self.game.request_skill(slot),
            CmdAction::ToggleInventory => self.ui.toggle_bag(),
            CmdAction::EquipBag(idx) => {
                self.game.equip_from_bag(idx as usize);
            }
            CmdAction::UnequipSlot(slot) => {
                self.game.unequip(slot);
            }
            CmdAction::Respawn => self.game.respawn(),
            CmdAction::ToggleVillage => self.ui.toggle_village(),
            CmdAction::ToggleLevels => {
                // 纯 UI 状态：面板开合，不碰 game
                self.ui.levels.toggle();
            }
            CmdAction::PickLevel(n) => {
                // 选关 = 换当前关 + 开一局。若正打着一局，先收掉（和守村同一条纪律）
                if self.game.run_state().phase != 0 {
                    self.game.end_run();
                    let _ = self.game.take_run_end();
                }
                self.game.set_level(n);
                self.game.start_run();
                self.ui.levels.close();
                self.ui.toast(format!("第 {} 关 · 开打", n));
            }
            CmdAction::ToggleSiege => {
                // 守村的全部副作用在一处：`ui::siege_hud::toggle_siege`（可单测）。
                // 它内部只调 game 侧的公开方法：end_run / start_run / start_siege / end_siege。
                let on = crate::ui::siege_hud::toggle_siege(&mut self.game);
                self.ui.toast(if on { "守村开始 · 撑过 5 波" } else { "收兵 · 回到普通模式" });
            }
            CmdAction::ToggleSkills => {
                // 纯 UI 状态：面板开合，不碰 game
                self.ui.skills_panel.toggle();
            }
            CmdAction::ToggleShop => {
                // 纯 UI 状态：面板开合，不碰 game
                self.ui.shop_panel.toggle();
            }
            CmdAction::ShopBuy(id) => {
                // 唯一入口：判定/扣费在 `game::shop::buy`，加成同步在 `Game::buy_shop`
                // 内部调 `sync_shop_bonus`（所以面板/属性当帧就一致）。
                // 失败码 → 人话：翻译只有一处（`shop::reason_text`）。
                let name = game::shop::def(id).map(|d| d.name).unwrap_or("强化");
                match self.game.buy_shop(id) {
                    Ok(n) => {
                        self.ui.toast(format!("买到 {name} Lv.{n}"));
                    }
                    Err(code) => {
                        self.ui.toast(format!("{name}: {}", game::shop::reason_text(code)));
                    }
                }
            }
            CmdAction::ShopTab(t) => {
                // 纯 UI 状态：只翻页签，**不动面板开合**（切页签不许把面板关掉）
                self.ui.shop_panel.set_tab(t);
            }
            CmdAction::ShopBuyGear(slot) => {
                // 唯一入口：判定/扣费在 `shop::buy_gear`；造件走 `combat::roll_gear_item`，
                // 入包走 `Game::acquire_item`（包满回旧件/丢件提示都在那里，不重造）
                match self.game.buy_gear(slot) {
                    Ok(item) => {
                        self.ui.toast(format!(
                            "买到 {} {}",
                            item.quality_name(),
                            item.name
                        ));
                    }
                    Err(code) => {
                        self.ui.toast(format!("装备铺: {}", game::shop::reason_text(code)));
                    }
                }
            }
            CmdAction::ShopBuyBuff(id) => {
                // 唯一入口：判定/扣费在 `shop::buy_buff`；「坚韧」的补满在 `Game::buy_buff`
                // 内部（买完立刻补满到新上限）。失败码 → 人话仍是 `shop::reason_text` 一处。
                let name = game::shop::buff_def(id).map(|d| d.name).unwrap_or("补给");
                match self.game.buy_buff(id) {
                    Ok(()) => self.ui.toast(format!("本局补给 · {name}")),
                    Err(code) => {
                        self.ui.toast(format!("{name}: {}", game::shop::reason_text(code)));
                    }
                }
            }
            CmdAction::EquipSkill(id) => {
                // UI 不做第二套判定：这颗技能属于哪个槽、能不能装，全由 `game::skills` 回答
                let name = game::skills::def(id).map(|d| d.name).unwrap_or("?");
                let ok = game::skills::def(id)
                    .map(|d| self.game.skills.equip(d.slot, id))
                    .unwrap_or(false);
                self.ui.toast(if ok {
                    format!("已装上 · {} · {name}", game::skills::def(id).map(|d| d.slot.label()).unwrap_or("?"))
                } else {
                    format!("{name} 装不上（未解锁或槽位不符）")
                });
                #[cfg(not(target_arch = "wasm32"))]
                if std::env::var("XSJ_SKILLS_PROBE").is_ok() {
                    println!(
                        "[skills] equip id={} ok={} equipped={:?} unlocked={}/{}",
                        id,
                        ok,
                        self.game.skills.equipped,
                        self.game.skills.unlocked_count(),
                        game::skills::SKILLS.len()
                    );
                }
            }
            CmdAction::UnlockSkill(id) => {
                // 三条门槛（星/魂晶/等级）全在 `game::skills::unlock_if`；失败码原样翻人话。
                // 星数用**总星数**（8 关星级求和），与数据层的 `UnlockRule.stars` 同一口径。
                let stars_u32: u32 = self.game.stars.iter().map(|v| *v as u32).sum();
                let stars = stars_u32.min(255) as u8;
                let res = self.game.skills.unlock_if(
                    id,
                    stars,
                    self.game.player.shards,
                    self.game.player.level.min(255) as u8,
                );
                let name = game::skills::def(id).map(|d| d.name).unwrap_or("?");
                let msg = match res {
                    Ok(()) => format!("解锁成功 · {name} · 点一下装到槽里"),
                    // 失败码 → 人话（唯一一处翻译在 ui::skill_panel）
                    Err(code) => format!("{name}: {}", ui::skill_panel::unlock_reason_text(code)),
                };
                self.ui.toast(&msg);
                // 落盘：本批**不碰 save.rs**。解锁只改内存态，随 main 每 10 秒的
                // `Game::autosave()`（快照里本来就带 `skills`）写进当前槽。
                #[cfg(not(target_arch = "wasm32"))]
                if std::env::var("XSJ_SKILLS_PROBE").is_ok() {
                    println!(
                        "[skills] unlock id={} res={:?} stars={} shards={} lv={} unlocked={}/{}",
                        id,
                        res,
                        stars,
                        self.game.player.shards,
                        self.game.player.level,
                        self.game.skills.unlocked_count(),
                        game::skills::SKILLS.len()
                    );
                }
            }
            CmdAction::SiegeBuild(slot) => {
                // 建 vs 升的判定在 `ui::siege_build::act`（那里只调 game 的公开 API，
                // 没有第二套"够不够钱/能不能建"的判定）；文案也在那一处映射。
                let i = slot as usize;
                let act = crate::ui::siege_build::act(&mut self.game, i);
                self.ui
                    .siege_build_toast(i, &crate::ui::siege_build::flash_text(&act));
                #[cfg(not(target_arch = "wasm32"))]
                if std::env::var("XSJ_SIEGE_PROBE").is_ok() {
                    println!(
                        "[siege-build] slot={} act={:?} towers={}/{} gold={} gold_spent={}",
                        i,
                        act,
                        self.game.siege.tower_count(),
                        self.game.siege.max_tower_level(),
                        self.game.player.gold,
                        self.game.siege.gold_spent
                    );
                }
            }
            CmdAction::UpgradeFacility(k) => {
                // UI 不做第二套判定：能不能升、为什么升不了，全由引擎回答；
                // 失败码原样翻成人话挂成 toast（面板下方那条）
                if let Some(f) = game::Facility::from_index(k) {
                    let res = self.game.upgrade_facility(f);
                    if let Err(code) = res {
                        // 失败码 → 人话（唯一一处翻译在 ui::village_panel::reason_text）
                        self.ui.village_toast(ui::village_panel::reason_text(code));
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    if std::env::var("XSJ_VILLAGE_PROBE").is_ok() {
                        println!(
                            "[village] upgrade f={:?} -> {:?} lv={} gold={} shards={}",
                            f,
                            res,
                            self.game.village_level(f),
                            self.game.player.gold,
                            self.game.player.shards
                        );
                    }
                }
            }
            CmdAction::StartRun => {
                #[cfg(not(target_arch = "wasm32"))]
                let chain = std::env::var("XSJ_RUN_CHAIN").is_ok();
                #[cfg(not(target_arch = "wasm32"))]
                if chain {
                    let r = self.game.run_state();
                    println!(
                        "[run-chain] main: UiCmd::StartRun matched BEFORE phase={} seg={} run_t={:.2} seg_kill={} kills={}",
                        r.phase, r.seg, r.run_t, r.seg_kill, r.kills
                    );
                }
                self.game.start_run();
                #[cfg(not(target_arch = "wasm32"))]
                if chain {
                    let r = self.game.run_state();
                    println!(
                        "[run-chain] main: AFTER start_run phase={} seg={} run_t={:.2} seg_kill={} kills={} => phase==1 {}",
                        r.phase,
                        r.seg,
                        r.run_t,
                        r.seg_kill,
                        r.kills,
                        if r.phase == 1 { "PASS" } else { "FAIL" }
                    );
                }
            }
        }
    }
}

#[macroquad::main(window_conf)]
async fn main() {
    let mut app = App::new().await;
    // 素材/世界已全部就绪：放行加载页淡出（input::ready 内部 Once 保证只调一次）
    input::ready();

    #[cfg(not(target_arch = "wasm32"))]
    let autoshot: u32 = std::env::var("XSJ_AUTOSHOT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    #[cfg(not(target_arch = "wasm32"))]
    if autoshot > 0 {
        app.started = true;
    }
    // 验收探针：`XSJ_SKILLS_OPEN=1` 启动即打开技能换装面板（截图取证用；之后的开合
    // 走「技能」按钮 / `K` 键 / 面板内点击，全是真实路径）
    #[cfg(not(target_arch = "wasm32"))]
    if std::env::var("XSJ_SKILLS_OPEN").is_ok() {
        app.ui.skills_panel.toggle();
    }
    // 对话条验收（**native only**，`XSJ_*` 一律不许进 wasm 分支）：
    //   `XSJ_TALK=0..3` 开局走**真实交互路径**（`npc::interact` + `npc::advance_talk`）
    //   说第 N 句并推完打字 —— 截图里就能同时看到「【老闫】…」整条与右下 ▼。
    //   不直接写 `game.talk` 的手工值，全部走真接口。
    #[cfg(not(target_arch = "wasm32"))]
    if let Ok(v) = std::env::var("XSJ_TALK") {
        let line: u8 = v.trim().parse().unwrap_or(0);
        if let Some((idx, _)) = game::npc::nearest(&app.game) {
            let k: game::dialogue::NpcKind = app.game.npcs[idx].kind.into();
            app.game.talk_line[k.index() as usize] = line % game::dialogue::LINES_PER_NPC as u8;
            game::npc::interact(&mut app.game, idx);
            // 推完打字（真实的 dt 推进路径；native 的 `sfx` 是空函数）
            for _ in 0..240 {
                game::npc::advance_talk(&mut app.game, 0.05);
            }
            println!(
                "[talk-ui] npc={:?} line={} done={}",
                k,
                app.game.talk.as_ref().map(|t| t.line_i).unwrap_or(9),
                app.game.talk.as_ref().map(|t| t.done).unwrap_or(false)
            );
        }
    }
    // 商店面板验收（native only，与上面 `XSJ_SKILLS_OPEN` 同款）：
    //   `XSJ_SHOP_OPEN=1`      启动即打开商店面板（截图取证用）
    //   `XSJ_SHARDS=5000`      开局一次性补魂晶（真玩家靠打怪掉；截图里要能看到"买得起"那几行）
    //   `XSJ_SHOP_BUY="0:2,2:5"` 开局按 (id:次数) 走 **`Game::buy_shop`** 真实购买路径，
    //      只为把"Lv.2/5"与"已满级"两行都摆进同一张图（绝不直接写 `game.shop` 那个镜像）
    #[cfg(not(target_arch = "wasm32"))]
    if std::env::var("XSJ_SHOP_OPEN").is_ok() {
        app.ui.shop_panel.toggle();
    }
    // `XSJ_SHOP_TAB=1` 开局停在「装备铺」页（**native only**，只为截图/验收，
    // 走的仍是 `ShopHud::set_tab` 那条真接口，不直接改私有字段）
    #[cfg(not(target_arch = "wasm32"))]
    if let Ok(v) = std::env::var("XSJ_SHOP_TAB") {
        if let Ok(t) = v.trim().parse::<u8>() {
            app.ui.shop_panel.set_tab(t);
            println!("[shop-ui] inject tab => {}", app.ui.shop_panel.tab());
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    if let Ok(v) = std::env::var("XSJ_SHARDS") {
        if let Ok(n) = v.trim().parse::<u32>() {
            app.game.player.shards = n;
            println!("[shop-ui] inject shards => {}", app.game.player.shards);
        }
    }
    // `XSJ_GOLD=500` 开局补本关金币（E5 补给页花的是金币，不是魂晶）——
    // 与 `XSJ_SHARDS` 同款：只为让截图里同时存在"买得起 / 差 N 金 / 本局已购"三行
    #[cfg(not(target_arch = "wasm32"))]
    if let Ok(v) = std::env::var("XSJ_GOLD") {
        if let Ok(n) = v.trim().parse::<u32>() {
            app.game.player.gold = n;
            println!("[shop-ui] inject gold => {}", app.game.player.gold);
        }
    }
    // `XSJ_SHOP_BUY_BUFF="0,1"` 逐个走 **`UiCmd::ShopBuyBuff` → `ui_cmd_action` → `apply_cmd`
    // → `Game::buy_buff`** 的真实路径（native only）。证明补给页不是只有单测绿。
    #[cfg(not(target_arch = "wasm32"))]
    if let Ok(v) = std::env::var("XSJ_SHOP_BUY_BUFF") {
        for part in v.split(',') {
            if let Ok(id) = part.trim().parse::<u8>() {
                app.apply_cmd(UiCmd::ShopBuyBuff(id));
                if let Some(t) = app.ui.toasts_last() {
                    println!("[shop-ui] buy_buff id={} toast={}", id, t);
                }
            }
        }
        println!(
            "[shop-ui] after buff buys gold={} buffs={:?} hp={:.0}/{:.0}",
            app.game.player.gold,
            app.game.run_buffs,
            app.game.player.hp,
            app.game.player.hp_max_eff(),
        );
    }
    #[cfg(not(target_arch = "wasm32"))]
    if let Ok(v) = std::env::var("XSJ_SHOP_BUY") {
        for part in v.split(',') {
            let mut it = part.split(':');
            let id: u8 = it.next().and_then(|t| t.trim().parse().ok()).unwrap_or(255);
            let times: u32 = it.next().and_then(|t| t.trim().parse().ok()).unwrap_or(0);
            for _ in 0..times {
                // 走**真实分发**（`UiCmd::ShopBuy` → `ui_cmd_action` → `apply_cmd` → `Game::buy_shop`），
                // 不在这里直接调引擎：这样探针证明的是整条接线，而不是"我手写了一句 buy"
                app.apply_cmd(UiCmd::ShopBuy(id));
                if let Some(t) = app.ui.toasts_last() {
                    println!("[shop-ui] buy id={} toast={}", id, t);
                }
            }
        }
        println!(
            "[shop-ui] after buys lv={:?} shards={}",
            app.game.shop, app.game.player.shards
        );
    }
    // `XSJ_SHOP_BUY_GEAR="0,2"` 逐个走 **`UiCmd::ShopBuyGear` → 真实分发 → `Game::buy_gear`**，
    // 证明装备铺不是只有单测绿（native only，验收用；不改存档格式、不写盘）
    #[cfg(not(target_arch = "wasm32"))]
    if let Ok(v) = std::env::var("XSJ_SHOP_BUY_GEAR") {
        for part in v.split(',') {
            if let Ok(slot) = part.trim().parse::<u8>() {
                app.apply_cmd(UiCmd::ShopBuyGear(slot));
                if let Some(t) = app.ui.toasts_last() {
                    println!("[shop-ui] buy_gear slot={} toast={}", slot, t);
                }
            }
        }
        println!(
            "[shop-ui] after gear buys shards={} bag={} eq=({:?},{:?},{:?})",
            app.game.player.shards,
            app.game.player.items.len(),
            app.game.player.eq_weapon.as_ref().map(|i| i.name.clone()),
            app.game.player.eq_armor.as_ref().map(|i| i.name.clone()),
            app.game.player.eq_trinket.as_ref().map(|i| i.name.clone()),
        );
    }
    #[cfg(not(target_arch = "wasm32"))]
    if std::env::var("XSJ_PROBE").is_ok() {
        let w = &app.game.world;
        let mut roofs = 0;
        let mut woods = 0;
        let mut planks = 0;
        let mut sample = Vec::new();
        for tz in -12..24 {
            for tx in -12..24 {
                let h = w.height_at(tx, tz);
                for y in (h + 1)..(h + 8) {
                    match w.block(tx, y, tz) {
                        crate::world::Block::Roof
                        | crate::world::Block::RoofGrey
                        | crate::world::Block::RoofBrown => {
                            roofs += 1;
                            if sample.len() < 6 {
                                sample.push((tx, y, tz));
                            }
                        }
                        crate::world::Block::Wood => woods += 1,
                        crate::world::Block::Plank => planks += 1,
                        _ => {}
                    }
                }
            }
        }
        println!("[probe] roofs={} woods={} planks={} sample={:?}", roofs, woods, planks, sample);
    }
    #[cfg(not(target_arch = "wasm32"))]
    if std::env::var("XSJ_WATER").is_ok() {
        // 找到最近的水域，站到岸边 4 格处，相机对准水面（验证浅滩/水波）
        let p0 = app.game.player.pos;
        let mut found: Option<(i32, i32)> = None;
        'outer: for r in 2..260i32 {
            for dz in -r..=r {
                for dx in -r..=r {
                    if dx.abs() != r && dz.abs() != r {
                        continue;
                    }
                    let x = p0.x as i32 + dx;
                    let z = p0.z as i32 + dz;
                    let hh = app.game.world.height_at(x, z);
                    if app.game.world.block(x, hh, z) == crate::world::Block::Water {
                        found = Some((x, z));
                        break 'outer;
                    }
                }
            }
        }
        if let Some((wx, wz)) = found {
            let dir = vec2(p0.x - wx as f32, p0.z - wz as f32).normalize_or_zero();
            let (sx, sz) = (wx as f32 + dir.x * 3.5, wz as f32 + dir.y * 3.5);
            let sy = app.game.world.surface_y(sx, sz);
            app.game.player.pos = vec3(sx, sy, sz);
            app.cam.center = vec2(sx, sz) * art::TILE as f32;
            println!("[water] shore=({:.1},{:.1}) water=({},{})", sx, sz, wx, wz);
        } else {
            println!("[water] not found in 260 tiles");
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    if std::env::var("XSJ_VILLAGE").is_ok() {
        // 传送到村庄中心，检查 2D 下房子的表现
        let y = app.game.world.surface_y(1.5, 9.5);
        app.game.player.pos = vec3(1.5, y, 9.5);
        app.cam.center = vec2(1.5, 9.5) * art::TILE as f32;
    }
    #[cfg(not(target_arch = "wasm32"))]
    if std::env::var("XSJ_NIGHT").is_ok() {
        app.game.day = 0.85; // 夜晚
    }
    #[cfg(not(target_arch = "wasm32"))]
    if std::env::var("XSJ_BOSS").is_ok() {
        let p = app.game.player.pos;
        app.game.monsters.push(game::Monster {
            id: 9999,
            kind: game::MonsterKind::Boss,
            pos: vec3(p.x + 4.0, p.y, p.z + 1.0),
            // XSJ_BOSS_HP=0.15 可让 BOSS 直接以 15% 血出场，用于三阶段/冲击波验收
            hp: 620.0
                * std::env::var("XSJ_BOSS_HP")
                    .ok()
                    .and_then(|v| v.parse::<f32>().ok())
                    .unwrap_or(0.7742),
            hp_max: 620.0,
            elite: false,
            treasure: false,
            state: game::AiState::Chase,
            anim: 0.0,
            atk_cd: 1.0,
            vel: Vec3::ZERO,
            yaw: 0.0,
            state_t: 0.0,
            wander: 0.0,
            hurt: 0.0,
            atk_wind: 0.0,
            size: 2.1,
            dead_t: 0.0,
            bob: 0.0,
            home: p,
            enraged: false,
            leg: 0,
            frenzy: false,
            wave_cd: 8.0,
            wave_warn: 0.0,
            flee_cd: 0.0,
            flash: 0.0,
        });
    }
    // native 验收：`XSJ_SIM_CLEAR=1` 开局直接通关（模拟 boss 被打死）——
    // 用来验证「通关后先看到的是结算面板，还是被自动回大厅盖掉」。
    #[cfg(not(target_arch = "wasm32"))]
    if std::env::var("XSJ_SIM_CLEAR").is_ok() {
        app.ui.lobby = false;
        app.game.start_run();
        println!("[sim-clear] init: start_run phase={}", app.game.run_state().phase);
    }

    // 长跑/压测要直接在关卡里，不能停在菜单（菜单是 UI 密集但**世界时停**的状态，
    // 拿它测 fps 没有意义：`stress.sh` 全程停在 `lobby` 会把最低 fps 从 30+ 拉到 13）。
    // native 验收：`XSJ_TREASURE=1` 把玩家 14 格内 2 只怪强制变宝箱怪（验「宝」标记与逃跑）
    #[cfg(not(target_arch = "wasm32"))]
    if std::env::var("XSJ_TREASURE").is_ok() {
        let p0 = app.game.player.pos;
        // 按距离排序后取最近的两只，保证它们在屏幕里（不然截图上根本看不到）
        let mut order: Vec<(usize, f32)> = app
            .game
            .monsters
            .iter()
            .enumerate()
            .filter(|(_, m)| m.kind != game::MonsterKind::Boss)
            .map(|(i, m)| (i, crate::game::flat_dist(m.pos, p0)))
            .collect();
        order.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
        let mut n = 0;
        for (i, d) in order.into_iter().take(2) {
            if d < 16.0 {
                game::monster::promote_to_treasure(&mut app.game.monsters[i]);
                n += 1;
            }
        }
        println!("[treasure] 强制提升 {n} 只怪为宝箱怪");
    }

    // native 验收：`XSJ_ELITE=1` 开局把附近 3 只怪强制提升成精英（验头顶「精英」标记）
    #[cfg(not(target_arch = "wasm32"))]
    if std::env::var("XSJ_ELITE").is_ok() {
        let mut n = 0;
        let p0 = app.game.player.pos;
        for i in 0..app.game.monsters.len() {
            if n >= 3 {
                break;
            }
            // 只提升**玩家 14 格内**的：不然提到的是地图另一头的怪，截图上根本看不到
            let d = crate::game::flat_dist(app.game.monsters[i].pos, p0);
            if app.game.monsters[i].kind != game::MonsterKind::Boss && d < 14.0 {
                game::monster::promote_to_elite(&mut app.game.monsters[i]);
                println!("[elite] 提升 #{} 距离 {:.1} 格", app.game.monsters[i].id, d);
                n += 1;
            }
        }
        println!("[elite] 强制提升 {n} 只怪为精英");
    }

    // native 验收：`XSJ_WALK_MAP=1` 打印玩家周围 ±10 格的可走性（`#`=挡路）
    // 用来挑"目标在墙里 / 目标在墙那边"的坐标，验自动寻路真的绕障。
    #[cfg(not(target_arch = "wasm32"))]
    if std::env::var("XSJ_WALK_MAP").is_ok() {
        let (px, pz) = (app.game.player.pos.x, app.game.player.pos.z);
        let (cx, cz) = (px.floor() as i32, pz.floor() as i32);
        println!("[walk-map] player cell=({cx},{cz})  #=挡住 .=可走 P=玩家");
        for dz in -10..=10 {
            let mut line = String::new();
            for dx in -10..=10 {
                let (x, z) = (cx + dx, cz + dz);
                let ch = if dx == 0 && dz == 0 {
                    'P'
                } else if app.game.world.walkable(x as f32 + 0.5, z as f32 + 0.5) {
                    '.'
                } else {
                    '#'
                };
                line.push(ch);
            }
            println!("[walk-map] {line}");
        }
    }

    // native 验收：XSJ_AUTO_GO="x,z" 开局就自动走向该点（走真实 `auto_walk_to` 路径），
    // 用 `[autoshot] player=(x,z)` 的首尾坐标差证明"它真的在走"。
    #[cfg(not(target_arch = "wasm32"))]
    if let Ok(v) = std::env::var("XSJ_AUTO_GO") {
        let mut it = v.split(',');
        if let (Some(x), Some(z)) = (it.next(), it.next()) {
            if let (Ok(x), Ok(z)) = (x.trim().parse::<f32>(), z.trim().parse::<f32>()) {
                app.game.auto_walk_to(x, z);
                println!("[auto-go] target=({x:.1},{z:.1}) from=({:.1},{:.1})",
                    app.game.player.pos.x, app.game.player.pos.z);
            }
        }
    }
    // native 验收：`XSJ_BOARD=1` 直接开局打开排行榜（不必靠点注入，几何改动可以肉眼验）
    // native 验收：`XSJ_QUEST_OPEN=1` 开局把任务卡展开（验「自动前往」按钮/箭头排版）
    #[cfg(not(target_arch = "wasm32"))]
    if std::env::var("XSJ_QUEST_OPEN").is_ok() {
        crate::ui::quest::set_expanded(true);
    }
    #[cfg(not(target_arch = "wasm32"))]
    if std::env::var("XSJ_BOARD").is_ok() {
        app.ui.board_open = true;
    }
    #[cfg(not(target_arch = "wasm32"))]
    if std::env::var("XSJ_BOARD_REMOTE").is_ok() {
        app.ui.board_open = true;
        app.ui.set_board_tab_for_probe(1);
    }
    #[cfg(not(target_arch = "wasm32"))]
    if std::env::var("XSJ_NO_LOBBY").is_ok() {
        app.ui.lobby = false;
    }
    #[cfg(not(target_arch = "wasm32"))]
    if std::env::var("XSJ_MAP").is_ok() {
        app.ui.map_open = true;
    }
    #[cfg(not(target_arch = "wasm32"))]
    if std::env::var("XSJ_ACH").is_ok() {
        app.ui.stats_open = true;
        app.game.kills = 12;
        app.game.player.gold = 620;
        app.game.player.level = 6;
    }
    #[cfg(not(target_arch = "wasm32"))]
    if std::env::var("XSJ_GEAR").is_ok() {
        use game::{Item, ItemKind};
        app.ui.stats_open = true;
        for (kind, q, pow, name) in [
            (ItemKind::Weapon, 2u8, 12.0f32, "龙牙"),
            (ItemKind::Armor, 1, 7.0, "锁子甲"),
            (ItemKind::Trinket, 0, 3.0, "木戒"),
        ] {
            app.game.player.acquire_item(Item {
                kind,
                quality: q,
                power: pow,
                name: name.to_string(),
                affixes: game::Affix::roll(q),
            });
        }
        for i in 0..4 {
            app.game.player.acquire_item(Item {
                kind: ItemKind::Weapon,
                quality: 0,
                power: 1.0 + i as f32,
                name: "铁剑".to_string(),
                affixes: game::Affix::roll(0),
            });
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    if std::env::var("XSJ_PANEL").is_ok() {
        app.ui.stats_open = true;
        app.game.player.gold = 137;
        app.game.player.shards = 9;
        app.game.player.weapon_lv = 2;
        app.game.player.gear_lv = 1;
        app.game.kills = 7;
    }
    // 背包面板截图态：塞几件有词条的装备（`acquire_item` 会自动穿更强的，
    // 换下来的旧件落进背包 —— 正好是玩家真实看到的样子），然后开面板。
    #[cfg(not(target_arch = "wasm32"))]
    if std::env::var("XSJ_BAG").is_ok() {
        use game::{Item, ItemKind};
        for (kind, q, pow, name) in [
            (ItemKind::Weapon, 2u8, 12.0f32, "龙牙剑"),
            (ItemKind::Armor, 1, 7.0, "锁子甲"),
            (ItemKind::Trinket, 1, 4.0, "银戒"),
            (ItemKind::Weapon, 1, 8.0, "精铁长刀"),
            (ItemKind::Armor, 0, 3.0, "破布衣"),
            (ItemKind::Trinket, 2, 9.0, "深渊护符"),
            (ItemKind::Weapon, 0, 5.0, "锈剑"),
            (ItemKind::Armor, 2, 11.0, "龙鳞胸甲"),
        ] {
            app.game.player.acquire_item(Item {
                kind,
                quality: q,
                power: pow,
                name: name.to_string(),
                affixes: game::Affix::roll(q),
            });
        }
        app.ui.toggle_bag();
    }
    // 村庄设施面板截图态：`XSJ_VILLAGE_PANEL=rich|poor|max`
    //   rich → 资源充裕（全部按钮亮）;  poor → 全部灰显但花费照写;
    //   max  → 铁匠铺先升满（走真引擎 `upgrade_facility`，不是硬塞等级），
    //          再把钱花到"祭坛差魂晶"的状态 → 一张图同时有 满级/可升/灰显 三态。
    // 打开方式走 `Ui::toggle_village`（与 HUD 按钮同一条路径）。
    #[cfg(not(target_arch = "wasm32"))]
    if let Ok(mode) = std::env::var("XSJ_VILLAGE_PANEL") {
        match mode.as_str() {
            "poor" => {
                app.game.player.gold = 800;
                app.game.player.shards = 5;
            }
            "max" => {
                app.game.player.gold = 60000;
                app.game.player.shards = 300;
                for _ in 0..3 {
                    let _ = app.game.upgrade_facility(game::Facility::Forge);
                }
                // 升完把资源压到"猎人小屋买得起、祭坛差魂晶"的量级
                app.game.player.gold = 3000;
                app.game.player.shards = 10;
            }
            _ => {
                app.game.player.gold = 20000;
                app.game.player.shards = 200;
            }
        }
        app.ui.toggle_village();
        // 打印本帧几何：截图脚本按这个坐标注入点击（不手算）
        let s = ui::theme::ui_scale();
        let lay = ui::village_panel::layout(screen_width(), screen_height(), s);
        println!(
            "[village-panel] mode={} size={}x{} s={:.2} rect={:?}",
            mode,
            screen_width(),
            screen_height(),
            s,
            lay.rect
        );
        for i in 0..ui::village_panel::ROWS {
            let (bx, by, bw, bh) = lay.btn_rect(i);
            println!(
                "[village-panel] btn{} center={:.0},{:.0} rect={:.1},{:.1},{:.1},{:.1}",
                i,
                bx + bw * 0.5,
                by + bh * 0.5,
                bx,
                by,
                bw,
                bh
            );
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    if std::env::var("XSJ_BANNER").is_ok() {
        app.game
            .show_banner("深渊领主 出现", "它在西北方向的荒野中苏醒");
    }
    #[cfg(not(target_arch = "wasm32"))]
    let sim: Option<String> = std::env::var("XSJ_SIM").ok();
    // 临时探针（验收后删除）：每 30 帧打一行档位状态，证明"量化把降档抹掉"
    #[cfg(not(target_arch = "wasm32"))]
    // 验收命令统一用 XSJ_PROBE=1，所以它也要能开 [scale] 行（XSJ_SCALE_PROBE 保留为旧名）
    let scale_probe = std::env::var("XSJ_SCALE_PROBE").is_ok() || std::env::var("XSJ_PROBE").is_ok();
    let mut fr: u32 = 0;
    // 压测仪器：跳过前 60 帧预热后累计真实帧耗时（比 get_fps() 的整秒粒度更细）
    // 只在 native 探针里被读（wasm 下整块 cfg 掉，否则会有 never-read 警告）
    #[cfg(not(target_arch = "wasm32"))]
    let mut ft_acc: f64 = 0.0;
    #[cfg(not(target_arch = "wasm32"))]
    let mut ft_n: u64 = 0;

    // ---- 相机抖动探针（native only）：`[cam]` 行 ----
    // 开法：XSJ_CAM_PROBE=1（或已有的 XSJ_PROBE=1，经 scale_probe 复用），另外**跑 XSJ_SIM
    // 时自动开** —— 相机手感验收就是"同 seed 走 600 帧看 judder"，不该再多记一个开关。
    #[cfg(not(target_arch = "wasm32"))]
    let cam_probe = std::env::var("XSJ_CAM_PROBE").is_ok() || scale_probe || sim.is_some();
    // 相机"完全静止"的判据（世界像素）：远低于 1 个屏幕像素，视觉上零位移。
    #[cfg(not(target_arch = "wasm32"))]
    const CAM_STEP_EPS: f32 = 1e-4;
    // 最近 60 帧的相机位移长度（judder = 它们的标准差）—— 直接用**确定性计数**，
    // 不碰 ft_ms（本机 llvmpipe 的帧时间噪声 ±2 倍，拿它下结论必错）。
    #[cfg(not(target_arch = "wasm32"))]
    let mut cam_steps: std::collections::VecDeque<f32> = std::collections::VecDeque::with_capacity(64);

    loop {
        fr = fr.wrapping_add(1);
        // `XSJ_SIM_CLEAR`：跑到第 60 帧再把这一局「打死 BOSS」→ 模拟真实通关（此时 UI 已观察过 Seg 阶段）
        #[cfg(not(target_arch = "wasm32"))]
        if std::env::var("XSJ_SIM_CLEAR").is_ok() {
            if fr == 60 {
                app.game.debug_force_clear();
                // 别让残留小怪在截图窗口里把玩家打死（会叠死亡遮罩）
                app.game.player.invuln_t = 30.0;
                println!("[sim-clear] frame60 phase={} kills={}", app.game.run_state().phase, app.game.kills);
            }
            if fr % 30 == 0 {
                let rs = app.game.run_state();
                println!("[sim-clear] fr={} phase={} run_t={:.2} dead={} lv={} seg_need={}", fr,
                    rs.phase, rs.run_t, app.game.player.dead, app.game.level, rs.seg_need);
            }
        }
        // 输入层帧号：`click_point()` 的帧内粘性 + 原生注入探针的帧号比对都读它
        input::begin_frame();
        let real_dt = get_frame_time();
        #[cfg(not(target_arch = "wasm32"))]
        {
            if fr > 60 {
                ft_acc += real_dt as f64;
                ft_n += 1;
            }
        }
        let dt = FIXED_DT.with(|v| *v).unwrap_or_else(|| real_dt.clamp(0.0005, 0.05));

        #[cfg(not(target_arch = "wasm32"))]
        if let Some(k) = &sim {
            // 移动模式：w/s/a/d = 单向直线（原有）；另外两个是**相机手感取证**专用的节奏 ——
            // 匀速直线跑再久，相机位移也是常量（step 恒定 → judder 恒 0），量不出"抖"；
            // 真正的抖动来自**速度不连续**（启停、撞墙滑动、微调站位），所以补这两种：
            //   burst  = 走走停停（15 走 / 8 停 / 7 走 / 7 停，37 帧循环）
            //   wiggle = 每 24 帧反向（玩家原地左右来回约 ±50px = 微调站位/贴墙滑动的手感）
            let d = match k.as_str() {
                "w" => vec2(0.0, -1.0),
                "s" => vec2(0.0, 1.0),
                "a" => vec2(-1.0, 0.0),
                "d" => vec2(1.0, 0.0),
                "burst" => {
                    let t = fr % 37;
                    if t < 15 || (23..30).contains(&t) {
                        vec2(0.0, -1.0)
                    } else {
                        Vec2::ZERO
                    }
                }
                // 24 帧换一次向：够玩家把速度提满、单边走出约 50 像素再折回（幅度仍 < 死区）——
                // 这正是"在怪堆里左右微调站位/贴着墙滑动"的真实位移形态（幅度仍在死区内）
                "wiggle" => {
                    if (fr / 24) % 2 == 0 {
                        vec2(1.0, 0.0)
                    } else {
                        vec2(-1.0, 0.0)
                    }
                }
                _ => Vec2::ZERO,
            };
            app.game.set_move_input(d);
            if std::env::var("XSJ_FIGHT").is_ok() {
                app.game.request_attack();
                if fr % 45 == 0 {
                    app.game.request_skill(1 + (fr / 45) as u8 % 3);
                }
            }
        }

        // 特效取证：在指定帧放技能，随后几帧截图
        #[cfg(not(target_arch = "wasm32"))]
        if std::env::var("XSJ_RING").is_ok() {
            if fr == 60 {
                app.game.request_skill(1);
            }
            if fr == 90 {
                app.game.request_skill(2);
            }
            if fr == 120 {
                app.game.request_skill(4);
            }
        }

        // 守村建塔验收：`XSJ_SIEGE_GOLD=900` 开局一次性补一份金币（native only）。
        // 真玩家靠打怪攒钱，60 秒探针跑不出 300 金；这里只是让"点按钮 → 真扣钱"能被看到。
        #[cfg(not(target_arch = "wasm32"))]
        {
            use std::sync::OnceLock;
            static GOLD_DONE: OnceLock<()> = OnceLock::new();
            if GOLD_DONE.get().is_none() {
                if let Ok(v) = std::env::var("XSJ_SIEGE_GOLD") {
                    if let Ok(n) = v.trim().parse::<u32>() {
                        let got = app.game.add_gold(n);
                        println!(
                            "[siege-build] inject gold +{} (got {}) => {}",
                            n, got, app.game.player.gold
                        );
                    }
                }
                let _ = GOLD_DONE.set(());
            }
        }

        // 相机探针需要"本帧推进前"的中心（step = 本帧相机位移长度）
        #[cfg(not(target_arch = "wasm32"))]
        let cam_prev = app.cam.center;
        app.update(dt);
        app.draw();

        // ---- 相机手感探针：`[cam]` 行（每 60 帧一条，native only）----
        // 列义（全部是世界像素 / 确定性计数，不看 ft_ms）：
        //   gap  = 玩家与相机中心的距离（gapx/gapy = 逐轴分量）；死区生效后它应常驻在 dead 附近
        //   step = 本帧相机位移长度（相机挪了多少）
        //   judder = 最近 60 帧 step 的**标准差** ← 抖动的直接度量（死区生效后应显著下降）
        //   dead = 当前死区半径（世界像素）
        //   zero = 最近 60 帧里 step≈0（相机完全静止）的帧占比
        //   avg  = 最近 60 帧 step 的均值 = 每帧相机平均挪多少（抖动总量：越小画面越稳）
        #[cfg(not(target_arch = "wasm32"))]
        if cam_probe {
            let step = (app.cam.center - cam_prev).length();
            cam_steps.push_back(step);
            if cam_steps.len() > 60 {
                cam_steps.pop_front();
            }
            if fr % 60 == 0 {
                let n = cam_steps.len() as f32;
                let mean = cam_steps.iter().sum::<f32>() / n.max(1.0);
                let var = cam_steps
                    .iter()
                    .map(|s| (s - mean) * (s - mean))
                    .sum::<f32>()
                    / n.max(1.0);
                let player_w = vec2(app.game.player.pos.x, app.game.player.pos.z) * TILE as f32;
                let d = player_w - app.cam.center;
                let zero = cam_steps.iter().filter(|s| **s < CAM_STEP_EPS).count() as f32 / n.max(1.0);
                println!(
                    "[cam] fr={} gap={:.1} gapx={:.1} gapy={:.1} step={:.2} judder={:.3} dead={:.1} zero={:.2} avg={:.2}",
                    fr,
                    d.length(),
                    d.x.abs(),
                    d.y.abs(),
                    step,
                    var.sqrt(),
                    cam_dead_zone(screen_height(), app.cam.zoom),
                    zero,
                    mean
                );
            }
        }


        // 分辨率档探针。列名对 ops-deploy 的 `scripts/dyn-audit.sh` 是契约：只许追加不许改名。
        // `idx=` 与 `lvl=` 同值保留（两套解析都要能读到）；`alloc=` 本帧是否新建过 RT，
        // `total=` 进程累计 glTexImage2D 张数（池化生效时全程数个位数），`pool=` 池里已建档档位数。
        #[cfg(not(target_arch = "wasm32"))]
        // 建档/切档那一帧也打一行（alloc=1）→ 这是"池化生效"的硬证据
        if scale_probe && (fr % 30 == 0 || fr == 1 || app.gfx.alloc_frame()) {
            println!(
                "[scale] fr={} idx={} lvl={} k={:.3} scale={:.3} scene={:.3} zoom={:.2} rt_px={} \
                 fx={} hz={} target={} fps={} alloc={} total={} light_px={} pool={} comp={} \
                 gain={:.2} dpi={:.2} phys={}x{} frozen={} budget={} hz_src={}",
                fr,
                app.gfx.lvl,
                app.gfx.lvl,
                app.gfx.lvl_k(),
                app.gfx.scene_scale,
                app.gfx.scene_scale,
                app.cam.zoom,
                app.gfx.rt_px() as u32,
                app.gfx.fx_level(),
                app.gfx.screen_hz as u32,
                app.gfx.target_fps as u32,
                app.fps_smooth as u32,
                app.gfx.alloc_frame() as u32,
                app.gfx.alloc_total(),
                app.gfx.light_px() as u32,
                app.gfx.pool_slots(),
                (app.gfx.comp_scale() * 100.0) as u32,
                app.gfx.gain_last(),
                app.gfx.dpi(),
                app.gfx.rt_dims().0,
                app.gfx.rt_dims().1,
                (!app.gfx.dyn_on()) as u32,
                (app.gfx.budget() / 1000.0) as u32,
                hz_src()
            );
        }

        // ---- 分段计时探针：`[gpu]` 行（XSJ_GPU_PROBE=1，每 60 帧一行）----
        // 列义：scene/light/comp/hud = 各趟**命令记录**的 CPU 毫秒（滑动均值）；
        //       rest = ft − 四段之和 = 帧末提交/GPU 执行/交换缓冲/垂直同步 ≈ GPU 侧成本；
        //       ft = 1000/fps（实测帧时间）；lights/tris = 本帧光源数与世界三角形数。
        // `gpu_timer=` 说明见报告：miniquad 0.4.11 的 ElapsedQuery 是空实现
        // （is_supported() 直接 unimplemented!()，glGetQueryObjectiv 的 JS 胶水调用了
        //  WebGL 里不存在的 gl.getQueryObject），所以真机 GPU 计时探针拿不到数，只能给
        //  "rest" 这个上界估计。要真 GPU ms 得动 web/index.html 加一个 JS 函数。
        // 顿帧/手感探针：**确定性计数**（每秒累计顿帧 ms），不依赖 ft_ms（本机噪声 ±2 倍）
        if app.gpu_probe && fr % 60 == 0 && fr > 0 {
            println!(
                "[hitstop] hits={} used_ms={:.0} budget_ms={:.0} hitstop_t={:.3} shake={:.2} mobs={} hp_sum={:.0}",
                app.hit_count,
                app.hitstop_used_ms,
                HITSTOP_BUDGET_MS,
                app.hitstop_t,
                app.shake_scale,
                app.game.monsters.len(),
                app.game.monsters.iter().map(|m| m.hp).sum::<f32>()
            );
        }
        if app.gpu_probe && fr % 60 == 0 && fr > 0 {
            let ft = if app.fps_smooth > 1.0 { 1000.0 / app.fps_smooth } else { 0.0 };
            let (chunks, tris) = app.game.world.stats();
            // GPU 四段（真机可用；native/无扩展 = -1 → gpu_timer=unavailable）
            let g = [gpu_timer(0, 2), gpu_timer(1, 2), gpu_timer(2, 2), gpu_timer(3, 2)];
            let gpu_ok = g.iter().all(|v| *v >= 0.0);
            println!(
                "[gpu] scene={:.2} light={:.2} comp={:.2} hud={:.2} rest={:.2} ft={:.2} \
                 gpu_timer={} g_scene={:.2} g_light={:.2} g_comp={:.2} g_hud={:.2} \
                 fps={:.1} lights={} tris={} chunks={} calls={} alloc={} total={} pool={}",
                app.gp_scene,
                app.gp_light,
                app.gp_comp,
                app.gp_hud,
                (ft - (app.gp_scene + app.gp_light + app.gp_comp + app.gp_hud)).max(0.0),
                ft,
                if gpu_ok { "ok" } else { "unavailable" },
                g[0].max(0.0),
                g[1].max(0.0),
                g[2].max(0.0),
                g[3].max(0.0),
                app.fps_smooth,
                app.dbg_lights,
                tris,
                chunks,
                app.gfx.batch_switches(),
                app.gfx.alloc_frame() as u32,
                app.gfx.alloc_total(),
                app.gfx.pool_slots()
            );
        }

        #[cfg(not(target_arch = "wasm32"))]
        if autoshot > 0 && fr == autoshot {
            let path = std::env::var("XSJ_SHOT").unwrap_or_else(|_| "/tmp/xsj_shot.png".to_string());
            let img = get_screen_data();
            img.export_png(&path);
            println!("[autoshot] export_png -> {}", path);
            let (chunks, tris) = app.game.world.stats();
            // 进程内存（native 诊断用，查泄漏）
            #[cfg(not(target_arch = "wasm32"))]
            let rss = std::fs::read_to_string("/proc/self/status")
                .ok()
                .and_then(|s| {
                    s.lines()
                        .find(|l| l.starts_with("VmRSS:"))
                        .and_then(|l| l.split_whitespace().nth(1).and_then(|v| v.parse::<u32>().ok()))
                })
                .unwrap_or(0);
            #[cfg(target_arch = "wasm32")]
            let rss: u32 = 0;
            println!("[autoshot] rss={}KB", rss);
            let ft_ms = if ft_n > 0 { ft_acc * 1000.0 / ft_n as f64 } else { 0.0 };
            println!(
                "[autoshot] perf fpss={} ft_ms={:.2} fps_eq={:.1} n={} fix_dt={} scale={:.2}",
                get_fps(),
                ft_ms,
                if ft_ms > 0.0 { 1000.0 / ft_ms } else { 0.0 },
                ft_n,
                if FIXED_DT.with(|v| v.is_some()) { 1 } else { 0 },
                app.gfx.scene_scale
            );
            println!(
                "[autoshot] screen={}x{} dpi={:.2}",
                screen_width(),
                screen_height(),
                screen_dpi_scale()
            );
            println!(
                "[autoshot] tier={} q={:.2} chunks={} tris={} mobs={} fps={} player=({:.1},{:.1}) cam=({:.0},{:.0}) chests={} portals={}",
                app.dev_tier,
                app.art.quality,
                chunks,
                tris,
                app.game.monsters.len(),
                get_fps(),
                app.game.player.pos.x,
                app.game.player.pos.z,
                app.cam.center.x,
                app.cam.center.y,
                app.game.chests.len(),
                app.game.portals.len()
            );
            println!(
                "[autoshot] gfx_en={} q={} lights={} amb=({:.2},{:.2},{:.2}) day={:.2} water={} bphase={} hz={} target={} lvl={}/{} dyn={:.2} k={:.2} scene={:.3} rt_px={}K fx={}",
                app.gfx.enabled,
                app.gfx.quality as u32,
                app.dbg_lights,
                app.lights.ambient.r,
                app.lights.ambient.g,
                app.lights.ambient.b,
                app.game.day,
                app.dbg_water,
                app.game.boss_phase(),
                app.gfx.screen_hz as u32,
                app.gfx.target_fps as u32,
                app.gfx.lvl,
                gfx::LVL_MIN,
                app.gfx.dyn_ratio(app.cam.zoom),
                app.gfx.lvl_k(),
                app.gfx.scene_scale,
                (app.gfx.rt_px() / 1000.0) as u32,
                app.gfx.fx_level()
            );
            // 特效档是不是真的生效：水面高光条条数（fx_level≥1 必须为 0）
            println!(
                "[autoshot] fx stripes={} clouds={} light_filter={}",
                app.dbg_water_stripes,
                if app.gfx.fx_level() < 1 && !NO_CLOUDS.with(|v| *v) { 1 } else { 0 },
                if app.gfx.fx_level() >= 3 { "nearest" } else { "linear" }
            );
            std::process::exit(0);
        }

        next_frame().await;
    }
}

fn window_conf() -> macroquad::conf::Conf {
    // native 调试：XSJ_SIZE=414x896 可指定窗口尺寸（用于验证竖屏布局）
    #[cfg(not(target_arch = "wasm32"))]
    let (ww, wh) = std::env::var("XSJ_SIZE")
        .ok()
        .and_then(|v| {
            let mut it = v.split('x');
            Some((
                it.next()?.parse::<i32>().ok()?,
                it.next()?.parse::<i32>().ok()?,
            ))
        })
        .unwrap_or((1024, 600));
    #[cfg(target_arch = "wasm32")]
    let (ww, wh) = (1024, 600);
    macroquad::conf::Conf {
        miniquad_conf: macroquad::miniquad::conf::Conf {
            window_title: "XIAOYU WORLD".to_owned(),
            window_width: ww,
            window_height: wh,
            high_dpi: true,
            sample_count: 1,
            ..Default::default()
        },
        update_on: None,
        default_filter_mode: FilterMode::Nearest,
        draw_call_vertex_capacity: 60_000,
        draw_call_index_capacity: 90_000,
    }
}
