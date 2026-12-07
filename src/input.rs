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
