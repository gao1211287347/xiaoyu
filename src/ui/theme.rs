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
/// 小地图/大地图的地形配色。
///
/// 2026-12-11 用户反馈"世界地图一大团马赛克根本不知道哪是哪" —— 根因就是这里：
/// **石头/矿洞入口（3）原来是 (44,60,40) 深绿，和草地（58,74,50）几乎分不开**，
/// 而水面又太暗。整套换成"同一片区域的游戏内配色浓缩小样"：
/// 水偏蓝、沙偏暖黄、草中绿、林冠更深的绿、石头中性灰、地标紫、村庄金。
pub fn terrain_color(level: u8) -> Color {
    match level {
        0 => Color::from_rgba(38, 74, 116, 255),  // 水（比旧值亮，和夜色分清）
        1 => Color::from_rgba(176, 154, 98, 255), // 沙 / 土路
        2 => Color::from_rgba(74, 116, 66, 255),  // 草地（中绿）
        3 => Color::from_rgba(122, 122, 130, 255),// 石头 / 矿洞入口（中性灰，一眼可辨）
        4 => Color::from_rgba(34, 62, 38, 255),   // 树冠 / 建筑（深绿）
        5 => Color::from_rgba(158, 110, 205, 255),// 地标遗迹（紫）
        _ => Color::from_rgba(96, 96, 104, 255),
    }
}

/// 图例文字（顺序与 `terrain_color` 的 level 对齐；大地图图例直接读它）
pub fn terrain_name(level: u8) -> &'static str {
    match level {
        0 => "水",
        1 => "沙/路",
        2 => "草地",
        3 => "岩石/洞口",
        4 => "林冠/建筑",
        5 => "地标",
        _ => "其他",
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
