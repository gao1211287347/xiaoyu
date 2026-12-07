// 硬像素主题：有限调色板 + 硬描边，无圆角/无渐变/无玻璃效果。
// 暗夜奇幻：深靛底 + 羊皮纸 + 血红 + 金。
use macroquad::prelude::*;

// ── 调色板（有限 10 色）───────────────────────────────
#[inline]
pub fn ink() -> Color {
    Color::new(0.0, 0.0, 0.0, 1.0) // 描边黑
}
#[inline]
pub fn night() -> Color {
    Color::from_rgba(20, 18, 28, 236) // #14121c 深靛底（面板）
}
#[inline]
pub fn night_solid() -> Color {
    Color::from_rgba(20, 18, 28, 255)
}
#[inline]
pub fn night_soft() -> Color {
    Color::from_rgba(28, 25, 40, 214) // 面板内层
}
#[inline]
pub fn paper() -> Color {
    Color::from_rgba(232, 216, 176, 255) // #e8d8b0 羊皮纸
}
#[inline]
pub fn paper_dim() -> Color {
    Color::from_rgba(163, 150, 122, 255)
}
#[inline]
pub fn blood() -> Color {
    Color::from_rgba(192, 57, 43, 255) // #c0392b
}
#[inline]
pub fn blood_dark() -> Color {
    Color::from_rgba(112, 32, 26, 255)
}
#[inline]
pub fn gold() -> Color {
    Color::from_rgba(230, 180, 34, 255) // #e6b422
}
#[inline]
pub fn gold_dark() -> Color {
    Color::from_rgba(133, 100, 18, 255)
}
#[inline]
pub fn mana() -> Color {
    Color::from_rgba(58, 108, 176, 255) // 深蓝 MP
}
#[inline]
pub fn mana_dark() -> Color {
    Color::from_rgba(30, 54, 96, 255)
}
#[inline]
pub fn mint() -> Color {
    Color::from_rgba(126, 176, 122, 255) // 少量绿（怪物/成功）
}

/// 小地图高度等级 0..=4 → 颜色（0 深水 → 4 雪/石）
pub fn terrain_color(level: u8) -> Color {
    match level {
        0 => Color::from_rgba(24, 38, 58, 255),
        1 => Color::from_rgba(84, 82, 66, 255),
        2 => Color::from_rgba(58, 74, 50, 255),
        3 => Color::from_rgba(44, 60, 40, 255),
        5 => Color::from_rgba(126, 92, 168, 255), // 地标遗迹（紫）
        _ => Color::from_rgba(112, 110, 104, 255),
    }
}

/// UI 缩放：以 720p 为基准，取整后避免半像素（保证硬像素）
pub fn ui_scale() -> f32 {
    // 用屏幕短边做基准：竖屏手机上若按高度算，5 格技能栏会超出屏幕宽度
    let s = screen_width().min(screen_height()) / 720.0;
    (s.clamp(0.60, 2.2) * 4.0).round() / 4.0
}

/// 对齐到整数像素
#[inline]
pub fn px(v: f32) -> f32 {
    v.round()
}
