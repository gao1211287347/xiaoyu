//! 触控输入桥：读取 index.html 里 DOM 触控层的状态。
//!
//! 为什么不用 macroquad 的 `touches()`：在部分移动端 WebView / 浏览器里，
//! touch 事件不会落到 canvas 上（被容器拦截或 pointer 事件模型不同），
//! 导致 `touches()` 始终为空 —— 表现为"屏幕上所有按钮都点不动"。
//! 这里改用原生 DOM 的 pointerdown/pointermove，由 JS 写入全局位，
//! Rust 每帧轮询。可靠性最高，且不影响桌面鼠标/键盘。

use macroquad::prelude::*;

#[cfg(target_arch = "wasm32")]
#[link(wasm_import_module = "env")]
extern "C" {
    fn xsj_btn_bits() -> u32;
    /// 坐标桥：`(x, y)` 是这一次 pointerdown 的 client 坐标；`seq` 每点一次 +1。
    /// 用 seq 而不是「按住位」判定，是为了让按住不重复触发（一次性语义）。
    fn xsj_tap_x() -> f32;
    /// 全区榜：提交一次成绩（数值参数，JSON 在 JS 侧拼；不阻塞游戏）
    fn xsj_board_submit(level: u32, stars: u32, run_t_x10: u32, kills: u32, combo: u32);
    /// 全区榜：请求第 `level` 关的前 20 名（异步，结果由 `xsj_board_read` 取）
    fn xsj_board_fetch(level: u32);
    /// 全区榜：把已拿到的 JSON 复制进 wasm 内存，返回实际字节数（可能 > cap）
    fn xsj_board_read(ptr: *mut u8, cap: usize) -> usize;
    /// 把**引擎自己认为的屏幕尺寸**告诉 JS（每帧一次；变了才真发）。
    /// 手机点击换算必须按这个空间走 —— `canvas.width`（设备像素）与 `screen_width()`
    /// 在部分 WebView 上并不相等，硬套 dpr 会算错（2026-12-13 真机"点背包打开地图"）。
    fn xsj_screen(w: i32, h: i32);
    /// 把小地图矩形（引擎坐标）告诉 JS：`#btn-map` 那个 DOM 热区要**精确盖在小地图上**。
    /// 早先它是 `right:0 top:0 30vw×16vh` —— 在 414 宽屏上覆盖 y0..143，
    /// 正好把 HUD 的「背包」按钮（y≈120）盖住，于是"点背包却打开了地图"（2026-12-13 真机）。
    fn xsj_map_zone(x: i32, y: i32, w: i32, h: i32);
    /// 告诉 JS「现在有面板/大厅挡着」→ 长按类热区（摇杆/攻击/技能/小地图/属性）**让位**。
    /// 否则 `#stick-zone`（左下 46vw×46vh）会盖住大厅的「开始/背包」和面板底部，真机上点它们等于推摇杆。
    fn xsj_ui_blocking(v: u32);
    /// 把 UI 状态字符串（如 `lobby=1 bag=0 shop=0 …`）推给 JS，**只给自动化测试断言用**。
    /// 直接在 wasm 线性内存里读，所以传 (ptr, len)。
    fn xsj_state(ptr: *const u8, len: usize);
    fn xsj_tap_y() -> f32;
    fn xsj_tap_seq() -> u32;
    fn xsj_stick_x() -> f32;
    fn xsj_stick_y() -> f32;
    fn xsj_talk_visible(v: i32);
    fn xsj_set_rect(idx: u32, x: f32, y: f32, w: f32, h: f32);
    fn xsj_sfx(id: u32);
    fn xsj_vibrate(ms: u32);
    fn xsj_char_read(ptr: *mut u8, cap: usize) -> usize;
    fn xsj_device_tier() -> u32;
    /// 把当前帧率推给 JS（诊断面板读 window.__xsjFps）
    fn xsj_push_fps(x100: u32);
    /// 把当前画质档推给 JS（诊断面板读 window.__xsjQuality，之前漏了推送所以显示 ?）
    fn xsj_push_quality(q: u32);
    fn xsj_choice_read(ptr: *mut u8, cap: usize) -> usize;
    /// 切换加载页阶段文案（2=生成高清素材 3=准备角色 4=生成世界）
    fn xsj_stage(id: u32);
    /// 素材/世界全部就绪，放行加载页淡出
    fn xsj_ready();
}

