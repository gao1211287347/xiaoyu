// 像素控件：硬描边框、分段条、冷却扇形、图标字形（全部 draw_rectangle / draw_triangle 手绘，无纹理无抗锯齿）。
use macroquad::prelude::*;

use super::theme::*;
// 计数探针：同名遮蔽 macroquad 图元（见 ui::probe 注释）
use super::probe::{draw_line, draw_rectangle, draw_triangle};

/// 矩形环带：把外框 (x,y,w,h) 的**边框带**（厚 t，内部空）画出来。
/// 四条带互不重叠，覆盖的像素集合与"整块画一次"完全相同（同一像素只被覆盖一次），
/// 所以逐像素一致；但填充量从 (w+4t)(h+4t) 降到 2t(w+2t)+2t(h+2t)。
#[inline]
fn ring(x: f32, y: f32, w: f32, h: f32, t: f32, c: Color) {
    if w <= t * 2.0 || h <= t * 2.0 {
        // 尺寸退化（比两条带还窄）：退回整块，保证覆盖不比原来少
        draw_rectangle(x, y, w, h, c);
        return;
    }
    draw_rectangle(x, y, w, t, c);
    draw_rectangle(x, y + h - t, w, t, c);
    draw_rectangle(x, y + t, t, h - t * 2.0, c);
    draw_rectangle(x + w - t, y + t, t, h - t * 2.0, c);
}

/// 硬描边像素框：2px 外黑边 + 1px 内高光（左上亮、右下暗），转角切角 2px。
pub fn pixel_frame(x: f32, y: f32, w: f32, h: f32, fill: Color, edge: Color, t: f32) {
    let (x, y, w, h) = (px(x), px(y), px(w), px(h));
    let t = px(t.max(1.0));
    // 外黑框 / 彩边：这两层可见部分只有 1px 宽，用环带画，省掉大面积重复填充
    ring(x - t * 2.0, y - t * 2.0, w + t * 4.0, h + t * 4.0, t, ink());
    ring(x - t, y - t, w + t * 2.0, h + t * 2.0, t, edge);
    // 不透明底：原来由"外黑框/彩边两块整块"顺带提供 —— fill 多半是半透明（night() alpha=236），
    // 它下面必须是**不透明的黑**，否则会透出后面的 3D 场景（逐像素会差 1~8）。
    // fill 本身不透明（night_solid / ink）时这层被完全盖住、一个像素都影响不到 → 不画，
    // 属性面板 600×892 那种大面板能省掉整整一块填充。
    if fill.a < 0.999 {
        draw_rectangle(x, y, w, h, ink());
    }
    // 底
    draw_rectangle(x, y, w, h, fill);
    // 内高光（左上 1px 亮线）
    let hi = Color::new(1.0, 1.0, 0.75, 0.16);
    draw_rectangle(x, y, w, px(1.0), hi);
    draw_rectangle(x, y, px(1.0), h, hi);
    // 右下暗线
    let lo = Color::new(0.0, 0.0, 0.0, 0.35);
    draw_rectangle(x, y + h - px(1.0), w, px(1.0), lo);
    draw_rectangle(x + w - px(1.0), y, px(1.0), h, lo);
}

/// 四角铆钉装饰（羊皮纸风格边角），强化硬像素质感
pub fn corner_marks(x: f32, y: f32, w: f32, h: f32, c: Color, l: f32) {
    let l = px(l);
    draw_rectangle(x, y, l, px(2.0), c);
    draw_rectangle(x, y, px(2.0), l, c);
    draw_rectangle(x + w - l, y, l, px(2.0), c);
    draw_rectangle(x + w - px(2.0), y, px(2.0), l, c);
    draw_rectangle(x, y + h - px(2.0), l, px(2.0), c);
    draw_rectangle(x, y + h - l, px(2.0), l, c);
    draw_rectangle(x + w - l, y + h - px(2.0), l, px(2.0), c);
    draw_rectangle(x + w - px(2.0), y + h - l, px(2.0), l, c);
}

/// 分段条：整数格填充（像素感），带黑描边与末尾暗块
pub fn chunk_bar(x: f32, y: f32, w: f32, h: f32, ratio: f32, col: Color, col_dark: Color) {
    let (x, y, w, h) = (px(x), px(y), px(w), px(h));
    draw_rectangle(x - 1.0, y - 1.0, w + 2.0, h + 2.0, ink());
    let r = ratio.clamp(0.0, 1.0);
    let fw = px(w * r);
    // 暗底其实只看得见"填充色没盖住"的那一段。填充色不透明时整条暗底会被覆盖，
    // 于是只画余量：覆盖关系不变（先暗底后填充），填充区的像素由填充色一次给出，逐像素一致。
    if col.a >= 0.999 && fw > 0.0 && fw < w {
        draw_rectangle(x + fw, y, w - fw, h, col_dark);
    } else {
        draw_rectangle(x, y, w, h, col_dark);
    }
    if fw > 0.0 {
        draw_rectangle(x, y, fw, h, col);
        // 顶部 1px 亮带
        draw_rectangle(
            x,
            y,
            fw,
            px(1.0),
            Color::new(1.0, 1.0, 1.0, 0.22),
        );
    }
    // 刻度（每 1/10 一条暗线）
    let step = px(w / 10.0);
    if step >= 4.0 {
        let mut i = 1;
        while i < 10 {
            draw_rectangle(x + step * i as f32, y, 1.0, h, Color::new(0.0, 0.0, 0.0, 0.28));
            i += 1;
        }
    }
}