/// 加载页阶段：换 `#l-stage` 文案（只在预加载阶段调用）
pub fn stage(id: u32) {
    #[cfg(target_arch = "wasm32")]
    unsafe {
        xsj_stage(id);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = id;
    }
}

/// 通知网页"可以淡出了"。门闩在 JS 侧：调用之前加载页不消失。
/// 内部用 Once 保证只真正触发一次。
pub fn ready() {
    #[cfg(target_arch = "wasm32")]
    {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| unsafe { xsj_ready() });
    }
}

/// 设备能力档位：0 低 / 1 中 / 2 高（由 JS 侧探测 DPR/核数/内存/GPU 型号得出）
/// 把平滑后的帧率推给网页（千分位整数，避免 f32 跨语言精度问题）
pub fn push_fps(fps: f32) {
    #[cfg(target_arch = "wasm32")]
    unsafe {
        xsj_push_fps((fps.clamp(0.0, 240.0) * 100.0) as u32);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = fps;
    }
}

/// 把画质档推给网页（0/1/2）
pub fn push_quality(q: u32) {
    #[cfg(target_arch = "wasm32")]
    unsafe {
        xsj_push_quality(q);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = q;
    }
}

pub fn device_tier() -> u32 {
    #[cfg(target_arch = "wasm32")]
    unsafe {
        xsj_device_tier().min(2)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        1
    }
}

/// 读取槽位选择（"load:1" / "new:2"）
pub fn read_choice() -> Option<String> {
    #[cfg(target_arch = "wasm32")]
    unsafe {
        let mut buf = vec![0u8; 32];
        let n = xsj_choice_read(buf.as_mut_ptr(), buf.len());
        if n == 0 || n > buf.len() {
            return None;
        }
        String::from_utf8(buf[..n].to_vec()).ok()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        None
    }
}

/// 读取角色外观 JSON（localStorage 'xsj_char'）
pub fn read_char_json() -> Option<String> {
    #[cfg(target_arch = "wasm32")]
    unsafe {
        let mut buf = vec![0u8; 512];
        let n = xsj_char_read(buf.as_mut_ptr(), buf.len());
        if n == 0 || n > buf.len() {
            return None;
        }
        String::from_utf8(buf[..n].to_vec()).ok()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        None
    }
}

/// 触觉反馈（移动端震动，桌面/iOS 静默无效）
pub fn vibrate(ms: u32) {
    #[cfg(target_arch = "wasm32")]
    unsafe {
        xsj_vibrate(ms);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = ms;
    }
}

/// 播一个 8bit 音效（1挥空 2命中 3击杀 4拾取 5升级 6受伤 7开箱 8BOSS）
pub fn sfx(id: u32) {
    #[cfg(target_arch = "wasm32")]
    unsafe {
        xsj_sfx(id);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = id;
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct TouchInput {
    /// 按住攻击键
    pub atk: bool,
    /// 按住技能 1
    pub skill1: bool,
    /// 技能 2/3/4 槽
    pub skill2: bool,
    pub skill3: bool,
    pub skill4: bool,
    /// 点了 NPC 交互面板
    pub talk: bool,
    /// 点了属性面板按钮
    pub stats: bool,
    /// 点了大地图按钮
    pub map: bool,
    /// 这是触摸设备（曾经收到过 pointer 事件）
    pub is_touch: bool,
    /// 摇杆轴：x 右为正，y 下为正（与屏幕一致）
    pub axis: Vec2,
}

/// 把引擎的屏幕尺寸同步给 JS（**变了才发**，每帧调用也不产生垃圾）。
/// 只在 wasm 有效；native 是 no-op。
pub fn push_screen(w: f32, h: f32) {
    #[cfg(target_arch = "wasm32")]
    unsafe {
        use std::sync::atomic::{AtomicI32, Ordering};
        static LAST: AtomicI32 = AtomicI32::new(-1);
        let wi = w.round() as i32;
        let hi = h.round() as i32;
        let packed = (wi << 16) ^ (hi & 0xFFFF);
        if LAST.swap(packed, Ordering::Relaxed) != packed {
            xsj_screen(wi, hi);
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = (w, h);
    }
}

/// 把 UI 状态同步给 JS（变了才发）。native 是 no-op。
pub fn push_state(state: &str) {
    #[cfg(target_arch = "wasm32")]
    unsafe {
        use std::sync::atomic::{AtomicU32, Ordering};
        static LAST: AtomicU32 = AtomicU32::new(u32::MAX);
        // 整串 FNV-1a 哈希做键。**不能用"长度+首尾字符"**：状态串长度几乎不变、
        // 首尾字符也常相同，于是 `bag=0→1` 这种变化会被判成"没变"，JS 一直读到旧值
        // （2026-12-14 排查踩到，害我一度以为点击没进引擎）。
        let b = state.as_bytes();
        let mut key: u32 = 0x811c_9dc5;
        for &c in b {
            key ^= c as u32;
            key = key.wrapping_mul(0x0100_0193);
        }
        if LAST.swap(key, Ordering::Relaxed) != key {
            xsj_state(b.as_ptr(), b.len());
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = state;
    }
}

/// 面板/大厅打开时，让 DOM 长按热区让位给坐标层（变了才发）。native 是 no-op。
pub fn push_ui_blocking(blocking: bool) {
    #[cfg(target_arch = "wasm32")]
    unsafe {
        use std::sync::atomic::{AtomicU8, Ordering};
        static LAST: AtomicU8 = AtomicU8::new(2);
        let v = if blocking { 1 } else { 0 };
        if LAST.swap(v, Ordering::Relaxed) != v {
            xsj_ui_blocking(v as u32);
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = blocking;
    }
}

/// 把小地图矩形同步给 JS（变了才发）。native 是 no-op。
pub fn push_map_zone(x: f32, y: f32, w: f32, h: f32) {
    #[cfg(target_arch = "wasm32")]
    unsafe {
        use std::sync::atomic::{AtomicI64, Ordering};
        static LAST: AtomicI64 = AtomicI64::new(i64::MIN);
        let pack = |a: f32, b: f32| -> i64 { ((a.round() as i64) << 16) ^ (b.round() as i64 & 0xFFFF) };
        let v = pack(x, y) ^ pack(w, h).rotate_left(7);
        if LAST.swap(v, Ordering::Relaxed) != v {
            xsj_map_zone(
                x.round() as i32,
                y.round() as i32,
                w.round() as i32,
                h.round() as i32,
            );
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = (x, y, w, h);
    }
}

/// 提交一条成绩到全区榜（**失败静默**：网络/接口问题不许影响游戏）。
pub fn board_submit(level: u8, stars: u8, run_t: f32, kills: u32, combo: u32) {
    #[cfg(target_arch = "wasm32")]
    unsafe {
        let t10 = (run_t * 10.0).round().clamp(0.0, 3.6e6) as u32;
        xsj_board_submit(level as u32, stars as u32, t10, kills, combo);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = (level, stars, run_t, kills, combo);
    }
}

/// 请求全区榜第 `level` 关前 20 名（异步；用 `board_read` 取结果）。
pub fn board_fetch(level: u8) {
    #[cfg(target_arch = "wasm32")]
    unsafe {
        xsj_board_fetch(level as u32);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = level;
    }
}

/// 取全区榜 JSON（`[{"name":…,"stars":…,"run_t":…,"kills":…,"combo":…}]`）。
/// 拿不到就给 `"[]"`（面板显示"暂无全区数据"，不许崩）。
pub fn board_read() -> String {
    #[cfg(target_arch = "wasm32")]
    unsafe {
        let mut buf = vec![0u8; 8192];
        let n = xsj_board_read(buf.as_mut_ptr(), buf.len());
        let n = n.min(buf.len());
        buf.truncate(n);
        String::from_utf8(buf).unwrap_or_else(|_| "[]".to_string())
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        // native 没有桥：给空榜（本地开发/单测不该依赖网络）
        "[]".to_string()
    }
}

/// 本帧是否有一次**新的点击**（坐标桥）。`None` = 这一帧没有新点击。
///
/// 为什么需要它：`touches()` 在部分手机 WebView 里恒空、合成鼠标事件也不进引擎，
/// 于是画在 canvas 里的 HUD 按钮（背包/村庄/守村/关卡/技能/商店/角色）在手机上
/// 天生点不到（2026-12-11 用户真机反馈）。DOM 触控层里给每个按钮加热区是治不了根的
/// —— 面板里的行、背包格、选关列表同样点不到。所以这里改成**坐标层**：
/// JS 把 pointerdown 的坐标 + 序号推上来，Rust 拿坐标去命中自己画出来的矩形。
///
/// 一次性语义：同一次按下只会返回一次 `Some`（`seq` 不变就是没有新点击），
/// 按住不动不会每帧重复触发。
/// 帧内粘性判据（纯函数，单测可喂）：一次点击只在**它到达的那一帧**可见。
///
/// 为什么必须有这条：`click_point()` 每帧被十几个控件调用。如果"谁先问谁吃掉"，
/// 就只有排在最前面的控件能响应点击（手机上表现为"按钮点不动"）；
/// 真实鼠标左键在一帧内是对所有消费者都成立的，桥必须与之同语义。
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))] // wasm 侧才是唯一调用点
fn tap_visible(tap_seq: u32, tap_frame: u32, frame: u32) -> bool {
    tap_seq > 0 && tap_frame == frame
}

thread_local! {
    /// `tap_point()` 成功返回的次数（诊断用：能看出点击是否真的进了引擎）
    static TAPS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// 引擎最近一次观察到的 `tapseq`（诊断用：能区分"事件没到"和"到了但没命中"）
pub fn seq_seen() -> u32 {
    TAP_STATE.with(|st: &std::cell::RefCell<(u32, f32, f32, u32)>| st.borrow().0)
}

/// 点击被引擎成功消费的次数（诊断/自动化测试用）
pub fn taps_consumed() -> u32 {
    TAPS.with(|c: &std::cell::Cell<u32>| c.get())
}

pub fn tap_point() -> Option<Vec2> {
    #[cfg(target_arch = "wasm32")]
    unsafe {
        let seq = xsj_tap_seq();
        let frame = frame_no();
        TAP_STATE.with(|st| {
            let mut st = st.borrow_mut();
            if seq != st.0 {
                // 新的一次按下：记坐标 + 记它到达的帧号
                let (x, y) = (xsj_tap_x(), xsj_tap_y());
                st.0 = seq;
                st.1 = x;
                st.2 = y;
                st.3 = frame;
            }
            if tap_visible(st.0, st.3, frame) && st.1.is_finite() && st.2.is_finite() && st.1 >= 0.0 && st.2 >= 0.0
            {
                TAPS.with(|c| c.set(c.get() + 1));
                Some(Vec2::new(st.1, st.2))
            } else {
                None
            }
        })
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        None
    }
}

thread_local! {
    /// 坐标桥的"上一次点击"状态：`(seq, x, y, 到达的帧号)`。
    /// **帧内粘性**（见 `tap_point`）：同一帧里所有消费者都要能看到这次点击，
    /// 否则"谁先问谁吃掉"，别的控件就永远不会响应（真实鼠标输入天生就是帧内粘性的）。
    static TAP_STATE: std::cell::RefCell<(u32, f32, f32, u32)> =
        const { std::cell::RefCell::new((0, -1.0, -1.0, u32::MAX)) };
    /// 本帧序号：`begin_frame()` 每帧 +1（桌面/手机共用；原生注入探针也靠它）
    static FRAME_NO: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// 每帧开头调用一次：帧号 +1。**必须由主循环调用**（`main_frame` 最外层）。
pub fn begin_frame() {
    FRAME_NO.with(|c| c.set(c.get().wrapping_add(1)));
}

/// 本帧帧号（0 起）。
pub fn frame_no() -> u32 {
    FRAME_NO.with(|c| c.get())
}

pub fn poll() -> TouchInput {
    #[cfg(target_arch = "wasm32")]
    unsafe {
        let bits = xsj_btn_bits();
        let ax = xsj_stick_x();
        let ay = xsj_stick_y();
        TouchInput {
            atk: bits & 1 != 0,
            skill1: bits & 2 != 0,
            talk: bits & 4 != 0,
            is_touch: bits & 8 != 0,
            skill2: bits & 16 != 0,
            skill3: bits & 32 != 0,
            skill4: bits & 64 != 0,
            stats: bits & 128 != 0,
            map: bits & 256 != 0,
            axis: Vec2::new(
                if ax.is_finite() { ax.clamp(-1.0, 1.0) } else { 0.0 },
                if ay.is_finite() { ay.clamp(-1.0, 1.0) } else { 0.0 },
            ),
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        TouchInput::default()
    }
}

/// 把 canvas 里计算出的按钮矩形同步给 DOM 触控层（保证点击区域与画出来的按钮完全重合）
/// idx: 0=攻击 1=技能 2=NPC 3=摇杆区 4=技能2 5=技能3 6=技能4 7=属性面板 8=大地图
pub fn set_rect(idx: u32, x: f32, y: f32, w: f32, h: f32) {
    #[cfg(target_arch = "wasm32")]
    unsafe {
        xsj_set_rect(idx, x, y, w, h);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = (idx, x, y, w, h);
    }
}

/// 显示/隐藏 DOM 的 NPC 交互按钮（只在状态变化时调用，避免每帧操作 DOM）
pub fn set_talk_visible(v: bool) {
    #[cfg(target_arch = "wasm32")]
    unsafe {
        xsj_talk_visible(if v { 1 } else { 0 });
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = v;
    }
}

#[cfg(test)]
mod tap_bridge_tests {
    /// 帧内粘性：同一次点击在它到达的**那一帧**对所有消费者都可见，下一帧立刻消失
    /// （不能一直可见 → 会把按钮按一次触发很多次；也不能只给第一个消费者 →
    /// 手机上只有排在最先的控件能响应，正是 2026-12-11 真机那个"按钮点不动"）。
    #[test]
    fn tap_is_visible_only_on_its_own_frame() {
        assert!(super::tap_visible(7, 100, 100), "到达那一帧必须可见");
        assert!(!super::tap_visible(7, 100, 101), "下一帧必须消失");
        assert!(!super::tap_visible(0, 0, 0), "还没点过（seq=0）不许可见");
    }

    /// 帧号每次 begin_frame +1（注入探针按帧号比对，靠它才不会"按调用次数"乱落）
    #[test]
    fn frame_no_increments() {
        let a = super::frame_no();
        super::begin_frame();
        super::begin_frame();
        assert_eq!(super::frame_no(), a.wrapping_add(2));
    }

    /// native（桌面二进制）上坐标桥必须是 None —— 否则会把鼠标/探针输入吃掉，
    /// 桌面端所有按钮会变成"点一次触发两次"或"完全不响应"。
    #[test]
    fn native_tap_point_never_fires() {
        assert!(super::tap_point().is_none(), "native 上坐标桥必须恒为 None");
        assert!(super::tap_point().is_none(), "连续两次也不许返回");
    }
}