/// 冷却扇形遮罩：从 12 点方向顺时针，遮掉 ratio 比例（1.0=刚放出，全暗；0.0=无遮罩）
pub fn cooldown_fan(cx: f32, cy: f32, r: f32, ratio: f32) {
    let ratio = ratio.clamp(0.0, 1.0);
    if ratio <= 0.0 {
        return;
    }
    let start = -std::f32::consts::FRAC_PI_2;
    let sweep = std::f32::consts::TAU * ratio;
    let seg = 24usize;
    let shade = Color::new(0.0, 0.0, 0.0, 0.62);
    let mut i = 0;
    while i < seg {
        let a0 = start + sweep * (i as f32 / seg as f32);
        let a1 = start + sweep * ((i + 1) as f32 / seg as f32);
        let p0 = vec2(cx + a0.cos() * r, cy + a0.sin() * r);
        let p1 = vec2(cx + a1.cos() * r, cy + a1.sin() * r);
        draw_triangle(vec2(cx, cy), p0, p1, shade);
        i += 1;
    }
    // 分割线（硬边）
    let p_end = vec2(cx + start.cos() * r, cy + start.sin() * r);
    draw_line(cx, cy, p_end.x, p_end.y, 1.0, Color::new(1.0, 1.0, 1.0, 0.18));
}

/// 技能图标：用矩形拼的像素字形（0 剑 / 1 火焰 / 2 盾 / 3 药 / 4 疾风）
/// `s` 为格子边长，图标居中绘制。
pub fn skill_glyph(kind: u8, x: f32, y: f32, s: f32, tint: Color) {
    let u = px((s / 16.0).max(1.0)); // 1 像素单位
    let cx = px(x + s * 0.5);
    let cy = px(y + s * 0.5);
    match kind {
        0 => {
            // 剑：竖刃 + 护手 + 柄
            draw_rectangle(cx - u, cy - u * 6.0, u * 2.0, u * 8.0, tint);
            draw_rectangle(cx - u, cy - u * 6.0, u, u * 8.0, Color::new(1.0, 1.0, 1.0, 0.45));
            draw_rectangle(cx - u * 4.0, cy + u * 2.0, u * 8.0, u, tint);
            draw_rectangle(cx - u, cy + u * 3.0, u * 2.0, u * 3.0, gold_dark());
        }
        1 => {
            // 火焰：菱形阶梯
            draw_rectangle(cx - u * 2.0, cy - u * 2.0, u * 4.0, u * 4.0, tint);
            draw_rectangle(cx - u, cy - u * 5.0, u * 2.0, u * 3.0, tint);
            draw_rectangle(cx - u * 3.0, cy - u, u * 6.0, u * 2.0, tint);
            draw_rectangle(cx - u, cy + u * 2.0, u * 2.0, u * 2.0, blood_dark());
            draw_rectangle(cx - u, cy - u * 2.0, u * 2.0, u * 2.0, Color::new(1.0, 0.95, 0.7, 0.9));
        }
        2 => {
            // 盾
            draw_rectangle(cx - u * 4.0, cy - u * 5.0, u * 8.0, u * 6.0, tint);
            draw_rectangle(cx - u * 3.0, cy + u, u * 6.0, u * 2.0, tint);
            draw_rectangle(cx - u * 2.0, cy + u * 3.0, u * 4.0, u * 2.0, tint);
            draw_rectangle(cx - u, cy - u * 3.0, u * 2.0, u * 5.0, gold());
        }
        3 => {
            // 药瓶
            draw_rectangle(cx - u, cy - u * 6.0, u * 2.0, u * 2.0, paper_dim());
            draw_rectangle(cx - u * 3.0, cy - u * 4.0, u * 6.0, u * 2.0, tint);
            draw_rectangle(cx - u * 3.0, cy - u * 2.0, u * 6.0, u * 7.0, tint);
            draw_rectangle(cx - u * 2.0, cy + u * 2.0, u * 4.0, u * 3.0, blood());
        }
        _ => {
            // 疾风：三道斜杠
            let mut i = 0;
            while i < 3 {
                let o = (i as f32 - 1.0) * u * 2.5;
                draw_rectangle(cx - u * 4.0 + o, cy - u * 4.0, u * 4.0, u * 2.0, tint);
                draw_rectangle(cx - u * 2.0 + o, cy - u * 1.0, u * 5.0, u * 2.0, tint);
                draw_rectangle(cx - u * 4.0 + o, cy + u * 2.0, u * 4.0, u * 2.0, tint);
                i += 1;
            }
        }
    }
}

/// 像素十字/星形闪光（用于暴击提示）
pub fn star_burst(cx: f32, cy: f32, r: f32, c: Color) {
    let r = px(r);
    draw_rectangle(cx - r, cy - 1.0, r * 2.0, 2.0, c);
    draw_rectangle(cx - 1.0, cy - r, 2.0, r * 2.0, c);
    draw_rectangle(cx - r * 0.6, cy - r * 0.6, 2.0, 2.0, c);
    draw_rectangle(cx + r * 0.6 - 2.0, cy - r * 0.6, 2.0, 2.0, c);
    draw_rectangle(cx - r * 0.6, cy + r * 0.6 - 2.0, 2.0, 2.0, c);
    draw_rectangle(cx + r * 0.6 - 2.0, cy + r * 0.6 - 2.0, 2.0, 2.0, c);
}
