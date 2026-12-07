//! 程序化像素贴图：启动时用 Image 直接画出所有素材（tile / 树 / 房子 / 角色 / 怪物）。
//!
//! 为什么程序生成而不是下载图集：
//! - 风格绝对统一、体积为零（不占 wasm 与网络）
//! - 可精确控制像素粒度与调色板（16×16 tile，有限 24 色）
//! - 改一处调色板全场景同步变化
//!
//! 调色板走"暖调像素 RPG"：草绿/土黄/砖红/石灰，避免 Minecraft 那种纯方块感。

use macroquad::prelude::*;

pub const TILE: i32 = 32; // 一格 = 32 世界像素（密度翻倍）
pub const TEX: u16 = 32;

// ---- 调色板 ----
pub const GRASS_A: Color = Color::new(0.36, 0.55, 0.28, 1.0);
pub const GRASS_B: Color = Color::new(0.31, 0.49, 0.24, 1.0);
pub const GRASS_C: Color = Color::new(0.42, 0.62, 0.32, 1.0);
pub const SAND_A: Color = Color::new(0.80, 0.72, 0.48, 1.0);
pub const SAND_B: Color = Color::new(0.72, 0.64, 0.42, 1.0);
pub const WATER_A: Color = Color::new(0.19, 0.38, 0.60, 1.0);
pub const WATER_B: Color = Color::new(0.24, 0.46, 0.70, 1.0);
pub const STONE_A: Color = Color::new(0.42, 0.42, 0.46, 1.0);
pub const STONE_B: Color = Color::new(0.35, 0.35, 0.39, 1.0);
pub const SNOW_A: Color = Color::new(0.88, 0.90, 0.94, 1.0);
pub const PATH_A: Color = Color::new(0.58, 0.50, 0.36, 1.0);
pub const DIRT_A: Color = Color::new(0.42, 0.31, 0.21, 1.0);
pub const WOOD: Color = Color::new(0.44, 0.30, 0.19, 1.0);
pub const LEAF_A: Color = Color::new(0.22, 0.45, 0.24, 1.0);
pub const LEAF_B: Color = Color::new(0.28, 0.54, 0.28, 1.0);
pub const ROOF_RED: Color = Color::new(0.62, 0.25, 0.20, 1.0);
pub const ROOF_GREY: Color = Color::new(0.34, 0.36, 0.40, 1.0);
pub const ROOF_BROWN: Color = Color::new(0.44, 0.31, 0.21, 1.0);
pub const PLANK: Color = Color::new(0.62, 0.47, 0.28, 1.0);
pub const GLOW: Color = Color::new(0.95, 0.78, 0.26, 1.0);
pub const SKIN: Color = Color::new(0.87, 0.72, 0.58, 1.0);
pub const CLOAK: Color = Color::new(0.30, 0.44, 0.70, 1.0);
pub const INK: Color = Color::new(0.09, 0.08, 0.12, 1.0);

fn hash2(x: i32, y: i32, s: u32) -> u32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B9)
        ^ (y as u32).wrapping_mul(0x85EB_CA6B)
        ^ s.wrapping_mul(0xC2B2_AE35);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2545_F491);
    h ^= h >> 13;
    h
}

fn rnd01(x: i32, y: i32, s: u32) -> f32 {
    (hash2(x, y, s) & 0xFFFF) as f32 / 65535.0
}

/// 一张贴图的构建器（内部是 Image）
pub struct Canvas {
    pub img: Image,
    pub w: i32,
    pub h: i32,
}

impl Canvas {
    pub fn new(w: i32, h: i32) -> Self {
        Self {
            img: Image::gen_image_color(w as u16, h as u16, Color::new(0.0, 0.0, 0.0, 0.0)),
            w,
            h,
        }
    }
    #[inline]
    pub fn px(&mut self, x: i32, y: i32, c: Color) {
        if x >= 0 && y >= 0 && x < self.w && y < self.h {
            self.img.set_pixel(x as u32, y as u32, c);
        }
    }
    pub fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: Color) {
        for j in y..(y + h) {
            for i in x..(x + w) {
                self.px(i, j, c);
            }
        }
    }
    pub fn outline(&mut self, x: i32, y: i32, w: i32, h: i32, c: Color, t: i32) {
        self.rect(x, y, w, t, c);
        self.rect(x, y + h - t, w, t, c);
        self.rect(x, y, t, h, c);
        self.rect(x + w - t, y, t, h, c);
    }
    /// 噪点填充：在两色间随机抖动，做出像素纹理
    pub fn noise_fill(&mut self, x: i32, y: i32, w: i32, h: i32, a: Color, b: Color, seed: u32) {
        for j in 0..h {
            for i in 0..w {
                let r = rnd01(x + i, y + j, seed);
                let c = if r < 0.35 {
                    a
                } else if r < 0.72 {
                    Color::new(
                        (a.r + b.r) * 0.5,
                        (a.g + b.g) * 0.5,
                        (a.b + b.b) * 0.5,
                        a.a,
                    )
                } else {
                    b
                };
                self.px(x + i, y + j, c);
            }
        }
    }
    pub fn tex(&self) -> Texture2D {
        let t = Texture2D::from_image(&self.img);
        t.set_filter(FilterMode::Nearest);
        t
    }
}

// ---------------------------------------------------------------- tiles

pub fn tile_grass(seed: u32) -> Canvas {
    let mut c = Canvas::new(TILE, TILE);
    c.noise_fill(0, 0, TILE, TILE, GRASS_A, GRASS_B, seed);
    // 草丛：3-5 根细叶（2px 宽），成簇分布
    for i in 0..7 {
        let bx = (rnd01(i, 0, seed + 7) * 28.0) as i32 + 1;
        let by = (rnd01(i, 1, seed + 9) * 24.0) as i32 + 4;
        let h = 4 + (rnd01(i, 2, seed + 11) * 5.0) as i32;
        for k in 0..h {
            c.px(bx, by - k, GRASS_C);
            if k % 2 == 1 {
                c.px(bx + 1, by - k, GRASS_C);
            }
        }
        if i % 3 == 0 {
            c.px(bx + 2, by - h + 2, Color::new(0.46, 0.66, 0.34, 1.0));
        }
    }
    // 小花（部分变体）
    if seed % 7 == 0 {
        let fx = (rnd01(9, 9, seed) * 26.0) as i32 + 2;
        let fy = (rnd01(8, 8, seed) * 24.0) as i32 + 3;
        let petal = match seed % 4 {
            0 => Color::new(0.95, 0.85, 0.30, 1.0),
            1 => Color::new(0.95, 0.95, 0.90, 1.0),
            2 => Color::new(0.92, 0.58, 0.72, 1.0),
            _ => Color::new(0.85, 0.70, 0.95, 1.0),
        };
        // 4 瓣 + 花心
        c.rect(fx, fy - 1, 3, 3, petal);
        c.rect(fx - 1, fy, 1, 1, petal);
        c.rect(fx + 3, fy, 1, 1, petal);
        c.px(fx + 1, fy, Color::new(0.98, 0.90, 0.45, 1.0));
        c.rect(fx + 1, fy + 3, 1, 3, Color::new(0.28, 0.46, 0.24, 1.0));
    }
    // 小石子
    if seed % 6 == 1 {
        let sx2 = (rnd01(5, 5, seed) * 26.0) as i32 + 2;
        let sy2 = (rnd01(6, 6, seed) * 26.0) as i32 + 2;
        c.rect(sx2, sy2, 3, 2, Color::new(0.52, 0.50, 0.48, 1.0));
        c.px(sx2, sy2, Color::new(0.62, 0.60, 0.56, 1.0));
        c.px(sx2 + 2, sy2 + 1, Color::new(0.40, 0.38, 0.36, 1.0));
    }
    c
}

pub fn tile_sand(seed: u32) -> Canvas {
    let mut c = Canvas::new(TILE, TILE);
    c.noise_fill(0, 0, TILE, TILE, SAND_A, SAND_B, seed);
    for i in 0..10 {
        let x = (rnd01(i, 2, seed + 3) * 31.0) as i32;
        let y = (rnd01(i, 3, seed + 5) * 31.0) as i32;
        c.px(x, y, Color::new(0.90, 0.84, 0.62, 1.0));
    }
    // 鹅卵石（更圆）
    if seed % 3 == 2 {
        let x = (rnd01(7, 7, seed) * 24.0) as i32 + 4;
        let y = (rnd01(4, 4, seed) * 24.0) as i32 + 4;
        c.rect(x + 1, y, 4, 1, Color::new(0.58, 0.52, 0.40, 1.0));
        c.rect(x, y + 1, 6, 3, Color::new(0.58, 0.52, 0.40, 1.0));
        c.rect(x + 1, y + 4, 4, 1, Color::new(0.50, 0.45, 0.35, 1.0));
        c.px(x + 1, y + 1, Color::new(0.68, 0.62, 0.48, 1.0));
    }
    c
}

/// 水面 tile（32×32）：深浅两层噪点 + 三道波纹 + 高光点（整体更"深"更好看）
pub fn tile_water(seed: u32) -> Canvas {
    let mut c = Canvas::new(TILE, TILE);
    let deep = Color::new(0.13, 0.28, 0.48, 1.0);
    let mid = Color::new(0.18, 0.36, 0.58, 1.0);
    let lit = Color::new(0.26, 0.48, 0.70, 1.0);
    // 底：深水噪点（大块斑 → 有水深感）
    c.noise_fill(0, 0, TILE, TILE, deep, mid, seed);
    for i in 0..6 {
        let bx = (rnd01(i, 1, seed + 3) * 26.0) as i32;
        let by = (rnd01(i, 2, seed + 5) * 26.0) as i32;
        c.rect(bx, by, 6, 3, shade(deep, 0.86));
    }
    // 波纹：每 5 行一道，短长交替，尾部渐隐
    let mut y = 3;
    while y < TILE - 2 {
        let off = (rnd01(y, 0, seed) * 18.0) as i32;
        let len = 8 + (rnd01(y, 1, seed) * 9.0) as i32;
        let x0 = off;
        c.rect(x0, y, len, 1, Color::new(0.40, 0.62, 0.82, 1.0));
        c.rect(x0 + len / 3, y + 1, len / 2, 1, Color::new(0.30, 0.52, 0.74, 1.0));
        c.px(x0, y, lit);
        c.px(x0 + len - 1, y, shade(lit, 0.9));
        y += 5;
    }
    // 高光碎点
    for i in 0..6 {
        let x = (rnd01(i, 5, seed) * 30.0) as i32;
        let y = (rnd01(i, 6, seed) * 30.0) as i32;
        c.px(x, y, Color::new(0.68, 0.84, 0.96, 1.0));
        if i % 2 == 0 {
            c.px(x + 1, y, Color::new(0.50, 0.70, 0.90, 1.0));
        }
    }
    c
}

/// 浅滩水 tile（32×32）：edges 位掩码决定哪几侧靠岸更亮
/// bit0=上(N) bit1=右(E) bit2=下(S) bit3=左(W)
pub fn tile_water_shore(seed: u32, edges: u8) -> Canvas {
    let mut c = tile_water(seed);
    let shallow = Color::new(0.34, 0.60, 0.66, 1.0);
    let shallow2 = Color::new(0.28, 0.50, 0.62, 1.0);
    let lit = Color::new(0.52, 0.78, 0.76, 1.0);
    let band = 4; // 浅滩带宽
    for d in 0..band {
        // 越靠岸越浅：d=0 岸边最亮
        let k = 1.0 - d as f32 / band as f32;
        let base = if d < 3 { mixc(shallow, lit, k * 0.45) } else { shallow2 };
        for t in 0..TILE {
            // 抖动边缘：用棋盘 + hash 让过渡有像素颗粒
            let jitter = if (t + d) % 2 == 0 { 0.06 } else { 0.0 };
            let col = mixc(base, Color::new(0.20, 0.40, 0.62, 1.0), (d as f32 / band as f32) * 0.55 - jitter);
            if edges & 1 != 0 {
                c.px(t, d, col);
                if d == 0 {
                    c.px(t, 0, mixc(col, lit, 0.35));
                }
            }
            if edges & 4 != 0 {
                c.px(t, TILE - 1 - d, col);
                if d == 0 {
                    c.px(t, TILE - 1, mixc(col, lit, 0.35));
                }
            }
            if edges & 2 != 0 {
                c.px(TILE - 1 - d, t, col);
                if d == 0 {
                    c.px(TILE - 1, t, mixc(col, lit, 0.35));
                }
            }
            if edges & 8 != 0 {
                c.px(d, t, col);
                if d == 0 {
                    c.px(0, t, mixc(col, lit, 0.35));
                }
            }
        }
    }
    // 岸边白沫（靠岸 1px 断续亮点）
    for t in 0..TILE {
        if (t * 7 + seed as i32) % 5 != 0 {
            if edges & 1 != 0 {
                c.px(t, 0, mixc(lit, Color::new(1.0, 1.0, 1.0, 1.0), 0.55));
            }
            if edges & 4 != 0 {
                c.px(t, TILE - 1, mixc(lit, Color::new(1.0, 1.0, 1.0, 1.0), 0.55));
            }
        }
    }
    c
}

pub fn tile_stone(seed: u32) -> Canvas {
    let mut c = Canvas::new(TILE, TILE);
    c.noise_fill(0, 0, TILE, TILE, STONE_A, STONE_B, seed);
    // 砖缝：3 行 + 交错竖缝
    for (row, y) in [0, 10, 20].iter().enumerate() {
        c.rect(0, *y, TILE, 1, Color::new(0.26, 0.26, 0.30, 1.0));
        let xs: [i32; 2] = if row % 2 == 0 { [15, 31] } else { [7, 23] };
        for x in xs {
            c.rect(x, *y, 1, 10, Color::new(0.30, 0.30, 0.34, 1.0));
        }
    }
    c.rect(0, 0, 1, TILE, Color::new(0.30, 0.30, 0.34, 1.0));
    c
}

/// 雪地 tile（32×32）：冷白噪点 + 斜向反光斜纹 + 冰晶亮点 + 浅洼阴影
pub fn tile_snow(seed: u32) -> Canvas {
    let mut c = Canvas::new(TILE, TILE);
    let base = Color::new(0.88, 0.90, 0.94, 1.0);
    let shade_ = Color::new(0.80, 0.84, 0.90, 1.0);
    let deep = Color::new(0.72, 0.78, 0.88, 1.0);
    let glare = Color::new(0.97, 0.98, 1.0, 1.0);
    c.noise_fill(0, 0, TILE, TILE, base, shade_, seed);
    // 浅洼：几处软阴影（用阶梯椭圆，抗锯齿靠抖动）
    for i in 0..3 {
        let cx = (rnd01(i, 1, seed + 11) * 24.0) as i32 + 4;
        let cy = (rnd01(i, 2, seed + 13) * 24.0) as i32 + 4;
        let rx = 4 + (rnd01(i, 3, seed) * 3.0) as i32;
        let ry = 2 + (rnd01(i, 4, seed) * 2.0) as i32;
        ellipse(&mut c, cx, cy, rx, ry, deep);
        ellipse(&mut c, cx, cy - 1, rx - 1, ry - 1, shade_);
    }
    // 斜向反光纹：45° 短划线（每 7px 一条，长度 8-14）
    for i in 0..7 {
        let sx = (rnd01(i, 5, seed) * 26.0) as i32;
        let sy = (rnd01(i, 6, seed) * 24.0) as i32;
        let len = 9 + (rnd01(i, 7, seed) * 8.0) as i32;
        for k in 0..len {
            let x = sx + k;
            let y = sy + k / 2; // 斜向（宽扁，俯视反光）
            if x < TILE && y < TILE {
                c.px(x, y, glare);
                if y + 1 < TILE {
                    c.px(x, y + 1, mixc(glare, shade_, 0.55));
                }
            }
        }
    }
    // 冰晶亮点（2px 十字）
    for i in 0..5 {
        let x = 2 + (rnd01(i, 8, seed) * 26.0) as i32;
        let y = 2 + (rnd01(i, 9, seed) * 26.0) as i32;
        c.px(x, y, Color::new(1.0, 1.0, 1.0, 1.0));
        c.px(x + 1, y, glare);
        c.px(x, y + 1, glare);
    }
    c
}

pub fn tile_path(seed: u32) -> Canvas {
    let mut c = Canvas::new(TILE, TILE);
    c.noise_fill(0, 0, TILE, TILE, PATH_A, Color::new(0.50, 0.43, 0.30, 1.0), seed);
    // 碎石粒
    for i in 0..12 {
        let x = (rnd01(i, 9, seed) * 30.0) as i32;
        let y = (rnd01(i, 10, seed) * 30.0) as i32;
        c.rect(x, y, 2, 1, Color::new(0.62, 0.55, 0.40, 1.0));
    }
    c
}

pub fn tile_dirt(seed: u32) -> Canvas {
    let mut c = Canvas::new(TILE, TILE);
    c.noise_fill(0, 0, TILE, TILE, DIRT_A, Color::new(0.36, 0.26, 0.17, 1.0), seed);
    for i in 0..8 {
        let x = (rnd01(i, 11, seed) * 30.0) as i32;
        let y = (rnd01(i, 12, seed) * 30.0) as i32;
        c.rect(x, y, 2, 2, Color::new(0.50, 0.38, 0.26, 1.0));
    }
    c
}


// ---------------------------------------------------------------- 图集

/// 所有地形 tile 合成一张图集：绘制时只换 UV 不换纹理，整屏地形降到个位数 draw call。
pub const ATLAS_W: i32 = 512;

pub struct Atlas {
    pub tex: Texture2D,
    pub grass: Vec<Rect>,
    pub sand: Vec<Rect>,
    pub water: Vec<Rect>,
    pub stone: Rect,
    pub snow: Rect,
    pub path: Rect,
    pub dirt: Rect,
    pub roof: Vec<Rect>,
    pub wall: Rect,
}

impl Atlas {
    pub fn build() -> Self {
        let mut c = Canvas::new(ATLAS_W, ATLAS_W);
        let slot = |i: i32| -> Rect {
            let col = i % 16;
            let row = i / 16;
            Rect::new((col * TILE) as f32, (row * TILE) as f32, TILE as f32, TILE as f32)
        };
        let mut idx = 0i32;
        let place = |c: &mut Canvas, src: &Canvas, slot_i: i32| {
            let col = slot_i % 16;
            let row = slot_i / 16;
            for y in 0..TILE {
                for x in 0..TILE {
                    if x < src.w && y < src.h {
                        c.px(col * TILE + x, row * TILE + y, src.img.get_pixel(x as u32, y as u32));
                    }
                }
            }
        };
        let mut grass = Vec::new();
        for k in 0..6 {
            let src = tile_grass(11 + k);
            place(&mut c, &src, idx);
            grass.push(slot(idx));
            idx += 1;
        }
        let mut sand = Vec::new();
        for k in 0..3 {
            let src = tile_sand(31 + k);
            place(&mut c, &src, idx);
            sand.push(slot(idx));
            idx += 1;
        }
        let mut water = Vec::new();
        for k in 0..2 {
            let src = tile_water(51 + k);
            place(&mut c, &src, idx);
            water.push(slot(idx));
            idx += 1;
        }
        let src = tile_stone(71);
        place(&mut c, &src, idx);
        let stone = slot(idx);
        idx += 1;
        let src = tile_snow(81);
        place(&mut c, &src, idx);
        let snow = slot(idx);
        idx += 1;
        let src = tile_path(91);
        place(&mut c, &src, idx);
        let path = slot(idx);
        idx += 1;
        let src = tile_dirt(101);
        place(&mut c, &src, idx);
        let dirt = slot(idx);
        idx += 1;
        // 屋顶 / 墙（16×16 源，放进 32 槽的左上角）
        let mut roof = Vec::new();
        for (k, col) in [ROOF_RED, ROOF_GREY, ROOF_BROWN].iter().enumerate() {
            let src = roof_tile(*col, 201 + k as u32);
            place(&mut c, &src, idx);
            roof.push(Rect::new(slot(idx).x, slot(idx).y, 16.0, 16.0));
            idx += 1;
        }
        let src = wall_tile(PLANK, 211);
        place(&mut c, &src, idx);
        let wall = Rect::new(slot(idx).x, slot(idx).y, 16.0, 16.0);

        Self {
            tex: c.tex(),
            grass,
            sand,
            water,
            stone,
            snow,
            path,
            dirt,
            roof,
            wall,
        }
    }
}

/// 树精灵：16×28（树干 + 蓬松树冠）
pub fn tree_sprite(seed: u32) -> Canvas {
    let mut c = Canvas::new(32, 56);
    // 树干（带纹理）
    c.rect(12, 32, 8, 24, WOOD);
    c.rect(12, 32, 2, 24, Color::new(0.34, 0.23, 0.13, 1.0));
    c.rect(18, 32, 2, 24, Color::new(0.34, 0.23, 0.13, 1.0));
    for k in 0..4 {
        c.rect(13, 35 + k * 6, 6, 1, Color::new(0.36, 0.26, 0.15, 1.0));
    }
    // 树冠：四层蓬松椭圆（带色差 + 高光）
    for (cy, cw, ch, col) in [
        (4i32, 26i32, 14i32, LEAF_A),
        (10, 32, 16, LEAF_A),
        (18, 28, 12, LEAF_B),
        (24, 20, 8, LEAF_B),
    ] {
        for j in 0..ch {
            let inset = if j < ch / 2 { j } else { ch - j };
            let w = cw - inset * 2;
            if w <= 0 {
                continue;
            }
            let x0 = (32 - w) / 2;
            for i in 0..w {
                let r = rnd01(x0 + i, cy + j, seed);
                let base = if r < 0.22 {
                    Color::new(0.18, 0.38, 0.20, 1.0)
                } else if r < 0.85 {
                    col
                } else {
                    Color::new(0.34, 0.60, 0.30, 1.0)
                };
                c.px(x0 + i, cy + j, base);
            }
        }
    }
    // 高光簇
    c.rect(10, 9, 6, 3, Color::new(0.40, 0.68, 0.36, 1.0));
    c.rect(20, 16, 4, 2, Color::new(0.38, 0.64, 0.34, 1.0));
    c
}

/// 房子：32×32 俯斜视（上：双坡瓦顶 + 屋脊 + 烟囱；下：木板墙 + 两窗一门 + 屋角石）
pub fn house_sprite(wall: Color, roof: Color, seed: u32) -> Canvas {
    let mut c = Canvas::new(32, 32);
    let wood_d = shade(wall, 0.66);
    let roof_d = shade(roof, 0.62);
    let roof_l = lighten(roof, 0.22);
    let stone = Color::new(0.56, 0.54, 0.50, 1.0);
    let stone_d = Color::new(0.34, 0.33, 0.31, 1.0);
    // ── 屋顶 y 2..19 ──
    c.rect(2, 2, 28, 17, roof);
    c.outline(2, 2, 28, 17, shade(roof, 0.48), 1);
    // 上坡 / 下坡瓦楞（每行 2px、瓦宽 4px 交错）
    for (r0, r1) in [(3i32, 10i32), (13, 19)] {
        let mut y = r0;
        let mut row = 0;
        while y < r1 {
            let off = if row % 2 == 0 { 0 } else { 2 };
            let mut x = 3 + off;
            while x < 29 {
                c.px(x, y, roof_l);
                c.rect(x + 1, y, 2, 1, shade(roof, 0.95 + 0.10 * rnd01(x, y, seed)));
                x += 4;
            }
            c.rect(3, y + 1, 26, 1, roof_d); // 瓦下沿落影
            y += 2;
            row += 1;
        }
    }
    // 屋脊
    c.rect(2, 10, 28, 2, shade(roof, 0.76));
    c.rect(2, 10, 28, 1, roof_l);
    // 烟囱（砖块 + 砖缝 + 顶受光）
    c.rect(21, 3, 6, 6, Color::new(0.46, 0.42, 0.38, 1.0));
    c.outline(21, 3, 6, 6, stone_d, 1);
    c.rect(22, 5, 4, 1, stone_d);
    c.rect(21, 3, 6, 1, Color::new(0.66, 0.62, 0.58, 1.0));
    // 屋檐落影
    c.rect(1, 19, 30, 2, Color::new(0.20, 0.15, 0.12, 1.0));
    c.rect(3, 19, 26, 1, shade(roof, 0.52));
    // ── 墙面 y 21..30 ──
    c.rect(2, 21, 28, 9, wall);
    let mut y = 22;
    while y < 30 {
        c.rect(3, y, 26, 1, wood_d);
        c.px(3 + (rnd01(y, 2, seed) * 24.0) as i32, y + 1, lighten(wall, 0.14));
        y += 2;
    }
    c.outline(2, 21, 28, 9, Color::new(0.24, 0.17, 0.12, 1.0), 1);
    // 窗（左右各一：木框 + 十字棂 + 玻璃反光）
    for wx in [4i32, 22] {
        let wy = 22;
        c.rect(wx - 1, wy - 1, 7, 6, Color::new(0.30, 0.21, 0.13, 1.0));
        c.rect(wx, wy, 5, 4, Color::new(0.22, 0.32, 0.46, 1.0));
        c.rect(wx + 2, wy, 1, 4, Color::new(0.30, 0.21, 0.13, 1.0));
        c.rect(wx, wy + 2, 5, 1, Color::new(0.30, 0.21, 0.13, 1.0));
        c.px(wx, wy, Color::new(0.62, 0.78, 0.96, 1.0));
        c.px(wx + 1, wy, Color::new(0.48, 0.66, 0.88, 1.0));
        c.px(wx + 3, wy + 3, Color::new(0.32, 0.46, 0.64, 1.0));
    }
    // 门（中央：门框 + 门板横缝 + 金门把 + 石阶）
    c.rect(12, 20, 8, 10, Color::new(0.26, 0.18, 0.11, 1.0));
    c.rect(13, 21, 6, 9, Color::new(0.44, 0.30, 0.18, 1.0));
    c.rect(13, 21, 6, 1, Color::new(0.58, 0.42, 0.26, 1.0));
    for k in 0..3 {
        c.rect(14, 22 + k * 3, 4, 1, Color::new(0.34, 0.23, 0.13, 1.0));
    }
    c.rect(17, 25, 1, 2, Color::new(0.94, 0.80, 0.34, 1.0));
    c.rect(11, 30, 10, 1, Color::new(0.62, 0.60, 0.56, 1.0));
    c.rect(12, 29, 8, 1, Color::new(0.48, 0.46, 0.43, 1.0));
    // 屋角石（四个墙角，砌缝明显）
    for (qx, qy) in [(2i32, 21i32), (26, 21), (2, 27), (26, 27)] {
        c.rect(qx, qy, 4, 4, stone);
        c.rect(qx + 1, qy + 2, 4, 1, stone_d);
        c.rect(qx + 2, qy, 1, 4, stone_d);
        c.px(qx, qy, Color::new(0.74, 0.72, 0.68, 1.0));
    }
    c
}

/// 屋顶瓦片（16×16，无缝平铺）：45° 斜向瓦垄 + 排间落影 + 瓦端缝
pub fn roof_tile(roof: Color, seed: u32) -> Canvas {
    let mut c = Canvas::new(16, 16);
    let shadow = shade(roof, 0.48);
    let lip = lighten(roof, 0.26);
    let mut y: i32 = 0;
    while y < 16 {
        let mut x: i32 = 0;
        while x < 16 {
            // 斜向排（周期 4，8 能整除 16 → 平铺无缝）
            let course = (x + y).rem_euclid(4);
            let ci = (x + y).div_euclid(4);
            // 排内瓦块（沿反对角线切分，周期 8）
            let sj = (x - y).rem_euclid(8);
            let si = (x - y).div_euclid(8);
            let v = 0.90 + 0.18 * rnd01(ci, si, seed);
            let mut col = shade(roof, v);
            if course == 0 {
                col = shadow; // 排间落影
            } else if course == 1 {
                col = lip; // 瓦唇受光
            } else if sj == 0 {
                col = shade(col, 0.58); // 瓦端缝
            } else if sj == 1 {
                col = lighten(col, 0.10);
            }
            c.px(x, y, col);
            x += 1;
        }
        y += 1;
    }
    // 零星苔斑
    for i in 0..6 {
        let x = (rnd01(i, 5, seed) * 15.0) as i32;
        let y = (rnd01(i, 6, seed) * 15.0) as i32;
        c.px(x, y, shade(roof, 0.84));
    }
    c
}

/// 围墙 / 板壁砖（16×16，可无缝平铺）：5 行叠瓦木板 + 钉头
pub fn wall_tile(wall: Color, seed: u32) -> Canvas {
    let mut c = Canvas::new(16, 16);
    let d = shade(wall, 0.70);
    let dd = shade(wall, 0.54);
    let l = lighten(wall, 0.14);
    c.noise_fill(0, 0, 16, 16, wall, shade(wall, 0.90), seed);
    // 5 行木板（3px 板 + 1px 缝 = 4px 一循环，16 整除）
    for row in 0..4i32 {
        let y = row * 4;
        c.rect(0, y + 3, 16, 1, d);          // 板缝落影
        c.rect(0, y, 16, 1, l);              // 板上沿受光
        // 木纹（横向短划）
        let mut x = if row % 2 == 0 { 1 } else { 6 };
        while x < 16 {
            c.rect(x, y + 1, 2, 1, shade(wall, 0.82));
            x += 5;
        }
        // 钉头（错位）
        let nx = if row % 2 == 0 { 3 } else { 11 };
        c.px(nx, y + 2, dd);
        c.px(nx + 1, y + 2, l);
    }
    // 竖向立柱（阴影 + 受光），给墙面结构感
    c.rect(0, 0, 1, 16, d);
    c.rect(1, 0, 1, 16, l);
    c
}

/// 窗（16×16，框外透明）：渲染层可直接叠到墙面瓦片上
pub fn window_tile() -> Canvas {
    let mut c = Canvas::new(16, 16);
    let frame = Color::new(0.30, 0.21, 0.13, 1.0);
    let frame_l = Color::new(0.46, 0.33, 0.20, 1.0);
    let glass = Color::new(0.22, 0.32, 0.46, 1.0);
    let glass_l = Color::new(0.52, 0.70, 0.90, 1.0);
    // 外框
    c.outline(2, 1, 12, 12, frame, 2);
    c.rect(2, 1, 12, 1, frame_l);
    // 玻璃
    c.rect(4, 3, 8, 8, glass);
    // 十字窗棂
    c.rect(7, 3, 2, 8, frame);
    c.rect(4, 6, 8, 2, frame);
    // 反光（左上两笔）
    c.rect(4, 3, 2, 1, glass_l);
    c.px(5, 4, Color::new(0.42, 0.60, 0.84, 1.0));
    c.px(4, 9, Color::new(0.30, 0.44, 0.62, 1.0));
    c.px(10, 10, Color::new(0.34, 0.48, 0.66, 1.0));
    // 窗台
    c.rect(1, 13, 14, 2, Color::new(0.52, 0.48, 0.44, 1.0));
    c.rect(1, 13, 14, 1, Color::new(0.68, 0.64, 0.58, 1.0));
    c
}

/// 门（16×16，框外透明）：门框 + 木板缝 + 金门把 + 石阶
pub fn door_tile() -> Canvas {
    let mut c = Canvas::new(16, 16);
    let frame = Color::new(0.26, 0.18, 0.11, 1.0);
    let plank = Color::new(0.44, 0.30, 0.18, 1.0);
    let seam = Color::new(0.33, 0.22, 0.13, 1.0);
    // 门框
    c.rect(2, 1, 12, 15, frame);
    // 门板
    c.rect(3, 2, 10, 13, plank);
    c.rect(3, 2, 10, 1, Color::new(0.58, 0.42, 0.26, 1.0));
    // 木板竖缝
    c.rect(6, 3, 1, 12, seam);
    c.rect(9, 3, 1, 12, seam);
    // 铁箍
    c.rect(3, 5, 10, 1, Color::new(0.40, 0.40, 0.44, 1.0));
    c.rect(3, 10, 10, 1, Color::new(0.40, 0.40, 0.44, 1.0));
    // 门把
    c.rect(10, 7, 2, 2, Color::new(0.94, 0.80, 0.34, 1.0));
    // 石阶
    c.rect(1, 14, 14, 1, Color::new(0.60, 0.58, 0.54, 1.0));
    c
}

/// 屋角石（16×16，框外透明）：交错砌石，贴在墙角
pub fn quoin_tile() -> Canvas {
    let mut c = Canvas::new(16, 16);
    let st = Color::new(0.56, 0.54, 0.50, 1.0);
    let st_l = Color::new(0.72, 0.70, 0.66, 1.0);
    let st_d = Color::new(0.34, 0.33, 0.31, 1.0);
    // 4 块错缝砌石
    let blocks = [(0i32, 0i32, 10i32, 7i32), (10, 0, 6, 7), (0, 7, 6, 9), (6, 7, 10, 9)];
    for (i, (x, y, w, h)) in blocks.iter().enumerate() {
        let col = if i % 2 == 0 { st } else { shade(st, 0.92) };
        c.rect(*x, *y, *w, *h, col);
        c.outline(*x, *y, *w, *h, st_d, 1);
        c.rect(*x + 1, *y + 1, *w - 2, 1, st_l);
    }
    c
}

/// 传送门：32×48，石拱 + 内旋光；frame 0/1 相位交替，frame 2 = 紫电环绕（Boss/激活态）
pub fn portal_sprite(frame: u8) -> Canvas {
    let mut c = Canvas::new(32, 48);
    let stone = Color::new(0.40, 0.38, 0.44, 1.0);
    let stone_d = Color::new(0.24, 0.22, 0.28, 1.0);
    let stone_l = Color::new(0.56, 0.54, 0.60, 1.0);
    let dark = Color::new(0.16, 0.10, 0.26, 1.0);
    let glow = Color::new(0.58, 0.34, 0.90, 1.0);
    let glow_l = Color::new(0.74, 0.52, 0.98, 1.0);
    let core = Color::new(0.92, 0.84, 1.0, 1.0);
    let spark = Color::new(0.86, 0.72, 1.0, 1.0);
    // 地面光斑
    ellipse(&mut c, 16, 45, 11, 2, Color::new(0.52, 0.30, 0.84, 0.55));
    ellipse(&mut c, 16, 45, 7, 1, Color::new(0.72, 0.50, 0.98, 0.65));
    // 石拱门框（左右柱 + 顶部拱块，砌缝明显）
    c.rect(3, 12, 5, 33, stone);
    c.rect(24, 12, 5, 33, stone);
    for y in (12..45).step_by(5) {
        c.rect(3, y, 5, 1, stone_d);
        c.rect(24, y, 5, 1, stone_d);
    }
    c.rect(3, 12, 2, 33, stone_l);
    c.rect(24, 12, 2, 33, stone_l);
    c.outline(3, 12, 5, 33, stone_d, 1);
    c.outline(24, 12, 5, 33, stone_d, 1);
    // 拱顶（三个错位石块）
    c.rect(5, 7, 22, 5, stone);
    c.rect(8, 4, 16, 4, stone);
    c.rect(5, 7, 22, 1, stone_l);
    c.rect(8, 4, 16, 1, stone_l);
    c.rect(13, 4, 1, 3, stone_d);
    c.rect(19, 7, 1, 5, stone_d);
    c.outline(5, 7, 22, 5, stone_d, 1);
    c.outline(8, 4, 16, 4, stone_d, 1);
    // 门内：暗底
    c.rect(8, 12, 16, 33, dark);
    // 旋涡（帧相位不同；帧 2 更亮）
    let boost = frame == 2;
    let mut y = 13;
    while y < 44 {
        let t = (y - 13) as f32 / 31.0;
        // 中间最宽、上下收窄的门洞
        let w = (5.0 + 5.0 * (1.0 - ((t - 0.5).abs() * 1.7).min(1.0))) as i32;
        let phase = if frame == 0 {
            0
        } else if frame == 1 {
            2
        } else {
            1
        };
        let off = ((y as f32 * 0.7 + phase as f32 * 1.5).sin() * 1.6) as i32;
        for x in (16 - w)..(16 + w) {
            let d = (x - 16).abs();
            let col = if d < 3 {
                core
            } else if d < w / 2 + 1 {
                if boost { glow_l } else { glow }
            } else {
                shade(glow, 0.72)
            };
            c.px(x + off, y, col);
        }
        // 涡臂（亮线，随帧移动）
        if (y + phase as i32 * 3) % 6 == 0 {
            let arm = if (y / 6) % 2 == 0 { 1 } else { -1 };
            for k in 0..(w / 2 + 1) {
                c.px(16 + off + arm * k, y, glow_l);
                c.px(16 + off + arm * k, y + 1, shade(glow, 0.82));
            }
        }
        y += 1;
    }
    // 悬浮光点
    for i in 0..5 {
        let px_ = 10 + (rnd01(i, 1, frame as u32 + 3) * 12.0) as i32;
        let py_ = 16 + (rnd01(i, 2, frame as u32 + 5) * 26.0) as i32;
        c.px(px_, py_, spark);
    }
    // 帧 2：紫电环绕（锯齿折线 + 外圈辉光）
    if frame == 2 {
        for k in 0..3 {
            let y0 = 14 + k * 10;
            let mut px_ = 6;
            let mut py_ = y0;
            while px_ < 26 {
                px_ += 2;
                py_ += if (px_ / 2 + k) % 2 == 0 { -2 } else { 2 };
                c.px(px_, py_, core);
                c.px(px_ + 1, py_, glow_l);
                if py_ + 1 < 48 {
                    c.px(px_, py_ + 1, glow);
                }
            }
        }
        // 拱门外辉光
        for i in 0..4 {
            let a = i as f32 * 0.4;
            c.px(2 + i, 10 + (a.sin() * 2.0) as i32, glow_l);
            c.px(29 - i, 10 + (a.cos() * 2.0) as i32, glow_l);
        }
    }
    c
}

/// 技能图标 16×16（0=普攻剑 1=震荡波 2=旋风 3=冲刺 4=治疗）
pub fn skill_icon(kind: u8, size: i32) -> Canvas {
    let mut c = Canvas::new(size, size);
    let sc = size as f32 / 16.0;
    let px = |v: f32| (v * sc) as i32;
    let gold = Color::new(0.95, 0.82, 0.32, 1.0);
    let pale = Color::new(0.90, 0.92, 0.96, 1.0);
    let blue = Color::new(0.45, 0.80, 1.0, 1.0);
    match kind {
        // 普攻：斜置剑
        0 => {
            for i in 0..11 {
                c.px(px(3.0) + i, px(12.0) - i, pale);
                c.px(px(3.0) + i, px(13.0) - i, Color::new(0.72, 0.75, 0.80, 1.0));
            }
            c.rect(px(3.0), px(11.0), px(4.0), px(2.0), Color::new(0.60, 0.44, 0.24, 1.0));
        }
        // 震荡：同心圆波
        1 => {
            c.rect(px(6.0), px(6.0), px(4.0), px(4.0), blue);
            for (r, col) in [(px(6.0) as i32, blue), (px(4.0) as i32, Color::new(0.35, 0.65, 0.90, 1.0))] {
                let cx = px(8.0);
                for a in 0..24 {
                    let ang = a as f32 / 24.0 * std::f32::consts::TAU;
                    let x = cx + (ang.cos() * r as f32) as i32;
                    let y = px(8.0) + (ang.sin() * r as f32) as i32;
                    c.px(x, y, col);
                }
            }
        }
        // 旋风：三个旋转箭头
        2 => {
            let cx = px(8.0);
            let cy = px(8.0);
            for k in 0..3 {
                let base = k as f32 * 2.094;
                for t in 0..10 {
                    let ang = base + t as f32 * 0.22;
                    let r = px(2.5) as f32 + t as f32 * sc * 0.45;
                    let x = cx + (ang.cos() * r) as i32;
                    let y = cy + (ang.sin() * r) as i32;
                    c.rect(x, y, px(2.0), px(2.0), pale);
                }
            }
        }
        // 冲刺：横向箭头
        3 => {
            for i in 0..7 {
                let w = px(1.0) + (7 - i) as i32 * px(1.2);
                c.rect(px(3.0) + i, px(8.0) - w / 2, px(1.2), w, gold);
            }
            c.rect(px(10.0), px(5.0), px(2.0), px(6.0), pale);
        }
        // 治疗：十字 + 光晕
        _ => {
            c.rect(px(6.0), px(3.0), px(4.0), px(10.0), Color::new(0.55, 0.95, 0.62, 1.0));
            c.rect(px(3.0), px(6.0), px(10.0), px(4.0), Color::new(0.55, 0.95, 0.62, 1.0));
            c.rect(px(7.0), px(5.0), px(2.0), px(6.0), Color::new(0.85, 1.0, 0.90, 1.0));
            c.rect(px(5.0), px(7.0), px(6.0), px(2.0), Color::new(0.85, 1.0, 0.90, 1.0));
        }
    }
    c
}

// ---------------------------------------------------------------- 武器 / 挥击 / 弹药
// 约定（便于渲染层旋转定位）：
// - 武器精灵 32×32，**刃/头朝上（-Y）**，握把中心在 (16, 26)；旋转时以 (16,26) 为轴心。
// - 箭矢 16×16，**箭头朝右（+X）**，画布中心 = 箭身中心；旋转角直接用速度方向。
// - 法术弹 16×16，画布中心 = 弹心。
// - 挥击弧 64×64，画布中心 = 圆心，弧线朝右（+X）方向展开；按挥击方向旋转即可。

/// 长剑：刃口高光 + 护手 + 缠柄 + 宝石
pub fn weapon_sword() -> Canvas {
    let mut c = Canvas::new(32, 32);
    let steel = Color::new(0.80, 0.83, 0.88, 1.0);
    let steel_l = Color::new(0.97, 0.98, 1.0, 1.0);
    let steel_d = Color::new(0.52, 0.55, 0.62, 1.0);
    let dark = Color::new(0.12, 0.11, 0.15, 1.0);
    let gold = Color::new(0.88, 0.72, 0.28, 1.0);
    let gold_d = Color::new(0.56, 0.42, 0.14, 1.0);
    let leather = Color::new(0.34, 0.23, 0.14, 1.0);
    let gem = Color::new(0.72, 0.20, 0.44, 1.0);
    // 剑身（上窄下略宽，中脊分左右明暗）
    let mut y = 2;
    while y < 19 {
        let t = (y - 2) as f32 / 17.0;
        let w = if t < 0.22 { 2 } else { 4 };
        let x = 16 - w / 2;
        c.rect(x, y, w, 1, steel);
        c.px(x, y, steel_l);          // 刃口高光
        c.px(x + w - 1, y, steel_d);  // 背侧暗
        if w > 2 {
            c.px(x + 1, y, steel_l);
            c.px(x + w - 2, y, steel_d);
        }
        y += 1;
    }
    c.px(16, 2, steel_l);
    c.px(15, 3, steel_l);
    // 剑尖轮廓
    c.px(16, 1, dark);
    c.px(15, 1, dark);
    // 剑身左右描边
    for yy in 3..19 {
        c.px(13, yy, dark);
        c.px(18, yy, dark);
    }
    // 血槽（中脊）
    c.rect(16, 5, 0, 0, dark);
    // 护手（横向金条 + 两端上翘）
    c.rect(8, 19, 16, 2, gold);
    c.rect(8, 19, 16, 1, Color::new(1.0, 0.90, 0.50, 1.0));
    c.rect(8, 21, 16, 1, gold_d);
    c.rect(7, 18, 2, 2, gold);
    c.rect(23, 18, 2, 2, gold);
    c.outline(8, 19, 16, 2, dark, 1);
    // 宝石（护手中央）
    c.rect(15, 18, 3, 3, gem);
    c.px(15, 18, Color::new(1.0, 0.72, 0.90, 1.0));
    c.px(17, 20, Color::new(0.44, 0.10, 0.28, 1.0));
    // 缠柄
    c.rect(14, 21, 4, 6, leather);
    c.rect(14, 21, 1, 6, shade(leather, 0.72));
    for k in 0..3 {
        c.rect(14, 22 + k * 2, 4, 1, shade(leather, 0.80));
    }
    // 柄头
    c.rect(13, 27, 6, 2, gold);
    c.rect(13, 27, 6, 1, Color::new(1.0, 0.90, 0.50, 1.0));
    c.outline(13, 27, 6, 2, dark, 1);
    c
}

/// 法杖：木杖 + 缠布 + 顶端三层辉光宝珠
pub fn weapon_staff() -> Canvas {
    let mut c = Canvas::new(32, 32);
    let wood = Color::new(0.42, 0.29, 0.17, 1.0);
    let wood_l = Color::new(0.56, 0.40, 0.24, 1.0);
    let wood_d = Color::new(0.26, 0.18, 0.11, 1.0);
    let cloth = Color::new(0.34, 0.29, 0.48, 1.0);
    let cloth_l = Color::new(0.46, 0.40, 0.62, 1.0);
    let cyan = Color::new(0.55, 0.88, 1.0, 1.0);
    // 杖身（略带弧度）
    for y in 10..31 {
        let bend = ((y as f32 - 10.0) * 0.16).sin() * 1.0;
        let x = 15 + bend as i32;
        c.rect(x, y, 2, 1, wood);
        c.px(x, y, wood_l);
        c.px(x + 1, y, wood_d);
    }
    // 缠布（三道）+ 飘带
    for k in 0..3 {
        c.rect(13, 14 + k * 5, 6, 2, cloth);
        c.rect(13, 14 + k * 5, 6, 1, cloth_l);
        c.px(19, 14 + k * 5 + 1, cloth);
    }
    c.rect(19, 22, 2, 4, cloth);
    c.rect(21, 24, 2, 3, shade(cloth, 0.8));
    // 杖头三爪（托住宝珠）
    c.rect(12, 10, 2, 4, wood_d);
    c.rect(18, 10, 2, 4, wood_d);
    c.rect(14, 11, 4, 2, wood_d);
    // 宝珠：三层辉光 + 硬芯
    let ox = 16;
    let oy = 7;
    ellipse(&mut c, ox, oy, 6, 6, Color::new(cyan.r, cyan.g, cyan.b, 0.22));
    ellipse(&mut c, ox, oy, 4, 4, Color::new(cyan.r, cyan.g, cyan.b, 0.52));
    ellipse(&mut c, ox, oy, 3, 3, Color::new(0.42, 0.78, 1.0, 0.95));
    c.px(ox, oy, Color::new(1.0, 1.0, 1.0, 1.0));
    c.px(ox - 1, oy - 1, Color::new(0.86, 0.97, 1.0, 1.0));
    c.px(ox + 1, oy + 1, Color::new(0.30, 0.62, 0.88, 1.0));
    c
}

/// 猎弓：弓臂弧线 + 弓弦 + 握把
pub fn weapon_bow() -> Canvas {
    let mut c = Canvas::new(32, 32);
    let wood = Color::new(0.50, 0.34, 0.18, 1.0);
    let wood_l = Color::new(0.66, 0.48, 0.26, 1.0);
    let wood_d = Color::new(0.30, 0.20, 0.11, 1.0);
    let string = Color::new(0.90, 0.88, 0.76, 1.0);
    let wrap = Color::new(0.36, 0.26, 0.15, 1.0);
    // 弓臂：右侧外凸弧（上下对称）
    for i in 0..29 {
        let y = 2 + i;
        let t = i as f32 / 28.0;
        // 弧线：中间最靠右，两端回收
        let x = 10 + ((t * std::f32::consts::PI).sin() * 11.0) as i32;
        c.px(x, y, wood);
        c.px(x - 1, y, wood_l); // 内侧受光
        c.px(x + 1, y, wood_d); // 外侧暗
        // 弓臂中段加厚
        if (0.42..0.62).contains(&t) {
            c.px(x + 1, y, wood_l);
        }
    }
    // 弓梢（两端收细 + 弦槽）
    c.px(10, 1, wood_d);
    c.px(10, 30, wood_d);
    // 弓弦：两端到握把的直线
    line_px(&mut c, 10, 2, 16, 16, string);
    line_px(&mut c, 16, 16, 10, 29, string);
    // 握把（中段缠皮）
    c.rect(13, 13, 5, 7, wrap);
    c.rect(13, 13, 5, 1, shade(wrap, 1.4));
    for k in 0..3 {
        c.rect(13, 14 + k * 2, 5, 1, shade(wrap, 0.78));
    }
    // 箭头搭弦处的高光
    c.px(15, 16, Color::new(1.0, 0.94, 0.70, 1.0));
    c
}

/// 双匕：两把短刃交叉
pub fn weapon_dagger() -> Canvas {
    let mut c = Canvas::new(32, 32);
    let steel = Color::new(0.82, 0.85, 0.90, 1.0);
    let steel_l = Color::new(0.98, 0.99, 1.0, 1.0);
    let steel_d = Color::new(0.50, 0.54, 0.60, 1.0);
    let dark = Color::new(0.12, 0.11, 0.15, 1.0);
    let gold = Color::new(0.86, 0.70, 0.26, 1.0);
    let grip = Color::new(0.30, 0.20, 0.14, 1.0);
    // 两把刀：沿两条对角线（左下→右上 / 左上→右下）
    for s in 0..2 {
        let (x0, y0, x1, y1) = if s == 0 { (5i32, 27i32, 27i32, 5i32) } else { (27, 27, 5, 5) };
        // 刃：三条平行线做出宽度和明暗
        for off in -1i32..=1 {
            let col = if off == -1 { steel_l } else if off == 0 { steel } else { steel_d };
            line_px(&mut c, x0 + if s == 0 { 0 } else { 0 }, y0 + off, x1, y1 + off, col);
        }
        // 刃尖
        c.px(x1, y1, steel_l);
        c.px(x1 - 1, y1 + 1, dark);
        // 护手（垂直于刃的小金条）
        let gx = if s == 0 { 8 } else { 24 };
        let gy = if s == 0 { 24 } else { 24 };
        c.rect(gx - 2, gy - 1, 4, 2, gold);
        c.rect(gx - 1, gy, 2, 2, gold);
        // 握把
        let bx = if s == 0 { 6 } else { 24 };
        c.rect(bx, 26, 2, 4, grip);
        c.rect(bx, 26, 1, 4, shade(grip, 1.4));
        // 柄头
        c.rect(bx - 1, 30, 4, 2, gold);
    }
    c
}

/// 圣杖：细杖 + 顶部光环 + 十字圣光
pub fn weapon_holy() -> Canvas {
    let mut c = Canvas::new(32, 32);
    let steel = Color::new(0.74, 0.78, 0.84, 1.0);
    let steel_l = Color::new(0.96, 0.98, 1.0, 1.0);
    let steel_d = Color::new(0.46, 0.50, 0.58, 1.0);
    let gold = Color::new(0.96, 0.86, 0.42, 1.0);
    let holy = Color::new(1.0, 0.98, 0.78, 1.0);
    // 细杖身
    for y in 12..31 {
        c.rect(15, y, 2, 1, steel);
        c.px(15, y, steel_l);
        c.px(16, y, steel_d);
    }
    // 杖身缠金环
    for k in 0..3 {
        c.rect(14, 16 + k * 5, 4, 1, gold);
    }
    // 光环（椭圆环，外圈淡光）
    ellipse(&mut c, 16, 8, 7, 7, Color::new(1.0, 0.96, 0.70, 0.14));
    ellipse_ring(&mut c, 16, 8, 7, 7, Color::new(1.0, 0.90, 0.52, 0.95), 1);
    ellipse_ring(&mut c, 16, 8, 6, 6, Color::new(1.0, 0.96, 0.70, 0.42), 1);
    // 十字圣光（环内）
    c.rect(15, 4, 2, 9, holy);
    c.rect(12, 7, 9, 2, holy);
    c.px(16, 8, Color::new(1.0, 1.0, 1.0, 1.0));
    // 四向光芒
    c.px(16, 0, holy);
    c.px(16, 1, Color::new(1.0, 0.98, 0.82, 0.7));
    c.px(9, 8, Color::new(1.0, 0.98, 0.82, 0.6));
    c.px(23, 8, Color::new(1.0, 0.98, 0.82, 0.6));
    // 杖尖连接环
    c.rect(15, 11, 2, 2, gold);
    c
}

/// 双斧：两侧斧刃（直背 + 弧形刃口）+ 3px 短柄 + 固定块
pub fn weapon_axe() -> Canvas {
    let mut c = Canvas::new(32, 32);
    let steel = Color::new(0.76, 0.79, 0.84, 1.0);
    let steel_l = Color::new(0.97, 0.99, 1.0, 1.0);
    let steel_d = Color::new(0.44, 0.47, 0.54, 1.0);
    let steel_dd = Color::new(0.28, 0.30, 0.36, 1.0);
    let wood = Color::new(0.44, 0.30, 0.18, 1.0);
    let wood_l = Color::new(0.58, 0.42, 0.25, 1.0);
    let dark = Color::new(0.12, 0.11, 0.15, 1.0);
    // 柄（3px，贯穿上下，带受光边）
    c.rect(14, 4, 3, 25, wood);
    c.rect(14, 4, 1, 25, wood_l);
    c.rect(16, 4, 1, 25, shade(wood, 0.76));
    // 柄头
    c.rect(13, 28, 6, 3, Color::new(0.42, 0.40, 0.44, 1.0));
    c.rect(13, 28, 6, 1, Color::new(0.60, 0.58, 0.62, 1.0));
    // 左右斧刃：直背（靠柄一侧竖直）+ 外凸刃口
    for side in 0..2 {
        let dir: i32 = if side == 0 { -1 } else { 1 };
        let back_x = if dir < 0 { 11 } else { 20 }; // 直背位置
        // 刃身：从直背向外，越靠外刃口越薄（用行扫描）
        for y in 6..24 {
            // 刃口曲线：中间最外凸
            let t = (y as f32 - 6.0) / 18.0;
            let bulge = (t * std::f32::consts::PI).sin(); // 0..1..0
            let len = (2.0 + 9.0 * bulge) as i32;
            let x = back_x + if dir < 0 { -len } else { 0 };
            for i in 0..len {
                let xx = x + i;
                let k = i as f32 / len.max(1) as f32;
                let col = if k > 0.78 { steel_l } else if k > 0.3 { steel } else { steel_d };
                c.px(xx, y, col);
            }
            // 直背加厚 1px 并压暗（斧背）
            c.px(if dir < 0 { back_x } else { back_x - 1 }, y, steel_dd);
        }
        // 刃口描边（最外缘 1px 暗，勾出刃线）
        for y in 6..24 {
            let t = (y as f32 - 6.0) / 18.0;
            let bulge = (t * std::f32::consts::PI).sin();
            let len = 2 + (9.0 * bulge) as i32;
            let xx = if dir < 0 { back_x - len - 1 } else { back_x + len };
            if bulge > 0.05 {
                c.px(xx, y, steel_dd);
            }
        }
        // 固定块（把斧刃卡在柄上）
        let sx = if dir < 0 { 10 } else { 19 };
        c.rect(sx, 8, 3, 8, Color::new(0.38, 0.34, 0.36, 1.0));
        c.outline(sx, 8, 3, 8, dark, 1);
        c.rect(sx + 1, 8, 1, 8, Color::new(0.54, 0.50, 0.52, 1.0));
    }
    c
}

/// 挥击弧（64×64，透明底）：frame 0 窄→1 宽→2 散开
pub fn slash_arc(frame: u8, color: Color) -> Canvas {
    let mut c = Canvas::new(64, 64);
    let cx = 32.0f32;
    let cy = 32.0f32;
    // 每帧：起止角、半径、厚度
    let (a0, a1, r_in, r_out, alpha, gaps) = match frame {
        0 => (-0.55f32, 0.55f32, 11.0f32, 20.0f32, 0.95f32, false),
        1 => (-0.95, 0.95, 12.0, 26.0, 0.85, false),
        _ => (-1.25, 1.25, 16.0, 31.0, 0.55, true),
    };
    let steps = 72;
    for i in 0..steps {
        let t = i as f32 / steps as f32;
        let ang = a0 + (a1 - a0) * t;
        // 弧两端渐细（新月形）
        let edge = (1.0 - (t * 2.0 - 1.0).abs()).powf(0.55);
        if gaps && (i * 7) % 5 == 0 {
            continue; // 最后一帧带断续，显得在散开
        }
        let r1 = r_in + (r_out - r_in) * edge;
        let r0 = r_in + (r_out - r_in) * edge * 0.42;
        let mut r = r0;
        while r <= r1 {
            let k = ((r - r0) / (r1 - r0).max(0.1)).clamp(0.0, 1.0);
            // 外缘更亮（刃光），内缘更淡
            let a = alpha * (0.25 + 0.75 * k) * edge;
            let col = if k > 0.82 {
                Color::new(1.0, 1.0, 1.0, a)
            } else {
                Color::new(color.r, color.g, color.b, a * 0.9)
            };
            let x = cx + ang.cos() * r;
            let y = cy + ang.sin() * r;
            c.px(x as i32, y as i32, col);
            // 加粗 1px（沿半径方向）
            c.px(x as i32, (y + 1.0) as i32, Color::new(col.r, col.g, col.b, a * 0.5));
            r += 1.0;
        }
    }
    c
}

/// 箭矢（16×16，箭头朝右）
pub fn arrow() -> Canvas {
    let mut c = Canvas::new(16, 16);
    let wood = Color::new(0.52, 0.36, 0.20, 1.0);
    let wood_l = Color::new(0.68, 0.50, 0.28, 1.0);
    let head = Color::new(0.84, 0.87, 0.92, 1.0);
    let head_l = Color::new(0.99, 1.0, 1.0, 1.0);
    let head_d = Color::new(0.52, 0.56, 0.64, 1.0);
    let feather = Color::new(0.92, 0.90, 0.82, 1.0);
    let feather_d = Color::new(0.62, 0.58, 0.50, 1.0);
    // 箭杆（1px 芯 + 上沿受光）
    c.rect(3, 7, 9, 2, wood);
    c.rect(3, 7, 9, 1, wood_l);
    // 箭头：逐行收窄的三角（右侧尖端）
    c.rect(12, 6, 2, 4, head);
    c.px(14, 6, head_l);
    c.px(14, 9, head_d);
    c.px(13, 5, head_l);
    c.px(13, 10, head_d);
    c.rect(11, 5, 1, 6, head);   // 倒钩底
    c.px(15, 7, head_l);
    c.px(15, 8, head);
    // 尾羽（上下两片，斜切口）
    c.rect(1, 4, 3, 3, feather);
    c.px(2, 3, feather_d);
    c.px(1, 3, feather);
    c.rect(1, 9, 3, 3, feather);
    c.px(2, 12, feather_d);
    c.px(1, 12, feather);
    // 羽轴 → 箭杆
    c.px(4, 7, feather_d);
    c.px(4, 8, feather_d);
    // 尾端凹口
    c.px(0, 7, feather_d);
    c.px(0, 8, feather_d);
    c
}

/// 法术弹通用（16×16）：core 芯色 + halo 光晕色，2 帧环绕光相位不同
pub fn magic_orb(frame: u8, core: Color, halo: Color) -> Canvas {
    let mut c = Canvas::new(16, 16);
    let f = frame & 1;
    // 外层光晕（两圈淡，alpha 更低，避免发灰）
    ellipse(&mut c, 8, 8, 6, 6, Color::new(halo.r, halo.g, halo.b, 0.20));
    ellipse(&mut c, 8, 8, 4, 4, Color::new(halo.r, halo.g, halo.b, 0.42));
    // 弹体：3×3 去角圆芯
    for (dx2, dy2) in [(0i32, 0i32), (-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)] {
        c.px(8 + dx2, 8 + dy2, halo);
    }
    c.px(7, 8, core);
    c.px(8, 8, core);
    c.px(9, 8, core);
    c.px(8, 7, core);
    c.px(8, 9, core);
    c.px(8, 8, Color::new(1.0, 1.0, 1.0, 1.0));
    c.px(7, 7, Color::new(1.0, 1.0, 1.0, 0.85));
    // 环绕光点（两帧位置不同 → 有旋转感）
    let off = if f == 0 { 0.0 } else { 1.6 };
    for i in 0..3 {
        let a = i as f32 * 2.09 + off;
        let x = 8.0 + a.cos() * 5.6;
        let y = 8.0 + a.sin() * 5.6;
        c.px(x as i32, y as i32, Color::new(halo.r, halo.g, halo.b, 0.85));
    }
    // 拖尾（朝左，速度朝右时）
    if f == 0 {
        c.px(2, 8, Color::new(halo.r, halo.g, halo.b, 0.45));
        c.px(3, 7, Color::new(halo.r, halo.g, halo.b, 0.30));
        c.px(3, 9, Color::new(halo.r, halo.g, halo.b, 0.30));
    } else {
        c.px(1, 8, Color::new(halo.r, halo.g, halo.b, 0.38));
        c.px(2, 7, Color::new(halo.r, halo.g, halo.b, 0.26));
        c.px(2, 9, Color::new(halo.r, halo.g, halo.b, 0.26));
    }
    c
}

/// 法师法术弹：蓝紫球（2 帧）
pub fn magic_bolt(frame: u8) -> Canvas {
    magic_orb(
        frame,
        Color::new(0.90, 0.92, 1.0, 1.0),
        Color::new(0.52, 0.42, 1.0, 1.0),
    )
}

/// 圣光弹（kind=3 可直接替换现在的方块绘制）
pub fn holy_bolt(frame: u8) -> Canvas {
    magic_orb(
        frame,
        Color::new(1.0, 1.0, 0.92, 1.0),
        Color::new(1.0, 0.90, 0.48, 1.0),
    )
}

/// 宝箱：32×32；open=false 关闭态，open=true 开盖态（第一帧，无光效）
pub fn chest_sprite(open: bool) -> Canvas {
    chest_sprite_fx(open, 0)
}

/// 宝箱带帧：frame 0 = 常态；frame 1 = 开盖金光溢出（光柱 + 金粒 + 箱口亮金）
pub fn chest_sprite_fx(open: bool, frame: u8) -> Canvas {
    let mut c = Canvas::new(32, 32);
    let wood = Color::new(0.52, 0.34, 0.18, 1.0);
    let wood_d = Color::new(0.34, 0.21, 0.11, 1.0);
    let wood_l = Color::new(0.64, 0.45, 0.24, 1.0);
    let iron = Color::new(0.42, 0.42, 0.48, 1.0);
    let iron_l = Color::new(0.60, 0.60, 0.66, 1.0);
    let gold = Color::new(0.96, 0.82, 0.28, 1.0);
    let gold_l = Color::new(1.0, 0.95, 0.66, 1.0);

    if frame >= 1 && open {
        // ── 金光溢出：从箱口向上的锥形光柱（alpha 逐层递减）──
        for k in 0..8 {
            let t = k as f32 / 8.0;
            let w = (12.0 + 12.0 * t) as i32;
            let a = 0.60 * (1.0 - t * 0.85);
            let y0 = 15 - k * 2;
            for x in (16 - w / 2)..(16 + w / 2) {
                // 中心更亮、边缘更淡 → 出光柱
                let d = ((x - 16) as f32).abs() / (w as f32 * 0.5);
                let fade = (1.0 - d * 0.55).max(0.15);
                c.px(x, y0, Color::new(1.0, 0.94, 0.56, a * fade));
                if k < 6 {
                    c.px(x, y0 + 1, Color::new(1.0, 0.88, 0.44, a * fade * 0.6));
                }
            }
        }
        // 金色粒子 + 三颗金星
        for i in 0..8 {
            let px_ = 7 + (rnd01(i, 1, 41) * 18.0) as i32;
            let py_ = 1 + (rnd01(i, 2, 43) * 13.0) as i32;
            c.px(px_, py_, gold_l);
            if i % 2 == 0 {
                c.px(px_, py_ + 1, gold);
            }
        }
        for (sx0, sy0) in [(10i32, 6i32), (21, 4), (15, 1)] {
            c.px(sx0, sy0, gold_l);
            c.px(sx0 - 1, sy0, gold);
            c.px(sx0 + 1, sy0, gold);
            c.px(sx0, sy0 - 1, gold);
            c.px(sx0, sy0 + 1, gold);
        }
    }

    if open {
        // 掀开的盖（向后压扁）
        c.rect(4, 4, 24, 7, wood_d);
        c.rect(5, 5, 22, 5, shade(wood, 0.92));
        c.rect(4, 4, 24, 1, wood_l);
        c.rect(4, 4, 3, 7, iron);
        c.rect(25, 4, 3, 7, iron);
        c.rect(5, 6, 22, 1, wood_d);
        // 箱体
        c.rect(5, 12, 22, 16, wood);
        c.outline(5, 12, 22, 16, wood_d, 2);
        c.rect(5, 12, 22, 1, wood_l);
        // 内衬亮金（箱口 + 内部）
        c.rect(7, 12, 18, 4, gold);
        c.rect(8, 12, 16, 2, gold_l);
        c.rect(7, 16, 18, 1, shade(gold, 0.7));
        // 木纹
        for k in 0..3 {
            c.rect(8, 18 + k * 3, 16, 1, shade(wood, 0.82));
        }
        // 铁包角
        c.rect(5, 12, 3, 16, iron);
        c.rect(24, 12, 3, 16, iron);
        c.rect(5, 12, 1, 16, iron_l);
        c.rect(24, 12, 1, 16, iron_l);
    } else {
        // 关闭：箱盖 + 箱体 + 金锁 + 铁箍 + 木纹
        c.rect(4, 8, 24, 20, wood);
        c.outline(4, 8, 24, 20, wood_d, 2);
        c.rect(4, 8, 24, 7, shade(wood, 1.08)); // 盖
        c.rect(4, 8, 24, 2, wood_l);
        c.rect(4, 14, 24, 1, wood_d); // 盖缝
        c.rect(4, 8, 4, 20, iron);
        c.rect(24, 8, 4, 20, iron);
        c.rect(4, 8, 1, 20, iron_l);
        c.rect(24, 8, 1, 20, iron_l);
        // 锁扣
        c.rect(13, 6, 6, 7, iron_l);
        c.rect(14, 14, 4, 7, gold);
        c.rect(15, 16, 2, 2, Color::new(0.58, 0.44, 0.12, 1.0));
        c.px(14, 14, gold_l);
        c.px(17, 20, shade(gold, 0.72));
        // 木纹
        for k in 0..3 {
            c.rect(9, 17 + k * 4, 14, 1, shade(wood, 0.80));
        }
        // 底部落影
        c.rect(6, 27, 20, 1, Color::new(0.0, 0.0, 0.0, 0.20));
    }
    c
}

/// 围栏 / 路灯等小物件
pub fn lamp_sprite() -> Canvas {
    let mut c = Canvas::new(16, 40);
    c.rect(7, 16, 2, 24, WOOD);
    c.rect(6, 8, 4, 8, GLOW);
    c.rect(7, 9, 2, 6, Color::new(1.0, 0.94, 0.6, 1.0));
    c.outline(6, 8, 4, 8, Color::new(0.5, 0.36, 0.12, 1.0), 1);
    c.rect(5, 16, 6, 1, Color::new(0.42, 0.30, 0.16, 1.0));
    c
}

// ---------------------------------------------------------------- 角色

/// 角色外观参数（来自角色创建）
#[derive(Clone, Copy, Debug)]
pub struct CharLook {
    pub skin: Color,
    pub hair_color: Color,
    pub outfit: Color,
    pub hair: u8,  // 0 短发 1 长发 2 马尾 3 光头
    pub body: u8,  // 0 瘦 1 匀称 2 壮
}

impl Default for CharLook {
    fn default() -> Self {
        Self {
            skin: SKIN,
            hair_color: Color::new(0.14, 0.11, 0.10, 1.0),
            outfit: CLOAK,
            hair: 0,
            body: 1,
        }
    }
}

/// 玩家：16×22，dir 0=下 1=上 2=左 3=右，frame 0/1 行走
pub fn player_sprite(dir: u8, frame: u8) -> Canvas {
    player_sprite_look(dir, frame, &CharLook::default())
}

/// 带外观参数的玩家精灵：32×44（密度翻倍，能画出衣褶/手指/护手）
pub fn player_sprite_look(dir: u8, frame: u8, look: &CharLook) -> Canvas {
    let mut c = Canvas::new(32, 44);
    let bob = if frame == 1 { 2 } else { 0 };
    let leg_l = if frame == 1 { 2 } else { 0 };
    let leg_r = if frame == 1 { 0 } else { 2 };
    let dark = Color::new(0.10, 0.08, 0.10, 1.0);
    let outfit_dark = Color::new(look.outfit.r * 0.62, look.outfit.g * 0.62, look.outfit.b * 0.62, 1.0);
    let outfit_light = Color::new(
        (look.outfit.r * 1.22).min(1.0),
        (look.outfit.g * 1.22).min(1.0),
        (look.outfit.b * 1.22).min(1.0),
        1.0,
    );

    // 影子（椭圆感：三层）
    c.rect(6, 40, 20, 3, Color::new(0.0, 0.0, 0.0, 0.16));
    c.rect(9, 39, 14, 2, Color::new(0.0, 0.0, 0.0, 0.22));

    // 腿（裤 + 靴）
    c.rect(11, 30 + leg_l, 4, 10 - leg_l, Color::new(0.22, 0.18, 0.20, 1.0));
    c.rect(17, 30 + leg_r, 4, 10 - leg_r, Color::new(0.22, 0.18, 0.20, 1.0));
    c.rect(11, 37 + leg_l, 4, 3, Color::new(0.28, 0.20, 0.16, 1.0));
    c.rect(17, 37 + leg_r, 4, 3, Color::new(0.28, 0.20, 0.16, 1.0));

    // 身体（衣色 + 明暗 + 衣褶）
    let (bx, bw) = match look.body {
        0 => (12, 8),
        2 => (9, 14),
        _ => (10, 12),
    };
    let by = 16 + bob;
    c.rect(bx, by, bw, 15, look.outfit);
    c.rect(bx, by, 2, 15, outfit_dark);          // 左阴影
    c.rect(bx + bw - 2, by, 2, 15, outfit_dark); // 右阴影
    c.rect(bx + 2, by, bw - 4, 2, outfit_light); // 肩部高光
    c.rect(bx + bw / 2 - 1, by + 3, 1, 10, outfit_dark); // 衣褶
    c.outline(bx, by, bw, 15, dark, 1);

    // 金腰带
    c.rect(bx, by + 10, bw, 2, GLOW);
    c.rect(bx + bw / 2 - 2, by + 10, 4, 2, Color::new(1.0, 0.90, 0.45, 1.0));

    // 肩甲
    c.rect(bx - 2, by + 1, 3, 4, outfit_dark);
    c.rect(bx + bw - 1, by + 1, 3, 4, outfit_dark);

    // 手
    c.rect(bx - 2, by + 6, 3, 4, look.skin);
    c.rect(bx + bw - 1, by + 6, 3, 4, look.skin);

    // 头（肤色 + 明暗 + 五官）
    let hy = 5 + bob;
    c.rect(11, hy, 10, 10, look.skin);
    c.rect(11, hy, 2, 10, Color::new(look.skin.r * 0.86, look.skin.g * 0.86, look.skin.b * 0.86, 1.0));
    c.outline(11, hy, 10, 10, dark, 1);

    // 头发（按发型，更多层次）
    match look.hair {
        1 => {
            c.rect(10, hy - 3, 12, 5, look.hair_color);
            c.rect(9, hy - 1, 2, 12, look.hair_color);
            c.rect(21, hy - 1, 2, 12, look.hair_color);
            c.rect(11, hy + 1, 3, 2, Color::new(
                (look.hair_color.r * 1.3).min(1.0),
                (look.hair_color.g * 1.3).min(1.0),
                (look.hair_color.b * 1.3).min(1.0), 1.0));
        }
        2 => {
            c.rect(11, hy - 3, 10, 4, look.hair_color);
            c.rect(21, hy - 2, 2, 13, look.hair_color);
            c.rect(22, hy + 8, 2, 3, look.hair_color);
        }
        3 => {
            c.rect(11, hy - 2, 10, 2, look.hair_color);
            c.rect(12, hy + 1, 2, 1, Color::new(0.9, 0.85, 0.75, 0.5));
        }
        _ => {
            c.rect(11, hy - 3, 10, 4, look.hair_color);
            c.rect(12, hy + 1, 8, 1, look.hair_color);
        }
    }
    // 额带
    c.rect(11, hy + 3, 10, 1, GLOW);

    // 眼睛（按朝向）
    match dir {
        0 => {
            c.rect(13, hy + 5, 2, 2, INK);
            c.rect(17, hy + 5, 2, 2, INK);
            c.px(13, hy + 5, Color::new(1.0, 1.0, 1.0, 0.8));
            c.px(17, hy + 5, Color::new(1.0, 1.0, 1.0, 0.8));
        }
        1 => {}
        2 => {
            c.rect(12, hy + 5, 2, 2, INK);
            c.rect(15, hy + 5, 2, 2, INK);
        }
        _ => {
            c.rect(15, hy + 5, 2, 2, INK);
            c.rect(18, hy + 5, 2, 2, INK);
        }
    }

    // 武器：右手持剑（刃口高光 + 血槽 + 护手 + 缠柄 + 柄头），朝左时被身体遮住不画
    if dir != 2 {
        let steel = Color::new(0.82, 0.85, 0.90, 1.0);
        let steel_l = Color::new(0.98, 0.99, 1.0, 1.0);
        let steel_d = Color::new(0.54, 0.57, 0.64, 1.0);
        let gold_g = Color::new(0.86, 0.70, 0.26, 1.0);
        let leather = Color::new(0.34, 0.23, 0.14, 1.0);
        let wx = 25; // 剑身在角色右侧
        let top = by - 6;
        let bot = by + 11;
        // 剑身：上窄（尖）下宽，左侧刃口高光，右侧压暗
        let mut y = top;
        while y < bot {
            let t = (y - top) as f32 / (bot - top) as f32;
            let w = if t < 0.16 { 1 } else { 2 };
            c.rect(wx, y, w, 1, steel);
            c.px(wx, y, steel_l);
            if w > 1 {
                c.px(wx + 1, y, steel_d);
            }
            y += 1;
        }
        c.px(wx, top - 1, steel_l); // 剑尖
        c.px(wx, bot - 1, steel_d);
        // 护手（横向金条，比剑身宽）
        c.rect(wx - 2, bot, 6, 2, gold_g);
        c.rect(wx - 2, bot, 6, 1, Color::new(1.0, 0.90, 0.50, 1.0));
        c.outline(wx - 2, bot, 6, 2, Color::new(0.12, 0.11, 0.15, 1.0), 1);
        // 缠柄 + 柄头
        c.rect(wx, bot + 2, 2, 4, leather);
        c.px(wx, bot + 2, shade(leather, 1.5));
        c.rect(wx, bot + 3, 2, 1, shade(leather, 0.78));
        c.rect(wx, bot + 5, 2, 1, shade(leather, 0.78));
        c.rect(wx - 1, bot + 6, 4, 2, gold_g);
        c.rect(wx - 1, bot + 6, 4, 1, Color::new(1.0, 0.90, 0.50, 1.0));
        // 握剑的手（盖在柄上，肤色）
        c.rect(wx - 1, bot + 2, 3, 3, look.skin);
        c.px(wx + 1, bot + 2, shade(look.skin, 0.84));
        c.px(wx - 1, bot + 4, shade(look.skin, 0.72));
    }
    c
}

// ---------------------------------------------------------------- 调色/形状小工具

/// 压暗
#[inline]
fn shade(c: Color, k: f32) -> Color {
    Color::new(c.r * k, c.g * k, c.b * k, c.a)
}

/// 提亮
#[inline]
fn lighten(c: Color, k: f32) -> Color {
    Color::new((c.r * (1.0 + k)).min(1.0), (c.g * (1.0 + k)).min(1.0), (c.b * (1.0 + k)).min(1.0), c.a)
}

/// 按比例混色（不透明，保证像素边缘干净）
#[inline]
fn mixc(a: Color, b: Color, t: f32) -> Color {
    Color::new(
        a.r + (b.r - a.r) * t,
        a.g + (b.g - a.g) * t,
        a.b + (b.b - a.b) * t,
        1.0,
    )
}

/// 硬像素椭圆填充（无抗锯齿）
fn ellipse(c: &mut Canvas, cx: i32, cy: i32, rx: i32, ry: i32, col: Color) {
    if rx <= 0 || ry <= 0 {
        return;
    }
    let (rx, ry) = (rx as f32, ry as f32);
    for y in -(ry as i32)..=(ry as i32) {
        let t = 1.0 - (y as f32 / ry) * (y as f32 / ry);
        if t <= 0.0 {
            continue;
        }
        let w = (t.sqrt() * rx).round() as i32;
        for x in -w..=w {
            c.px(cx + x, cy + y, col);
        }
    }
}

/// 硬像素椭圆环（描边用）
fn ellipse_ring(c: &mut Canvas, cx: i32, cy: i32, rx: i32, ry: i32, col: Color, t: i32) {
    let (fx, fy) = (rx as f32, ry as f32);
    for y in -(fy as i32)..=(fy as i32) {
        for x in -(fx as i32)..=(fx as i32) {
            let d = (x as f32 / fx).powi(2) + (y as f32 / fy).powi(2);
            if d <= 1.0 && d >= 1.0 - 0.34 * t as f32 {
                c.px(cx + x, cy + y, col);
            }
        }
    }
}

/// 果冻/穹顶形状：顶部圆肩、底部平（史莱姆身体）
fn dome(c: &mut Canvas, x: i32, y: i32, w: i32, h: i32, col: Color) {
    if w <= 0 || h <= 0 {
        return;
    }
    for j in 0..h {
        let t = j as f32 / h as f32;
        let k = 0.42 + 0.58 * (t * std::f32::consts::FRAC_PI_2).sin();
        let ww = (w as f32 * k).round() as i32;
        let x0 = x + (w - ww) / 2;
        for i in 0..ww {
            c.px(x0 + i, y + j, col);
        }
    }
}

/// 锯齿裂缝：从 (x,y) 往 (dx,dy) 方向走出 1px 折线
fn crack(c: &mut Canvas, x: i32, y: i32, dx: i32, dy: i32, steps: i32, col: Color) {
    let mut cx = x;
    let mut cy = y;
    for i in 0..steps {
        cx += if i % 2 == 0 { dx } else { dx / 2 };
        cy += dy;
        c.px(cx, cy, col);
        if i % 3 == 1 {
            c.px(cx + 1, cy, shade(col, 0.85));
        }
    }
}

// ---------------------------------------------------------------- 怪物

/// 怪物精灵：底边落地、面朝镜头（狼/蝙蝠侧视），每种 2 帧。
/// kind: 0 史莱姆 1 狼 2 蝙蝠 3 石傀儡 4 骷髅法师
pub fn monster_sprite(kind_color: Color, kind: u8, frame: u8, size: i32) -> Canvas {
    let mut c = Canvas::new(size, size);
    let s = size;
    let f1 = frame == 1;
    let deep = Color::new(0.09, 0.08, 0.12, 1.0);
    let white = Color::new(1.0, 1.0, 1.0, 1.0);

    // 接地阴影（两层硬椭圆；蝙蝠改淡，因为它在飞）
    let sa = if kind == 2 { 0.13 } else { 0.24 };
    ellipse(&mut c, s / 2, s - 2, s / 2 - s / 6, 2, Color::new(0.0, 0.0, 0.0, sa * 0.45));
    ellipse(&mut c, s / 2, s - 2, s / 2 - s / 3, 2, Color::new(0.0, 0.0, 0.0, sa));

    match kind {
        // ── 0 史莱姆：分层受光 + 双高光 + 内部气泡 + 底部沉降 ──
        0 => {
            let sq = if f1 { 2 } else { 0 };
            let w = s - s / 4 + sq;
            let x = (s - w) / 2;
            let bottom = s - 3;
            let h = (s as f32 * 0.60) as i32 + sq;
            let top = bottom - h;
            let dk = shade(kind_color, 0.44);
            // 描边
            dome(&mut c, x - 1, top - 1, w + 2, h + 1, dk);
            // 身体三层（下暗上亮）
            dome(&mut c, x, top, w, h, kind_color);
            dome(&mut c, x + 1, top + 1, w - 2, (h as f32 * 0.62) as i32, mixc(kind_color, white, 0.10));
            dome(&mut c, x + 2, top + 2, w - 4, (h as f32 * 0.36) as i32, mixc(kind_color, white, 0.26));
            // 底部沉降
            dome(&mut c, x + 1, bottom - (h as f32 * 0.26) as i32, w - 2, (h as f32 * 0.26) as i32, shade(kind_color, 0.74));
            c.rect(x + w / 5, bottom - 1, w - 2 * (w / 5), 1, shade(kind_color, 0.56));
            // 左上轮廓受光（1px）
            let rim = mixc(kind_color, white, 0.42);
            for j in (h / 4)..(h * 3 / 4) {
                let r = ((w.min(h) as f32) * 0.45).max(2.0) as i32;
                let cut = if j < r {
                    let a = (r - j) as f32;
                    let rr = r as f32;
                    (rr - (rr * rr - a * a).max(0.0).sqrt()).round() as i32
                } else {
                    0
                };
                c.px(x + cut, top + j, rim);
            }
            // 高光：柔光 + 硬芯
            let hlx = x + w / 3;
            let hly = top + (h as f32 * 0.34) as i32;
            ellipse(&mut c, hlx, hly, (w as f32 * 0.19) as i32, (h as f32 * 0.13) as i32, mixc(kind_color, white, 0.50));
            ellipse(&mut c, hlx, hly, (w as f32 * 0.09) as i32, (h as f32 * 0.06) as i32, mixc(kind_color, white, 0.85));
            c.px(hlx, hly, white);
            // 内部气泡
            for i in 0..3 {
                let bx = x + 4 + (rnd01(i, 1, 7) * (w - 8) as f32) as i32;
                let by = top + (h as f32 * 0.45) as i32 + (rnd01(i, 2, 9) * (h as f32 * 0.35) as f32) as i32;
                c.px(bx, by, mixc(kind_color, white, 0.60));
                c.px(bx + 1, by, mixc(kind_color, white, 0.34));
            }
            // 眼睛 + 嘴
            let ey = top + (h as f32 * 0.42) as i32;
            let e1 = x + w / 4;
            let e2 = x + w - w / 4 - 1;
            for ex in [e1, e2] {
                c.rect(ex, ey, 2, 3, deep);
                c.px(ex, ey, white);
            }
            c.rect(x + w / 2 - 2, ey + 5, 4, 1, shade(kind_color, 0.42));
            c.px(x + w / 2 - 3, ey + 4, shade(kind_color, 0.42));
            c.px(x + w / 2 + 2, ey + 4, shade(kind_color, 0.42));
        }

        // ── 1 狼：圆桶躯干 + 四腿 + 摆动尾 + 竖耳 + 背毛 ──
        1 => {
            let ground = s - 3;
            let bh = ((s as f32) * 0.30) as i32;
            let bw = ((s as f32) * 0.55) as i32;
            let bx = s / 5;
            let by = s / 2 - bh / 2 + if f1 { 1 } else { 0 };
            let dk = shade(kind_color, 0.70);
            let lt = lighten(kind_color, 0.24);
            let lw = (s / 9).max(3);
            let leg_top = by + bh - 1;
            let leg_h = (ground - leg_top).max(3);
            // 尾巴（身后左上翘，帧 1 再抬高）
            let lift = if f1 { 3 } else { 0 };
            for k in 0..3i32 {
                let ww = (3 - k / 2).max(1);
                let x = bx - 1 - k * 2;
                let y = by + bh / 3 - k * 2 - lift;
                c.rect(x, y, ww + 1, 3 - k, shade(kind_color, 0.86 - 0.07 * k as f32));
            }
            c.rect(bx - 6, by + bh / 3 - 5 - lift, 2, 2, lt);
            // 后腿（压暗）
            for i in 0..2 {
                let lx = bx + 1 + i * (bw / 3);
                let off = if f1 { (1 - i) * 2 } else { i * 2 };
                let h = leg_h - off;
                c.rect(lx, leg_top, lw, h, dk);
                c.rect(lx, leg_top, 1, h, shade(kind_color, 0.54));
                c.rect(lx - 1, leg_top + h, lw + 2, 2, shade(kind_color, 0.46));
            }
            // 躯干：椭圆 + 矩形填充（避免过扁）
            ellipse(&mut c, bx + bw / 2, by + bh / 2, bw / 2, bh / 2, kind_color);
            c.rect(bx + 2, by + 1, bw - 4, bh - 2, kind_color);
            // 臀/胸鼓包
            ellipse(&mut c, bx + bw / 5, by + bh / 2 + 1, bw / 4, bh / 2, kind_color);
            ellipse(&mut c, bx + bw - bw / 5, by + bh / 2 + 1, bw / 4, bh / 2, kind_color);
            // 背脊受光 / 腹部落影
            c.rect(bx + 3, by, bw - 6, 2, lt);
            c.rect(bx + 2, by + bh - 2, bw - 4, 1, shade(kind_color, 0.64));
            // 背毛束
            for i in 0..7 {
                let fx = bx + 3 + i * (bw - 5) / 7;
                c.px(fx, by - 1, shade(kind_color, 0.80));
                c.px(fx + 1, by - 1, lt);
            }
            // 前腿（亮）
            for i in 0..2 {
                let lx = bx + bw / 2 + i * (bw / 4);
                let off = if f1 { i * 2 } else { (1 - i) * 2 };
                let h = leg_h - off;
                c.rect(lx, leg_top, lw, h, shade(kind_color, 0.94));
                c.rect(lx, leg_top, 1, h, shade(kind_color, 0.76));
                c.rect(lx - 1, leg_top + h, lw + 2, 2, shade(kind_color, 0.58));
            }
            // 脖子
            c.rect(bx + bw - 4, by - 1, 5, 4, kind_color);
            // 头
            let hx = bx + bw + s / 14;
            let hy = by - s / 12;
            ellipse(&mut c, hx, hy, s / 7, s / 8, kind_color);
            c.rect(hx - s / 12, hy - 1, s / 6, 1, lt);
            // 吻部
            let mz = hx + s / 10;
            let mw = (s / 9).max(3);
            c.rect(mz, hy + 1, mw, (s as f32 * 0.13) as i32, shade(kind_color, 0.96));
            c.rect(mz + mw - 1, hy + 1, 1, (s as f32 * 0.13) as i32, shade(kind_color, 0.68));
            c.rect(mz + 1, hy + (s as f32 * 0.13) as i32, 1, 1, deep); // 嘴
            c.rect(mz + mw - 2, hy + 1, 1, 1, deep); // 鼻
            // 耳（阶梯三角）
            for i in 0..4i32 {
                c.rect(hx - s / 9 + i, hy - s / 6 + i, 1, 3, shade(kind_color, 0.84));
                c.rect(hx + s / 24 + i, hy - s / 7 + i, 1, 3, shade(kind_color, 0.84));
            }
            // 眼（琥珀）
            let ex = hx - s / 20;
            c.rect(ex, hy - 1, 2, 2, Color::new(1.0, 0.80, 0.24, 1.0));
            c.px(ex + 1, hy - 1, deep);
            // 獠牙
            c.px(mz + 1, hy + (s as f32 * 0.13) as i32 + 1, Color::new(1.0, 0.96, 0.90, 1.0));
        }

        // ── 2 蝙蝠：拱形翼膜 + 三根翼骨 + 扇贝后缘 + 红眼 ──
        2 => {
            let cx = s / 2;
            let cy = s / 2 + if f1 { 2 } else { 0 };
            let bw2 = ((s as f32) * 0.17) as i32;
            let bh2 = ((s as f32) * 0.26) as i32;
            let span = s / 2 - bw2 - 1;
            let mem = shade(kind_color, 0.96);
            let mem_d = shade(kind_color, 0.62);
            let mem_l = mixc(kind_color, Color::new(1.0, 1.0, 1.0, 1.0), 0.24);
            let up = if f1 { 2 } else { -2 };
            for side in 0..2 {
                let dir: i32 = if side == 0 { -1 } else { 1 };
                // 翼膜：按列扫，越靠翼尖越薄，上缘拱起，后缘下垂
                for i in 0..span {
                    let t = i as f32 / span as f32;
                    let thick = ((1.0 - t * 0.85) * (s as f32 * 0.32) + 1.0) as i32;
                    let arch = ((t * std::f32::consts::PI).sin() * (s as f32 * 0.12)) as i32;
                    let y = cy - bh2 + up - arch + ((t * t) * (s as f32 * 0.10)) as i32;
                    let x = cx + dir * (bw2 + i);
                    c.rect(x, y, 1, thick, if t > 0.74 { mem_d } else { mem });
                    c.px(x, y, mem_l);
                    // 扇贝后缘：每 3 列收 1px
                    if i % 3 == 2 && thick > 2 {
                        c.px(x, y + thick - 1, mem_d);
                    }
                }
                // 翼骨（3 根斜线，从肩到翼尖方向）
                for k in 0..3 {
                    let t0 = 0.16 + 0.26 * k as f32;
                    let x0 = cx + dir * (bw2 + (span as f32 * t0) as i32);
                    let y0 = cy - bh2 + up;
                    let x1 = cx + dir * (span + bw2 - 1);
                    let y1 = cy - bh2 + up + (s as f32 * 0.14) as i32;
                    let steps = ((x1 - x0) as f32).abs().max(1.0) as i32;
                    for st in 0..steps {
                        let tt = st as f32 / steps as f32;
                        let x = x0 + ((x1 - x0) as f32 * tt) as i32;
                        let y = y0 + ((y1 - y0) as f32 * tt) as i32;
                        c.px(x, y, shade(kind_color, 0.52));
                    }
                }
            }
            // 身体（绒球）
            ellipse(&mut c, cx, cy, bw2 + 1, bh2, kind_color);
            ellipse(&mut c, cx, cy - 2, bw2, bh2 - 2, mixc(kind_color, Color::new(1.0, 1.0, 1.0, 1.0), 0.18));
            ellipse_ring(&mut c, cx, cy, bw2 + 1, bh2, shade(kind_color, 0.45), 1);
            // 耳（两只尖三角）
            for e in 0..2 {
                let ex = cx + if e == 0 { -bw2 + 1 } else { bw2 - 3 };
                for i in 0..3 {
                    c.rect(ex + i, cy - bh2 - 2 + i, 1, 3, shade(kind_color, 0.82));
                }
            }
            // 红眼 + 反光
            let ey = cy - 1;
            c.rect(cx - 2, ey, 2, 2, Color::new(1.0, 0.30, 0.28, 1.0));
            c.rect(cx + 1, ey, 2, 2, Color::new(1.0, 0.30, 0.28, 1.0));
            c.px(cx - 2, ey, Color::new(1.0, 0.88, 0.84, 1.0));
            c.px(cx + 2, ey, Color::new(1.0, 0.88, 0.84, 1.0));
            // 獠牙
            c.px(cx - 1, ey + 3, Color::new(1.0, 1.0, 0.96, 1.0));
            c.px(cx + 1, ey + 3, Color::new(1.0, 1.0, 0.96, 1.0));
        }

        // ── 3 石傀儡：粗石墩腿 + 方块躯干 + 深裂 + 苔藓 + 熔核眼 ──
        3 => {
            let st = kind_color;
            let dk = shade(st, 0.52);
            let lt = lighten(st, 0.22);
            let moss = Color::new(0.28, 0.50, 0.24, 1.0);
            let moss_l = Color::new(0.44, 0.66, 0.34, 1.0);
            let ember = Color::new(1.0, 0.62, 0.20, 1.0);
            let ember_h = Color::new(1.0, 0.95, 0.74, 1.0);
            let lift = if f1 { 2 } else { 0 };
            // 腿
            let lw = (s / 5).max(4);
            let ly = s - (s as f32 * 0.20) as i32;
            for lx in [s / 6 + 1, s - s / 6 - 1 - lw] {
                c.rect(lx, ly, lw, s - ly - 2, shade(st, 0.76));
                c.outline(lx, ly, lw, s - ly - 2, dk, 1);
                c.rect(lx + 1, ly + 1, lw - 2, 1, lt);
            }
            // 躯干
            let tx = s / 6;
            let tw = s - s / 3;
            let ty = (s as f32 * 0.30) as i32 + if f1 { 1 } else { 0 };
            let th = (ly - ty - 1).max(6);
            c.rect(tx, ty, tw, th, st);
            c.outline(tx, ty, tw, th, dk, 1);
            // 岩面：左上受光 / 右下暗面 / 胸腹分块
            c.rect(tx + 1, ty + 1, tw - 2, 3, lt);
            c.rect(tx + 1, ty + 1, 2, th - 2, lighten(st, 0.10));
            c.rect(tx + tw - 3, ty + 2, 2, th - 4, shade(st, 0.74));
            c.rect(tx + 2, ty + th - 2, tw - 4, 1, shade(st, 0.60));
            c.rect(tx + 2, ty + th / 2, tw - 4, 1, shade(st, 0.66));
            // 深裂（暗线，旁边不再提亮，硬边）
            crack(&mut c, tx + tw / 3, ty + 4, 1, 1, 5, shade(st, 0.34));
            crack(&mut c, tx + tw - 4, ty + 3, -1, 1, 6, shade(st, 0.34));
            crack(&mut c, tx + 3, ty + th - 4, 1, -1, 4, shade(st, 0.34));
            // 手臂 + 拳
            let aw = (s / 7).max(4);
            for side in 0..2 {
                let ax = if side == 0 { tx - aw } else { tx + tw };
                let ay = ty + 3 - lift;
                let ah = th - 4;
                c.rect(ax, ay, aw, ah, shade(st, 0.90));
                c.outline(ax, ay, aw, ah, dk, 1);
                c.rect(ax + 1, ay + 1, aw - 2, 2, lt);
                // 拳
                let fw = aw + 2;
                let fx = ax - 1;
                let fy = ay + ah - fw;
                c.rect(fx, fy, fw, fw, shade(st, 0.82));
                c.outline(fx, fy, fw, fw, dk, 1);
                c.rect(fx + 1, fy + 1, fw - 2, 1, lt);
                c.rect(fx + 1, fy + fw / 2, fw - 2, 1, shade(st, 0.60));
            }
            // 头
            let hw = ((tw as f32) * 0.76) as i32;
            let hx = (s - hw) / 2;
            let hh = ((s as f32) * 0.22) as i32;
            let hy = ty - hh + 1;
            c.rect(hx, hy, hw, hh, lighten(st, 0.12));
            c.outline(hx, hy, hw, hh, dk, 1);
            c.rect(hx + 1, hy + 1, hw - 2, 2, lighten(st, 0.30));
            crack(&mut c, hx + hw / 2, hy + 2, 1, 1, 3, shade(st, 0.34));
            // 熔核眼（暗圈 + 亮芯）
            for e in 0..2 {
                let ex = hx + 3 + e * (hw - 6).max(1);
                let ey = hy + hh / 2 - 1;
                c.rect(ex - 1, ey - 1, 4, 3, shade(st, 0.34));
                c.rect(ex, ey, 3, 2, ember);
                c.px(ex, ey, ember_h);
                c.px(ex + 1, ey, ember_h);
                if f1 {
                    c.px(ex + 1, ey + 2, Color::new(1.0, 0.50, 0.16, 1.0));
                }
            }
            // 肩头 / 头顶苔藓
            for i in 0..9 {
                let mx = tx + 1 + (rnd01(i, 3, 401) * (tw - 2) as f32) as i32;
                let my = ty + (rnd01(i, 4, 402) * 2.0) as i32;
                c.px(mx, my, moss);
                if i % 2 == 0 {
                    c.px(mx, my + 1, moss_l);
                }
            }
            c.rect(hx + 1, hy - 1, 3, 1, moss);
            c.px(hx + hw - 2, hy - 1, moss_l);
        }

        // ── 4 骷髅法师：宽袍竖褶 + 尖兜帽 + 骨脸鬼火 + 法杖宝珠辉光 ──
        _ => {
            let robe = Color::new(0.34, 0.29, 0.48, 1.0);
            let robe_d = shade(robe, 0.68);
            let robe_l = lighten(robe, 0.22);
            let bone = Color::new(0.94, 0.92, 0.86, 1.0);
            let bone_d = shade(bone, 0.76);
            let cyan = Color::new(0.55, 0.88, 1.0, 1.0);
            let white = Color::new(1.0, 1.0, 1.0, 1.0);
            let sway = if f1 { 1 } else { 0 };
            let cx = s / 2;
            let top = (s as f32 * 0.42) as i32;
            let bot = s - 3;
            let rows = (bot - top).max(4);
            // 袍身（上窄下宽 + 竖褶）
            for j in 0..rows {
                let t = j as f32 / rows as f32;
                let w = (s as f32 * 0.36 * (0.72 + 0.62 * t)) as i32;
                let x0 = cx - w / 2 + sway;
                for i in 0..w {
                    let col = match (i + j / 7) % 6 {
                        0 => robe_l,
                        1 | 2 | 3 => robe,
                        _ => robe_d,
                    };
                    c.px(x0 + i, top + j, col);
                }
                c.px(x0, top + j, robe_d);
                c.px(x0 + w - 1, top + j, robe_d);
            }
            // 袍摆锯齿
            let hem_w = (s as f32 * 0.36 * 1.34) as i32;
            for i in 0..hem_w {
                if i % 3 != 0 {
                    c.px(cx - hem_w / 2 + sway + i, bot, robe_d);
                }
            }
            // 腰带 + 金坠
            let bw2 = (s as f32 * 0.36) as i32;
            c.rect(cx - bw2 / 2 + sway, top + rows / 3, bw2, 2, Color::new(0.52, 0.38, 0.20, 1.0));
            c.rect(cx - bw2 / 2 + sway, top + rows / 3, bw2, 1, Color::new(0.66, 0.50, 0.28, 1.0));
            c.rect(cx - 1 + sway, top + rows / 3 + 1, 2, 3, Color::new(0.88, 0.72, 0.28, 1.0));
            // 兜帽（尖顶三角）
            let hood_h = ((s as f32) * 0.30) as i32;
            for j in 0..hood_h {
                let w = (s as f32 * 0.36 * (0.34 + 0.66 * j as f32 / hood_h as f32)) as i32;
                let x0 = cx - w / 2 + sway;
                for i in 0..w {
                    let col = if i < 2 {
                        robe_l
                    } else if i > w - 3 {
                        robe_d
                    } else {
                        shade(robe, 0.86)
                    };
                    c.px(x0 + i, top - hood_h + j, col);
                }
            }
            c.rect(cx - 1 + sway, top - hood_h - 2, 2, 3, robe_d);
            // 骷髅脸
            let fw = (s / 5).max(4);
            let fh = (s / 7).max(4);
            let fx = cx - fw / 2 + sway;
            let fy = top - hood_h + ((hood_h as f32) * 0.45) as i32;
            c.rect(fx, fy, fw, fh, bone);
            c.rect(fx, fy + fh - 1, fw, 1, bone_d);
            // 眼窝 + 鬼火（帧 1 更亮）
            c.rect(fx + 1, fy + 1, 2, 2, Color::new(0.08, 0.07, 0.12, 1.0));
            c.rect(fx + fw - 3, fy + 1, 2, 2, Color::new(0.08, 0.07, 0.12, 1.0));
            let gl = if f1 { cyan } else { mixc(cyan, Color::new(0.18, 0.44, 0.76, 1.0), 0.40) };
            c.px(fx + 1, fy + 1, gl);
            c.px(fx + fw - 3, fy + 1, gl);
            // 牙缝
            for i in 0..3 {
                c.px(fx + 1 + i * 2, fy + fh - 1, bone_d);
            }
            // 法杖
            let sx = s - s / 5 - 1 + sway;
            let s_top = (s as f32 * 0.16) as i32;
            let shaft_h = s - s_top - 8;
            c.rect(sx, s_top + 2, 2, shaft_h, Color::new(0.40, 0.28, 0.16, 1.0));
            c.rect(sx, s_top + 2, 1, shaft_h, Color::new(0.54, 0.40, 0.24, 1.0));
            for k in 0..4 {
                c.rect(sx - 1, s_top + 6 + k * 5, 4, 1, shade(robe, 0.92));
            }
            // 握杖的骨手
            c.rect(sx - 1, top + 2, 3, 3, bone);
            c.px(sx + 2, top + 3, bone_d);
            c.px(sx + 2, top + 4, bone_d);
            // 宝珠：三层辉光 + 硬芯
            let ox = sx + 1;
            let oy = s_top;
            let r = if f1 { 3 } else { 2 };
            ellipse(&mut c, ox, oy, r + 2, r + 2, mixc(cyan, robe, 0.60));
            ellipse(&mut c, ox, oy, r + 1, r + 1, mixc(cyan, robe, 0.30));
            ellipse(&mut c, ox, oy, r, r, cyan);
            c.px(ox, oy, white);
            c.px(ox - 1, oy - 1, mixc(cyan, white, 0.70));
            // 脚
            c.rect(cx - s / 8, bot, 3, 2, bone);
            c.rect(cx + s / 8 - 2, bot, 3, 2, bone);
        }
    }
    c
}

// ---------------------------------------------------------------- 树（三种，供渲染层按群系挑）

/// 直像素线（branches / 闪电都用它）
fn line_px(c: &mut Canvas, x0: i32, y0: i32, x1: i32, y1: i32, col: Color) {
    let dx = (x1 - x0).abs();
    let dy = -(y1 - y0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    let (mut x, mut y) = (x0, y0);
    let mut guard = 0;
    loop {
        c.px(x, y, col);
        if (x == x1 && y == y1) || guard > 200 {
            break;
        }
        guard += 1;
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            y += sy;
        }
    }
}

/// 松树：32×64（4 层锥形针叶 + 层间落影 + 树干）
pub fn tree_pine() -> Canvas {
    tree_pine_seed(311)
}

pub fn tree_pine_seed(seed: u32) -> Canvas {
    let mut c = Canvas::new(32, 64);
    let trunk = Color::new(0.34, 0.23, 0.14, 1.0);
    let trunk_l = Color::new(0.46, 0.32, 0.20, 1.0);
    let d0 = Color::new(0.12, 0.26, 0.18, 1.0);
    let d1 = Color::new(0.16, 0.34, 0.22, 1.0);
    let d2 = Color::new(0.22, 0.44, 0.28, 1.0);
    let d3 = Color::new(0.32, 0.56, 0.34, 1.0);
    // 树干（底部更粗）
    c.rect(13, 46, 6, 18, trunk);
    c.rect(13, 46, 2, 18, trunk_l);
    c.rect(18, 46, 1, 18, shade(trunk, 0.74));
    c.rect(11, 60, 10, 4, shade(trunk, 0.86)); // 根部
    // 4 层针叶锥（上一层层间压在下层上，形成轮廓）
    let tiers = [(2i32, 16i32, 13i32, d1), (12, 30, 20, d2), (26, 44, 26, d1), (40, 58, 31, d2)];
    for (ty0, ty1, maxw, body) in tiers {
        let h = (ty1 - ty0).max(1);
        for j in 0..h {
            let t = j as f32 / h as f32;
            // 锥形：顶部窄（20%），底部满宽
            let w = (maxw as f32 * (0.22 + 0.78 * t)) as i32;
            let x0 = (32 - w) / 2;
            let y = ty0 + j;
            for i in 0..w {
                // 左 1/3 受光，右 1/4 压暗，抖动出针叶质感
                let rel = i as f32 / w.max(1) as f32;
                let jitter = rnd01(x0 + i, y, seed) * 0.10;
                let col = if rel < 0.34 {
                    mixc(body, d3, 0.55 - jitter)
                } else if rel > 0.78 {
                    mixc(body, d0, 0.45)
                } else {
                    mixc(body, d1, jitter)
                };
                c.px(x0 + i, y, col);
            }
            // 锥形边缘锯齿（每 2 行收 1px，避免死板）
            if j % 2 == 1 {
                c.px(x0, y, d0);
                c.px(x0 + w - 1, y, d0);
            }
        }
        // 层下沿：台阶硬边 + 落影（这是松树"层次感"的关键）
        let w_bot = maxw;
        let xb = (32 - w_bot) / 2;
        c.rect(xb, ty1 - 2, w_bot, 1, d3);           // 层底受光唇
        c.rect(xb, ty1 - 1, w_bot, 1, shade(d0, 0.9)); // 层下落影
        c.rect(xb + 3, ty1, w_bot - 6, 1, d0);        // 阴影过渡
        // 针叶尖端（左右各一簇，打破直线）
        c.px(xb - 1, ty1 - 2, d2);
        c.px(xb + w_bot, ty1 - 2, d2);
    }
    // 树尖
    c.rect(15, 2, 2, 3, d1);
    c.px(15, 1, d3);
    // 顶部受光
    c.rect(12, 20, 4, 1, d3);
    c
}

/// 白桦：32×64（白干黑斑 + 稀疏细冠 + 透光缝隙）
pub fn tree_birch() -> Canvas {
    tree_birch_seed(321)
}

pub fn tree_birch_seed(seed: u32) -> Canvas {
    let mut c = Canvas::new(32, 64);
    let bark = Color::new(0.90, 0.89, 0.84, 1.0);
    let bark_d = Color::new(0.70, 0.69, 0.65, 1.0);
    let spot = Color::new(0.22, 0.20, 0.20, 1.0);
    let leaf_a = Color::new(0.44, 0.64, 0.30, 1.0);
    let leaf_b = Color::new(0.56, 0.74, 0.38, 1.0);
    let leaf_c = Color::new(0.34, 0.52, 0.26, 1.0);
    // 树干（白，带轻微左右摆动）
    for y in 20..64 {
        let lean = ((y as f32 - 20.0) * 0.02).sin() * 0.6;
        let x = 14 + lean as i32;
        let w = if y > 54 { 4 } else { 3 };
        c.rect(x, y, w, 1, bark);
        c.px(x, y, Color::new(1.0, 1.0, 0.98, 1.0));
        c.px(x + w - 1, y, bark_d);
    }
    // 黑斑 / 皮孔
    for i in 0..9 {
        let y = 24 + (rnd01(i, 1, seed) * 38.0) as i32;
        let x = 14 + (rnd01(i, 2, seed) * 2.0) as i32;
        c.rect(x, y, 1 + (i % 2), 1, spot);
        if i % 3 == 0 {
            c.px(x + 1, y + 1, shade(spot, 1.6));
        }
    }
    // 枝条（细，向上斜出）
    for i in 0..4 {
        let y0 = 24 + i * 6;
        let dir = if i % 2 == 0 { 1 } else { -1 };
        line_px(&mut c, 14 + if dir > 0 { 2 } else { 0 }, y0, 14 + dir * 8, y0 - 6, bark_d);
    }
    // 树冠：三层抖动叶团（有空隙，显稀疏）
    let clusters = [(2i32, 4i32, 28i32, 14i32), (1, 14, 30, 12), (6, 24, 20, 10)];
    for (cx0, cy0, cw, ch) in clusters {
        for j in 0..ch {
            for i in 0..cw {
                // 椭圆遮罩 + 抖动挖空
                let nx = (i as f32 - cw as f32 / 2.0) / (cw as f32 / 2.0);
                let ny = (j as f32 - ch as f32 / 2.0) / (ch as f32 / 2.0);
                let r = nx * nx + ny * ny;
                let keep = rnd01(cx0 + i, cy0 + j, seed + 7);
                if r > 1.0 || keep < 0.09 {
                    continue;
                }
                let col = if ny < -0.3 {
                    leaf_b
                } else if ny > 0.45 {
                    leaf_c
                } else {
                    leaf_a
                };
                c.px(cx0 + i, cy0 + j, col);
                if keep > 0.88 {
                    c.px(cx0 + i, cy0 + j, leaf_b); // 高光叶
                }
            }
        }
    }
    c
}

/// 枯树：32×56（无叶枯枝 + 断杈 + 树结）
pub fn tree_dead() -> Canvas {
    tree_dead_seed(331)
}

pub fn tree_dead_seed(seed: u32) -> Canvas {
    let mut c = Canvas::new(32, 56);
    let trunk = Color::new(0.38, 0.33, 0.28, 1.0);
    let trunk_d = Color::new(0.24, 0.21, 0.18, 1.0);
    let trunk_l = Color::new(0.50, 0.44, 0.37, 1.0);
    let twig = Color::new(0.30, 0.26, 0.22, 1.0);
    // 主干（上细下粗，轻微弯曲）
    for y in 12..56 {
        let t = (y - 12) as f32 / 44.0;
        let w = (2.0 + 3.0 * t) as i32;
        let bend = ((y as f32) * 0.12).sin() * 1.2;
        let x = 15 - w / 2 + bend as i32;
        c.rect(x, y, w, 1, trunk);
        c.px(x, y, trunk_l);
        c.px(x + w - 1, y, trunk_d);
    }
    // 根部
    c.rect(11, 52, 12, 4, trunk);
    c.rect(11, 52, 12, 1, trunk_l);
    c.rect(9, 54, 4, 2, trunk_d);
    c.rect(21, 54, 4, 2, trunk_d);
    // 主枝（左右各 3 根，末端再分叉）
    let branches = [
        (16i32, 22i32, -10i32, -8i32),
        (16, 30, 11, -9),
        (16, 38, -11, -7),
        (17, 44, 9, -6),
        (15, 16, -6, -8),
    ];
    for (i, (x0, y0, dx, dy)) in branches.iter().enumerate() {
        let x1 = x0 + dx;
        let y1 = y0 + dy;
        line_px(&mut c, *x0, *y0, x1, y1, trunk);
        // 枝干稍粗：旁边补 1px
        line_px(&mut c, *x0, *y0 + 1, x1, y1 + 1, trunk_d);
        // 末端分叉（两根细梢）
        let fdir = if *dx > 0 { 1 } else { -1 };
        let jit = (rnd01(i as i32, 3, seed) * 3.0) as i32;
        line_px(&mut c, x1, y1, x1 + fdir * 3, y1 - 4 - jit, twig);
        line_px(&mut c, x1, y1, x1 - fdir * 2, y1 - 3, twig);
    }
    // 树结
    c.rect(14, 34, 3, 3, trunk_d);
    c.px(15, 35, Color::new(0.16, 0.14, 0.12, 1.0));
    c.px(14, 34, trunk_l);
    // 断口（齐平截面亮点）
    c.rect(6, 13, 3, 1, Color::new(0.56, 0.50, 0.42, 1.0));
    c.px(26, 20, Color::new(0.56, 0.50, 0.42, 1.0));
    c
}

// ---------------------------------------------------------------- 装饰物（程序化，底边居中落地）
// 说明：所有装饰物的"落点"为底部中心，渲染端按 base-center 对齐即可。

/// 草丛簇（24×24，可换 seed 变体）：5-7 根弯叶 + 深色根簇，风吹两帧可用 seed 变体
pub fn grass_tuft(seed: u32) -> Canvas {
    let mut c = Canvas::new(24, 24);
    let base_d = Color::new(0.20, 0.34, 0.18, 1.0);
    let g1 = Color::new(0.30, 0.50, 0.24, 1.0);
    let g2 = Color::new(0.42, 0.64, 0.30, 1.0);
    let g3 = Color::new(0.55, 0.76, 0.38, 1.0);
    // 根簇
    c.rect(6, 21, 12, 2, base_d);
    c.rect(8, 20, 8, 1, shade(base_d, 1.2));
    // 叶片：每根按 seed 决定高度与弯曲方向
    for i in 0..7i32 {
        let bx = 5 + (rnd01(i, 1, seed) * 14.0) as i32;
        let h = 6 + (rnd01(i, 2, seed) * 12.0) as i32;
        let bend = if rnd01(i, 3, seed) > 0.5 { 1 } else { -1 };
        let col = match i % 3 {
            0 => g2,
            1 => g1,
            _ => g3,
        };
        let mut x = bx;
        for k in 0..h {
            let y = 21 - k;
            c.px(x, y, col);
            // 叶尖更亮
            if k > h - 3 {
                c.px(x, y, g3);
            }
            // 1/3 处开始弯曲
            if k > h / 3 && k % 3 == 0 {
                x += bend;
                c.px(x, y, shade(col, 0.88));
            }
        }
    }
    c
}

/// 花丛（24×24）：叶团 + 5-8 朵小花（花色随 seed）
pub fn flower_bush_seed(seed: u32) -> Canvas {
    let mut c = Canvas::new(24, 24);
    let leaf = Color::new(0.26, 0.46, 0.24, 1.0);
    let leaf_l = Color::new(0.36, 0.58, 0.30, 1.0);
    let leaf_d = Color::new(0.18, 0.32, 0.18, 1.0);
    // 叶团（噪声三色）
    c.noise_fill(4, 12, 16, 10, leaf, leaf_l, seed);
    c.rect(5, 21, 14, 2, leaf_d);
    c.rect(3, 16, 3, 5, leaf_d);
    c.rect(18, 15, 3, 6, leaf_d);
    c.rect(7, 11, 10, 2, leaf_l);
    // 花色
    let pal = [
        Color::new(0.95, 0.85, 0.32, 1.0),
        Color::new(0.96, 0.94, 0.90, 1.0),
        Color::new(0.92, 0.56, 0.72, 1.0),
        Color::new(0.72, 0.62, 0.96, 1.0),
    ];
    let petal = pal[(seed % 4) as usize];
    let core = Color::new(1.0, 0.92, 0.45, 1.0);
    let n = 5 + (seed % 3) as i32;
    for i in 0..n {
        let fx = 4 + (rnd01(i, 5, seed) * 15.0) as i32;
        let fy = 6 + (rnd01(i, 6, seed) * 12.0) as i32;
        // 茎
        c.rect(fx, fy + 2, 1, 21 - (fy + 2), leaf_d);
        // 四瓣 + 花心
        c.rect(fx - 1, fy, 3, 2, petal);
        c.rect(fx, fy - 1, 2, 1, petal);
        c.rect(fx, fy + 2, 1, 1, petal);
        c.px(fx, fy + 1, core);
        c.px(fx - 1, fy, lighten(petal, 0.3));
    }
    c
}

/// 蘑菇群（24×20）：三朵大小不同的伞菌 + 苔斑
pub fn mushroom_cluster_seed(seed: u32) -> Canvas {
    let mut c = Canvas::new(24, 20);
    let stem = Color::new(0.90, 0.86, 0.74, 1.0);
    let stem_d = Color::new(0.68, 0.62, 0.52, 1.0);
    let cap = if seed % 2 == 0 {
        Color::new(0.78, 0.26, 0.22, 1.0)
    } else {
        Color::new(0.82, 0.52, 0.22, 1.0)
    };
    let cap_d = shade(cap, 0.66);
    let cap_l = lighten(cap, 0.25);
    let spot = Color::new(0.96, 0.93, 0.84, 1.0);
    // 苔斑地面
    c.noise_fill(2, 17, 20, 3, Color::new(0.24, 0.38, 0.20, 1.0), Color::new(0.32, 0.48, 0.26, 1.0), seed);
    // 三朵：(x, y, 伞半径)
    let shrooms = [(6i32, 14i32, 4i32), (14, 15, 3), (10, 11, 2)];
    for (sx, sy, sr) in shrooms {
        // 柄
        c.rect(sx - 1, sy, 3, 19 - sy, stem);
        c.rect(sx + 1, sy, 1, 19 - sy, stem_d);
        c.px(sx - 1, sy + 2, stem_d); // 菌环
        // 伞盖（半椭圆）
        for j in 0..=(sr) {
            let w = sr - j / 2;
            for i in -w..=w {
                c.px(sx + i, sy - j, if j == 0 { cap_d } else { cap });
            }
        }
        c.rect(sx - sr, sy - 1, sr * 2, 1, cap_l);
        // 白斑
        c.px(sx - sr / 2, sy - 2, spot);
        c.px(sx + sr / 2, sy - 3, spot);
        if sr > 2 {
            c.px(sx, sy - sr + 1, spot);
        }
        // 伞下阴影
        c.rect(sx - 1, sy + 1, 3, 1, cap_d);
    }
    c
}

/// 碎石堆（24×16）：五块石头 + 碎屑，左上受光
pub fn rubble_pile(seed: u32) -> Canvas {
    let mut c = Canvas::new(24, 16);
    let st = Color::new(0.50, 0.49, 0.46, 1.0);
    let st_d = Color::new(0.32, 0.31, 0.30, 1.0);
    let st_l = Color::new(0.66, 0.65, 0.60, 1.0);
    // 石块：圆角矩形 + 硬高光
    let rocks = [(6i32, 10i32, 7i32, 5i32), (13, 11, 6, 4), (9, 6, 5, 4), (16, 7, 4, 3), (3, 12, 4, 3)];
    for (i, (x, y, w, h)) in rocks.iter().enumerate() {
        let jit = (rnd01(i as i32, 7, seed) * 2.0) as i32;
        let (x, y, w, h) = (*x + jit, *y, *w - jit.min(*w - 3), *h);
        c.rect(x, y, w, h, st);
        c.outline(x, y, w, h, st_d, 1);
        c.rect(x + 1, y + 1, w - 2, 1, st_l); // 受光面
        c.px(x + 1, y + h - 2, st_d);
        c.px(x + w - 2, y + 1, shade(st, 0.86));
    }
    // 碎屑
    for i in 0..6 {
        let px_ = (rnd01(i, 9, seed) * 21.0) as i32 + 1;
        let py_ = (rnd01(i, 10, seed) * 5.0) as i32 + 10;
        c.px(px_, py_, st_d);
        c.px(px_ + 1, py_, st);
    }
    c
}

/// 木桶（20×24）：竖桶板 + 两道铁箍 + 顶部桶口
pub fn barrel() -> Canvas {
    let mut c = Canvas::new(20, 24);
    let wood = Color::new(0.56, 0.38, 0.20, 1.0);
    let wood_d = shade(wood, 0.72);
    let wood_l = lighten(wood, 0.18);
    let iron = Color::new(0.44, 0.44, 0.48, 1.0);
    let iron_l = Color::new(0.62, 0.62, 0.66, 1.0);
    // 桶身（微鼓：左右各收 1px）
    for y in 3..22 {
        let inset = if y < 6 || y > 19 { 1 } else { 0 };
        c.rect(2 + inset, y, 16 - inset * 2, 1, wood);
    }
    c.outline(2, 3, 16, 19, Color::new(0.24, 0.16, 0.09, 1.0), 1);
    // 桶板竖纹
    for x in [5i32, 8, 11, 14] {
        c.rect(x, 4, 1, 17, wood_d);
    }
    // 左侧受光、右侧落影
    c.rect(3, 4, 2, 17, wood_l);
    c.rect(16, 4, 2, 17, shade(wood, 0.62));
    // 铁箍（上下各一道，2px）
    for hy in [7i32, 17] {
        c.rect(1, hy, 18, 2, iron);
        c.rect(1, hy, 18, 1, iron_l);
        c.px(1, hy, Color::new(0.30, 0.30, 0.34, 1.0));
        c.rect(9, hy, 1, 2, Color::new(0.30, 0.30, 0.34, 1.0)); // 铆接缝
    }
    // 桶口（椭圆 + 内部暗）
    ellipse(&mut c, 10, 3, 7, 2, wood_l);
    ellipse(&mut c, 10, 3, 5, 1, Color::new(0.26, 0.18, 0.10, 1.0));
    c.rect(5, 2, 10, 1, wood_l);
    c
}

/// 水缸（20×24）：陶缸 + 水面 + 缺口反光
pub fn water_jar() -> Canvas {
    let mut c = Canvas::new(20, 24);
    let clay = Color::new(0.52, 0.36, 0.28, 1.0);
    let clay_d = shade(clay, 0.70);
    let clay_l = lighten(clay, 0.20);
    let water = Color::new(0.26, 0.48, 0.68, 1.0);
    let water_l = Color::new(0.52, 0.76, 0.92, 1.0);
    // 缸体（上宽下窄）
    for y in 5..22 {
        let t = (y - 5) as f32 / 17.0;
        let w = (16.0 - 5.0 * t) as i32;
        let x0 = 10 - w / 2;
        c.rect(x0, y, w, 1, clay);
    }
    c.outline(2, 5, 16, 3, clay_d, 1); // 肩部
    // 缸口（宽沿）
    c.rect(2, 4, 16, 2, clay_l);
    c.rect(2, 4, 16, 1, Color::new(0.68, 0.52, 0.42, 1.0));
    c.outline(2, 4, 16, 2, clay_d, 1);
    // 水面（缸口内）
    ellipse(&mut c, 10, 5, 6, 1, water);
    c.rect(6, 5, 3, 1, water_l);
    // 侧面受光 + 底部落影
    c.rect(4, 7, 2, 14, clay_l);
    c.rect(14, 8, 2, 13, clay_d);
    // 裂纹（1px 锯齿）
    crack(&mut c, 6, 12, 1, 1, 4, clay_d);
    // 缸底
    c.rect(6, 22, 8, 1, clay_d);
    c
}

/// 草丛簇（无参版，供渲染层直接调用）
pub fn grass_cluster() -> Canvas {
    grass_tuft(7)
}

/// 花丛（无参版）
pub fn flower_bush() -> Canvas {
    flower_bush_seed(3)
}

/// 蘑菇群（无参版）
pub fn mushroom_patch() -> Canvas {
    mushroom_cluster_seed(5)
}

/// 晾衣绳（48×28）：两根木桩 + 下垂绳 + 三件衣物（随 seed 摆动）
pub fn clothesline(seed: u32) -> Canvas {
    let mut c = Canvas::new(48, 28);
    let wood = Color::new(0.46, 0.32, 0.18, 1.0);
    let wood_d = shade(wood, 0.70);
    let rope = Color::new(0.80, 0.74, 0.56, 1.0);
    // 木桩（左右）
    for px_ in [2i32, 43] {
        c.rect(px_, 4, 2, 23, wood);
        c.rect(px_, 4, 1, 23, lighten(wood, 0.16));
        c.rect(px_ - 1, 3, 4, 2, wood_d); // 横担
        c.rect(px_ - 1, 26, 4, 1, wood_d);
    }
    // 下垂的绳（分段阶梯，形成弧线）
    for x in 3..45 {
        let t = (x - 3) as f32 / 41.0;
        let sag = ((t * std::f32::consts::PI).sin() * 4.0) as i32;
        c.px(x, 6 + sag, rope);
        if x % 5 == 0 {
            c.px(x, 7 + sag, shade(rope, 0.82)); // 绳结
        }
    }
    // 三件衣物：布面 + 明暗褶 + 夹子
    let cloths = [
        (8i32, 9i32, 9i32, 11i32, Color::new(0.86, 0.84, 0.74, 1.0)),
        (22, 10, 11, 9, Color::new(0.52, 0.66, 0.86, 1.0)),
        (36, 9, 7, 8, Color::new(0.86, 0.66, 0.44, 1.0)),
    ];
    for (i, (x, y, w, h, col)) in cloths.iter().enumerate() {
        let sway = ((rnd01(i as i32, 3, seed) * 2.0) as i32) - 1;
        let (x, y, w, h) = (*x, *y + sway.max(0), *w, *h);
        c.rect(x, y, w, h, *col);
        c.outline(x, y, w, h, shade(*col, 0.62), 1);
        // 褶
        for v in 1..3 {
            c.rect(x + v * w / 3, y + 1, 1, h - 2, shade(*col, 0.80));
        }
        c.rect(x, y + h - 2, w, 1, shade(*col, 0.88));
        // 夹子
        c.rect(x + w / 2 - 1, y - 1, 2, 2, Color::new(0.66, 0.50, 0.30, 1.0));
    }
    c
}

// ══════════════════════════════════════════════════════════════════════════════
// HD 高清图层（64 像素 / 格）  —— pixel-ui 新增，纯增量
//
// 设计约束：
//   · 不改动任何旧 API（上面所有 pub fn / Atlas / TILE / TEX 全部原样保留），
//     接线失败或要回退时删掉本模块即可，不会连带其它文件。
//   · 所有贴图用 Image::gen_image_color 逐像素程序化绘制，零外部素材、零下载。
//   · 高清 ≠ 把 32×32 拉伸：这里每一格都是真正的 64×64 源像素，
//     并且细节层级真实增加（草叶三层、沙粒两色+风纹、水面双色波纹、
//     石缝高光/内阴影、精灵外描边+内阴影+服饰分色）。
//   · tile 图集缓存到静态 OnceLock，只生成/上传一次。
//
// 接线方式（render2d 侧，一行切换）：
//   let atlas = art::hd::tile_atlas();                       // 512×256
//   let uv    = art::hd::tile_rect(art::hd::Kind::Grass, i); // 64×64 的源矩形
//   绘制时 dest 尺寸仍按旧 TILE=32 的几何关系给（HD 只管"源更细"），
//   于是 3x~5x 放大时不再糊。
// ══════════════════════════════════════════════════════════════════════════════
#[allow(dead_code)]
pub mod hd {
    use super::*;
    use std::sync::OnceLock;
    // ------------------------------------------------------------ 房屋（HD，64×64）
    //
    // 与地表/树同一套约定：源密度翻倍，绘制端 dest 尺寸取旧版一半，世界占位不变。
    // 全部程序化生成，透明底，不依赖任何外部素材。

    /// 墙：叠瓦木板 + 钉头 + 上下压边（用于房屋侧面）
    pub fn house_wall(seed: u32) -> Canvas {
        let mut c = Canvas::new(TILE, TILE);
        let base = PLANK;
        c.noise_fill(0, 0, TILE, TILE, shade(base, 0.92), lighten(base, 0.06), seed);
        // 横向木板，每块 12px，板间留暗缝
        let mut y = 2;
        while y < TILE - 2 {
            let h = 11 + (rnd01(y, 3, seed) * 3.0) as i32;
            c.rect(0, y, TILE, 1, shade(base, 0.62));
            c.rect(0, y + 1, TILE, 1, lighten(base, 0.10));
            // 木纹
            for i in 0..6 {
                let gx = (rnd01(y, i as i32 + 9, seed) * (TILE as f32 - 8.0)) as i32 + 2;
                let gy = y + 3 + (rnd01(y, i as i32 + 21, seed) * (h as f32 - 5.0)) as i32;
                c.rect(gx, gy, 5 + (rnd01(y, i as i32 + 31, seed) * 6.0) as i32, 1, shade(base, 0.80));
            }
            // 钉头：亮顶 + 暗影
            let nx = 5 + (rnd01(y, 41, seed) * (TILE as f32 - 12.0)) as i32;
            c.rect(nx, y + 4, 2, 2, lighten(base, 0.35));
            c.rect(nx, y + 6, 2, 1, shade(base, 0.55));
            y += h;
        }
        // 上下压边（让相邻墙格接缝干净）
        c.rect(0, 0, TILE, 2, shade(base, 0.55));
        c.rect(0, 1, TILE, 1, lighten(base, 0.12));
        c.rect(0, TILE - 2, TILE, 2, shade(base, 0.70));
        c
    }

    /// 屋顶：45° 斜瓦垄 + 屋脊高光 + 檐口暗边。`kind`: 0 红 / 1 灰 / 2 棕
    pub fn house_roof(kind: u8, seed: u32) -> Canvas {
        let mut c = Canvas::new(TILE, TILE);
        let base = match kind {
            0 => ROOF_RED,
            1 => ROOF_GREY,
            _ => ROOF_BROWN,
        };
        c.noise_fill(0, 0, TILE, TILE, shade(base, 0.94), lighten(base, 0.05), seed);
        // 斜向瓦垄：每 8px 一道，交替亮暗形成"瓦片厚度"
        let mut x = -TILE;
        let mut i = 0u32;
        while x < TILE * 2 {
            // 一道垄 = 暗缝 + 亮面
            for y in 0..TILE {
                let xx = x + y; // 45°
                if xx >= 0 && xx < TILE {
                    c.px(xx, y, shade(base, 0.72));
                    if xx + 1 < TILE {
                        c.px(xx + 1, y, lighten(base, 0.16));
                    }
                    if xx + 2 < TILE {
                        c.px(xx + 2, y, lighten(base, 0.06));
                    }
                }
            }
            // 横向瓦片断口，错行排布
            let step = 16;
            let mut y = if i % 2 == 0 { 0 } else { step / 2 };
            while y < TILE {
                let xx = x + y;
                if xx >= 0 && xx < TILE {
                    c.rect(xx, y, 2, 1, shade(base, 0.60));
                }
                y += step;
            }
            x += 8;
            i += 1;
        }
        // 屋脊：靠近上缘一条高光带 + 下缘檐口暗边
        c.rect(0, 0, TILE, 3, lighten(base, 0.26));
        c.rect(0, 3, TILE, 1, shade(base, 0.66));
        c.rect(0, TILE - 3, TILE, 3, shade(base, 0.58));
        c
    }

    /// 窗：外框 + 十字窗棂 + 内亮（夜间用 `lit=true` 让窗户发暖光）
    pub fn house_window(lit: bool) -> Canvas {
        let mut c = Canvas::new(TILE, TILE);
        let frame = Color::new(0.30, 0.21, 0.14, 1.0);
        let glass = if lit {
            Color::new(0.98, 0.86, 0.52, 1.0)
        } else {
            Color::new(0.24, 0.32, 0.40, 1.0)
        };
        c.rect(8, 10, TILE - 16, TILE - 20, frame);
        c.rect(10, 12, TILE - 20, TILE - 24, glass);
        // 玻璃反光：左上斜亮条
        for k in 0..10 {
            let x = 12 + k;
            let y = 14 + k;
            if x < TILE - 12 && y < TILE - 14 {
                c.rect(x, y, 3, 2, if lit { lighten(glass, 0.35) } else { lighten(glass, 0.22) });
            }
        }
        // 十字窗棂
        c.rect(TILE / 2 - 1, 12, 2, TILE - 24, frame);
        c.rect(10, TILE / 2 - 1, TILE - 20, 2, frame);
        // 窗台
        c.rect(6, TILE - 12, TILE - 12, 3, shade(frame, 1.2));
        c
    }

    /// 门：门框石阶 + 竖木板 + 门把手 + 上缘横梁
    pub fn house_door() -> Canvas {
        let mut c = Canvas::new(TILE, TILE);
        let wood = Color::new(0.40, 0.26, 0.15, 1.0);
        let stone = Color::new(0.44, 0.43, 0.42, 1.0);
        // 门框
        c.rect(12, 8, TILE - 24, TILE - 8, shade(stone, 0.9));
        c.rect(14, 10, TILE - 28, TILE - 12, wood);
        // 竖木板缝
        let mut x = 16;
        while x < TILE - 16 {
            c.rect(x, 12, 1, TILE - 16, shade(wood, 0.68));
            x += 8;
        }
        // 上缘横梁 + 门把手
        c.rect(14, 10, TILE - 28, 3, lighten(wood, 0.22));
        c.rect(TILE - 26, TILE / 2, 3, 3, Color::new(0.86, 0.72, 0.30, 1.0));
        // 门槛石阶
        c.rect(8, TILE - 6, TILE - 16, 6, stone);
        c.rect(8, TILE - 6, TILE - 16, 2, lighten(stone, 0.24));
        c
    }


    /// 高清素材一格边长（源像素）。绘制端几何不变，只是源纹理密度翻倍。
    pub const TILE: i32 = 64;
    /// 单张贴图的纹理边长
    pub const TEX: u16 = 64;
    /// 高清相对旧版的像素倍率（64 / 32）
    pub const SCALE: f32 = 2.0;

    /// ═══ Shore（浅滩）edges 位掩码约定 ═══
    /// bit0=1 上(N) / bit1=2 右(E) / bit2=4 下(S) / bit3=8 左(W)，含义是
    /// **这一侧相邻格是陆地**。高清水面想在岸边有渐变时，岸格画 Shore 而不是 Water。
    ///
    /// 3×3 例子（W=水，L=陆；x 向右，z 向下；边界外按水处理）：
    /// ```text
    ///        x=0  x=1  x=2
    ///  z=0    L    L    L
    ///  z=1    L    W    W
    ///  z=2    W    W    W
    ///
    ///  (1,1): 上=L 右=W 下=W 左=L → 1+8 =  9  → hd::shore_rect(9)   // 对角 NW
    ///  (2,1): 上=L 右=W 下=W 左=W → 1        → hd::shore_rect(1)   // 单边 N
    ///  (0,2): 上=L 右=W 下=W 左=W → 1        → hd::shore_rect(1)
    ///  (1,2): 上=W 右=W 下=W 左=L → 8        → hd::shore_rect(8)   // 单边 W
    ///  (2,2): 上=W 右=W 下=W 左=W → 0        → 不是岸，画 hd::Kind::Water
    /// ```
    /// 图集内置 10 种组合：1 2 4 8（单边）/ 3 6 12 9（对角）/ 15（四面陆地）/ 10（东西夹水）。
    /// 其它组合用 `shore_supported()` 判断，false 时直接生成一次 `shore(seed, mask).tex()` 缓存。
    pub const SHORE_EDGES: [u8; 4] = [1, 2, 4, 8];

    /// 额外浅滩组合占用图集槽位 26..31，顺序即下表
    pub const SHORE_EXTRA: [u8; 6] = [3, 6, 12, 9, 15, 10];
    /// 额外浅滩组合的起始槽位
    pub const SHORE_DIAG_BASE: u8 = 26;

    /// 高清 tile 图集：8 列 × 4 行，每格 64×64 → 512×256
    pub const ATLAS_COLS: i32 = 8;
    pub const ATLAS_ROWS: i32 = 4;
    pub const ATLAS_W: i32 = ATLAS_COLS * TILE;
    pub const ATLAS_H: i32 = ATLAS_ROWS * TILE;

    /// 玩家高清精灵尺寸（旧版 32×44 的 2 倍画布，细节另加）
    pub const PLAYER_W: i32 = 64;
    pub const PLAYER_H: i32 = 88;

    /// 高清图层是否可用。素材随 wasm 一起编译，生成无外部依赖，
    /// 所以这里恒为 true；"要不要用"由调用方按画质档位决定（建议 High 档启用）。
    #[inline]
    pub fn available() -> bool {
        true
    }

    const WHITE: Color = Color::new(1.0, 1.0, 1.0, 1.0);
    const DEEP: Color = Color::new(0.09, 0.08, 0.12, 1.0);
    const STEEL: Color = Color::new(0.82, 0.85, 0.90, 1.0);
    const STEEL_HI: Color = Color::new(0.99, 1.0, 1.0, 1.0);
    const STEEL_DK: Color = Color::new(0.52, 0.56, 0.64, 1.0);
    const GOLD: Color = Color::new(0.88, 0.72, 0.28, 1.0);
    /// 泥土里的碎石：暖灰棕（r > g > b，低饱和，绝不出蓝）
    const DIRT_GRAVEL: Color = Color::new(0.48, 0.42, 0.34, 1.0);
    /// 沙子/土路上的碎石：暖砂岩色（替代带蓝的 STONE_A/STONE_B）
    const GRAVEL_WARM: Color = Color::new(0.50, 0.44, 0.34, 1.0);
    /// 沙/路碎石的暗侧
    const GRAVEL_DARK: Color = Color::new(0.33, 0.29, 0.22, 1.0);
    /// 苔藓（暖绿，b 不超过 r，避免和"蓝点"混淆）
    const MOSS_A: Color = Color::new(0.26, 0.46, 0.22, 1.0);
    const MOSS_B: Color = Color::new(0.32, 0.54, 0.26, 1.0);
    /// 淤泥湿面反光：暖灰白（不是天蓝）
    const MUD_SHEEN: Color = Color::new(0.62, 0.58, 0.48, 1.0);
    /// 淤泥积水洼：暖中性深色
    const MUD_POOL: Color = Color::new(0.26, 0.24, 0.20, 1.0);

    // ---------------------------------------------------------------- tile 种类

    /// 高清地表种类（与旧 tile_* 一一对应，另加 Mud / GrassDark / Shore 变体）
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub enum Kind {
        Grass,
        GrassDark,
        Sand,
        Water,
        Shore,
        Stone,
        Snow,
        Path,
        Dirt,
        Mud,
    }

    impl Kind {
        pub const ALL: [Kind; 10] = [
            Kind::Grass,
            Kind::GrassDark,
            Kind::Sand,
            Kind::Water,
            Kind::Shore,
            Kind::Stone,
            Kind::Snow,
            Kind::Path,
            Kind::Dirt,
            Kind::Mud,
        ];

        pub fn id(self) -> u8 {
            Kind::ALL.iter().position(|k| *k == self).unwrap_or(0) as u8
        }

        pub fn from_id(id: u8) -> Kind {
            Kind::ALL[(id as usize) % Kind::ALL.len()]
        }

        /// 该种类的变体数量（Grass/Sand 各 6、Mud 4，用来打断"每格一模一样"的复印感）
        pub fn variants(self) -> u8 {
            match self {
                Kind::Grass => 6,
                Kind::GrassDark => 3,
                Kind::Sand => 6,
                Kind::Water => 6,
                Kind::Shore => 4,
                Kind::Stone => 2,
                Kind::Snow => 2,
                Kind::Path => 3,
                Kind::Dirt => 3,
                Kind::Mud => 4,
            }
        }

        /// 主图集（512×256，8×4=32 槽）里实际容纳的变体数。
        /// 超出的变体走 `tile_ref()` 的溢出图集分支，不再挤占主图集槽位。
        pub fn atlas_variants(self) -> u8 {
            match self {
                Kind::Grass => 4,
                Kind::GrassDark => 2,
                Kind::Sand => 3,
                Kind::Water => 2,
                Kind::Shore => 4,
                Kind::Stone => 2,
                Kind::Snow => 2,
                Kind::Path => 2,
                Kind::Dirt => 2,
                Kind::Mud => 2,
            }
        }

        /// 图集里的起始槽位
        pub fn slot_base(self) -> u8 {
            match self {
                Kind::Grass => 0,
                Kind::GrassDark => 4,
                Kind::Sand => 6,
                Kind::Water => 9,
                Kind::Shore => 11,
                Kind::Stone => 16,
                Kind::Snow => 18,
                Kind::Path => 20,
                Kind::Dirt => 22,
                Kind::Mud => 24,
            }
        }

        pub fn name(self) -> &'static str {
            match self {
                Kind::Grass => "Grass",
                Kind::GrassDark => "GrassDark",
                Kind::Sand => "Sand",
                Kind::Water => "Water",
                Kind::Shore => "Shore",
                Kind::Stone => "Stone",
                Kind::Snow => "Snow",
                Kind::Path => "Path",
                Kind::Dirt => "Dirt",
                Kind::Mud => "Mud",
            }
        }
    }

    // ---------------------------------------------------------------- 绘制小工具

    /// 宏观色块：cell 像素一方块，三色抖动 —— 相当于旧 32 版的一像素
    fn macro_cells(c: &mut Canvas, a: Color, b: Color, cell: i32, seed: u32) {
        let mid = mixc(a, b, 0.5);
        let mut y = 0;
        while y < TILE {
            let mut x = 0;
            while x < TILE {
                let r = rnd01(x / cell, y / cell, seed);
                let col = if r < 0.40 {
                    a
                } else if r < 0.76 {
                    mid
                } else {
                    b
                };
                c.rect(x, y, cell, cell, col);
                x += cell;
            }
            y += cell;
        }
    }

    /// 细分色块：2px 一格 + 1px 棋盘抖动，制造真实的"亚像素"过渡
    fn fine_cells(c: &mut Canvas, a: Color, b: Color, seed: u32) {
        macro_cells(c, a, b, 2, seed);
        dither(c, 0, 0, TILE, TILE, mixc(a, b, 0.78), 0.30, seed ^ 0x7777);
    }

    /// 棋盘抖动覆盖（只落在偶数格，形成像素画特有的过渡带）
    fn dither(c: &mut Canvas, x0: i32, y0: i32, w: i32, h: i32, col: Color, density: f32, seed: u32) {
        for j in 0..h {
            for i in 0..w {
                let (x, y) = (x0 + i, y0 + j);
                if (x + y) % 2 != 0 {
                    continue;
                }
                if rnd01(x, y, seed) < density {
                    c.px(x, y, col);
                }
            }
        }
    }

    /// 随机散点（沙粒 / 噪点 / 苔藓）
    fn speckle(c: &mut Canvas, count: i32, col: Color, max_size: i32, seed: u32) {
        for i in 0..count {
            let x = (rnd01(i, 11, seed) * (TILE - 1) as f32) as i32;
            let y = (rnd01(i, 23, seed ^ 0x5A5A) * (TILE - 1) as f32) as i32;
            let s = 1 + (rnd01(i, 37, seed ^ 0x3333) * max_size as f32) as i32;
            c.rect(x, y, s, s, col);
        }
    }

    /// 一根草叶：根暗尖亮 + 右缘压暗，向上收 1px 尖
    fn blade(c: &mut Canvas, x: i32, y: i32, h: i32, lean: i32, root: Color, tip: Color) {
        let h = h.max(2);
        for i in 0..h {
            let t = i as f32 / (h - 1) as f32;
            let cx = x + (lean as f32 * t).round() as i32;
            let col = mixc(root, tip, t);
            c.px(cx, y - i, col);
            if i < h - 2 {
                c.px(cx + 1, y - i, shade(col, 0.76));
            }
            if i == 0 {
                c.px(cx - 1, y, shade(root, 0.84));
            }
        }
    }

    /// 一整层草叶（count 根，高度 hmin..hmax）
    fn blade_field(c: &mut Canvas, seed: u32, root: Color, tip: Color, count: i32, hmin: i32, hmax: i32) {
        let span = (hmax - hmin).max(1) as f32;
        for i in 0..count {
            let x = 1 + (rnd01(i, 3, seed) * (TILE - 3) as f32) as i32;
            let y = 3 + (rnd01(i, 5, seed ^ 0x1111) * (TILE - 5) as f32) as i32;
            let h = hmin + (rnd01(i, 7, seed ^ 0x2222) * span) as i32;
            let lean = if rnd01(i, 9, seed ^ 0x4444) > 0.45 { 1 } else { -1 };
            blade(c, x, y, h, lean, root, tip);
        }
    }

    /// 正弦纹理线（水面波纹 / 沙纹）：亮脊 + 紧贴下方的暗槽
    fn ripple(c: &mut Canvas, y0: i32, amp: f32, period: f32, phase: f32, crest: Color, trough: Color) {
        for x in 0..TILE {
            let y = y0 as f32 + (x as f32 / period * std::f32::consts::TAU + phase).sin() * amp;
            let yi = y.round() as i32;
            c.px(x, yi, crest);
            c.px(x, yi + 1, trough);
            if (x + yi).rem_euclid(6) == 0 {
                c.px(x, yi + 2, trough);
            }
        }
    }

    /// 带斜率的波纹（水面用）：y = y0 + slope * x + sin(...) * amp
    /// slope≠0 → 波纹整体倾斜，配合负 period 可以做出"左推/右推/斜推"三种方向
    fn ripple_slant(c: &mut Canvas, y0: i32, amp: f32, period: f32, phase: f32, slope: f32, crest: Color, trough: Color) {
        for x in 0..TILE {
            let y = y0 as f32
                + slope * (x as f32 - TILE as f32 * 0.5)
                + (x as f32 / period * std::f32::consts::TAU + phase).sin() * amp;
            let yi = y.round() as i32;
            c.px(x, yi, crest);
            c.px(x, yi + 1, trough);
            if (x + yi).rem_euclid(6) == 0 {
                c.px(x, yi + 2, trough);
            }
        }
    }

    /// 小石子：亮面 + 底部投影
    fn pebble(c: &mut Canvas, x: i32, y: i32, r: i32, base: Color) {
        ellipse(c, x, y, r, (r - r / 3).max(1), base);
        ellipse(c, x - r / 3, y - r / 3, (r / 2).max(1), (r / 3).max(1), lighten(base, 0.22));
        c.px(x + r / 2, y + r / 2, shade(base, 0.62));
    }

    /// 小石子（柔和版）：投影只用 0.78 压暗，避免在地表上形成小黑洞/小白点
    fn pebble_soft(c: &mut Canvas, x: i32, y: i32, r: i32, base: Color) {
        ellipse(c, x, y, r, (r - r / 3).max(1), base);
        ellipse(c, x - r / 3, y - r / 3, (r / 2).max(1), (r / 3).max(1), lighten(base, 0.14));
        c.px(x + r / 2, y + r / 2, shade(base, 0.78));
    }

    /// 落叶：叶身 + 叶脉 + 高光边
    fn leaf(c: &mut Canvas, x: i32, y: i32, tilt: i32, col: Color) {
        c.rect(x, y, 4, 3, col);
        c.px(x + 1, y + 3, col);
        c.px(x + tilt, y - 1, shade(col, 0.88));
        c.rect(x + 1, y + 1, 2, 1, shade(col, 0.74));
        c.rect(x, y, 3, 1, lighten(col, 0.10));
    }

    /// 三叶草（草地的细小点缀）
    fn clover(c: &mut Canvas, x: i32, y: i32, seed: u32) {
        let col = lighten(GRASS_C, if seed % 2 == 0 { 0.10 } else { 0.04 });
        c.rect(x, y, 2, 2, col);
        c.rect(x + 2, y + 1, 2, 2, col);
        c.rect(x + 1, y + 2, 2, 2, shade(col, 0.92));
        c.px(x + 1, y + 1, shade(GRASS_B, 0.78));
    }

    /// 地表 tile 的亮度自检：每像素亮度必须落在 [0.15, 0.85]，
    /// 目的是压掉 1px 纯黑/纯白的**高频对比**——那种点在镜头缓移时会产生 texture shimmer。
    /// debug 构建会真的扫；release 整段编译掉，零开销。
    /// 水/雪/石/浅滩允许更宽的动态范围（自带体积感），不参与本断言。
    fn debug_assert_ground(c: &Canvas, name: &str) {
        #[cfg(debug_assertions)]
        {
            let lum = |p: Color| 0.299 * p.r + 0.587 * p.g + 0.114 * p.b;
            let (mut hi, mut lo) = (0.0f32, 1.0f32);
            for y in 0..c.h {
                for x in 0..c.w {
                    let p = c.img.get_pixel(x as u32, y as u32);
                    if p.a < 0.5 {
                        continue;
                    }
                    let l = lum(p);
                    hi = hi.max(l);
                    lo = lo.min(l);
                }
            }
            debug_assert!(
                hi <= 0.851 && lo >= 0.149,
                "地表 tile {name} 亮度越界：max={hi:.3} min={lo:.3}（要求 [0.15,0.85]）"
            );
        }
        #[cfg(not(debug_assertions))]
        {
            let _ = (c, name);
        }
    }

    /// 土类 tile 的调色守卫：不允许出现冷色像素（b > r + 4，8bit）。
    /// debug 构建里会真的扫一遍并 debug_assert；release 构建整段被编译掉，零开销。
    fn debug_assert_warm(c: &Canvas, name: &str) {
        #[cfg(debug_assertions)]
        {
            let mut bad = 0;
            for y in 0..c.h {
                for x in 0..c.w {
                    let p = c.img.get_pixel(x as u32, y as u32);
                    if p.a > 0.5 && (p.b * 255.0) > (p.r * 255.0) + 4.0 {
                        bad += 1;
                    }
                }
            }
            debug_assert!(bad == 0, "土类 tile {name} 出现 {bad} 个冷色像素 (b > r + 4)");
            let _ = name;
        }
        #[cfg(not(debug_assertions))]
        {
            let _ = (c, name);
        }
    }

    /// 变体亮度均匀性自检：同类变体两两**平均亮度**相对差必须 < 3%。
    /// 这是"打散但不补丁"的硬指标：变体只允许错开相位/方向/纹理起点，
    /// 一旦整格平均亮度不同，连排就会出现"贴了不同材质地砖"的观感。
    fn debug_assert_variants_luma_even(kind: Kind) {
        #[cfg(debug_assertions)]
        {
            let n = (kind.variants() as usize).min(8);
            let mut ms = [0.0f32; 8];
            for v in 0..n {
                let c = paint(kind, v as u8);
                let mut acc = 0.0f32;
                let mut cnt = 0.0f32;
                for y in 0..c.h {
                    for x in 0..c.w {
                        let p = c.img.get_pixel(x as u32, y as u32);
                        if p.a < 0.5 {
                            continue;
                        }
                        acc += 0.299 * p.r + 0.587 * p.g + 0.114 * p.b;
                        cnt += 1.0;
                    }
                }
                ms[v] = acc / cnt.max(1.0);
            }
            let mut worst = 0.0f32;
            for a in 0..n {
                for b in (a + 1)..n {
                    let d = (ms[a] - ms[b]).abs() / ((ms[a] + ms[b]) * 0.5).max(0.01);
                    worst = worst.max(d);
                }
            }
            debug_assert!(
                worst < 0.03,
                "变体亮度不均：{:?} 最大相对差 {:.1}%（要求 <3%，否则拼接会出补丁感）",
                kind,
                worst * 100.0
            );
            let _ = worst;
        }
        #[cfg(not(debug_assertions))]
        {
            let _ = kind;
        }
    }

    /// 变体差异自检：把两张 64×64 降采样成 8×8（每块 8×8 平均），
    /// 逐块算 **相对差 = 平均通道绝对差 / 块内均亮度**；
    /// 要求任意两个同类变体**至少有一块 ≥ 12%**（8×8 尺度上肉眼可辨），
    /// 否则说明"看着还是同一张"，复印网格就还在。
    /// （用相对差是因为深色 tile（淤泥 lum≈0.23）的 12% 绝对差等于把它挖掉半块，
    ///   那种强度必然产生拼贴感；相对差才是"看得出来"的正确度量。）
    /// debug 构建才跑；release 整段编译掉。
    fn debug_assert_variants_distinct(kind: Kind) {
        #[cfg(debug_assertions)]
        {
            let n = kind.variants() as i32;
            let mut worst = 1.0f32;
            let mut worst_pair = (0u8, 0u8);
            // worst = 该种类下"最像的一对"里的最大相对块差
            for a in 0..n {
                for b in (a + 1)..n {
                    let ca = paint(kind, a as u8);
                    let cb = paint(kind, b as u8);
                    let mut d = 0.0f32; // 该 pair 里最大的相对块差
                    for by in 0..8 {
                        for bx in 0..8 {
                            let mut s = [0.0f32; 6];
                            for y in 0..8 {
                                for x in 0..8 {
                                    let px = ca.img.get_pixel((bx * 8 + x) as u32, (by * 8 + y) as u32);
                                    let py = cb.img.get_pixel((bx * 8 + x) as u32, (by * 8 + y) as u32);
                                    s[0] += px.r;
                                    s[1] += px.g;
                                    s[2] += px.b;
                                    s[3] += py.r;
                                    s[4] += py.g;
                                    s[5] += py.b;
                                }
                            }
                            let mut ad = 0.0f32;
                            for k in 0..3 {
                                ad += (s[k] - s[k + 3]).abs() / 64.0 / 3.0;
                            }
                            let la = (0.299 * s[0] + 0.587 * s[1] + 0.114 * s[2]) / 64.0;
                            let lb = (0.299 * s[3] + 0.587 * s[4] + 0.114 * s[5]) / 64.0;
                            let rel = ad / ((la + lb) * 0.5).max(0.05);
                            d = d.max(rel);
                        }
                    }
                    if d < worst {
                        worst = d;
                        worst_pair = (a as u8, b as u8);
                    }
                }
            }
            debug_assert!(
                worst > 0.12,
                "地表变体差异不足：{:?} v{} vs v{} 8x8 相对块差 {:.3}（要求 > 0.12）",
                kind, worst_pair.0, worst_pair.1, worst
            );
            let _ = (worst, worst_pair);
        }
        #[cfg(not(debug_assertions))]
        {
            let _ = kind;
        }
    }

    /// 圆润穹顶：按二次曲线收边（比 dome() 的 0.42 起步更饱满），平底
    fn dome_round(c: &mut Canvas, x: i32, y: i32, w: i32, h: i32, col: Color) {
        if w <= 0 || h <= 0 {
            return;
        }
        for j in 0..h {
            let t = j as f32 / h as f32;
            let k = (1.0 - (1.0 - t).powi(2)).sqrt().max(0.02);
            let ww = (w as f32 * k).round() as i32;
            let x0 = x + (w - ww) / 2;
            c.rect(x0, y + j, ww.max(1), 1, col);
        }
    }

    // ---------------------------------------------------------------- 10 种高清地表

    /// 草：4px 地形大斑 → 2px 细分 → 三层草叶（远暗近亮）→ 三叶草/坑
    pub fn grass(seed: u32) -> Canvas {
        grass_variant(seed, 0)
    }

    /// 草的变体（v = 0..5）：大斑相位、草叶簇位置/密度、三叶草数量与位置、整体色温都不同，
    /// 相邻两格不会共用一张图案。
    fn grass_variant(seed: u32, v: u8) -> Canvas {
        let mut c = Canvas::new(TILE, TILE);
        let vs = seed ^ (v as u32).wrapping_mul(0x9E37_79B9);
        // 变体之间**不做**整体亮度/色温偏移（那会产生"补丁感"），只错开纹理位置与方向
        let tone = 1.0f32;
        macro_cells(&mut c, shade(GRASS_B, tone), shade(GRASS_A, tone), 4, vs);
        fine_cells(&mut c, shade(GRASS_A, tone), shade(GRASS_C, tone), vs + 91);
        // 变体专属草丛斑：**成对**出现（暗核 + 等面积等强度亮核，位置随变体移动）。
        // 成对 = 整格平均亮度不变 → 拼接时不会出现"补丁"，但 8×8 尺度上差异明显。
        let b1x = 8 + (v as i32 * 23) % 40;
        let b1y = 10 + (v as i32 * 17) % 42;
        ellipse(&mut c, b1x, b1y, 6, 5, shade(GRASS_A, 0.66));
        ellipse(&mut c, b1x - 1, b1y - 1, 4, 3, shade(GRASS_A, 0.58));
        dither(&mut c, b1x - 12, b1y - 11, 24, 22, shade(GRASS_A, 0.70), 0.86, vs + 101);
        // 对位亮核（同样尺寸/同样强度，中心关于格子中心对称）
        let m1x = 62 - b1x;
        let m1y = 62 - b1y;
        ellipse(&mut c, m1x, m1y, 6, 5, lighten(GRASS_A, 0.42));
        ellipse(&mut c, m1x + 1, m1y + 1, 4, 3, lighten(GRASS_A, 0.52));
        dither(&mut c, m1x - 12, m1y - 11, 24, 22, lighten(GRASS_A, 0.38), 0.86, vs + 103);
        dither(&mut c, 0, 0, TILE, 10, lighten(GRASS_C, 0.05), 0.30, vs + 11);
        dither(&mut c, 0, 42, TILE, 22, shade(GRASS_B, 0.90), 0.40, vs + 5);
        dither(&mut c, 44, 0, 20, TILE, shade(GRASS_B, 0.93), 0.32, vs + 9);
        // 三层草叶：数量随变体浮动
        // 各层草叶数量**固定**（数量变化会改变整格平均亮度），只让位置/倾角不同
        blade_field(&mut c, vs, shade(GRASS_B, 0.82), GRASS_C, 30, 3, 6);
        blade_field(&mut c, vs + 7, shade(GRASS_B, 0.96), lighten(GRASS_C, 0.05), 32, 5, 9);
        blade_field(&mut c, vs + 13, shade(GRASS_A, 1.02), lighten(GRASS_C, 0.10), 12, 7, 12);
        speckle(&mut c, 12, shade(GRASS_B, 0.78), 2, vs + 29);
        for i in 0..(4 + (v % 3) as i32) {
            let x = 3 + (rnd01(i + v as i32 * 7, 3, vs + 31) * 54.0) as i32;
            let y = 5 + (rnd01(i + v as i32 * 5, 5, vs + 37) * 50.0) as i32;
            clover(&mut c, x, y, i as u32 + v as u32);
        }
        debug_assert_ground(&c, "grass");
        c
    }

    /// 森林地表：更暗的草 + 落叶层 + 苔藓斑
    pub fn grass_dark(seed: u32) -> Canvas {
        grass_dark_variant(seed, 0)
    }

    /// 林地表变体（v = 0..2）：落叶堆位置、苔藓簇位置、整体色温都不同，
    /// 每格还带一个变体专属的暗斑核（不靠它也能看出是两片不同的林地）。
    fn grass_dark_variant(seed: u32, v: u8) -> Canvas {
        let mut c = Canvas::new(TILE, TILE);
        let vs = seed ^ (v as u32).wrapping_mul(0x85EB_CA6B);
        let tone = 1.0f32; // 不做整体亮度偏移
        macro_cells(&mut c, shade(GRASS_B, 0.80 * tone), shade(GRASS_A, 0.78 * tone), 4, vs);
        fine_cells(&mut c, shade(GRASS_B, 0.88 * tone), shade(GRASS_A, 0.90 * tone), vs + 3);
        dither(&mut c, 0, 40, TILE, 24, shade(GRASS_B, 0.72), 0.42, vs + 71);
        // 变体专属暗斑（苔藓阴影核）
        let (px_, py_) = match v % 3 {
            1 => (38i32, 20i32),
            2 => (18, 34),
            _ => (26, 14),
        };
        // 苔藓阴影核 + 对位等强度受光核（平均亮度中性）
        ellipse(&mut c, px_, py_, 7, 5, shade(GRASS_B, 0.66));
        ellipse(&mut c, 62 - px_, 62 - py_, 7, 5, lighten(GRASS_B, 0.30));
        blade_field(&mut c, vs, shade(GRASS_B, 0.70), mixc(GRASS_C, GRASS_A, 0.45), 24, 4, 8);
        // 苔藓：成簇的亮绿小点
        for i in 0..7 {
            let cx = 4 + (rnd01(i + v as i32 * 9, 13, vs) * 56.0) as i32;
            let cy = 4 + (rnd01(i + v as i32 * 7, 17, vs) * 56.0) as i32;
            for k in 0..7 {
                let ox = (rnd01(k, i, vs + 5) * 9.0) as i32 - 4;
                let oy = (rnd01(k, i, vs + 6) * 7.0) as i32 - 3;
                c.px(cx + ox, cy + oy, if k % 3 == 0 { MOSS_B } else { MOSS_A });
            }
        }
        // 落叶：棕黄叶片，两种取向
        let leaf_cols = [
            Color::new(0.52, 0.36, 0.18, 1.0),
            Color::new(0.62, 0.44, 0.20, 1.0),
            Color::new(0.44, 0.30, 0.16, 1.0),
        ];
        for i in 0..9 {
            let x = 3 + (rnd01(i + v as i32 * 5, 21, vs) * 55.0) as i32;
            let y = 3 + (rnd01(i + v as i32 * 11, 27, vs) * 55.0) as i32;
            let tilt = if rnd01(i, 33, vs) > 0.5 { 1 } else { 0 };
            leaf(&mut c, x, y, tilt, leaf_cols[(i as usize + v as usize) % 3]);
        }
        debug_assert_ground(&c, "grass_dark");
        c
    }

    /// 沙：两色沙粒 + 风纹弧线 + 小石子
    pub fn sand(seed: u32) -> Canvas {
        sand_variant(seed, 0)
    }

    /// 沙的变体（v = 0..5）：偶变体风纹向右推、奇变体向左推，波峰位置/幅度/相位都错开，
    /// 沙粒与石子位置也随变体变化 —— 这是消除"复印网格"的关键。
    fn sand_variant(seed: u32, v: u8) -> Canvas {
        let mut c = Canvas::new(TILE, TILE);
        let vs = seed ^ (v as u32).wrapping_mul(0x51ED_2701);
        let tone = 1.0f32; // 不做整体亮度偏移
        macro_cells(&mut c, shade(SAND_B, tone), shade(SAND_A, tone), 4, vs);
        fine_cells(&mut c, shade(SAND_B, tone), shade(SAND_A, tone), vs + 61);
        speckle(&mut c, 70, lighten(SAND_A, 0.05), 1, vs + 2);
        speckle(&mut c, 64, shade(SAND_B, 0.96), 1, vs + 4);
        speckle(&mut c, 14, mixc(SAND_B, GRAVEL_DARK, 0.30), 2, vs + 6);
        // 风纹：亮脊 + 暗槽，三段错相位
        let crest = lighten(SAND_A, 0.09);
        let trough = shade(SAND_B, 0.87);
        let mirror = v % 2 == 1; // 奇数变体波纹反向
        let base_period = 17.0 + (v as f32) * 3.0; // 17~32：周期本身随变体变化
        let period = if mirror { -base_period } else { base_period };
        let amp = 1.2 + (v as f32) * 0.34;
        let yoff = (v as i32 * 7) % 64;
        for (i, y0) in [13, 30, 47].iter().enumerate() {
            let yy = (y0 + yoff).rem_euclid(64);
            ripple(&mut c, yy, amp, period, i as f32 * 1.9 + v as f32 * 0.73, crest, trough);
        }
        // 石子改用"柔影"版本：底部投影从 0.62 提到 0.78，避免沙地上出现小黑洞
        // 变体专属沙丘阴影带（12px 宽、位置随变体移动）—— 大尺度差异锚点
        // 沙丘阴影带：**所有变体同一位置同一强度**（只错开波纹/石子，不改变整格平均亮度）
        let band = 20i32;
        dither(&mut c, 0, band, TILE, 18, shade(SAND_B, 0.80), 0.80, vs + 151);
        // 变体专属局部凹凸：暗核 + 对位等强度亮核（平均亮度中性）
        let dcx = 12 + (v as i32 * 17) % 40;
        let dcy = 14 + (v as i32 * 23) % 36;
        ellipse(&mut c, dcx, dcy, 7, 4, shade(SAND_B, 0.84));
        ellipse(&mut c, dcx - 1, dcy - 1, 5, 2, shade(SAND_B, 0.80));
        let (mcx, mcy) = (62 - dcx, 62 - dcy);
        ellipse(&mut c, mcx, mcy, 7, 4, lighten(SAND_A, 0.14));
        ellipse(&mut c, mcx + 1, mcy + 1, 5, 2, lighten(SAND_A, 0.18));
        // 石子位置随变体错开，避免"每格同一位置一颗石子"
        let px1 = 8 + (v as i32 * 13) % 36;
        let py1 = 12 + (v as i32 * 19) % 40;
        let px2 = 10 + (v as i32 * 23) % 36;
        let py2 = 8 + (v as i32 * 29) % 44;
        pebble_soft(&mut c, px1, py1, 3, GRAVEL_WARM);
        pebble_soft(&mut c, px2, py2, 2, mixc(GRAVEL_WARM, GRAVEL_DARK, 0.45));
        dither(&mut c, 0, 54, TILE, 10, shade(SAND_B, 0.94), 0.30, vs + 81);
        debug_assert_warm(&c, "sand");
        debug_assert_ground(&c, "sand");
        c
    }

    /// 水：深水噪点 + 双色波纹（亮脊 + 暗槽成对）+ 阳光短高光
    pub fn water(seed: u32) -> Canvas {
        water_variant(seed, 0)
    }

    /// 水的变体（v = 0..5）：波纹方向（左推 / 右推 / 斜推）、周期、相位、高光条位置全不同。
    /// 水面允许冷色、亮度可超 [0.15,0.85]，但**不出现 1px 纯白高光**（最高亮脊只到 lighten 0.30 档）。
    fn water_variant(seed: u32, v: u8) -> Canvas {
        let mut c = Canvas::new(TILE, TILE);
        let vs = seed ^ (v as u32).wrapping_mul(0x2545_F491);
        macro_cells(&mut c, shade(WATER_A, 0.92), WATER_A, 4, vs);
        fine_cells(&mut c, WATER_A, mixc(WATER_A, WATER_B, 0.62), vs + 41);
        speckle(&mut c, 46, shade(WATER_A, 0.80), 2, vs + 5);
        speckle(&mut c, 30, mixc(WATER_B, WHITE, 0.10), 1, vs + 8);
        // 方向：v%3==0 → 向右推；1 → 向左推；2 → 斜推（斜率 0.16，v5 反向斜）
        let (period, slope) = match v % 3 {
            1 => (-(18.0 + v as f32 * 2.0), 0.02),
            2 => (16.0 + v as f32 * 1.5, if v >= 4 { -0.16 } else { 0.16 }),
            _ => (19.0 + v as f32 * 2.5, -0.02),
        };
        let amp = 1.5 + (v as f32 % 3.0) * 0.5;
        let yoff = (v as i32 * 9) % 64;
        for (i, y0) in [9, 22, 35, 48].iter().enumerate() {
            let yy = (y0 + yoff).rem_euclid(64);
            ripple_slant(
                &mut c,
                yy,
                amp,
                period,
                i as f32 * 1.35 + v as f32 * 0.61,
                slope,
                lighten(WATER_B, 0.30),
                shade(WATER_A, 0.74),
            );
        }
        // 阳光短高光条（1~4px），亮芯 + 断点
        // 变体专属的两块大尺度特征（水面"自然"的两种：一片日光反光带 / 一处深水暗区），
        // 这是打断 8×8 复制感的关键；都是软抖动过渡，不会像贴了色块。
        let gband = (v as i32 * 11) % 52;
        dither(&mut c, 0, gband, TILE, 14, lighten(WATER_B, 0.24), 0.80, vs + 201);
        dither(&mut c, 0, gband + 4, TILE, 6, lighten(WATER_B, 0.30), 0.60, vs + 203);
        let (dcx, dcy) = (10 + (v as i32 * 17) % 42, 12 + (v as i32 * 23) % 44);
        ellipse(&mut c, dcx, dcy, 7, 5, shade(WATER_A, 0.88));
        ellipse(&mut c, dcx - 1, dcy + 1, 5, 3, shade(WATER_A, 0.82));
        // 第二层极淡波纹（幅度约 ±1.2%，远低于 3% 上限）：解决"静态贴图没有水感"的问题。
        // 亮脊与暗槽成对、每列各 1px → 每列净亮度变化 ~0.001，整格平均亮度不变。
        let period2 = if v % 2 == 1 { -(11.0 + (v / 2) as f32) } else { 11.0 + (v / 2) as f32 };
        let phase2 = if v % 2 == 1 {
            std::f32::consts::PI + v as f32 * 0.4
        } else {
            v as f32 * 0.31
        };
        for i in 0..3 {
            let yy = ((8 + i * 21 + (v as i32 * 5)) % 64 + 64) % 64;
            ripple_slant(
                &mut c,
                yy,
                0.9,
                period2,
                phase2 + i as f32 * 1.1,
                if v % 3 == 2 { 0.10 } else { 0.0 } * if v % 2 == 1 { -1.0 } else { 1.0 },
                lighten(WATER_B, 0.035),
                shade(WATER_A, 0.965),
            );
        }
        // 高光短条：数量 12~18、位置随变体变化；最亮只到 lighten 0.30（绝不 1px 纯白）
        let n_hi = 12 + (v as i32 % 3) * 3;
        for i in 0..n_hi {
            let x = (rnd01(i + v as i32 * 3, 41, vs) * 58.0) as i32;
            let y = (rnd01(i + v as i32 * 5, 43, vs) * 60.0) as i32;
            let w = 1 + (rnd01(i + v as i32 * 7, 47, vs) * 3.0) as i32;
            c.rect(x, y, w, 1, lighten(WATER_B, 0.26));
            if rnd01(i, 53, vs) > 0.55 {
                c.px(x + w, y + 1, lighten(WATER_B, 0.14));
            }
        }
        c
    }

    /// 浅滩：edges 位掩码表示"陆地侧"（1 上 / 2 右 / 4 下 / 8 左），
    /// 从陆侧向内 16px 由湿沙渐变到深水，交界处一条白沫。
    ///
    /// 绘制约定（重要）：
    ///   · 本图**全不透明**（无透明像素），所以既可以直接"顶替"该格的水面，
    ///     也可以后画在这一格水面之上把它盖掉 —— 两种都行，**不需要半透明混合**，
    ///     也不要给它加 tint（内部已经含水面基色，再乘色会发灰）。
    ///   · 顺序：先陆地/水面各画一遍，再对该画岸格的位置画 Shore（覆盖），
    ///     即"一个格只出一次 Shore，不要和 Water 叠两层 alpha"。
    ///   · 只有一格四邻都是水（edges=0）时不要画 Shore。
    pub fn shore(seed: u32, edges: u8) -> Canvas {
        // 基底直接复用 water()，保证与相邻纯水格**没有色缝**（同 seed 即同基色/同波纹相位）
        let mut c = water(seed);
        let wet_sand = mixc(SAND_B, WATER_A, 0.30);
        let depth = 16;
        for d in 0..depth {
            let t = d as f32 / depth as f32;
            let col = mixc(wet_sand, WATER_A, t * 0.92);
            // 抖动过渡，避免出现生硬色带
            let dens = 0.30 + 0.55 * (1.0 - t);
            if edges & 1 != 0 {
                dither(&mut c, 0, d, TILE, 1, col, dens, seed + d as u32);
            }
            if edges & 4 != 0 {
                dither(&mut c, 0, TILE - 1 - d, TILE, 1, col, dens, seed + d as u32 + 90);
            }
            if edges & 8 != 0 {
                dither(&mut c, d, 0, 1, TILE, col, dens, seed + d as u32 + 180);
            }
            if edges & 2 != 0 {
                dither(&mut c, TILE - 1 - d, 0, 1, TILE, col, dens, seed + d as u32 + 270);
            }
        }
        // 白沫：陆地侧 2~3px 不连续泡沫
        let foam = Color::new(0.93, 0.96, 1.0, 1.0);
        for i in 0..TILE {
            let r = rnd01(i, 61, seed);
            if edges & 1 != 0 && r > 0.35 {
                c.px(i, 0, foam);
                if r > 0.72 {
                    c.px(i, 1, mixc(foam, wet_sand, 0.45));
                }
            }
            if edges & 4 != 0 && r > 0.35 {
                c.px(i, TILE - 1, foam);
                if r > 0.72 {
                    c.px(i, TILE - 2, mixc(foam, wet_sand, 0.45));
                }
            }
            if edges & 8 != 0 && r > 0.35 {
                c.px(0, i, foam);
                if r > 0.72 {
                    c.px(1, i, mixc(foam, wet_sand, 0.45));
                }
            }
            if edges & 2 != 0 && r > 0.35 {
                c.px(TILE - 1, i, foam);
                if r > 0.72 {
                    c.px(TILE - 2, i, mixc(foam, wet_sand, 0.45));
                }
            }
        }
        c
    }

    /// 石：16px 石块矩阵，每块独立色差 + 左上高光 + 右下内阴影 + 石缝苔藓
    pub fn stone(seed: u32) -> Canvas {
        let mut c = Canvas::new(TILE, TILE);
        c.rect(0, 0, TILE, TILE, shade(STONE_B, 0.72));
        let blk = 16;
        let mut row = 0;
        let mut y = 0;
        while y < TILE {
            let mut col = 0;
            let mut x = 0;
            while x < TILE {
                let jitter = (rnd01(col, row, seed) * 3.0) as i32;
                let bx = x + jitter - 1;
                let by = y + ((rnd01(col, row, seed ^ 0x1234) * 3.0) as i32) - 1;
                let base = mixc(STONE_B, STONE_A, rnd01(col, row, seed ^ 0x9999));
                c.rect(bx + 1, by + 1, blk - 2, blk - 2, base);
                // 左上受光
                c.rect(bx + 1, by + 1, blk - 2, 1, lighten(base, 0.20));
                c.rect(bx + 1, by + 1, 1, blk - 2, lighten(base, 0.14));
                // 右下内阴影
                c.rect(bx + 1, by + blk - 2, blk - 2, 1, shade(base, 0.70));
                c.rect(bx + blk - 2, by + 1, 1, blk - 2, shade(base, 0.76));
                // 石缝（1px 深色）
                c.rect(bx + blk - 1, by + 1, 1, blk - 1, shade(STONE_B, 0.48));
                c.rect(bx + 1, by + blk - 1, blk - 1, 1, shade(STONE_B, 0.48));
                // 块内质点
                for k in 0..7 {
                    let px_ = bx + 2 + (rnd01(k, col + row * 3, seed) * (blk - 4) as f32) as i32;
                    let py_ = by + 2 + (rnd01(k, col + row * 5, seed ^ 0x777) * (blk - 4) as f32) as i32;
                    c.px(px_, py_, if k % 2 == 0 { lighten(base, 0.16) } else { shade(base, 0.86) });
                }
                // 每个块最多一条细裂
                if rnd01(col, row, seed ^ 0xABC) > 0.55 {
                    crack(
                        &mut c,
                        bx + 4 + (rnd01(col, row, seed ^ 0x5151) * 8.0) as i32,
                        by + 3,
                        1,
                        1,
                        4,
                        shade(base, 0.62),
                    );
                }
                col += 1;
                x += blk;
            }
            row += 1;
            y += blk;
        }
        // 石缝里的苔藓
        for i in 0..5 {
            let gx = 3 + (rnd01(i, 71, seed) * 58.0) as i32;
            let gy = 3 + (rnd01(i, 73, seed) * 58.0) as i32;
            c.rect(gx, gy, 3, 2, LEAF_A);
            c.px(gx + 1, gy, LEAF_B);
        }
        c
    }

    /// 雪：冷调阴影 + 雪垄波纹 + 1px 冰晶十字闪光 + 浅洼
    pub fn snow(seed: u32) -> Canvas {
        let mut c = Canvas::new(TILE, TILE);
        let cold = mixc(SNOW_A, Color::new(0.62, 0.70, 0.86, 1.0), 0.34);
        macro_cells(&mut c, SNOW_A, cold, 4, seed);
        fine_cells(&mut c, SNOW_A, mixc(SNOW_A, cold, 0.55), seed + 12);
        // 雪垄：亮脊 + 冷调槽
        for (i, y0) in [11, 27, 43, 57].iter().enumerate() {
            ripple(&mut c, *y0, 2.6, 30.0, i as f32 * 2.1, WHITE, cold);
        }
        // 浅洼（凹陷阴影，两层）
        for i in 0..3 {
            let cx = 8 + (rnd01(i, 15, seed) * 48.0) as i32;
            let cy = 8 + (rnd01(i, 19, seed) * 48.0) as i32;
            ellipse(&mut c, cx, cy, 6, 3, shade(cold, 0.94));
            ellipse(&mut c, cx, cy + 1, 4, 2, shade(cold, 0.88));
        }
        // 冰晶：1px 十字 + 斜向的点
        for i in 0..9 {
            let x = 4 + (rnd01(i, 23, seed) * 56.0) as i32;
            let y = 4 + (rnd01(i, 29, seed) * 56.0) as i32;
            let col = mixc(WHITE, Color::new(0.72, 0.86, 1.0, 1.0), 0.35);
            c.px(x, y, WHITE);
            c.px(x - 1, y, col);
            c.px(x + 1, y, col);
            c.px(x, y - 1, col);
            c.px(x, y + 1, col);
        }
        speckle(&mut c, 40, WHITE, 1, seed + 3);
        speckle(&mut c, 24, shade(cold, 0.92), 1, seed + 7);
        c
    }

    /// 土路：夯土底 + 车辙双带 + 碎石（带高光与投影）
    pub fn path(seed: u32) -> Canvas {
        path_variant(seed, 0)
    }

    /// 土路变体（v = 0..2）：车辙位置/深浅、碎石分布、变体专属踩踏暗斑都不同。
    fn path_variant(seed: u32, v: u8) -> Canvas {
        let mut c = Canvas::new(TILE, TILE);
        let vs = seed ^ (v as u32).wrapping_mul(0xC2B2_AE35);
        let dark = shade(PATH_A, 0.80);
        macro_cells(&mut c, PATH_A, dark, 4, vs);
        fine_cells(&mut c, PATH_A, mixc(PATH_A, dark, 0.6), vs + 24);
        // 车辙：两条横向压暗带，位置随变体移动（v1 更靠中、v2 一高一低）
        let ruts = match v % 3 {
            1 => [22i32, 40],
            2 => [10, 52],
            _ => [16, 44],
        };
        for (i, y0) in ruts.iter().enumerate() {
            dither(&mut c, 0, *y0, TILE, 5, shade(PATH_A, 0.74), 0.55, vs + i as u32);
            dither(&mut c, 0, *y0 + 5, TILE, 2, shade(PATH_A, 0.84), 0.30, vs + 10 + i as u32);
        }
        // 变体专属踩踏暗斑（大尺度差异锚点）
        let (sx_, sy_) = match v % 3 {
            1 => (40i32, 30i32),
            2 => (22, 14),
            _ => (30, 48),
        };
        ellipse(&mut c, sx_, sy_, 8, 5, shade(PATH_A, 0.66));
        ellipse(&mut c, sx_ - 1, sy_ - 1, 6, 3, shade(PATH_A, 0.58));
        // 碎石：亮顶 + 暗底
        for i in 0..(12 + v as i32 * 3) {
            let x = 2 + (rnd01(i + v as i32 * 5, 31, vs) * 60.0) as i32;
            let y = 2 + (rnd01(i + v as i32 * 9, 37, vs) * 60.0) as i32;
            let r = 1 + (rnd01(i, 41, vs) * 2.0) as i32;
            let base = mixc(GRAVEL_WARM, SAND_B, rnd01(i, 43, vs) * 0.5);
            pebble_soft(&mut c, x, y, r + 1, base);
        }
        speckle(&mut c, 46 + v as i32 * 4, shade(PATH_A, 0.86), 1, vs + 5);
        speckle(&mut c, 26 + v as i32 * 3, lighten(PATH_A, 0.16), 1, vs + 8);
        debug_assert_warm(&c, "path");
        debug_assert_ground(&c, "path");
        c
    }

    /// 土/砂土：暖褐基调 + 土块（亮顶暗底）+ 暖灰碎石 + 细根。
    /// 调色板约束：所有像素 r >= g >= b，明度差 ≤ 25%，不允许出现任何冷色/蓝色点。
    pub fn dirt(seed: u32) -> Canvas {
        dirt_variant(seed, 0)
    }

    /// 土/砂土变体（v = 0..2）：土块、碎石、细根、斑点的**位置**不同，整体亮度/色相完全一致；
    /// 大尺度差异用"暗斑 + 对位等强度亮斑"（净平均亮度中性）。
    fn dirt_variant(seed: u32, v: u8) -> Canvas {
        let mut c = Canvas::new(TILE, TILE);
        let vs = seed ^ (v as u32).wrapping_mul(0x27D4_EB2F);
        let dark = shade(DIRT_A, 0.74);
        macro_cells(&mut c, DIRT_A, dark, 4, vs);
        fine_cells(&mut c, DIRT_A, mixc(DIRT_A, dark, 0.58), vs + 14);
        // 土块：随机 3~7px 团，顶部亮 1px、底部暗 1px
        for i in 0..14 {
            let x = 2 + (rnd01(i + v as i32 * 5, 13, vs) * 58.0) as i32;
            let y = 2 + (rnd01(i + v as i32 * 7, 17, vs) * 58.0) as i32;
            let w = 3 + (rnd01(i, 19, vs) * 4.0) as i32;
            let h = 2 + (rnd01(i, 23, vs) * 3.0) as i32;
            let base = mixc(mixc(DIRT_A, PLANK, 0.28), dark, rnd01(i, 29, vs) * 0.85);
            c.rect(x, y, w, h, base);
            c.rect(x, y, w, 1, lighten(base, 0.13));
            c.rect(x, y + h, w, 1, shade(base, 0.76));
        }
        // 大尺度差异：暗斑 + 对位等强度亮斑（净平均亮度中性，不产生补丁感）
        let (px_, py_) = match v % 3 {
            1 => (18i32, 40i32),
            2 => (40, 16),
            _ => (26, 26),
        };
        dither(&mut c, px_ - 11, py_ - 9, 22, 18, shade(DIRT_A, 0.74), 0.86, vs + 201);
        ellipse(&mut c, px_, py_, 6, 5, shade(DIRT_A, 0.74));
        dither(&mut c, 62 - px_ - 11, 62 - py_ - 9, 22, 18, lighten(DIRT_A, 0.26), 0.86, vs + 203);
        ellipse(&mut c, 62 - px_, 62 - py_, 6, 5, lighten(DIRT_A, 0.26));
        // 细根：2 条 1px 折线（深棕），起点随变体错开
        let rx = (v as i32 * 7) % 18;
        let ry = (v as i32 * 5) % 14;
        crack(&mut c, 10 + rx, 16 + ry, 1, 1, 6, shade(DIRT_A, 0.66));
        crack(&mut c, 44 - ry, 40 - rx, -1, 1, 5, shade(DIRT_A, 0.64));
        // 土粒：三档暖色，明度差都 ≤ 25%
        speckle(&mut c, 70, shade(DIRT_A, 0.84), 1, vs + 3);
        speckle(&mut c, 34, lighten(DIRT_A, 0.12), 1, vs + 6);
        speckle(&mut c, 12, lighten(DIRT_A, 0.21), 1, vs + 9);
        // 碎石：暖灰棕，带亮顶与暗影（原来用了带蓝的 STONE_B，泥地上会看成水珠）
        let gx = (v as i32 * 11) % 20;
        for (i, (px_, py_, r)) in [(44 + gx, 14, 2i32), (12, 44 + gx, 2), (33, 31 - gx, 1)].iter().enumerate() {
            let base = mixc(DIRT_GRAVEL, DIRT_A, rnd01(i as i32, 3, vs) * 0.5);
            pebble(&mut c, *px_, *py_, *r + 1, base);
        }
        debug_assert_warm(&c, "dirt");
        debug_assert_ground(&c, "dirt");
        c
    }

    /// 淤泥/湿地：更湿更暗的暖褐，湿面反光 + 龟裂 + 积水洼。
    /// 反光用暖灰白（MUD_SHEEN）而不是天蓝；积水洼用暖中性深色（MUD_POOL）。
    /// 同样约束 r >= g >= b，画面上不会出现"蓝色小点"。
    pub fn mud(seed: u32) -> Canvas {
        mud_variant(seed, 0)
    }

    /// 淤泥变体（v = 0..3）：龟裂起点、水洼位置、湿光条相位、斑点密度都错开。
    fn mud_variant(seed: u32, v: u8) -> Canvas {
        let mut c = Canvas::new(TILE, TILE);
        let vs = seed ^ (v as u32).wrapping_mul(0x7F4A_7C15);
        let base = shade(DIRT_A, 0.68); // 不变整体亮度
        let damp = shade(base, 0.84);
        macro_cells(&mut c, base, damp, 4, vs);
        fine_cells(&mut c, base, mixc(base, damp, 0.62), seed + 18);
        // 湿面反光：暖灰短条（1~3px）
        // 变体专属湿斑（20×18 软斑）——大尺度差异锚点
        let (dxo, dyo) = match v % 4 {
            1 => (16i32, 24i32),
            2 => (42, 32),
            3 => (24, 10),
            _ => (36, 20),
        };
        // 湿斑成对：暗斑 + 对位等强度亮斑（平均亮度中性）
        dither(&mut c, dxo - 10, dyo - 8, 20, 16, shade(base, 0.82), 0.82, vs + 211);
        dither(&mut c, 62 - dxo - 10, 62 - dyo - 8, 20, 16, mixc(base, MUD_SHEEN, 0.30), 0.82, vs + 213);
        for i in 0..16 {
            let x = 2 + (rnd01(i, 47, vs) * 58.0) as i32;
            let y = 2 + (rnd01(i, 53, vs) * 58.0) as i32;
            let w = 1 + (rnd01(i, 59, vs) * 3.0) as i32;
            c.rect(x, y, w, 1, mixc(base, MUD_SHEEN, 0.34));
        }
        // 少量更亮的湿光芯（让"湿"读得出来，但仍是暖色）
        for i in 0..5 {
            let x = 4 + (rnd01(i, 61, seed) * 54.0) as i32;
            let y = 4 + (rnd01(i, 67, seed) * 54.0) as i32;
            c.rect(x, y, 2, 1, mixc(MUD_SHEEN, Color::new(0.86, 0.82, 0.70, 1.0), 0.45));
        }
        // 龟裂纹：3 条
        let ox = (v as i32 * 9) % 20;
        let oy = (v as i32 * 13) % 18;
        crack(&mut c, 6 + ox, 8 + oy, 1, 1, 7, shade(base, 0.86));
        crack(&mut c, 40 - ox / 2, 6 + oy / 2, 1, 1, 6, shade(base, 0.84));
        crack(&mut c, 18 + oy, 34 - ox / 2, 1, 1, 8, shade(base, 0.88));
        // 积水洼：暖中性深色 + 一圈暖灰亮边
        // 水洼固定在右下角（不随变体移动，避免整格平均亮度漂移）；变体差异交给龟裂/湿斑
        let (pcx, pcy) = (44i32, 46i32);
        ellipse(&mut c, pcx, pcy, 9, 5, mixc(base, MUD_POOL, 0.55));
        ellipse(&mut c, pcx, pcy, 7, 3, MUD_POOL);
        c.rect(pcx - 6, pcy - 1, 4, 1, mixc(MUD_POOL, MUD_SHEEN, 0.55));
        speckle(&mut c, 30, shade(base, 0.80), 1, vs + 4);
        debug_assert_warm(&c, "mud");
        debug_assert_ground(&c, "mud");
        c
    }

    /// 按种类 + 变体生成一张 64×64 高清 tile
    pub fn tile_canvas(kind: Kind, variant: u8) -> Canvas {
        paint(kind, variant % kind.variants())
    }

    fn paint(kind: Kind, v: u8) -> Canvas {
        let seed = 11 + kind.id() as u32 * 37 + v as u32 * 7;
        match kind {
            Kind::Grass => grass_variant(seed, v),
            Kind::GrassDark => grass_dark_variant(seed, v),
            Kind::Sand => sand_variant(seed, v),
            Kind::Water => water_variant(seed, v),
            Kind::Shore => shore(seed, SHORE_EDGES[(v as usize).min(3)]),
            Kind::Stone => stone(seed),
            Kind::Snow => snow(seed),
            Kind::Path => path_variant(seed, v),
            Kind::Dirt => dirt_variant(seed, v),
            Kind::Mud => mud_variant(seed, v),
        }
    }

    // ---------------------------------------------------------------- 图集

    /// 图集槽位 → 源矩形（64×64 一格）
    pub fn slot_rect(slot: u8) -> Rect {
        let col = (slot as i32) % ATLAS_COLS;
        let row = (slot as i32) / ATLAS_COLS;
        Rect::new((col * TILE) as f32, (row * TILE) as f32, TILE as f32, TILE as f32)
    }

    /// 某种类某变体的源矩形（直接喂 draw_texture_ex 的 source）
    pub fn tile_rect(kind: Kind, variant: u8) -> Rect {
        let v = variant % kind.variants();
        slot_rect(kind.slot_base() + v)
    }

    /// 主图集里已使用的槽位数：26 个地表变体 + 6 个额外浅滩组合 = 32（8×4 满）
    pub fn slots_used() -> u8 {
        let mut n = 0;
        for k in Kind::ALL {
            n += k.atlas_variants();
        }
        n + SHORE_EXTRA.len() as u8
    }

    /// 溢出变体清单：不在主图集里的 (种类, 变体)，按顺序放进 `tile_atlas_extra()` 的槽位
    pub const OVERFLOW: [(Kind, u8); 14] = [
        (Kind::Grass, 4),
        (Kind::Grass, 5),
        (Kind::GrassDark, 2),
        (Kind::Sand, 3),
        (Kind::Sand, 4),
        (Kind::Sand, 5),
        (Kind::Water, 2),
        (Kind::Water, 3),
        (Kind::Water, 4),
        (Kind::Water, 5),
        (Kind::Path, 2),
        (Kind::Dirt, 2),
        (Kind::Mud, 2),
        (Kind::Mud, 3),
    ];

    /// 该 edges 组合是否已内置在图集里（false 就自己生成缓存一张）
    pub fn shore_supported(edges: u8) -> bool {
        matches!(edges & 0x0F, 1 | 2 | 3 | 4 | 6 | 8 | 9 | 10 | 12 | 15)
    }

    /// 四邻居 → edges 位掩码（1上 2右 4下 8左 = 该侧是陆地）
    #[inline]
    pub fn shore_edges(up: bool, right: bool, down: bool, left: bool) -> u8 {
        (up as u8) | ((right as u8) << 1) | ((down as u8) << 2) | ((left as u8) << 3)
    }

    fn first_edge_index(m: u8) -> u8 {
        if m & 1 != 0 {
            0
        } else if m & 2 != 0 {
            1
        } else if m & 4 != 0 {
            2
        } else {
            3
        }
    }

    /// 岸格 edges → 图集源矩形。不支持的多边组合退化为第一条边的单边图，
    /// 想要精确的多边渐变就用 `shore(seed, mask)` 直接生成。
    pub fn shore_rect(edges: u8) -> Rect {
        match edges & 0x0F {
            1 => tile_rect(Kind::Shore, 0),
            2 => tile_rect(Kind::Shore, 1),
            4 => tile_rect(Kind::Shore, 2),
            8 => tile_rect(Kind::Shore, 3),
            3 => slot_rect(SHORE_DIAG_BASE),
            6 => slot_rect(SHORE_DIAG_BASE + 1),
            12 => slot_rect(SHORE_DIAG_BASE + 2),
            9 => slot_rect(SHORE_DIAG_BASE + 3),
            15 => slot_rect(SHORE_DIAG_BASE + 4),
            10 => slot_rect(SHORE_DIAG_BASE + 5),
            _ => tile_rect(Kind::Shore, first_edge_index(edges & 0x0F)),
        }
    }

    fn blit(dst: &mut Canvas, src: &Canvas, x: i32, y: i32) {
        for sy in 0..src.h {
            for sx in 0..src.w {
                let p = src.img.get_pixel(sx as u32, sy as u32);
                if p.a > 0.004 {
                    dst.px(x + sx, y + sy, p);
                }
            }
        }
    }

    /// HD tile 图集（512×256，8×4 格，每格 64×64）。首次调用生成并缓存，之后零开销。
    /// 注意：必须在图形上下文初始化之后调用（和旧 Atlas::build 一样在 renderer 构造里调）。
    pub fn tile_atlas() -> &'static Texture2D {
        static CACHE: OnceLock<Texture2D> = OnceLock::new();
        CACHE.get_or_init(|| {
            let mut sheet = Canvas::new(ATLAS_W, ATLAS_H);
            for kind in Kind::ALL {
                for v in 0..kind.atlas_variants() {
                    let src = tile_canvas(kind, v);
                    let r = slot_rect(kind.slot_base() + v);
                    blit(&mut sheet, &src, r.x as i32, r.y as i32);
                }
            }
            // 变体差异自检（debug 构建才跑）
            debug_assert_variants_distinct(Kind::Grass);
            debug_assert_variants_distinct(Kind::Sand);
            debug_assert_variants_distinct(Kind::Mud);
            debug_assert_variants_distinct(Kind::Water);
            debug_assert_variants_distinct(Kind::GrassDark);
            debug_assert_variants_distinct(Kind::Path);
            for k in Kind::ALL {
                if k.variants() > 1 {
                    debug_assert_variants_luma_even(k);
                }
            }
            // 额外浅滩组合（槽 26..31）：对角 / 四面陆地 / 东西夹水
            for (i, edges) in SHORE_EXTRA.iter().enumerate() {
                let src = shore(731 + i as u32 * 13, *edges);
                let r = slot_rect(SHORE_DIAG_BASE + i as u8);
                blit(&mut sheet, &src, r.x as i32, r.y as i32);
            }
            sheet.tex()
        })
    }

    /// 溢出变体图集：512×128（8 列 × 2 行 = 16 槽，每格 64×64），只装主图集塞不下的变体。
    /// 首次调用生成并缓存；主图集不变，所以老接线（tile_rect）语义完全不受影响。
    pub fn tile_atlas_extra() -> &'static Texture2D {
        static CACHE: OnceLock<Texture2D> = OnceLock::new();
        CACHE.get_or_init(|| {
            let mut sheet = Canvas::new(ATLAS_W, TILE * 2);
            for (i, (kind, v)) in OVERFLOW.iter().enumerate() {
                let src = tile_canvas(*kind, *v);
                let r = slot_rect(i as u8);
                blit(&mut sheet, &src, r.x as i32, r.y as i32);
            }
            sheet.tex()
        })
    }

    /// 一张 tile 的完整引用（纹理 + 源矩形）。
    /// 主图集里的变体返回主图集；溢出变体自动切到溢出图集 —— 调用方无感。
    #[derive(Clone, Copy)]
    pub struct TileRef {
        pub tex: &'static Texture2D,
        pub rect: Rect,
    }

    /// 全变体安全取法：`let t = hd::tile_ref(kind, v); draw_texture_ex(t.tex, .., source: Some(t.rect))`
    pub fn tile_ref(kind: Kind, variant: u8) -> TileRef {
        let v = variant % kind.variants();
        if v < kind.atlas_variants() {
            TileRef {
                tex: tile_atlas(),
                rect: slot_rect(kind.slot_base() + v),
            }
        } else {
            let slot = OVERFLOW
                .iter()
                .position(|(k, ov)| *k == kind && *ov == v)
                .unwrap_or(0) as u8;
            TileRef {
                tex: tile_atlas_extra(),
                rect: slot_rect(slot),
            }
        }
    }

    // ---------------------------------------------------------------- 精灵小工具

    /// 给不透明区域加 1px 外描边（只写透明像素，不破坏本体）
    fn outline_alpha(c: &mut Canvas, col: Color) {
        let (w, h) = (c.w, c.h);
        let mut mask = vec![false; (w * h) as usize];
        for y in 0..h {
            for x in 0..w {
                if c.img.get_pixel(x as u32, y as u32).a > 0.55 {
                    mask[(y * w + x) as usize] = true;
                }
            }
        }
        for y in 0..h {
            for x in 0..w {
                if mask[(y * w + x) as usize] {
                    continue;
                }
                let mut near = false;
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let (xx, yy) = (x + dx, y + dy);
                        if xx >= 0 && yy >= 0 && xx < w && yy < h && mask[(yy * w + xx) as usize] {
                            near = true;
                        }
                    }
                }
                if near {
                    c.px(x, y, col);
                }
            }
        }
    }

    /// 底部内阴影：不透明像素下方是空的就压暗，让轮廓有重量（不做整体缩放）
    fn inner_bottom(c: &mut Canvas, k: f32) {
        let (w, h) = (c.w, c.h);
        let mut edits: Vec<(i32, i32, Color)> = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let p = c.img.get_pixel(x as u32, y as u32);
                if p.a <= 0.55 {
                    continue;
                }
                let below = if y + 1 < h {
                    c.img.get_pixel(x as u32, (y + 1) as u32).a
                } else {
                    0.0
                };
                if below <= 0.55 {
                    edits.push((x, y, shade(p, k)));
                }
            }
        }
        for (x, y, col) in edits {
            c.px(x, y, col);
        }
    }

    /// 只在透明像素上画半透明辉光（避免糊掉本体）
    fn glow_empty(c: &mut Canvas, cx: i32, cy: i32, rx: i32, ry: i32, col: Color) {
        if rx <= 0 || ry <= 0 {
            return;
        }
        for y in -ry..=ry {
            for x in -rx..=rx {
                let d = (x as f32 / rx as f32).powi(2) + (y as f32 / ry as f32).powi(2);
                if d > 1.0 {
                    continue;
                }
                let (px_, py_) = (cx + x, cy + y);
                if px_ < 0 || py_ < 0 || px_ >= c.w || py_ >= c.h {
                    continue;
                }
                if c.img.get_pixel(px_ as u32, py_ as u32).a < 0.1 {
                    c.px(px_, py_, col);
                }
            }
        }
    }

    // ---------------------------------------------------------------- 角色精灵

    /// 玩家高清精灵（64×88，dir 0下 1上 2左 3右）
    pub fn player_sprite(dir: u8, frame: u8) -> Canvas {
        player_sprite_look(dir, frame, &CharLook::default())
    }

    /// 玩家高清精灵 + 外观参数。比 32 版多：1px 外描边、服饰分色（衣/裤/靴/披风/腰带）、
    /// 布料竖褶、护肩包边、靴带、发丝分层、眼部高光。
    /// **不含武器**：佩剑已交给 hd::weapon 层（握把枢轴对到右手），避免叠影。
    pub fn player_sprite_look(dir: u8, frame: u8, look: &CharLook) -> Canvas {
        let mut c = Canvas::new(PLAYER_W, PLAYER_H);
        let f1 = frame == 1;
        let bob = if f1 { 2 } else { 0 };
        let leg_l = if f1 { 3 } else { 0 };
        let leg_r = if f1 { 0 } else { 3 };
        let cloth_dk = shade(look.outfit, 0.62);
        let cloth_mid = look.outfit;
        let cloth_lt = lighten(look.outfit, 0.20);
        let pants = Color::new(0.24, 0.21, 0.28, 1.0);
        let pants_dk = shade(pants, 0.72);
        let boot = Color::new(0.32, 0.22, 0.16, 1.0);
        let boot_dk = shade(boot, 0.68);
        let skin_dk = shade(look.skin, 0.86);
        let hair_lt = lighten(look.hair_color, 0.30);

        // 接地影（两层硬椭圆）
        ellipse(&mut c, 32, 83, 17, 4, Color::new(0.0, 0.0, 0.0, 0.16));
        ellipse(&mut c, 32, 82, 12, 3, Color::new(0.0, 0.0, 0.0, 0.22));

        // 披风（在身体后面，两侧各露出 3px，底摆锯齿）
        let cape_l = 14;
        let cape_r = 50;
        c.rect(cape_l, 30 + bob, cape_r - cape_l, 40, shade(cloth_dk, 0.88));
        c.rect(cape_l + 1, 30 + bob, 2, 40, cloth_dk);
        c.rect(cape_r - 3, 30 + bob, 2, 40, cloth_dk);
        for i in 0..6 {
            let x = cape_l + i * 5;
            c.rect(x, 70 + bob, 3, 2 + (i % 2), shade(cloth_dk, 0.90));
        }

        // 腿（裤 + 靴 + 靴带），frame1 腿交替
        for (lx, lift) in [(22, leg_l), (37, leg_r)] {
            c.rect(lx, 58 + lift, 6, 18 - lift, pants);
            c.rect(lx, 58 + lift, 1, 18 - lift, pants_dk);
            c.rect(lx + 5, 58 + lift, 1, 18 - lift, pants_dk);
            c.rect(lx - 1, 74 + lift, 8, 10 - (10 - 8).min(lift), boot);
            c.rect(lx - 1, 74 + lift, 8, 2, shade(boot, 1.25));
            c.rect(lx - 1, 80 + lift, 8, 2, boot_dk);
            c.rect(lx + 1, 77 + lift, 4, 1, boot_dk); // 靴带
        }

        // 躯干（衣色 + 左右压暗 + 竖褶 + 肩部提亮）
        let (bx, bw) = match look.body {
            0 => (24, 16),
            2 => (17, 30),
            _ => (20, 24),
        };
        let by = 28 + bob;
        let bh = 32;
        c.rect(bx, by, bw, bh, cloth_mid);
        c.rect(bx, by, 2, bh, cloth_dk);
        c.rect(bx + bw - 2, by, 2, bh, cloth_dk);
        c.rect(bx + 2, by, bw - 4, 2, cloth_lt);
        let mut fold = bx + 5;
        while fold < bx + bw - 3 {
            c.rect(fold, by + 3, 1, bh - 6, shade(cloth_mid, 0.84));
            fold += 6;
        }
        // 腰带 + 带扣 + 宝石
        c.rect(bx, by + 20, bw, 5, Color::new(0.30, 0.22, 0.15, 1.0));
        c.rect(bx, by + 20, bw, 1, Color::new(0.52, 0.38, 0.22, 1.0));
        c.rect(30, by + 20, 5, 5, GOLD);
        c.rect(31, by + 21, 3, 3, Color::new(1.0, 0.92, 0.52, 1.0));
        c.px(32, by + 22, WHITE);
        // 护肩（包边 + 铆钉）
        c.rect(bx - 3, by + 1, 5, 7, cloth_dk);
        c.rect(bx + bw - 2, by + 1, 5, 7, cloth_dk);
        c.rect(bx - 3, by + 1, 5, 1, cloth_lt);
        c.rect(bx + bw - 2, by + 1, 5, 1, cloth_lt);
        c.px(bx - 1, by + 5, GOLD);
        c.px(bx + bw, by + 5, GOLD);
        // 手
        c.rect(bx - 3, by + 13, 5, 6, look.skin);
        c.rect(bx - 3, by + 18, 5, 1, skin_dk);
        c.rect(bx + bw - 2, by + 13, 5, 6, look.skin);
        c.rect(bx + bw - 2, by + 18, 5, 1, skin_dk);

        // 颈 + 头（16×20，带左颊阴影与下巴暗部）
        let hy = 6 + bob;
        c.rect(29, hy + 18, 6, 3, skin_dk);
        c.rect(24, hy, 16, 20, look.skin);
        c.rect(24, hy, 2, 20, skin_dk);
        c.rect(24, hy + 17, 16, 3, shade(look.skin, 0.80));
        c.rect(26, hy + 2, 12, 1, lighten(look.skin, 0.14));

        // 发型（四款，都带 1px 发丝）
        match look.hair {
            1 => {
                c.rect(23, hy - 4, 18, 7, look.hair_color);
                c.rect(22, hy - 2, 2, 18, look.hair_color);
                c.rect(40, hy - 2, 2, 18, look.hair_color);
                c.rect(23, hy - 4, 18, 1, hair_lt);
                for i in 0..3 {
                    c.rect(26 + i * 5, hy - 2, 1, 10, hair_lt);
                }
            }
            2 => {
                c.rect(24, hy - 4, 16, 6, look.hair_color);
                c.rect(40, hy - 3, 3, 22, look.hair_color);
                c.rect(43, hy + 13, 3, 5, look.hair_color);
                c.rect(40, hy - 3, 1, 22, hair_lt);
                c.rect(25, hy - 4, 14, 1, hair_lt);
            }
            3 => {
                c.rect(24, hy - 3, 16, 3, look.hair_color);
                c.rect(26, hy - 2, 12, 1, lighten(look.hair_color, 0.10));
                for i in 0..4 {
                    c.rect(26 + i * 4, hy - 3, 1, 2, hair_lt);
                }
            }
            _ => {
                c.rect(24, hy - 4, 16, 6, look.hair_color);
                c.rect(25, hy + 2, 14, 2, look.hair_color);
                c.rect(24, hy - 4, 4, 1, hair_lt);
                for i in 0..4 {
                    c.rect(27 + i * 3, hy - 3, 1, 3, hair_lt);
                }
            }
        }
        // 额带（织物 + 结）
        c.rect(24, hy + 7, 16, 2, GOLD);
        c.px(40, hy + 8, Color::new(1.0, 0.94, 0.56, 1.0));

        // 五官：按朝向
        match dir {
            0 => {
                c.rect(27, hy + 10, 3, 3, INK);
                c.rect(34, hy + 10, 3, 3, INK);
                c.px(27, hy + 10, WHITE);
                c.px(34, hy + 10, WHITE);
                c.rect(29, hy + 15, 6, 1, shade(look.skin, 0.72));
                c.px(30, hy + 14, shade(look.skin, 0.80));
            }
            1 => {}
            2 => {
                c.rect(25, hy + 10, 3, 3, INK);
                c.px(25, hy + 10, WHITE);
                c.rect(28, hy + 15, 5, 1, shade(look.skin, 0.74));
                c.rect(22, hy + 8, 2, 4, look.skin);
            }
            _ => {
                c.rect(36, hy + 10, 3, 3, INK);
                c.px(36, hy + 10, WHITE);
                c.rect(33, hy + 15, 5, 1, shade(look.skin, 0.74));
                c.rect(40, hy + 8, 2, 4, look.skin);
            }
        }

        // 注：内嵌佩剑已移除（旧版在同一位置画过一把剑）。
        // 现在武器统一由 hd::weapon(kind, frame) 单独一层绘制，
        // 把它的握把枢轴 (32,52) 对到右手握持点即可，避免"HD 剑 + 内嵌剑"叠影。
        // 手本身（左右各一只）在上面已经画好，这里不再重复。
        outline_alpha(&mut c, DEEP);
        inner_bottom(&mut c, 0.84);
        c
    }

    // ---------------------------------------------------------------- 怪物精灵

    /// 各怪物在 HD 下建议的画布边长（旧版 32/36/40，这里翻倍并留出细节余量）
    pub fn monster_size(kind: u8) -> i32 {
        match kind {
            1 => 72,  // 狼（长条侧视）
            3 => 80,  // 石傀儡
            4 => 72,  // 骷髅法师（带法杖）
            6 => 96,  // BOSS
            _ => 64,
        }
    }

    /// 怪物高清精灵。kind: 0 史莱姆 1 狼 2 蝙蝠 3 石傀儡 4 骷髅法师 5 爆裂虫 6 BOSS
    /// 与旧 `monster_sprite` 同参同义（kind_color/kind/frame/size），size 建议用 `monster_size(kind)`。
    pub fn monster_sprite(kind_color: Color, kind: u8, frame: u8, size: i32) -> Canvas {
        let mut c = match kind {
            1 => m_wolf(kind_color, frame, size),
            2 => m_bat(kind_color, frame, size),
            3 => m_golem(kind_color, frame, size),
            4 => m_shaman(kind_color, frame, size),
            5 => m_bomber(kind_color, frame, size),
            6 => m_boss(kind_color, frame, size),
            _ => m_slime(kind_color, frame, size),
        };
        outline_alpha(&mut c, DEEP);
        inner_bottom(&mut c, 0.80);
        c
    }

    /// 史莱姆：四档受光分层 + 边缘折射亮弧 + 内部气泡 + 滴落水珠
    fn m_slime(col: Color, frame: u8, s: i32) -> Canvas {
        let mut c = Canvas::new(s, s);
        let f1 = frame == 1;
        let squash = if f1 { 3 } else { 0 };
        let w = s - s / 5 + squash;
        let x = (s - w) / 2;
        let h = (w as f32 * 0.92) as i32;
        let bottom = s - 4;
        let top = bottom - h;
        // 接地影
        ellipse(&mut c, s / 2, s - 2, w / 2 - 1, 3, Color::new(0.0, 0.0, 0.0, 0.22));
        // 三档受光：暗边 → 本色 → 上亮部
        dome_round(&mut c, x, top, w, h, shade(col, 0.64));
        dome_round(&mut c, x + 1, top + 1, w - 2, h - 1, col);
        dome_round(&mut c, x + 4, top + 4, w - 8, (h as f32 * 0.60) as i32, mixc(col, WHITE, 0.18));
        // 底部沉降 + 接触暗线
        ellipse(&mut c, s / 2, bottom - (h as f32 * 0.10) as i32, (w / 2 - 2).max(2), ((h as f32 * 0.12) as i32).max(2), shade(col, 0.52));
        c.rect(x + w / 5, bottom - 2, w - 2 * (w / 5), 2, shade(col, 0.42));
        // 镜面高光（左偏上，两层椭圆，不是同心的色带）
        let hx = x + (w as f32 * 0.30) as i32;
        let hy = top + (h as f32 * 0.22) as i32;
        ellipse(&mut c, hx, hy, ((w as f32 * 0.14) as i32).max(2), ((h as f32 * 0.11) as i32).max(2), mixc(col, WHITE, 0.44));
        ellipse(&mut c, hx - 1, hy - 1, ((w as f32 * 0.06) as i32).max(1), ((h as f32 * 0.05) as i32).max(1), WHITE);
        // 右上边缘反光弧
        for i in 0..(w / 3).max(2) {
            let t = i as f32 / (w / 3).max(2) as f32;
            let yy = top + (3.0 + 10.0 * t * t) as i32;
            c.px(x + w - 2 - i, yy, mixc(col, WHITE, 0.32));
        }
        // 内部气泡（外圈 + 芯 + 高光）
        let bubbles = [
            (x + w / 3, bottom - h / 2, 3),
            (x + w / 5 + 1, bottom - h / 4, 2),
            (x + w * 3 / 5, bottom - (h as f32 * 0.66) as i32, 2),
        ];
        for (bx, by, r) in bubbles {
            ellipse(&mut c, bx, by, r + 1, r + 1, shade(col, 0.84));
            ellipse(&mut c, bx, by, r, r, mixc(col, WHITE, 0.36));
            c.px(bx - 1, by - 1, WHITE);
        }
        // 眼睛（大眼：白 7×8 + 瞳 5×6 + 双高光），帧 1 眯眼
        let eye_y = top + (h as f32 * 0.46) as i32;
        let eye_dx = (w as f32 * 0.20) as i32;
        for sgn in [-1i32, 1] {
            let ex = s / 2 + sgn * eye_dx;
            if f1 {
                c.rect(ex - 4, eye_y, 8, 2, INK);
                c.px(ex - 4, eye_y - 1, mixc(col, WHITE, 0.34));
            } else {
                c.rect(ex - 3, eye_y - 4, 7, 8, WHITE);
                c.rect(ex - 2, eye_y - 3, 5, 6, INK);
                c.rect(ex - 1, eye_y - 1, 3, 3, Color::new(0.18, 0.26, 0.24, 1.0));
                c.px(ex - 2, eye_y - 3, WHITE);
                c.px(ex + 1, eye_y + 1, mixc(WHITE, INK, 0.45));
            }
        }
        // 嘴（下弯小弧 + 嘴角）
        let my = eye_y + 9;
        c.rect(s / 2 - 3, my, 7, 1, shade(col, 0.40));
        c.px(s / 2 - 4, my - 1, shade(col, 0.46));
        c.px(s / 2 + 4, my - 1, shade(col, 0.46));
        // 顶部滴落水珠
        let dx = x + w / 2 + (if f1 { 4 } else { -3 });
        ellipse(&mut c, dx, top - 2, 2, 2, mixc(col, WHITE, 0.50));
        c.px(dx, top - 3, WHITE);
        c
    }

    /// 疾风狼：侧视四腿（粗腿落地）+ 拱背 + 低垂头 + 竖耳 + 背脊毛刺 + 摆尾
    fn m_wolf(col: Color, frame: u8, s: i32) -> Canvas {
        let mut c = Canvas::new(s, s);
        let f1 = frame == 1;
        let dark = shade(col, 0.58);
        let mid = mixc(col, Color::new(0.30, 0.28, 0.34, 1.0), 0.22);
        let light = lighten(col, 0.26);
        let f = s as f32;
        let ground = s - 5;
        ellipse(&mut c, s / 2 + 2, ground + 2, (f * 0.30) as i32, 3, Color::new(0.0, 0.0, 0.0, 0.22));
        let cx = (f * 0.44) as i32;
        let cy = (f * 0.50) as i32;
        let rx = (f * 0.26) as i32;
        let ry = (f * 0.15) as i32;
        // 腿：4 条粗腿，落地，frame1 前后交替
        let leg_y0 = cy + ry - 4;
        let legs = [
            (cx - rx + 4, if f1 { 3 } else { 0 }),
            (cx + rx - 10, if f1 { 3 } else { 0 }),
            (cx + rx - 15, if f1 { 0 } else { 3 }),
            (cx - rx - 1, if f1 { 0 } else { 3 }),
        ];
        for (lx, lift) in legs {
            let lh = (ground - leg_y0 - lift).max(4);
            c.rect(lx, leg_y0, 5, lh, mid);
            c.rect(lx, leg_y0, 1, lh, dark);
            c.rect(lx + 4, leg_y0, 1, lh, shade(col, 0.76));
            c.rect(lx - 1, ground - lift - 2, 8, 3, dark);
            c.rect(lx - 1, ground - lift - 2, 8, 1, lighten(col, 0.10));
        }
        // 身体（拱背，四层：暗底/本色/背脊受光/腹侧）
        ellipse(&mut c, cx, cy, rx + 1, ry + 2, dark);
        ellipse(&mut c, cx, cy, rx, ry + 1, mid);
        ellipse(&mut c, cx - 2, cy - 3, rx - 6, ry - 2, col);
        ellipse(&mut c, cx - 4, cy - 4, rx - 12, ry - 4, light);
        ellipse(&mut c, cx + rx - 8, cy + 2, 7, 8, mixc(col, WHITE, 0.10));
        // 背脊毛刺
        for i in 0..9 {
            let sx = cx - rx + 4 + i * ((rx * 2 - 8) / 9).max(1);
            let sy = cy - ry - 1 - (i % 3);
            c.px(sx, sy, light);
            c.px(sx + 1, sy - 1, light);
            c.px(sx + 1, sy, col);
            c.px(sx + 2, sy, dark);
        }
        // 尾巴（上翘 + 摆动 + 尾尖亮）
        let tx = cx - rx + 1;
        let ty = cy - ry + 2;
        let sway = if f1 { 5 } else { 2 };
        for i in 0..9 {
            let oy = i / 3;
            c.rect(tx - i, ty - sway + i / 2 + oy, 2, 3, if i > 6 { light } else { mid });
            c.px(tx - i, ty - sway + i / 2 + oy, col);
        }
        c.rect(tx - 9, ty - sway + 5, 3, 3, light);
        // 头（低垂 + 长吻 + 下颌）
        let hx = cx + rx - 8;
        let hy = cy - ry + 2;
        ellipse(&mut c, hx + 4, hy + 4, 9, 8, mid);
        ellipse(&mut c, hx + 4, hy + 3, 7, 6, col);
        c.rect(hx + 10, hy + 5, 9, 5, col);
        c.rect(hx + 10, hy + 5, 9, 1, light);
        c.rect(hx + 10, hy + 9, 9, 1, dark);
        c.rect(hx + 17, hy + 6, 2, 2, INK);
        // 耳（竖立三角 + 内耳暗）
        for (ox, hh) in [(1i32, 5i32), (6, 6)] {
            c.rect(hx + ox, hy - hh + 3, 3, hh, mid);
            c.px(hx + ox, hy - hh + 3, light);
            c.rect(hx + ox + 1, hy - hh + 5, 1, 3, dark);
        }
        // 眼（琥珀 + 高光 + 眉位压暗）
        let eye = Color::new(0.98, 0.74, 0.26, 1.0);
        c.rect(hx + 5, hy + 3, 3, 2, INK);
        c.px(hx + 5, hy + 3, eye);
        c.px(hx + 6, hy + 3, WHITE);
        c.rect(hx + 4, hy + 1, 4, 1, dark);
        // 獠牙
        c.px(hx + 13, hy + 9, WHITE);
        c.px(hx + 16, hy + 9, WHITE);
        c
    }

    /// 夜蝠：拱形翼膜 + 三根翼骨 + 膜面渐变 + 獠牙 + 飞行残影
    fn m_bat(col: Color, frame: u8, s: i32) -> Canvas {
        let mut c = Canvas::new(s, s);
        let f1 = frame == 1;
        let dark = shade(col, 0.58);
        let mid = mixc(col, Color::new(0.24, 0.18, 0.34, 1.0), 0.30);
        let light = lighten(col, 0.18);
        let cx = s / 2;
        let cy = s / 2 + 4;
        let spread = if f1 { (s as f32 * 0.42) as i32 } else { (s as f32 * 0.46) as i32 };
        let drop = if f1 { 4 } else { 0 };
        // 翼膜：左右各一条拱形（外缘低、中间高）
        for sgn in [-1i32, 1] {
            for i in 0..spread {
                let t = i as f32 / spread as f32;
                let arch = (t * std::f32::consts::PI).sin();
                let top = cy - (arch * 14.0) as i32 + drop;
                let h = (arch * 18.0) as i32 + 2;
                let x = cx + sgn * i;
                c.rect(x, top, 1, h, if i % 5 == 0 { mid } else { dark });
                c.px(x, top, mid); // 膜缘
                if i % 3 == 0 {
                    c.px(x, top + h - 1, shade(dark, 0.8)); // 膜缘齿
                }
            }
        }
        // 三根翼骨（从肩到翼缘）
        for k in 0..3 {
            let frac = 0.42 + k as f32 * 0.26;
            for sgn in [-1i32, 1] {
                let ex = cx + sgn * (spread as f32 * frac) as i32;
                let ey = cy - (spread as f32 * frac * 0.62) as i32 + drop;
                line_px(&mut c, cx + sgn * 2, cy - 3, ex, ey, lighten(col, 0.34));
            }
        }
        // 身体（毛绒三层）
        ellipse(&mut c, cx, cy, 8, 10, dark);
        ellipse(&mut c, cx, cy, 7, 9, col);
        ellipse(&mut c, cx - 1, cy - 2, 4, 5, light);
        for i in 0..6 {
            c.px(cx - 5 + i * 2, cy + 8, dark);
        }
        // 耳（尖）+ 内耳
        for sgn in [-1i32, 1] {
            c.rect(cx + sgn * 4 - if sgn < 0 { 2 } else { 0 }, cy - 12, 2, 5, col);
            c.px(cx + sgn * 4 - if sgn < 0 { 1 } else { 0 }, cy - 13, light);
        }
        // 眼（发红光，帧 1 更亮）
        let glow = if f1 { WHITE } else { Color::new(0.92, 0.72, 0.90, 1.0) };
        let eye = Color::new(0.94, 0.30, 0.34, 1.0);
        glow_empty(&mut c, cx - 3, cy - 2, 4, 3, Color::new(0.94, 0.30, 0.34, 0.16));
        glow_empty(&mut c, cx + 3, cy - 2, 4, 3, Color::new(0.94, 0.30, 0.34, 0.16));
        c.rect(cx - 4, cy - 2, 3, 2, eye);
        c.rect(cx + 2, cy - 2, 3, 2, eye);
        c.px(cx - 4, cy - 2, glow);
        c.px(cx + 2, cy - 2, glow);
        // 獠牙 + 尾
        c.px(cx - 2, cy + 6, WHITE);
        c.px(cx + 2, cy + 6, WHITE);
        c.rect(cx - 1, cy + 10, 2, 3, dark);
        c
    }

    /// 岩石傀儡：石板分层 + 熔核眼 + 裂纹 + 苔藓 + 浮空碎石
    fn m_golem(col: Color, frame: u8, s: i32) -> Canvas {
        let mut c = Canvas::new(s, s);
        let f1 = frame == 1;
        let dark = shade(col, 0.62);
        let light = lighten(col, 0.20);
        let crackc = shade(col, 0.44);
        let core = Color::new(0.98, 0.62, 0.24, 1.0);
        let cx = s / 2;
        ellipse(&mut c, cx, s - 3, (s as f32 * 0.30) as i32, 3, Color::new(0.0, 0.0, 0.0, 0.26));
        let bob = if f1 { 1 } else { 0 };
        // 腿（粗石柱 + 脚趾）
        let leg_top = s / 2 + (s as f32 * 0.16) as i32;
        for sgn in [-1i32, 1] {
            let lx = cx + sgn * 8 - 5;
            c.rect(lx, leg_top, 10, s - 6 - leg_top, col);
            c.rect(lx, leg_top, 10, 2, light);
            c.rect(lx, leg_top, 2, s - 6 - leg_top, dark);
            c.rect(lx - 1, s - 8, 12, 4, shade(col, 0.86));
            c.rect(lx - 1, s - 8, 12, 1, shade(col, 0.94));
            for k in 0..3 {
                c.px(lx + 1 + k * 4, s - 5, crackc);
            }
        }
        // 躯干（石块拼接：3 条横缝 + 左右竖缝）
        let tx = cx - (s as f32 * 0.24) as i32;
        let tw = (s as f32 * 0.48) as i32;
        let ty = (s as f32 * 0.24) as i32 - bob;
        let th = (s as f32 * 0.40) as i32;
        c.rect(tx, ty, tw, th, col);
        c.rect(tx, ty, tw, 2, light);
        c.rect(tx, ty, 2, th, dark);
        c.rect(tx + tw - 2, ty, 2, th, dark);
        for k in 1..4 {
            let y = ty + th * k / 4;
            c.rect(tx + 1, y, tw - 2, 1, crackc);
            c.rect(tx + 1, y + 1, tw - 2, 1, lighten(col, 0.10));
        }
        for k in 1..4 {
            let x = tx + tw * k / 4;
            c.rect(x, ty + 1, 1, th - 2, shade(col, 0.52));
        }
        // 裂纹 + 熔核从裂缝渗出
        crack(&mut c, cx - 6, ty + 6, 1, 1, 7, crackc);
        crack(&mut c, cx + 4, ty + 10, -1, 1, 6, crackc);
        c.rect(cx - 2, ty + th / 2 - 2, 5, 3, core);
        c.px(cx - 1, ty + th / 2 - 1, WHITE);
        // 手臂 + 拳头（frame1 抬右手）
        let raise = if f1 { 4 } else { 0 };
        for (sgn, lift) in [(-1i32, raise), (1, 0)] {
            let ax = cx + sgn * ((s as f32 * 0.30) as i32) - 5;
            let ay = ty + 4 - lift;
            c.rect(ax, ay, 10, th - 4, col);
            c.rect(ax, ay, 10, 2, light);
            c.rect(ax, ay, 2, th - 4, dark);
            c.rect(ax - 1, ay + th - 6, 12, 8, shade(col, 0.92));
            c.rect(ax - 1, ay + th - 6, 12, 1, light);
            c.rect(ax - 1, ay + th - 2, 12, 1, crackc);
        }
        // 头（小方块 + 熔核眼 + 石牙）
        let hw = (s as f32 * 0.26) as i32;
        let hx = cx - hw / 2;
        let hy = ty - (s as f32 * 0.16) as i32 - bob;
        c.rect(hx, hy, hw, (s as f32 * 0.15) as i32, col);
        c.rect(hx, hy, hw, 2, light);
        c.rect(hx, hy, 2, (s as f32 * 0.15) as i32, dark);
        let ey = hy + (s as f32 * 0.06) as i32;
        glow_empty(&mut c, hx + hw / 3, ey, 5, 4, Color::new(1.0, 0.62, 0.20, 0.22));
        glow_empty(&mut c, hx + hw * 2 / 3, ey, 5, 4, Color::new(1.0, 0.62, 0.20, 0.22));
        c.rect(hx + 2, hy + 2, hw - 4, 1, shade(col, 0.44)); // 眉脊（压出凶相）
        c.rect(hx + hw / 3 - 2, ey - 1, 5, 5, INK);
        c.rect(hx + hw * 2 / 3 - 2, ey - 1, 5, 5, INK);
        c.rect(hx + hw / 3 - 1, ey, 3, 3, core);
        c.rect(hx + hw * 2 / 3 - 1, ey, 3, 3, core);
        c.px(hx + hw / 3 - 1, ey, WHITE);
        c.px(hx + hw * 2 / 3 - 1, ey, WHITE);
        // 石牙
        for k in 0..4 {
            c.px(hx + 2 + k * 3, hy + (s as f32 * 0.14) as i32, WHITE);
        }
        // 身上的苔藓
        for i in 0..4 {
            let mx = tx + 3 + (rnd01(i, 5, 7) * (tw - 6) as f32) as i32;
            let my = ty + 3 + (rnd01(i, 9, 11) * (th - 6) as f32) as i32;
            c.rect(mx, my, 3, 2, LEAF_A);
            c.px(mx + 1, my, LEAF_B);
        }
        // 浮空碎石
        for (i, (ox, oy, r)) in [(-16, -6, 3), (17, -2, 2), (14, 8, 2)].iter().enumerate() {
            let px_ = cx + ox + if f1 && i == 0 { 1 } else { 0 };
            let py_ = ty + th / 2 + oy;
            ellipse(&mut c, px_, py_, *r + 1, *r, shade(col, 0.80));
            ellipse(&mut c, px_ - 1, py_ - 1, *r, *r - 1, col);
        }
        c
    }

    /// 骷髅法师：宽袍梯形 + 尖兜帽 + 大骷髅脸（眼窝鬼火）+ 胸前符文 + 骨手 + 法杖宝珠辉光
    fn m_shaman(col: Color, frame: u8, s: i32) -> Canvas {
        let mut c = Canvas::new(s, s);
        let f1 = frame == 1;
        let f = s as f32;
        let sway = if f1 { 1 } else { -1 };
        let cx = s / 2;
        let robe = mixc(col, CLOAK, 0.46);
        let robe_dk = shade(robe, 0.62);
        let robe_lt = lighten(robe, 0.20);
        let bone = Color::new(0.94, 0.92, 0.84, 1.0);
        let bone_dk = shade(bone, 0.74);
        let cyan = Color::new(0.44, 0.92, 1.0, 1.0);
        ellipse(&mut c, cx, s - 2, (f * 0.24) as i32, 3, Color::new(0.0, 0.0, 0.0, 0.22));
        let top = (f * 0.34) as i32;
        let bot = s - 5;
        // 袍身：上窄下宽的梯形，逐行画 + 左右压暗 + 左缘受光
        for y in top..bot {
            let t = (y - top) as f32 / (bot - top).max(1) as f32;
            let w = 18 + (t * 14.0) as i32;
            let x0 = cx - w / 2 + (sway as f32 * t) as i32;
            c.rect(x0, y, w, 1, robe);
            c.px(x0, y, robe_dk);
            c.px(x0 + w - 1, y, robe_dk);
            c.px(x0 + 1, y, mixc(robe, WHITE, 0.10));
        }
        // 竖褶 4 条
        for k in 1..5 {
            let x = cx - 7 + k * 4;
            c.rect(x, top + 3, 1, bot - top - 4, robe_dk);
        }
        // 肩线 + 下摆金边 + 破布
        c.rect(cx - 10, top, 20, 2, robe_lt);
        c.rect(cx - 15 + sway, bot - 3, 30, 1, GOLD);
        for k in 0..7 {
            let x = cx - 14 + k * 4 + sway;
            c.rect(x, bot - 2, 2 + (k % 2), 2 + (k % 3), robe_dk);
        }
        // 胸前符文（鬼火点）
        for k in 0..3 {
            c.px(cx - 4 + k * 4, top + 9, cyan);
        }
        // 尖兜帽（宽 cowl 逐行收顶 + 帽内阴影 + 亮边）
        let hy = top - (f * 0.20) as i32;
        for k in 0..12 {
            let w = 6 + k;
            let x0 = cx - w / 2 + sway;
            c.rect(x0, hy + k, w, 1, if k < 2 { robe_lt } else { robe });
            c.px(x0, hy + k, robe_dk);
        }
        c.rect(cx - 10 + sway, hy + 11, 20, 3, shade(robe, 0.40));
        c.rect(cx - 10 + sway, hy + 11, 20, 1, robe_lt);
        // 骷髅脸：颅顶半圆 + 颞部 + 下颌
        let fy = hy + 4;
        ellipse(&mut c, cx + sway, fy + 5, 7, 6, bone);
        c.rect(cx - 6 + sway, fy + 5, 13, 7, bone);
        c.rect(cx - 5 + sway, fy + 12, 11, 2, bone_dk);
        c.rect(cx - 5 + sway, fy + 2, 11, 1, WHITE);
        // 眼窝 + 鬼火（帧 1 更亮）
        c.rect(cx - 5 + sway, fy + 4, 4, 4, DEEP);
        c.rect(cx + 2 + sway, fy + 4, 4, 4, DEEP);
        let gl = if f1 {
            cyan
        } else {
            mixc(cyan, robe, 0.30)
        };
        c.px(cx - 5 + sway, fy + 4, gl);
        c.px(cx - 4 + sway, fy + 5, gl);
        c.px(cx + 2 + sway, fy + 4, gl);
        c.px(cx + 3 + sway, fy + 5, gl);
        // 鼻洞 + 牙缝
        c.px(cx + sway, fy + 8, DEEP);
        for k in 0..5 {
            c.px(cx - 4 + sway + k * 2, fy + 11, bone_dk);
        }
        // 骨手（握杖）+ 法杖 + 宝珠
        let sx = cx + 15 + sway;
        let st = hy - 3;
        c.rect(sx, st + 4, 2, bot - st - 6, Color::new(0.40, 0.28, 0.16, 1.0));
        c.rect(sx, st + 4, 1, bot - st - 6, Color::new(0.58, 0.44, 0.26, 1.0));
        for k in 0..4 {
            c.rect(sx - 1, st + 9 + k * 6, 4, 1, shade(robe, 0.92));
        }
        c.rect(sx - 2, top + 7, 5, 4, bone);
        c.rect(sx - 2, top + 7, 5, 1, WHITE);
        c.px(sx + 2, top + 10, bone_dk);
        // 宝珠：三层辉光 + 硬芯 + 高光
        let ox = sx + 1;
        let oy = st + 1;
        let r = if f1 { 4 } else { 3 };
        glow_empty(&mut c, ox, oy, r + 6, r + 6, Color::new(0.44, 0.92, 1.0, 0.13));
        glow_empty(&mut c, ox, oy, r + 4, r + 4, Color::new(0.52, 0.94, 1.0, 0.24));
        ellipse(&mut c, ox, oy, r + 2, r + 2, mixc(cyan, robe, 0.55));
        ellipse(&mut c, ox, oy, r + 1, r + 1, mixc(cyan, WHITE, 0.20));
        ellipse(&mut c, ox, oy, r, r, cyan);
        c.px(ox, oy, WHITE);
        c.px(ox - 1, oy - 1, mixc(cyan, WHITE, 0.70));
        c
    }

    /// 爆裂虫：鼓胀红球 + 引信火花 + 发光裂缝 + 装甲片
    fn m_bomber(col: Color, frame: u8, s: i32) -> Canvas {
        let mut c = Canvas::new(s, s);
        let f1 = frame == 1;
        let dark = shade(col, 0.60);
        let light = lighten(col, 0.26);
        let spark = Color::new(1.0, 0.86, 0.34, 1.0);
        let cx = s / 2;
        let cy = s / 2 + 4;
        let r = (s as f32 * 0.30) as i32 + if f1 { 2 } else { 0 };
        ellipse(&mut c, cx, s - 3, (s as f32 * 0.24) as i32, 3, Color::new(0.0, 0.0, 0.0, 0.22));
        // 球体四层
        ellipse(&mut c, cx, cy, r + 1, r + 1, dark);
        ellipse(&mut c, cx, cy, r, r, col);
        ellipse(&mut c, cx - 1, cy - 2, r - 3, r - 3, mixc(col, WHITE, 0.16));
        ellipse(&mut c, cx - 2, cy - 4, r - 6, r - 6, mixc(col, WHITE, 0.34));
        // 装甲片：三块弧形暗片 + 高光边
        for i in 0..3 {
            let a = -0.6 + i as f32 * 0.7;
            let ox = cx + (a.cos() * (r as f32 * 0.55)) as i32;
            let oy = cy + (a.sin() * (r as f32 * 0.55)) as i32 + 3;
            c.rect(ox - 3, oy, 7, 4, dark);
            c.rect(ox - 3, oy, 7, 1, light);
            c.px(ox - 2, oy + 3, shade(dark, 0.8));
        }
        // 发光裂缝（熔芯外露）
        let core = Color::new(1.0, 0.52, 0.22, 1.0);
        glow_empty(&mut c, cx, cy + 2, r - 2, r - 2, Color::new(1.0, 0.52, 0.22, 0.10));
        c.rect(cx - 4, cy, 9, 2, core);
        c.rect(cx - 2, cy + 2, 5, 1, core);
        c.px(cx - 1, cy, WHITE);
        // 眼（两只小三角感）
        c.rect(cx - 7, cy - 8, 4, 3, INK);
        c.rect(cx + 3, cy - 8, 4, 3, INK);
        c.px(cx - 6, cy - 7, WHITE);
        c.px(cx + 4, cy - 7, WHITE);
        // 引信 + 火花（帧 1 更亮更大）
        let fy = cy - r - 2;
        c.rect(cx - 1, fy - 3, 2, 4, Color::new(0.30, 0.26, 0.22, 1.0));
        c.px(cx, fy - 3, shade(spark, 0.9));
        let sr = if f1 { 4 } else { 3 };
        glow_empty(&mut c, cx, fy - 5, sr + 3, sr + 3, Color::new(1.0, 0.82, 0.30, 0.20));
        ellipse(&mut c, cx, fy - 5, sr, sr, mixc(spark, col, 0.30));
        ellipse(&mut c, cx, fy - 5, sr - 2, sr - 2, spark);
        c.px(cx, fy - 6, WHITE);
        c
    }

    /// BOSS：双角重装巨躯 + 岩浆裂缝 + 赤目 + 骨甲片
    fn m_boss(col: Color, frame: u8, s: i32) -> Canvas {
        let mut c = Canvas::new(s, s);
        let f1 = frame == 1;
        let dark = shade(col, 0.56);
        let light = lighten(col, 0.18);
        let lava = Color::new(1.0, 0.56, 0.20, 1.0);
        let cx = s / 2;
        let bob = if f1 { 2 } else { 0 };
        ellipse(&mut c, cx, s - 3, (s as f32 * 0.34) as i32, 4, Color::new(0.0, 0.0, 0.0, 0.26));
        // 腿
        let leg_top = s / 2 + (s as f32 * 0.14) as i32;
        for sgn in [-1i32, 1] {
            let lx = cx + sgn * 12 - 7;
            c.rect(lx, leg_top + bob, 14, s - 6 - leg_top - bob, col);
            c.rect(lx, leg_top + bob, 14, 2, light);
            c.rect(lx, leg_top + bob, 3, s - 6 - leg_top - bob, dark);
            c.rect(lx - 2, s - 9, 18, 6, shade(col, 0.84));
            c.rect(lx - 2, s - 9, 18, 1, lighten(col, 0.10));
            for k in 0..4 {
                c.px(lx + 1 + k * 4, s - 6, shade(col, 0.42));
            }
        }
        // 躯干（板甲：横向 3 段 + 边缘高光 + 岩浆缝）
        let tw = (s as f32 * 0.46) as i32;
        let tx = cx - tw / 2;
        let ty = (s as f32 * 0.22) as i32 + bob;
        let th = (s as f32 * 0.34) as i32;
        ellipse(&mut c, cx, ty + th / 2, tw / 2 + 2, th / 2 + 2, dark);
        c.rect(tx, ty, tw, th, col);
        c.rect(tx, ty, tw, 3, light);
        c.rect(tx, ty, 3, th, dark);
        c.rect(tx + tw - 3, ty, 3, th, dark);
        for k in 1..3 {
            let y = ty + th * k / 3;
            c.rect(tx + 2, y, tw - 4, 2, shade(col, 0.44));
            c.rect(tx + 2, y, tw - 4, 1, lava);
        }
        // 岩浆裂纹
        crack(&mut c, cx - 10, ty + 6, 1, 1, 10, lava);
        crack(&mut c, cx + 8, ty + 10, -1, 1, 9, lava);
        c.rect(cx - 3, ty + th / 2 - 3, 7, 5, lava);
        c.rect(cx - 1, ty + th / 2 - 2, 3, 3, WHITE);
        // 手臂 + 拳（比傀儡更大）
        for sgn in [-1i32, 1] {
            let ax = cx + sgn * ((s as f32 * 0.30) as i32) - 7;
            let ay = ty + 5;
            c.rect(ax, ay, 14, th - 6, col);
            c.rect(ax, ay, 14, 2, light);
            c.rect(ax, ay, 3, th - 6, dark);
            c.rect(ax - 2, ay + th - 12, 18, 12, shade(col, 0.90));
            c.rect(ax - 2, ay + th - 12, 18, 2, light);
            c.rect(ax - 2, ay + th - 4, 18, 2, shade(col, 0.46));
            for k in 0..4 {
                c.px(ax + k * 5, ay + th - 6, lava);
            }
        }
        // 头 + 双角 + 赤目
        let hw = (s as f32 * 0.30) as i32;
        let hx = cx - hw / 2;
        let hy = ty - (s as f32 * 0.14) as i32;
        c.rect(hx, hy, hw, (s as f32 * 0.14) as i32, col);
        c.rect(hx, hy, hw, 2, light);
        c.rect(hx, hy, 2, (s as f32 * 0.14) as i32, dark);
        // 角（左右外弯）
        for sgn in [-1i32, 1] {
            let bx = cx + sgn * (hw / 2);
            for k in 0..8 {
                c.rect(bx + sgn * (k / 2), hy + 4 - k, 2, 2, Color::new(0.86, 0.84, 0.78, 1.0));
            }
            c.px(bx + sgn * 4, hy - 4, WHITE);
        }
        let ey = hy + (s as f32 * 0.06) as i32;
        glow_empty(&mut c, hx + hw / 3, ey, 6, 5, Color::new(1.0, 0.30, 0.24, 0.22));
        glow_empty(&mut c, hx + hw * 2 / 3, ey, 6, 5, Color::new(1.0, 0.30, 0.24, 0.22));
        c.rect(hx + hw / 3 - 3, ey - 1, 6, 5, INK);
        c.rect(hx + hw * 2 / 3 - 3, ey - 1, 6, 5, INK);
        c.rect(hx + hw / 3 - 2, ey, 4, 3, Color::new(1.0, 0.62, 0.24, 1.0));
        c.rect(hx + hw * 2 / 3 - 2, ey, 4, 3, Color::new(1.0, 0.62, 0.24, 1.0));
        c.rect(hx + hw / 3 - 1, ey, 2, 2, Color::new(1.0, 0.92, 0.72, 1.0));
        c.rect(hx + hw * 2 / 3 - 1, ey, 2, 2, Color::new(1.0, 0.92, 0.72, 1.0));
        c.px(hx + hw / 3 - 1, ey, WHITE);
        c.px(hx + hw * 2 / 3 - 1, ey, WHITE);
        // 獠牙排
        for k in 0..6 {
            c.px(hx + 3 + k * 3, hy + (s as f32 * 0.13) as i32, WHITE);
        }
        c
    }

    // ════════════════════════════════════════════════════════════════
    // 植被 HD（pixel-ui）：松 / 桦 / 枯，透明底，底边中心枢轴
    //  · 尺寸：松 64×128、桦 64×128、枯 64×112
    //  · 枢轴 = (宽/2, 高)，即绘制时把纹理底边中点对到该格的地面中心
    //  · 变体 ≥2（实际各 3 个），seed 只用来打散噪点，不改变轮廓特征
    // ════════════════════════════════════════════════════════════════

    /// 树宽（三种树同宽，方便按列宽统一绘制）
    pub const TREE_W: i32 = 64;
    /// 松树高
    pub const TREE_PINE_H: i32 = 128;
    /// 白桦高
    pub const TREE_BIRCH_H: i32 = 128;
    /// 枯树高
    pub const TREE_DEAD_H: i32 = 112;

    /// 树种 id → (宽, 高)。kind: 0 松 / 1 桦 / 2 枯
    pub fn tree_size(kind: u8) -> (i32, i32) {
        match kind {
            1 => (TREE_W, TREE_BIRCH_H),
            2 => (TREE_W, TREE_DEAD_H),
            _ => (TREE_W, TREE_PINE_H),
        }
    }

    /// 该树种的变体数量
    pub fn tree_variants(kind: u8) -> u8 {
        match kind {
            1 => 3,
            2 => 3,
            _ => 3,
        }
    }

    /// 统一入口：kind 0 松 / 1 桦 / 2 枯
    pub fn tree_canvas(kind: u8, variant: u8, seed: u32) -> Canvas {
        let v = variant % tree_variants(kind);
        match kind {
            1 => tree_birch(v, seed),
            2 => tree_dead(v, seed),
            _ => tree_pine(v, seed),
        }
    }

    /// 一层针叶：台阶状边缘 + 底缘下扎针尖。tones = [中间, 暗, 亮, 内缘暗]
    fn pine_tier(c: &mut Canvas, cx: i32, y_bot: i32, half_w: i32, rows: i32, tones: [Color; 4]) {
        let [mid, dark, light, rim] = tones;
        for j in 0..rows {
            let t = j as f32 / rows as f32;
            let hw = (half_w as f32 * (1.0 - t * 0.80)).round() as i32;
            let y = y_bot - j;
            let step = (hw / 6).max(1);
            for i in -hw..=hw {
                let edge = ((hw - i.abs()) / step).min(2);
                let yy = y + edge; // 台阶：越靠外越低
                let col = if i < -hw + 3 {
                    light
                } else if i > hw - 4 {
                    dark
                } else if edge >= 2 {
                    rim
                } else if edge == 1 {
                    shade(mid, 0.86)
                } else {
                    mid
                };
                c.px(cx + i, yy, col);
            }
        }
        // 底缘针尖（每 3px 一组，长短交替）
        let mut i = -half_w + 1;
        while i < half_w - 1 {
            let xx = cx + i;
            c.px(xx, y_bot + 1, shade(dark, 0.92));
            if (i + half_w) % 6 < 3 {
                c.px(xx, y_bot + 2, dark);
            }
            i += 3;
        }
    }

    /// 针叶松：五层台阶锥叶（自下而上收窄、层间重叠、底缘下扎针尖）+ 树干年轮横纹 + 根部外扩。
    /// 尺寸 64×128，枢轴 = 底边中心 (32, 128)。
    pub fn tree_pine(variant: u8, seed: u32) -> Canvas {
        let mut c = Canvas::new(TREE_W, TREE_PINE_H);
        let v = (variant % 3) as i32;
        let trunk = Color::new(0.34, 0.23, 0.14, 1.0);
        let trunk_l = Color::new(0.47, 0.33, 0.21, 1.0);
        let trunk_d = shade(trunk, 0.72);
        let d0 = Color::new(0.10, 0.24, 0.16, 1.0);
        let d1 = Color::new(0.15, 0.33, 0.21, 1.0);
        let d2 = Color::new(0.21, 0.43, 0.27, 1.0);
        let d3 = Color::new(0.31, 0.56, 0.33, 1.0);
        let cx = TREE_W / 2;
        let base = TREE_PINE_H - 1;
        // 接地暗影 + 根部外扩
        ellipse(&mut c, cx, base - 2, 14, 3, Color::new(0.0, 0.0, 0.0, 0.20));
        c.rect(cx - 8, base - 5, 16, 5, shade(trunk, 0.88));
        c.rect(cx - 8, base - 5, 16, 1, trunk_l);
        // 树干（下粗上细）
        for j in 0..44 {
            let y = base - 5 - j;
            let w = if j < 16 { 9 } else { (9 - (j - 16) / 8).max(5) };
            let x0 = cx - w / 2;
            c.rect(x0, y, w, 1, trunk);
            c.rect(x0, y, 2, 1, trunk_l);
            c.rect(x0 + w - 1, y, 1, 1, trunk_d);
            if j % 7 == 3 {
                c.rect(x0 + 2, y, w - 4, 1, shade(trunk, 0.84));
            }
        }
        // 树节
        let knot_y = base - 18 - v * 3;
        ellipse(&mut c, cx + 2, knot_y, 2, 1, shade(trunk, 0.60));
        ellipse(&mut c, cx + 2, knot_y, 1, 1, trunk_l);
        // 五层针叶锥（自下而上，层间重叠 ~10px，宽度按变体抖动）
        let tiers: [(i32, i32); 5] = [
            (base - 24, 29 + v * 2),
            (base - 40, 25 + v * 2),
            (base - 56, 21),
            (base - 72, 16),
            (base - 88, 10),
        ];
        for (i, (yb, hw)) in tiers.iter().enumerate() {
            let lean = if i % 2 == 0 { v - 1 } else { 1 - v };
            let rows = if i == 0 { 22 } else { 20 };
            pine_tier(&mut c, cx + lean, *yb, *hw, rows, [d2, d1, d3, d0]);
        }
        // 树尖
        c.rect(cx - 1, 16, 3, 8, d2);
        c.rect(cx - 1, 12, 2, 5, d3);
        c.px(cx - 1, 10, d3);
        c.px(cx, 10, d2);
        let _ = seed;
        c
    }

    /// 白桦：白干黑斑 + 分叉细枝 + 密实三色冠层（含透光孔）。
    /// 尺寸 64×128，枢轴 = 底边中心 (32, 128)。
    pub fn tree_birch(variant: u8, seed: u32) -> Canvas {
        let mut c = Canvas::new(TREE_W, TREE_BIRCH_H);
        let v = (variant % 3) as i32;
        let bark = Color::new(0.93, 0.91, 0.87, 1.0);
        let bark_d = Color::new(0.78, 0.76, 0.72, 1.0);
        let mark = Color::new(0.16, 0.15, 0.15, 1.0);
        let leaf_d = Color::new(0.16, 0.34, 0.18, 1.0);
        let leaf_m = Color::new(0.24, 0.48, 0.24, 1.0);
        let leaf_l = Color::new(0.36, 0.62, 0.32, 1.0);
        let leaf_x = Color::new(0.48, 0.74, 0.40, 1.0);
        let cx = TREE_W / 2;
        let base = TREE_BIRCH_H - 1;
        ellipse(&mut c, cx, base - 2, 12, 3, Color::new(0.0, 0.0, 0.0, 0.18));
        // 树干：白色，带轻微倾斜
        for j in 0..66 {
            let y = base - 3 - j;
            let w = if j < 24 { 9 } else { (9 - (j - 24) / 9).max(4) };
            let lean = (v - 1) * (j / 24);
            let x0 = cx - w / 2 + lean;
            c.rect(x0, y, w, 1, bark);
            c.rect(x0, y, 1, 1, bark_d);
            c.rect(x0 + w - 1, y, 1, 1, shade(bark, 0.86));
        }
        // 黑斑：横向短划线
        for i in 0..18 {
            let y = base - 8 - (rnd01(i, 3, seed) * 56.0) as i32;
            let x0 = cx - 4 + (rnd01(i, 7, seed) * 3.0) as i32 + (v - 1) * ((base - y) / 24);
            let w = 2 + (rnd01(i, 11, seed) * 4.0) as i32;
            c.rect(x0, y, w, 1, mark);
            if rnd01(i, 13, seed) > 0.62 {
                c.rect(x0 + 1, y + 1, (w - 1).max(1), 1, shade(mark, 1.7));
            }
        }
        // 分叉细枝（3 根）
        for (i, len) in [16i32, 20, 12].iter().enumerate() {
            let sx = cx + (v - 1) * 2;
            let sy = base - 34 - i as i32 * 10;
            let dir = if i % 2 == 0 { -1 } else { 1 };
            line_px(&mut c, sx, sy, sx + dir * *len / 2, sy - *len, shade(bark, 0.92));
            c.px(sx + dir * *len / 2, sy - *len, bark);
        }
        // 冠层：7 团重叠叶（暗 → 中 → 亮），形成密实轮廓
        let canopy: [(i32, i32, i32, i32); 7] = [
            (0, 30, 26, 19),
            (-13, 40, 17, 14),
            (13, 38, 18, 14),
            (-6, 50, 19, 13),
            (8, 52, 17, 12),
            (0, 18, 16, 11),
            (-14, 22, 12, 9),
        ];
        for (ox, oy, rx, ry) in canopy {
            let x = cx + ox + (v - 1) * 2;
            let y = 22 + oy - v * 2;
            ellipse(&mut c, x, y, rx, ry, leaf_d);
        }
        for (ox, oy, rx, ry) in canopy {
            let x = cx + ox + (v - 1) * 2;
            let y = 22 + oy - v * 2;
            ellipse(&mut c, x - 1, y - 1, rx - 2, ry - 2, leaf_m);
        }
        for (ox, oy, rx, ry) in canopy {
            let x = cx + ox + (v - 1) * 2;
            let y = 22 + oy - v * 2;
            ellipse(&mut c, x - 3, y - 3, (rx - 6).max(1), (ry - 5).max(1), leaf_l);
        }
        // 顶部受光 + 零散透光点 + 叶隙
        ellipse(&mut c, cx - 8 + (v - 1) * 2, 34, 9, 6, leaf_x);
        ellipse(&mut c, cx + 10, 28, 6, 4, leaf_x);
        for i in 0..12 {
            let x = cx - 18 + (rnd01(i, 17, seed) * 36.0) as i32;
            let y = 26 + (rnd01(i, 19, seed) * 44.0) as i32;
            c.px(x, y, leaf_x);
        }
        for i in 0..7 {
            let x = cx - 14 + (rnd01(i, 23, seed) * 28.0) as i32;
            let y = 30 + (rnd01(i, 29, seed) * 38.0) as i32;
            c.px(x, y, Color::new(0.09, 0.18, 0.12, 1.0));
        }
        c
    }

    /// 枯树：无叶，主干顶端断裂锯齿 + 三根主枝（末端再分叉）+ 树皮龟裂 + 裸露树根。
    /// 尺寸 64×112，枢轴 = 底边中心 (32, 112)。
    pub fn tree_dead(variant: u8, seed: u32) -> Canvas {
        let mut c = Canvas::new(TREE_W, TREE_DEAD_H);
        let v = (variant % 3) as i32;
        let bark = Color::new(0.36, 0.31, 0.26, 1.0);
        let bark_l = Color::new(0.49, 0.43, 0.36, 1.0);
        let bark_d = shade(bark, 0.66);
        let cx = TREE_W / 2;
        let base = TREE_DEAD_H - 1;
        ellipse(&mut c, cx, base - 2, 11, 3, Color::new(0.0, 0.0, 0.0, 0.16));
        // 主干（下粗上细 + 倾斜）
        let top = 26 + v * 3;
        for y in top..=(base - 4) {
            let t = (base - 4 - y) as f32 / (base - 4 - top) as f32;
            let w = (10.0 - 4.0 * t) as i32;
            let lean = ((v - 1) as f32 * 5.0 * t) as i32;
            let x0 = cx - w / 2 + lean;
            c.rect(x0, y, w, 1, bark);
            c.rect(x0, y, 2, 1, bark_l);
            c.rect(x0 + w - 1, y, 1, 1, bark_d);
        }
        // 断口锯齿
        for k in 0..3 {
            let x = cx - 4 + k * 4 + (v - 1) * 4;
            c.rect(x, top - 1 - (k % 2) * 2, 3, 3 + (k % 2) * 2, bark);
            c.px(x, top - 2 - (k % 2) * 2, bark_l);
        }
        // 树皮龟裂
        crack(&mut c, cx - 3, base - 28, 1, -1, 8, bark_d);
        crack(&mut c, cx + 4, base - 18, -1, -1, 7, shade(bark, 0.56));
        crack(&mut c, cx - 1, base - 42, 1, -1, 6, bark_d);
        // 主枝（3 根，末端分叉）
        let branches: [(i32, i32, i32, i32); 3] = [
            (-12, -44, -24, -62),
            (12, -36, 24, -54),
            (5, -58, 16, -70),
        ];
        for (i, (dx0, dy0, dx1, dy1)) in branches.iter().enumerate() {
            let sx = cx + dx0 / 3 + (v - 1) * 2;
            let sy = base + dy0;
            let mx = (sx + cx + dx1 + (v - 1) * 3) / 2;
            let my = base + (dy0 + dy1) / 2;
            let ex = cx + dx1 + (v - 1) * 3;
            let ey = base + dy1 - i as i32 * 2;
            line_px(&mut c, sx, sy, mx, my, bark);
            line_px(&mut c, mx, my, ex, ey, bark);
            line_px(&mut c, sx, sy + 1, mx, my + 1, bark_d);
            line_px(&mut c, sx + 1, sy, mx + 1, my, bark_l);
            // 末端分叉
            line_px(&mut c, ex, ey, ex - 6, ey - 8, bark);
            line_px(&mut c, ex, ey, ex + 5, ey - 6, bark);
            c.px(ex - 6, ey - 8, bark_l);
            c.px(ex + 5, ey - 6, bark_l);
            c.px(ex, ey - 1, bark_l);
        }
        // 裸露树根
        c.rect(cx - 8, base - 5, 16, 5, bark_d);
        c.rect(cx - 8, base - 5, 16, 1, bark);
        c.px(cx - 9, base - 3, bark);
        c.px(cx + 8, base - 3, bark);
        let _ = seed;
        c
    }

    /// 宝箱 HD：闭合 = 铁箍木箱（拱顶盖 + 双竖铁箍 + 金锁扣 + 角铁）；
    /// 开启 = 掀盖 + 箱内金光溢出（frame 0/1/2 三档强弱：光柱 / 星点 / 放射条）。
    ///
    /// 尺寸 64×64，**透明底**。
    /// 枢轴 = 底边中心 **(32, 64)**：箱体底沿 y=61，y=62..63 是接地暗影；
    /// 接线时"底边中点贴该格地面中点"即可，与旧 `chest_sprite` 的贴法一致。
    pub fn chest(open: bool, frame: u8) -> Canvas {
        let mut c = Canvas::new(64, 64);
        let plank = PLANK;
        let plank_d = shade(plank, 0.66);
        let plank_l = lighten(plank, 0.16);
        let iron = Color::new(0.30, 0.30, 0.33, 1.0);
        let iron_l = Color::new(0.58, 0.60, 0.64, 1.0);
        let iron_d = Color::new(0.16, 0.16, 0.18, 1.0);
        let gold = GLOW;
        let gold_l = Color::new(1.0, 0.96, 0.66, 1.0);
        let bx = 8;
        let bw = 48;
        let by0 = 34;
        let by1 = 61;
        let f = frame % 3;
        let k = [0.35f32, 0.65, 1.0][f as usize]; // 金光强度系数

        // 接地暗影
        ellipse(&mut c, 32, 62, 22, 3, Color::new(0.0, 0.0, 0.0, 0.20));

        // ---------- 箱体 ----------
        for y in by0..by1 {
            let t = (y - by0) as f32 / (by1 - by0) as f32;
            c.rect(bx, y, bw, 1, mixc(plank, shade(plank, 0.80), t * 0.5));
        }
        c.rect(bx, by0, 2, by1 - by0, plank_l);
        c.rect(bx + bw - 2, by0, 2, by1 - by0, plank_d);
        // 竖板缝 + 木纹（交替 1px，读得出木头）
        for sx in [24i32, 40] {
            c.rect(sx, by0 + 1, 1, by1 - by0 - 1, plank_d);
            c.rect(sx + 1, by0 + 1, 1, by1 - by0 - 1, mixc(plank, plank_l, 0.5));
        }
        let mut gy = by0 + 4;
        while gy < by1 - 2 {
            c.rect(bx + 3, gy, bw - 6, 1, mixc(plank, plank_d, 0.55));
            if gy + 2 < by1 - 2 {
                c.rect(bx + 5, gy + 2, bw - 12, 1, mixc(plank, plank_l, 0.28));
            }
            gy += 6;
        }
        c.rect(bx, by1 - 2, bw, 2, shade(plank, 0.60));

        if !open {
            // ---------- 拱顶盖 ----------
            for j in 0..15 {
                let y = 19 + j;
                let t = j as f32 / 14.0;
                let inset = ((1.0 - t).powi(2) * 7.0).round() as i32;
                let lid = mixc(lighten(plank, 0.12), shade(plank, 0.86), t);
                c.rect(bx + inset, y, bw - inset * 2, 1, lid);
            }
            // 盖顶受光弧 + 盖沿暗线
            for i in 0..28 {
                let t = i as f32 / 27.0;
                let x = bx + 10 + i;
                let y = 19 + ((1.0 - (t * 2.0 - 1.0).abs()).powi(2) * 3.0) as i32;
                c.px(x, y, gold_l);
            }
            for sy in [25i32, 30] {
                c.rect(bx + 3, sy, bw - 6, 1, shade(plank, 0.58));
                c.rect(bx + 3, sy + 1, bw - 6, 1, mixc(plank, plank_l, 0.22));
            }
            c.rect(bx + 1, 32, bw - 2, 2, shade(plank, 0.44));
            c.rect(bx + 1, 34, bw - 2, 1, plank_l);
        } else {
            // ---------- 掀起的盖（后上方，可见盖内侧暗木 + 前沿亮边） ----------
            for j in 0..12 {
                let y = 10 + j;
                let inset = 4 - j / 4;
                let lid = if j < 3 {
                    shade(plank, 0.40)
                } else {
                    mixc(shade(plank, 0.52), plank, (j - 3) as f32 / 9.0)
                };
                c.rect(bx + 4 - inset, y, bw - 8 + inset * 2, 1, lid);
            }
            for sy in [14i32, 18] {
                c.rect(bx + 4, sy, bw - 8, 1, shade(plank, 0.34));
            }
            // 前沿（我们看到的是盖子的正棱）
            c.rect(bx + 3, 21, bw - 6, 2, shade(plank, 0.42));
            c.rect(bx + 3, 23, bw - 6, 2, lighten(plank, 0.26));
            c.rect(bx + 3, 25, bw - 6, 1, plank_d);
            // 合页
            for hx in [16i32, 44] {
                c.rect(hx, 25, 8, 6, iron);
                c.rect(hx, 25, 8, 1, iron_l);
                c.px(hx + 2, 28, iron_l);
                c.px(hx + 6, 28, iron_l);
            }
            // 箱内腔（暗）+ 内壁受光
            c.rect(bx + 4, 34, bw - 8, 12, Color::new(0.10, 0.08, 0.09, 1.0));
            c.rect(bx + 4, 34, 2, 12, shade(plank, 0.38));
            c.rect(bx + bw - 6, 34, 2, 12, shade(plank, 0.38));
            // 腔内金光（实色，覆盖暗腔上部）
            for y in 34..39 {
                let t = (y - 34) as f32 / 5.0;
                c.rect(bx + 6, y, bw - 12, 1, mixc(Color::new(1.0, 0.96, 0.70, 1.0), mixc(gold, plank, 0.25), t * 0.8));
            }
            // 金币堆（三层 + 高光 + 暗缝）
            for (i, (cx_, cy_, r)) in [
                (18i32, 44i32, 5i32),
                (27, 43, 5),
                (37, 43, 6),
                (46, 44, 5),
                (22, 40, 4),
                (33, 39, 5),
                (42, 40, 4),
            ]
            .iter()
            .enumerate()
            {
                let col = if i % 2 == 0 { mixc(gold, plank, 0.15) } else { gold };
                ellipse(&mut c, *cx_, *cy_, *r, (*r / 2).max(2), shade(col, 0.62));
                ellipse(&mut c, *cx_, *cy_ - 1, *r - 1, (*r / 2).max(2) - 1, col);
                c.px(*cx_ - 1, *cy_ - 2, gold_l);
                c.px(*cx_ + 2, *cy_ - 1, gold_l);
            }
            // 箱口前沿（亮木边，说明盖子已离开箱子）
            c.rect(bx + 2, 45, bw - 4, 3, lighten(plank, 0.22));
            c.rect(bx + 2, 47, bw - 4, 1, plank_d);
            // 光柱：从箱口向上 3 束（1~2px，半透明，越亮越长）
            let beams = [(32i32, 0i32), (26, -1), (38, 1)];
            for (bx_, dir) in beams {
                let len = (10.0 + 8.0 * k) as i32;
                for s in 0..len {
                    let x = bx_ + (dir * s) / 5;
                    let y = 33 - s;
                    if x >= 0 && y >= 0 && x < 64 && y < 64 {
                        if c.img.get_pixel(x as u32, y as u32).a < 0.1 {
                            let a = 0.34 * k * (1.0 - s as f32 / len as f32);
                            c.px(x, y, Color::new(1.0, 0.90, 0.52, a));
                            if s % 4 == 1 {
                                c.px(x + 1, y, Color::new(1.0, 0.86, 0.44, a * 0.5));
                            }
                        }
                    }
                }
            }
            // 箱口光晕（小而柔，不是大色块）
            glow_empty(&mut c, 32, 32, 17, 7, Color::new(1.0, 0.86, 0.40, 0.10 * k));
            glow_empty(&mut c, 32, 29, 11, 5, Color::new(1.0, 0.92, 0.56, 0.14 * k));
            // 星点：帧越高越多
            let spark = [4usize, 8, 13][f as usize];
            for i in 0..spark {
                let x = 13 + (rnd01(i as i32, 7, frame as u32 * 31 + 5) * 38.0) as i32;
                let y = 14 + (rnd01(i as i32, 11, frame as u32 * 17 + 3) * 22.0) as i32;
                if c.img.get_pixel(x as u32, y as u32).a > 0.1 {
                    continue;
                }
                c.px(x, y, if i % 3 == 0 { gold_l } else { mixc(gold, gold_l, 0.55) });
                if i % 3 == 0 {
                    c.px(x - 1, y, Color::new(1.0, 0.94, 0.66, 0.40 * k));
                    c.px(x + 1, y, Color::new(1.0, 0.94, 0.66, 0.40 * k));
                    c.px(x, y - 1, Color::new(1.0, 0.94, 0.66, 0.34 * k));
                }
            }
            // 帧 2：两条斜向放射条
            if f == 2 {
                for s in 0..14 {
                    for (sx, sy) in [(32 - s, 34 - s / 2), (32 + s, 34 - s / 2)] {
                        if sx >= 0 && sy >= 0 && sx < 64 && sy < 64 {
                            if c.img.get_pixel(sx as u32, sy as u32).a < 0.1 && s % 3 != 0 {
                                c.px(sx, sy, Color::new(1.0, 0.93, 0.60, 0.22));
                            }
                        }
                    }
                }
            }
        }

        // ---------- 双竖铁箍（盖 + 箱体贯穿）+ 铆钉 ----------
        let strap_y0 = if open { 10 } else { 19 };
        for sx in [16i32, 44] {
            c.rect(sx, strap_y0, 6, by1 - strap_y0, iron);
            c.rect(sx, strap_y0, 1, by1 - strap_y0, iron_l);
            c.rect(sx + 5, strap_y0, 1, by1 - strap_y0, iron_d);
            let mut ry = strap_y0 + 5;
            while ry < by1 - 3 {
                c.px(sx + 2, ry, iron_d);
                c.px(sx + 3, ry, iron_l);
                ry += 9;
            }
        }
        // ---------- 侧面角铁（左右各一） ----------
        for sx in [bx, bx + bw - 3] {
            c.rect(sx, 38, 3, 20, iron);
            c.rect(sx, 38, 1, 20, iron_l);
            c.px(sx + 1, 44, iron_d);
            c.px(sx + 1, 53, iron_d);
        }
        // ---------- 金锁扣（仅闭合可见） ----------
        if !open {
            // 扣在盖沿上的锁鼻
            c.rect(28, 26, 8, 5, iron);
            c.rect(28, 26, 8, 1, iron_l);
            // 金锁板
            c.rect(26, 31, 12, 12, shade(gold, 0.70));
            c.rect(27, 32, 10, 10, gold);
            c.rect(27, 32, 10, 1, gold_l);
            c.rect(27, 32, 1, 10, gold_l);
            c.rect(36, 33, 1, 9, shade(gold, 0.62));
            // 钥匙孔
            ellipse(&mut c, 32, 35, 2, 2, Color::new(0.08, 0.06, 0.06, 1.0));
            c.rect(31, 36, 2, 4, Color::new(0.08, 0.06, 0.06, 1.0));
            // 锁板高光点
            c.px(29, 33, WHITE);
        }
        c
    }

    /// 传送门 HD：紫色石拱 + 拱内旋涡（frame 0/1/2 三档角度/亮度）+ 两侧立柱带苔藓。
    ///
    /// 尺寸 **64×96**，**透明底**。
    /// 枢轴 = 底边中心 **(32, 96)**：立柱底沿在 y=91，y=92..95 是接地暗影；
    /// 接线时"底边中点贴该格地面中点"，与旧 `portal_sprite` 的贴法一致。
    pub fn portal(frame: u8) -> Canvas {
        let mut c = Canvas::new(64, 96);
        let f = (frame % 3) as f32;
        // 石料带紫调（紫石拱），仍是分层石块：暗缝/本色/受光/拱顶高光
        let stone = mixc(Color::new(0.47, 0.46, 0.50, 1.0), Color::new(0.46, 0.28, 0.64, 1.0), 0.44);
        let stone_d = mixc(Color::new(0.31, 0.30, 0.34, 1.0), Color::new(0.26, 0.14, 0.42, 1.0), 0.46);
        let stone_l = mixc(Color::new(0.62, 0.62, 0.67, 1.0), Color::new(0.64, 0.46, 0.84, 1.0), 0.40);
        let stone_l2 = mixc(Color::new(0.74, 0.74, 0.80, 1.0), Color::new(0.80, 0.66, 0.96, 1.0), 0.42);
        let mortar = mixc(Color::new(0.20, 0.19, 0.23, 1.0), Color::new(0.16, 0.08, 0.26, 1.0), 0.5);
        let p_dark = Color::new(0.24, 0.09, 0.40, 1.0);
        let p_mid = Color::new(0.45, 0.20, 0.68, 1.0);
        let p_light = Color::new(0.68, 0.42, 0.94, 1.0);
        let p_core = Color::new(0.96, 0.90, 1.0, 1.0);
        let rune = Color::new(0.72, 0.90, 1.0, 1.0);

        // 接地暗影（压在地面接触处）
        ellipse(&mut c, 32, 93, 26, 3, Color::new(0.0, 0.0, 0.0, 0.28));
        c.rect(6, 89, 52, 2, Color::new(0.0, 0.0, 0.0, 0.18));

        // ---------- 两侧立柱（石块分层 + 刻纹 + 苔藓） ----------
        for (px0, side) in [(4i32, 0i32), (45, 1)] {
            let pw = 15;
            let mut y = 36;
            let mut row = 0;
            while y < 91 {
                let bh = if y + 13 > 91 { 91 - y } else { 13 };
                let tone = mixc(stone, stone_d, if (row + side) % 2 == 0 { 0.10 } else { 0.32 });
                c.rect(px0, y, pw, bh, tone);
                // 块顶受光 / 块底勾缝
                c.rect(px0, y, pw, 1, stone_l);
                c.rect(px0 + 1, y + 1, pw - 2, 1, mixc(stone_l, stone, 0.5));
                if y + bh < 91 {
                    c.rect(px0, y + bh - 1, pw, 2, mortar);
                }
                // 左右缘
                c.rect(px0, y, 1, bh, stone_l);
                c.rect(px0 + pw - 1, y, 1, bh, mortar);
                // 竖刻纹凹槽（柱心一道：暗线 + 紧邻高光）
                let gx = px0 + pw / 2;
                c.rect(gx, y + 1, 1, bh - 1, mortar);
                c.rect(gx + 1, y + 1, 1, bh - 1, mixc(stone_l, stone, 0.35));
                // 石面颗粒
                for i in 0..5 {
                    let sx = px0 + 2 + (rnd01(i, row + side * 3, 91) * (pw - 4) as f32) as i32;
                    let sy = y + 2 + (rnd01(i, row + side * 5, 97) * (bh - 3).max(1) as f32) as i32;
                    c.px(sx, sy, if i % 2 == 0 { shade(tone, 0.88) } else { lighten(tone, 0.10) });
                }
                row += 1;
                y += bh;
            }
            // 苔藓（暖绿，两簇）
            for i in 0..2 {
                let mx = px0 + 2 + (rnd01(i, side, 7) * (pw - 5) as f32) as i32;
                let my = 58 + (rnd01(i, side, 11) * 28.0) as i32;
                for k in 0..6 {
                    let ox = (rnd01(k, i, 13) * 5.0) as i32 - 2;
                    let oy = (rnd01(k, i, 17) * 4.0) as i32 - 1;
                    c.px(mx + ox, my + oy, if k % 3 == 0 { MOSS_B } else { MOSS_A });
                }
            }
        }

        // ---------- 石拱（径向块 + 凹槽 + 拱顶高光） ----------
        let (acx, acy) = (32i32, 40i32);
        let inner = 17.0f32;
        let outer = 26.0f32;
        let segs = 9i32;
        for y in (acy - 27)..=acy {
            for x in (acx - 27)..=(acx + 27) {
                let dx = (x - acx) as f32;
                let dy = (y - acy) as f32;
                if dy > 0.0 {
                    continue;
                }
                let r = (dx * dx + dy * dy).sqrt();
                if r < inner || r > outer {
                    continue;
                }
                let ang = dy.atan2(dx); // -PI..0
                let t = (-ang / std::f32::consts::PI).clamp(0.0, 1.0); // 0 左 → 1 右
                let seg = (t * segs as f32) as i32;
                // 径向勾缝
                let seg_f = t * segs as f32;
                let near_seam = (seg_f - seg_f.round()).abs() < 0.06;
                // 环向凹槽（刻纹）：在 r≈21~22 划一道
                let groove = r > 21.0 && r < 22.2;
                let tone = mixc(stone, stone_l, 0.10 + (seg % 3) as f32 * 0.07);
                let col = if near_seam || (r < inner + 1.2) {
                    mortar
                } else if groove {
                    shade(tone, 0.62)
                } else if r > outer - 1.5 {
                    stone_l2 // 外缘受光
                } else if r < inner + 2.6 {
                    stone_l // 内缘受光（凹槽另一侧）
                } else {
                    tone
                };
                c.px(x, y, col);
            }
        }
        // 拱顶高光（正中 3 块）
        c.rect(acx - 5, acy - 26, 11, 2, stone_l2);
        c.rect(acx - 3, acy - 27, 7, 1, Color::new(0.86, 0.86, 0.92, 1.0));
        // 拱石上的刻纹（细十字纹）
        for i in 0..7 {
            let t = (i as f32 + 0.5) / 7.0;
            let ang = -std::f32::consts::PI * t;
            let rr = 23.5;
            let x = acx + (ang.cos() * rr) as i32;
            let y = acy + (ang.sin() * rr) as i32;
            c.px(x, y, rune);
            c.px(x, y + 1, shade(stone, 0.7));
        }

        // ---------- 拱内旋涡（只填透明像素，被石拱自然裁掉） ----------
        let (vcx, vcy, vrx, vry) = (32i32, 56i32, 13i32, 32i32);
        let phase = f * std::f32::consts::TAU / 3.0;
        for y in (vcy - vry)..=(vcy + vry) {
            for x in (vcx - vrx)..=(vcx + vrx) {
                if x < 0 || y < 0 || x >= 64 || y >= 96 {
                    continue;
                }
                if c.img.get_pixel(x as u32, y as u32).a > 0.1 {
                    continue; // 石拱/立柱已占位
                }
                let dx = (x - vcx) as f32 / vrx as f32;
                let dy = (y - vcy) as f32 / vry as f32;
                let r = (dx * dx + dy * dy).sqrt();
                if r > 1.0 {
                    continue;
                }
                let ang = dy.atan2(dx);
                let sw = (ang * 3.0 + r * 7.0 - phase).sin();
                let col = if r < 0.16 {
                    p_core
                } else if r < 0.34 {
                    mixc(p_core, p_light, (r - 0.16) / 0.18)
                } else if sw > 0.55 {
                    p_light
                } else if sw > -0.15 {
                    p_mid
                } else {
                    p_dark
                };
                // 越靠边越暗（洞口内壁阴影）
                let col = if r > 0.86 {
                    shade(col, 0.62)
                } else if r > 0.72 {
                    shade(col, 0.82)
                } else {
                    col
                };
                c.px(x, y, col);
            }
        }
        // 旋涡外围柔光（叠在透明处，做出"发光"感）
        glow_empty(&mut c, vcx, vcy, 17, 36, Color::new(0.62, 0.34, 0.96, 0.10 + 0.10 * f / 2.0));
        glow_empty(&mut c, vcx, vcy - 6, 11, 20, Color::new(0.80, 0.58, 1.0, 0.12 + 0.10 * f / 2.0));
        // 洞底压暗（与地面接触的一小条）
        c.rect(vcx - 12, 86, 25, 5, Color::new(0.10, 0.06, 0.14, 1.0));
        c.rect(vcx - 12, 86, 25, 1, Color::new(0.30, 0.16, 0.44, 1.0));
        // 帧 2：中心多一个亮芯十字
        if f >= 2.0 {
            c.rect(vcx - 3, vcy - 1, 7, 2, Color::new(1.0, 0.97, 1.0, 0.85));
            c.rect(vcx - 1, vcy - 4, 2, 8, Color::new(1.0, 0.97, 1.0, 0.70));
        }
        c
    }

    // ════════════════════════════════════════════════════════════════
    // 武器 / 挥击拖影 / 法术弹 HD（pixel-ui 第五轮，最后一批道具层）
    //  · 全部透明底；尺寸/枢轴见各 fn 文档
    //  · weapon：刃朝上、握柄在下，握把枢轴 (32,52)
    //  · slash_arc：弧心枢轴 (48,48)，弧朝右前方扫出
    //  · projectile：中心枢轴 (16,16)，朝 +X（右）
    // ════════════════════════════════════════════════════════════════

    /// 武器 HD：kind 0 剑 / 1 法杖 / 2 弓 / 3 匕首 / 4 圣器 / 5 斧。
    /// 尺寸 **64×64**，透明底，刃朝上。
    /// 握把枢轴 = **(32, 52)**（握柄中点）：绘制时把该点对到角色手部位置。
    /// frame 只做刃面反光位移/宝石呼吸（0 静 / 1 亮），造型不变。
    pub fn weapon(kind: u8, frame: u8) -> Canvas {
        let gl = frame % 2 == 1;
        let mut c = Canvas::new(64, 64);
        let dark = DEEP;
        let gold = GOLD;
        let gold_l = Color::new(1.0, 0.93, 0.56, 1.0);
        let gold_d = shade(gold, 0.60);
        let leather = Color::new(0.34, 0.23, 0.14, 1.0);
        let leather_l = Color::new(0.48, 0.33, 0.20, 1.0);
        let wood = Color::new(0.44, 0.30, 0.18, 1.0);
        let wood_l = Color::new(0.58, 0.41, 0.24, 1.0);
        let wood_d = shade(wood, 0.68);
        let gem = Color::new(0.74, 0.22, 0.46, 1.0);
        let gem_l = Color::new(1.0, 0.62, 0.82, 1.0);
        match kind {
            // ---------------- 0 剑 ----------------
            0 => {
                // 剑身（尖端 2px → 8px，左刃口高光 + 中脊血槽 + 右侧压暗）
                for y in 6..40 {
                    let w = if y < 12 { 2 } else if y < 18 { 4 } else { 8 };
                    let x0 = 32 - w / 2;
                    c.rect(x0, y, w, 1, STEEL);
                    c.px(x0, y, STEEL_HI);
                    if w > 2 {
                        c.px(x0 + 1, y, STEEL_HI);
                        c.px(x0 + w - 2, y, STEEL_DK);
                        c.px(x0 + w - 1, y, shade(STEEL_DK, 0.82));
                    }
                    if w >= 6 {
                        c.px(x0 + w / 2 - 1, y, shade(STEEL, 0.80)); // 血槽
                    }
                }
                c.px(32, 5, STEEL_HI);
                c.px(31, 5, dark);
                // 护手（金，横向 20px，带镶石）
                c.rect(22, 40, 20, 4, gold);
                c.rect(22, 40, 20, 1, gold_l);
                c.rect(22, 43, 20, 1, gold_d);
                c.rect(29, 39, 6, 6, gold_d);
                c.rect(30, 40, 4, 4, gem);
                c.px(31, 41, gem_l);
                // 握柄（皮革缠绕 + 金属箍）
                c.rect(29, 44, 6, 10, leather);
                c.rect(29, 44, 1, 10, leather_l);
                let mut gy = 45;
                while gy < 53 {
                    c.rect(29, gy, 6, 1, leather_l);
                    gy += 3;
                }
                c.rect(28, 43, 8, 1, gold_d);
                // 柄头（金 + 宝石）
                c.rect(27, 54, 10, 4, gold);
                c.rect(27, 54, 10, 1, gold_l);
                c.rect(27, 57, 10, 1, gold_d);
                c.rect(30, 55, 4, 2, gem);
                c.px(31, 55, gem_l);
                // 反光位移
                if gl {
                    c.rect(30, 16, 2, 8, WHITE);
                    c.px(33, 26, WHITE);
                }
                c.outline(22, 40, 20, 4, dark, 1);
            }
            // ---------------- 1 法杖 ----------------
            1 => {
                // 杖身（木 + 符文）
                c.rect(30, 14, 4, 46, wood);
                c.rect(30, 14, 1, 46, wood_l);
                c.rect(33, 14, 1, 46, wood_d);
                for k in 0..4 {
                    let y = 22 + k * 9;
                    c.px(31, y, Color::new(0.48, 0.86, 0.98, 1.0));
                    c.px(32, y + 1, Color::new(0.30, 0.62, 0.86, 1.0));
                }
                // 杖尾金属套
                c.rect(29, 55, 6, 5, STEEL);
                c.rect(29, 55, 6, 1, STEEL_HI);
                c.rect(29, 59, 6, 1, STEEL_DK);
                // 双叉托（左右弯爪）
                for sgn in [-1i32, 1] {
                    for k in 0..9 {
                        let x = 32 + sgn * (4 + k / 3 * 2);
                        let y = 14 - k;
                        c.px(x, y, gold);
                        c.px(x, y + 1, gold_d);
                        if k < 4 {
                            c.px(x + sgn, y, gold_l);
                        }
                    }
                }
                // 宝珠（三层 + 亮芯 + 辉光）
                let core = if gl {
                    Color::new(0.78, 0.86, 1.0, 1.0)
                } else {
                    Color::new(0.62, 0.70, 0.96, 1.0)
                };
                glow_empty(&mut c, 32, 10, 12, 12, Color::new(0.52, 0.60, 1.0, 0.14));
                glow_empty(&mut c, 32, 10, 9, 9, Color::new(0.66, 0.76, 1.0, 0.22));
                ellipse(&mut c, 32, 10, 7, 7, Color::new(0.34, 0.28, 0.62, 1.0));
                ellipse(&mut c, 32, 10, 6, 6, Color::new(0.48, 0.44, 0.88, 1.0));
                ellipse(&mut c, 31, 9, 4, 4, core);
                c.px(30, 8, WHITE);
                c.rect(30, 8, 2, 2, WHITE);
            }
            // ---------------- 2 弓 ----------------
            2 => {
                // 弓臂：向左拱的弧（3px 厚），上下反曲收尖；弦在右侧拉直
                for y in 6..58 {
                    let t = (y - 6) as f32 / 52.0;
                    let bulge = (t * std::f32::consts::PI).sin() * 11.0;
                    let x = 30 - bulge as i32;
                    c.rect(x, y, 3, 1, wood);
                    c.rect(x, y, 1, 1, wood_l);
                    c.rect(x + 2, y, 1, 1, wood_d);
                }
                // 反曲尖（向弦侧回勾）
                c.rect(27, 5, 6, 2, wood_d);
                c.rect(27, 57, 6, 2, wood_d);
                c.px(32, 4, wood_l);
                c.px(32, 58, wood_l);
                // 弦：右侧直线（1px 亮，半透）
                for y in 6..59 {
                    c.px(33, y, Color::new(0.94, 0.92, 0.84, 0.92));
                }
                // 握把缠绕（弧最内侧）
                c.rect(17, 27, 7, 12, leather);
                c.rect(17, 27, 1, 12, leather_l);
                let mut gy = 28;
                while gy < 38 {
                    c.rect(17, gy, 7, 1, leather_l);
                    gy += 3;
                }
                // 金镶饰
                c.px(22, 25, gold);
                c.px(22, 40, gold);
                if gl {
                    c.px(24, 18, WHITE);
                    c.px(24, 45, WHITE);
                }
            }
            // ---------------- 3 匕首 ----------------
            3 => {
                // 短刃（宽叶形，双面斜磨）
                for y in 18..38 {
                    let t = (y - 18) as f32 / 20.0;
                    let w = (2.0 + t * 6.0) as i32;
                    let x0 = 32 - w / 2;
                    c.rect(x0, y, w, 1, STEEL);
                    c.px(x0, y, STEEL_HI);
                    c.px(x0 + w - 1, y, STEEL_DK);
                    if w >= 4 {
                        c.px(x0 + w / 2, y, shade(STEEL, 0.82));
                    }
                }
                c.px(32, 17, STEEL_HI);
                // 护手（钢 + 金边）
                c.rect(24, 38, 16, 3, STEEL_DK);
                c.rect(24, 38, 16, 1, STEEL_HI);
                c.rect(31, 37, 4, 6, gold);
                c.px(32, 39, gem_l);
                // 握柄 + 柄头宝石
                c.rect(29, 41, 6, 10, leather);
                c.rect(29, 41, 1, 10, leather_l);
                let mut gy = 42;
                while gy < 50 {
                    c.rect(29, gy, 6, 1, leather_l);
                    gy += 3;
                }
                c.rect(28, 51, 8, 4, gold_d);
                c.rect(29, 51, 6, 3, gold);
                c.rect(30, 52, 4, 2, gem);
                c.px(31, 52, gem_l);
                if gl {
                    c.rect(31, 24, 2, 6, WHITE);
                }
            }
            // ---------------- 4 圣器（金十字权杖） ----------------
            4 => {
                // 杖身 + 环箍
                c.rect(30, 18, 4, 42, gold);
                c.rect(30, 18, 1, 42, gold_l);
                c.rect(33, 18, 1, 42, gold_d);
                for k in 0..3 {
                    c.rect(29, 26 + k * 12, 6, 2, gold_d);
                    c.rect(29, 26 + k * 12, 6, 1, gold_l);
                }
                // 十字头
                c.rect(30, 6, 4, 18, gold);
                c.rect(30, 6, 1, 18, gold_l);
                c.rect(22, 11, 20, 4, gold);
                c.rect(22, 11, 20, 1, gold_l);
                c.rect(22, 14, 20, 1, gold_d);
                // 中心圣石（白蓝）
                let holy = if gl {
                    Color::new(1.0, 1.0, 1.0, 1.0)
                } else {
                    Color::new(0.86, 0.94, 1.0, 1.0)
                };
                c.rect(30, 10, 5, 6, Color::new(0.36, 0.52, 0.78, 1.0));
                c.rect(31, 11, 3, 4, holy);
                c.px(31, 11, WHITE);
                // 光晕（只画在透明处）
                glow_empty(&mut c, 32, 13, 14, 12, Color::new(1.0, 0.94, 0.60, 0.09));
                glow_empty(&mut c, 32, 13, 10, 9, Color::new(1.0, 0.96, 0.72, 0.13));
                // 两侧小翼
                for sgn in [-1i32, 1] {
                    for k in 0..6 {
                        let x = 32 + sgn * (7 + k / 2 * 2);
                        let y = 17 + k / 2;
                        c.px(x, y, gold_l);
                        c.px(x, y + 1, gold_d);
                    }
                }
                // 柄尾坠饰
                c.rect(29, 57, 6, 3, gold_d);
                c.px(31, 58, gem_l);
            }
            // ---------------- 5 斧 ----------------
            _ => {
                // 长柄
                c.rect(30, 8, 4, 50, wood);
                c.rect(30, 8, 1, 50, wood_l);
                c.rect(33, 8, 1, 50, wood_d);
                // 斧刃：外弧（右凸）+ 内弧（凹向柄），中间是钢面
                for y in 8..36 {
                    let t = (y - 8) as f32 / 28.0;
                    let edge = (t * std::f32::consts::PI).sin();
                    if edge <= 0.02 {
                        continue;
                    }
                    let x_out = 30 - (5.0 + 16.0 * edge) as i32; // 刃口
                    let x_in = 30 - (1.0 + 5.0 * edge) as i32; // 背侧（凹）
                    for x in x_out..=x_in {
                        let k = (x - x_out) as f32 / (x_in - x_out).max(1) as f32;
                        let col = if k < 0.18 {
                            STEEL_HI // 刃口
                        } else if k < 0.55 {
                            mixc(STEEL, STEEL_HI, 0.35)
                        } else {
                            mixc(STEEL_DK, wood_d, 0.25) // 靠柄处压暗
                        };
                        c.px(x, y, col);
                    }
                }
                // 刃口白亮弧（描一条高光线）
                for i2 in 0..24 {
                    let t = i2 as f32 / 23.0;
                    let edge = (t * std::f32::consts::PI).sin();
                    let y = 8 + i2;
                    let x = 30 - (5.0 + 15.0 * edge) as i32;
                    c.px(x, y, WHITE);
                }
                // 背刺（右）
                for k2 in 0..6 {
                    c.rect(34, 15 + k2 / 2, 6 - k2 / 2, 1, STEEL_DK);
                    c.px(34, 15 + k2 / 2, STEEL);
                }
                // 楔形加固 + 铆钉
                c.rect(28, 12, 6, 12, mixc(STEEL_DK, wood_d, 0.35));
                c.px(30, 15, STEEL_HI);
                c.px(31, 21, STEEL_HI);
                // 握把缠绕
                c.rect(29, 40, 6, 14, leather);
                c.rect(29, 40, 1, 14, leather_l);
                let mut gy = 41;
                while gy < 53 {
                    c.rect(29, gy, 6, 1, leather_l);
                    gy += 3;
                }
                c.rect(28, 38, 8, 2, gold_d);
                c.rect(28, 54, 8, 2, gold_d);
                if gl {
                    c.px(18, 13, WHITE);
                    c.px(17, 22, WHITE);
                }
            }
        }
        c
    }

    /// 近战挥击拖影 HD：新月形，3 帧递进（扫角变大 + 拖尾变长 + 末帧散开）。
    /// 尺寸 **96×96**，透明底（尾部是半透明）。
    /// 弧心枢轴 = **(48, 48)**：把该点对到角色身体中心，弧向右前方（-X 起 → +X 收）扫出。
    /// kind: 0 普通剑 / 1 斧重击（更厚更暖）/ 2 匕首快击（更细更冷）
    pub fn slash_arc(frame: u8, kind: u8) -> Canvas {
        let mut c = Canvas::new(96, 96);
        let f = frame % 3;
        let (r_in, r_out, spread, warm) = match kind {
            1 => (24.0f32, 46.0f32, 1.15f32, true),
            2 => (16.0f32, 32.0f32, 0.80f32, false),
            _ => (19.0f32, 40.0f32, 0.95f32, false),
        };
        let cx = 48.0f32;
        let cy = 48.0f32;
        // 扫掠头角：随时间从后往前推
        let head = -2.35 + f as f32 * 0.62;
        let tail = head - spread * (0.55 + 0.30 * f as f32);
        let fade = [0.95f32, 0.85, 0.62][f as usize];
        let steps = 240;
        for i in 0..steps {
            let t = i as f32 / (steps - 1) as f32; // 0 尾 → 1 头
            let ang = tail + (head - tail) * t;
            // 新月：中间最宽，两端收尖
            let edge = (t * std::f32::consts::PI).sin().powf(0.55);
            if f == 2 && (i * 7) % 11 == 0 {
                continue; // 末帧断续，像散开的余痕
            }
            let r1 = r_in + (r_out - r_in) * edge;
            let r0 = r_in + (r_out - r_in) * edge * 0.42;
            let bright = t.powf(1.7) * fade;
            let mut r = r0;
            while r <= r1 {
                let k = ((r - r0) / (r1 - r0).max(0.1)).clamp(0.0, 1.0);
                let a = bright * (0.20 + 0.80 * k);
                let col = if k > 0.84 {
                    Color::new(1.0, 1.0, 1.0, a)
                } else if warm {
                    Color::new(1.0, 0.72 + 0.2 * k, 0.34, a * 0.95)
                } else {
                    Color::new(0.66 + 0.3 * k, 0.84 + 0.16 * k, 1.0, a * 0.95)
                };
                let x = cx + ang.cos() * r;
                let y = cy + ang.sin() * r;
                c.px(x as i32, y as i32, col);
                if k > 0.5 {
                    c.px(x as i32, (y + 1.0) as i32, Color::new(col.r, col.g, col.b, a * 0.45));
                }
                r += 1.0;
            }
            // 头部尖锋：更亮的一点
            if t > 0.94 {
                let x = cx + ang.cos() * r_out;
                let y = cy + ang.sin() * r_out;
                c.px(x as i32, y as i32, Color::new(1.0, 1.0, 1.0, fade));
            }
        }
        c
    }

    /// 法术弹 / 箭矢 HD：尺寸 **32×32**，透明底。
    /// 中心枢轴 = **(16, 16)**，朝 **+X（右）** 飞行（旋转交给 draw 层做）。
    /// kind: 0 箭矢 / 1 法术弹 / 2 圣光弹 / 3 敌方火球；各 2 帧（frame 0/1）
    pub fn projectile(kind: u8, frame: u8) -> Canvas {
        let mut c = Canvas::new(32, 32);
        let f1 = frame % 2 == 1;
        match kind {
            // ---------------- 0 箭矢 ----------------
            0 => {
                let wood = Color::new(0.52, 0.36, 0.20, 1.0);
                let wood_l = Color::new(0.68, 0.50, 0.28, 1.0);
                // 箭杆
                c.rect(7, 15, 15, 2, wood);
                c.rect(7, 15, 15, 1, wood_l);
                // 箭头（右侧尖）
                for i in 0..6 {
                    let h = 6 - i;
                    c.rect(22 + i, 16 - h / 2, 1, h.max(1), if i > 2 { STEEL_DK } else { STEEL });
                }
                c.px(27, 16, STEEL_HI);
                c.px(26, 16, STEEL_HI);
                // 尾羽（三片）
                for (k, dy) in [(0i32, -3i32), (2, 0), (4, 3)] {
                    c.rect(5 + k, 16 + dy, 4, 2, Color::new(0.94, 0.92, 0.84, 1.0));
                    c.px(5 + k, 16 + dy, Color::new(0.66, 0.62, 0.54, 1.0));
                }
                // 帧 1：速度残影
                if f1 {
                    c.rect(2, 14, 4, 1, Color::new(0.9, 0.9, 0.94, 0.35));
                    c.rect(1, 17, 5, 1, Color::new(0.9, 0.9, 0.94, 0.25));
                }
            }
            // ---------------- 1 法术弹 ----------------
            1 => {
                let halo = if f1 { 0.30 } else { 0.20 };
                glow_empty(&mut c, 18, 16, 13, 11, Color::new(0.52, 0.40, 1.0, halo));
                glow_empty(&mut c, 18, 16, 10, 8, Color::new(0.70, 0.58, 1.0, halo * 1.3));
                ellipse(&mut c, 18, 16, 7, 7, Color::new(0.34, 0.22, 0.62, 1.0));
                ellipse(&mut c, 18, 16, 6, 6, Color::new(0.52, 0.36, 0.92, 1.0));
                ellipse(&mut c, 17, 15, 4, 4, Color::new(0.78, 0.66, 1.0, 1.0));
                c.rect(16, 14, 3, 3, WHITE);
                c.px(15, 14, Color::new(0.92, 0.86, 1.0, 1.0));
                // 拖尾（左侧三道，帧 1 更长）
                let tail = if f1 { 9 } else { 6 };
                for i in 0..tail {
                    let a = 0.5 * (1.0 - i as f32 / tail as f32);
                    c.px(11 - i, 16, Color::new(0.60, 0.46, 1.0, a));
                    if i % 2 == 0 {
                        c.px(11 - i, 15, Color::new(0.72, 0.58, 1.0, a * 0.6));
                    }
                }
            }
            // ---------------- 2 圣光弹 ----------------
            2 => {
                let halo = if f1 { 0.34 } else { 0.22 };
                glow_empty(&mut c, 17, 16, 14, 12, Color::new(1.0, 0.92, 0.52, halo));
                glow_empty(&mut c, 17, 16, 10, 9, Color::new(1.0, 0.96, 0.70, halo * 1.4));
                ellipse(&mut c, 17, 16, 7, 7, Color::new(0.86, 0.70, 0.28, 1.0));
                ellipse(&mut c, 17, 16, 5, 5, Color::new(1.0, 0.92, 0.58, 1.0));
                c.rect(15, 14, 4, 4, WHITE);
                // 四向星芒
                let ray = if f1 { 9 } else { 6 };
                for i in 1..ray {
                    let a = 0.55 * (1.0 - i as f32 / ray as f32);
                    c.px(17 + i, 16, Color::new(1.0, 0.97, 0.72, a));
                    c.px(17 - i, 16, Color::new(1.0, 0.97, 0.72, a * 0.8));
                    c.px(17, 16 + i, Color::new(1.0, 0.97, 0.72, a));
                    c.px(17, 16 - i, Color::new(1.0, 0.97, 0.72, a));
                }
                // 十字高光
                c.rect(16, 13, 2, 6, Color::new(1.0, 1.0, 0.92, 0.9));
                c.rect(13, 15, 8, 2, Color::new(1.0, 1.0, 0.92, 0.7));
            }
            // ---------------- 3 敌方火球 ----------------
            _ => {
                let halo = if f1 { 0.28 } else { 0.18 };
                glow_empty(&mut c, 18, 16, 13, 12, Color::new(1.0, 0.42, 0.14, halo));
                glow_empty(&mut c, 18, 16, 9, 9, Color::new(1.0, 0.62, 0.22, halo * 1.3));
                ellipse(&mut c, 18, 16, 7, 7, Color::new(0.56, 0.12, 0.10, 1.0));
                ellipse(&mut c, 18, 16, 6, 6, Color::new(0.92, 0.30, 0.12, 1.0));
                ellipse(&mut c, 17, 15, 4, 4, Color::new(1.0, 0.66, 0.24, 1.0));
                c.rect(16, 14, 3, 3, Color::new(1.0, 0.94, 0.62, 1.0));
                // 焦壳斑点
                c.px(21, 18, Color::new(0.34, 0.08, 0.08, 1.0));
                c.px(16, 20, Color::new(0.34, 0.08, 0.08, 1.0));
                c.px(20, 13, Color::new(0.42, 0.10, 0.08, 1.0));
                // 火焰舌（向左后方，帧 1 更长）
                let tail = if f1 { 11 } else { 7 };
                for i in 0..tail {
                    let a = 0.85 * (1.0 - i as f32 / tail as f32);
                    let spread = (i / 2) as i32;
                    c.px(11 - i, 16 - spread, Color::new(1.0, 0.58, 0.18, a));
                    c.px(11 - i, 16 + spread, Color::new(1.0, 0.46, 0.14, a * 0.8));
                    if i % 3 == 0 {
                        c.px(11 - i, 16, Color::new(1.0, 0.86, 0.44, a));
                    }
                }
            }
        }
        c
    }

    // ════════════════════════════════════════════════════════════════
    // 库房 / 庭院装饰件 HD（pixel-ui 第六轮，最后一批）
    //  · 全部透明底；枢轴统一 = **底边中心**（贴地那头的中心）
    // ════════════════════════════════════════════════════════════════

    /// 酒桶：木条桶身（竖条 + 铁箍三道）+ 桶口内阴影。
    /// 尺寸 **32×40**，枢轴 (16, 40)。
    pub fn barrel() -> Canvas {
        let mut c = Canvas::new(32, 40);
        let stave = Color::new(0.52, 0.35, 0.19, 1.0);
        let stave_d = Color::new(0.38, 0.25, 0.13, 1.0);
        let stave_l = Color::new(0.66, 0.47, 0.26, 1.0);
        let hoop = Color::new(0.34, 0.34, 0.37, 1.0);
        let hoop_l = Color::new(0.60, 0.62, 0.66, 1.0);
        // 接地影
        ellipse(&mut c, 16, 38, 12, 2, Color::new(0.0, 0.0, 0.0, 0.22));
        // 桶身：中间鼓（半椭圆轮廓），竖木条交替明暗
        for y in 7..39 {
            let t = (y - 7) as f32 / 32.0;
            let bulge = (t * std::f32::consts::PI).sin();
            let hw = 10.0 + 4.0 * bulge;
            let x0 = 16 - hw as i32;
            let w = (hw * 2.0) as i32;
            c.rect(x0, y, w.max(1), 1, stave);
            // 竖条缝：每 5px 一条暗缝 + 右侧木条文亮边
            let mut sx = x0 + 4;
            while sx < x0 + w - 2 {
                c.rect(sx, y, 1, 1, stave_d);
                c.rect(sx + 1, y, 1, 1, mixc(stave, stave_l, 0.35));
                sx += 5;
            }
            // 左右缘明暗
            c.px(x0, y, stave_l);
            c.px(x0 + 1, y, mixc(stave, stave_l, 0.5));
            c.px(x0 + w - 1, y, stave_d);
        }
        // 三道铁箍（暗底 + 顶部受光）
        for hy in [11i32, 22, 33] {
            let t = (hy - 7) as f32 / 32.0;
            let bulge = (t * std::f32::consts::PI).sin();
            let hw = 10.0 + 4.0 * bulge;
            let x0 = 16 - hw as i32;
            let w = (hw * 2.0) as i32;
            c.rect(x0, hy, w, 2, hoop);
            c.rect(x0, hy, w, 1, hoop_l);
            c.px(x0, hy, shade(hoop, 1.4));
        }
        // 桶口：椭圆 + 内部阴影（看不见内容物，只有黑）
        ellipse(&mut c, 16, 7, 10, 3, stave_l);
        ellipse(&mut c, 16, 7, 9, 2, shade(stave_d, 0.62));
        ellipse(&mut c, 16, 8, 7, 1, Color::new(0.10, 0.07, 0.05, 1.0));
        c.rect(8, 6, 16, 1, mixc(stave, stave_l, 0.7));
        debug_assert_warm(&c, "barrel");
        c
    }

    /// 水缸：陶质鼓腹 + 双道刻纹 + 缸口水面反光 + 缸底影。
    /// 尺寸 **32×36**，枢轴 (16, 36)。
    pub fn water_jar() -> Canvas {
        let mut c = Canvas::new(32, 36);
        let clay = Color::new(0.62, 0.36, 0.24, 1.0);
        let clay_d = Color::new(0.42, 0.22, 0.15, 1.0);
        let clay_l = Color::new(0.78, 0.50, 0.34, 1.0);
        ellipse(&mut c, 16, 34, 11, 2, Color::new(0.0, 0.0, 0.0, 0.22));
        // 缸身：颈细腹鼓（分段宽度）
        for y in 10..35 {
            let t = (y - 10) as f32 / 24.0;
            // 上段收颈 → 中段鼓 → 底段略收
            let hw = if t < 0.28 {
                6.0 + t / 0.28 * 6.0
            } else if t < 0.78 {
                12.0 - (t - 0.28) / 0.5 * 1.0
            } else {
                11.0 - (t - 0.78) / 0.22 * 3.0
            };
            let x0 = 16 - hw as i32;
            let w = (hw * 2.0) as i32;
            c.rect(x0, y, w.max(1), 1, clay);
            c.px(x0, y, clay_l);
            c.px(x0 + 1, y, mixc(clay, clay_l, 0.55));
            c.px(x0 + w - 1, y, clay_d);
            c.px(x0 + w - 2, y, mixc(clay, clay_d, 0.5));
        }
        // 双道刻纹
        for (y, hw) in [(18i32, 12i32), (27, 11)] {
            c.rect(16 - hw, y, hw * 2, 1, clay_d);
            c.rect(16 - hw, y + 1, hw * 2, 1, mixc(clay, clay_l, 0.45));
        }
        // 缸口 + 水面（暗底 + 两道反光）
        ellipse(&mut c, 16, 10, 6, 2, clay_l);
        ellipse(&mut c, 16, 10, 5, 1, Color::new(0.20, 0.30, 0.38, 1.0));
        c.rect(12, 10, 4, 1, Color::new(0.44, 0.62, 0.72, 1.0));
        c.px(11, 10, Color::new(0.78, 0.90, 0.96, 1.0));
        c.px(17, 10, Color::new(0.32, 0.46, 0.56, 1.0));
        c
    }

    /// 货箱：4 条横板（深缝 + 上缘受光）+ 左右竖向角板 + 四角 L 形铁 + 铆钉 + 顶部盖沿。
    /// 尺寸 **32×32**，枢轴 (16, 32)。
    pub fn crate_box() -> Canvas {
        let mut c = Canvas::new(32, 32);
        let plank = Color::new(0.66, 0.48, 0.26, 1.0);
        let plank_d = Color::new(0.38, 0.25, 0.13, 1.0);
        let plank_l = Color::new(0.82, 0.64, 0.38, 1.0);
        let batten = Color::new(0.56, 0.39, 0.21, 1.0);
        let iron = Color::new(0.30, 0.30, 0.33, 1.0);
        let iron_l = Color::new(0.58, 0.60, 0.64, 1.0);
        ellipse(&mut c, 16, 30, 12, 2, Color::new(0.0, 0.0, 0.0, 0.22));
        // 箱体底 + 4 条横板
        c.rect(4, 6, 24, 24, plank_d);
        let mut y = 7;
        let mut row = 0;
        while y < 29 {
            let body = mixc(plank, plank_l, if row % 2 == 0 { 0.18 } else { 0.02 });
            c.rect(5, y, 22, 5, body);
            c.rect(5, y, 22, 1, lighten(body, 0.20));      // 板上缘受光
            c.rect(5, y + 4, 22, 1, shade(body, 0.60));    // 板下缝
            // 木纹（两段短线）
            c.rect(8, y + 2, 6, 1, mixc(body, plank_d, 0.42));
            c.rect(19, y + 1, 5, 1, mixc(body, plank_d, 0.30));
            row += 1;
            y += 6;
        }
        // 左右竖向角板（比横板深一档，带铆钉）
        for bx0 in [4i32, 25] {
            c.rect(bx0, 7, 3, 22, batten);
            c.rect(bx0, 7, 1, 22, lighten(batten, 0.16));
            c.px(bx0 + 1, 12, iron);
            c.px(bx0 + 1, 20, iron);
        }
        // 四角 L 形铁
        for (cx0, cy0, dx, dy) in [
            (5i32, 7i32, 1i32, 1i32),
            (22, 7, -1, 1),
            (5, 24, 1, -1),
            (22, 24, -1, -1),
        ] {
            for k in 0..5 {
                let x = cx0 + if dx > 0 { k } else { -k };
                let y = cy0 + if dy > 0 { 2 } else { 21 };
                c.px(x, y, iron);
                c.px(x, y + if dy > 0 { -1 } else { 1 }, iron_l);
                let vx = cx0 + if dx > 0 { 2 } else { 21 };
                let vy = cy0 + if dy > 0 { k } else { -k };
                c.px(vx, vy, iron);
                c.px(vx + if dx > 0 { -1 } else { 1 }, vy, iron_l);
            }
        }
        // 顶部盖沿（一条更亮的横板，提示盖子）
        c.rect(4, 5, 24, 2, plank_l);
        c.rect(4, 5, 24, 1, Color::new(0.92, 0.76, 0.48, 1.0));
        c.rect(4, 6, 24, 1, shade(plank_l, 0.80));
        debug_assert_warm(&c, "crate_box");
        c
    }

    /// 晾衣绳（静帧）：两根木桩 + 垂绳 + 4 件衣物 + 夹子。
    /// 尺寸 **32×32**，枢轴 (16, 32)。
    pub fn clothesline() -> Canvas {
        clothesline_frame(0)
    }

    /// 晾衣绳的轻摆帧：frame 0/1/2（衣物下摆左右偏 1px、绳垂度微变）。
    /// 尺寸 **32×32**，枢轴 (16, 32)。
    pub fn clothesline_frame(frame: u8) -> Canvas {
        let mut c = Canvas::new(32, 32);
        let f = (frame % 3) as i32;
        let wood = Color::new(0.46, 0.32, 0.18, 1.0);
        let wood_l = Color::new(0.60, 0.44, 0.26, 1.0);
        let rope = Color::new(0.82, 0.76, 0.62, 1.0);
        ellipse(&mut c, 16, 30, 14, 2, Color::new(0.0, 0.0, 0.0, 0.16));
        // 两根木桩
        for px0 in [1i32, 28] {
            c.rect(px0, 6, 3, 24, wood);
            c.rect(px0, 6, 1, 24, wood_l);
            c.rect(px0 + 2, 6, 1, 24, shade(wood, 0.70));
            c.rect(px0 - 1, 28, 5, 2, shade(wood, 0.84));
        }
        // 垂绳（中间下沉，随帧微变）
        for x in 3..29 {
            let t = (x - 3) as f32 / 26.0;
            let sag = (t * std::f32::consts::PI).sin() * (1.4 + f as f32 * 0.3);
            let y = 7 + sag as i32;
            c.px(x, y, rope);
            c.px(x, y + 1, shade(rope, 0.78));
        }
        // 4 件衣物：(x, 宽, 高, 颜色)
        let cloths = [
            (5i32, 6i32, 10i32, Color::new(0.86, 0.84, 0.76, 1.0)),
            (12, 6, 12, Color::new(0.48, 0.62, 0.82, 1.0)),
            (19, 5, 9, Color::new(0.82, 0.44, 0.38, 1.0)),
            (25, 4, 8, Color::new(0.80, 0.66, 0.38, 1.0)),
        ];
        for (i, (x, w, h, col)) in cloths.iter().enumerate() {
            let t = (*x as f32 - 3.0) / 26.0;
            let sag = (t * std::f32::consts::PI).sin() * (1.4 + f as f32 * 0.3);
            let y0 = 8 + sag as i32;
            let sway = if i % 2 == 0 { f - 1 } else { 1 - f }; // 交替轻摆
            let d = shade(*col, 0.74);
            let l = lighten(*col, 0.14);
            c.rect(*x, y0, *w, *h, *col);
            c.rect(*x, y0, 1, *h, l);
            c.rect(*x + w - 1, y0, 1, *h, d);
            c.rect(*x, y0 + h - 1, *w, 1, d);
            // 下摆随帧偏 1px
            c.rect(*x + sway.max(0), y0 + h, (*w - sway.abs() as i32).max(1), 1, d);
            // 衣褶
            let mut fx = *x + 2;
            while fx < *x + w - 1 {
                c.rect(fx, y0 + 1, 1, *h - 2, mixc(*col, d, 0.45));
                fx += 3;
            }
            // 夹子
            c.rect(*x + w / 2 - 1, y0 - 2, 2, 2, Color::new(0.62, 0.46, 0.28, 1.0));
        }
        c
    }

    /// 草垛：圆顶草堆（椭球轮廓）+ 斜向草秆纹理 + 两道捆绳 + 顶部受光 + 边缘散草。
    /// 尺寸 **32×36**，枢轴 (16, 36)。
    pub fn haystack() -> Canvas {
        let mut c = Canvas::new(32, 36);
        let hay = Color::new(0.84, 0.70, 0.34, 1.0);
        let hay_d = Color::new(0.62, 0.47, 0.21, 1.0);
        let hay_l = Color::new(0.96, 0.86, 0.50, 1.0);
        ellipse(&mut c, 16, 34, 14, 2, Color::new(0.0, 0.0, 0.0, 0.22));
        // 主体：椭球轮廓（下宽上圆）
        for y in 9..35 {
            let ny = (34 - y) as f32 / 26.0; // 0 底 → 1 顶
            let hw = 13.0 * (1.0 - ny * ny).sqrt().max(0.18);
            let x0 = 16 - hw as i32;
            let w = ((hw * 2.0) as i32).max(1);
            c.rect(x0, y, w, 1, hay);
            // 左右缘：左侧受光、右侧压暗
            c.px(x0, y, hay_l);
            c.px(x0 + 1, y, mixc(hay, hay_l, 0.45));
            c.px(x0 + w - 1, y, hay_d);
        }
        // 草秆纹理：斜向 1px 短划，按行交替方向（左倾/右倾）
        for i in 0..90 {
            let x = 3 + (rnd01(i, 3, 31) * 26.0) as i32;
            let y = 10 + (rnd01(i, 7, 37) * 23.0) as i32;
            // 只画在垛体内
            if c.img.get_pixel(x as u32, y as u32).a < 0.5 {
                continue;
            }
            let dir = if (y / 4) % 2 == 0 { 1 } else { -1 };
            let col = if i % 4 == 0 { hay_l } else if i % 3 == 0 { hay_d } else { mixc(hay, hay_d, 0.35) };
            c.px(x, y, col);
            c.px(x + dir, y - 1, col);
            if i % 5 == 0 {
                c.px(x + dir * 2, y - 2, mixc(hay, col, 0.6));
            }
        }
        // 顶部受光块
        ellipse(&mut c, 14, 12, 6, 3, hay_l);
        ellipse(&mut c, 15, 11, 4, 2, Color::new(1.0, 0.92, 0.60, 1.0));
        // 两道捆绳（断续，不要整条硬线）
        for (yy, hw) in [(23i32, 13i32), (28, 12)] {
            let mut x = 16 - hw;
            while x < 16 + hw {
                if (x / 3) % 2 == 0 {
                    c.rect(x, yy, 2, 1, Color::new(0.54, 0.41, 0.22, 1.0));
                }
                x += 2;
            }
        }
        // 边缘散草（轮廓外 1~2px 挑出的草茎）
        for i in 0..12 {
            let x = 3 + (rnd01(i, 11, 41) * 26.0) as i32;
            let y = 12 + (rnd01(i, 13, 43) * 20.0) as i32;
            let dir = if i % 2 == 0 { -1 } else { 1 };
            c.px(x + dir * 2, y - 1, hay_l);
            c.px(x + dir * 3, y - 2, hay_d);
        }
        debug_assert_warm(&c, "haystack");
        c
    }

    /// 路灯柱：石基 + 木柱 + 铁灯架 + 暖光灯芯（带柔光晕）。
    /// 尺寸 **32×48**，枢轴 (16, 48)。
    pub fn lamp_post() -> Canvas {
        let mut c = Canvas::new(32, 48);
        let wood = Color::new(0.44, 0.31, 0.19, 1.0);
        let wood_l = Color::new(0.58, 0.42, 0.26, 1.0);
        let iron = Color::new(0.28, 0.28, 0.31, 1.0);
        let iron_l = Color::new(0.54, 0.55, 0.60, 1.0);
        let glass = Color::new(1.0, 0.86, 0.46, 1.0);
        let stone = Color::new(0.52, 0.50, 0.47, 1.0);
        let stone_d = Color::new(0.34, 0.33, 0.31, 1.0);
        // 接地影 + 石基
        ellipse(&mut c, 16, 46, 11, 2, Color::new(0.0, 0.0, 0.0, 0.22));
        c.rect(8, 42, 16, 5, stone);
        c.rect(8, 42, 16, 1, lighten(stone, 0.20));
        c.rect(8, 46, 16, 1, stone_d);
        // 木柱
        c.rect(14, 16, 4, 27, wood);
        c.rect(14, 16, 1, 27, wood_l);
        c.rect(17, 16, 1, 27, shade(wood, 0.70));
        // 柱箍
        for hy in [22i32, 32, 40] {
            c.rect(13, hy, 6, 1, iron);
            c.px(13, hy, iron_l);
        }
        // 灯罩：上盖（梯形）+ 玻璃 + 下托
        c.rect(11, 5, 10, 2, iron);
        c.rect(12, 7, 8, 9, glass);
        // 暖光渐变（上亮下暖）
        for y in 7..16 {
            let t = (y - 7) as f32 / 9.0;
            c.rect(12, y, 8, 1, mixc(Color::new(1.0, 0.96, 0.74, 1.0), glass, t));
        }
        // 灯芯
        c.rect(15, 9, 2, 5, Color::new(1.0, 0.99, 0.86, 1.0));
        c.px(15, 8, WHITE);
        // 铁框架（四角竖筋 + 横档）
        for fx in [11i32, 19] {
            c.rect(fx, 7, 2, 9, iron);
            c.px(fx, 7, iron_l);
        }
        c.rect(11, 15, 10, 1, iron);
        c.rect(11, 16, 10, 1, iron_l);
        // 顶帽 + 顶珠
        c.rect(10, 3, 12, 2, iron);
        c.rect(10, 3, 12, 1, iron_l);
        c.rect(14, 1, 4, 2, iron);
        c.px(15, 0, Color::new(1.0, 0.94, 0.60, 1.0));
        // 柔光晕（只画在透明处）
        glow_empty(&mut c, 16, 11, 13, 11, Color::new(1.0, 0.88, 0.44, 0.10));
        glow_empty(&mut c, 16, 11, 9, 8, Color::new(1.0, 0.92, 0.56, 0.14));
        c
    }

    // ---------------------------------------------------------------- 库房/庭院 补充件

    /// 道具类自检：不允许出现 1px 极值（纯白 lum>0.92 / 纯黑 lum<0.07）。
    fn debug_assert_prop_no_hard(c: &Canvas, name: &str) {
        #[cfg(debug_assertions)]
        {
            let mut bad = 0;
            for y in 0..c.h {
                for x in 0..c.w {
                    let p = c.img.get_pixel(x as u32, y as u32);
                    if p.a < 0.5 {
                        continue;
                    }
                    let l = 0.299 * p.r + 0.587 * p.g + 0.114 * p.b;
                    if l > 0.92 || l < 0.07 {
                        bad += 1;
                    }
                }
            }
            debug_assert!(bad == 0, "道具 {name} 出现 {bad} 个极值像素（不许 1px 纯白/纯黑）");
        }
        #[cfg(not(debug_assertions))]
        {
            let _ = (c, name);
        }
    }

    /// 攀爬藤 / 常春藤（贴墙）：主藤波浪上升 + 侧枝 + 三档绿叶 + 卷须。
    /// 尺寸 **32×48**，透明底，枢轴 = **底边中心 (16, 48)**。
    /// `lit = true` 时给一半叶子加受光边（亮度只抬 ~2%，不改变整体明度）。
    pub fn climb(lit: bool) -> Canvas {
        let mut c = Canvas::new(32, 48);
        let stem = Color::new(0.34, 0.46, 0.22, 1.0);
        let stem_l = Color::new(0.46, 0.60, 0.30, 1.0);
        let leaf_d = Color::new(0.18, 0.36, 0.18, 1.0);
        let leaf_m = Color::new(0.26, 0.50, 0.24, 1.0);
        let leaf_l = if lit {
            Color::new(0.42, 0.66, 0.32, 1.0)
        } else {
            Color::new(0.38, 0.61, 0.30, 1.0)
        };
        // 主藤：左右摆动的 2px 竖茎（底部略粗）
        for y in 2..48 {
            let t = (47 - y) as f32 / 45.0;
            let sway = (t * std::f32::consts::TAU * 1.6).sin() * 4.0;
            let x = 16 + sway.round() as i32;
            let w = if t < 0.25 { 3 } else { 2 };
            c.rect(x, y, w, 1, stem);
            c.px(x, y, stem_l);
            if y % 9 == 0 {
                c.px(x + w, y, shade(stem, 0.82)); // 节
            }
        }
        // 侧枝 + 叶片（左右交替）
        let mut y = 6;
        let mut side = 1i32;
        let mut n = 0i32;
        while y < 45 {
            let t = (47 - y) as f32 / 45.0;
            let sway = (t * std::f32::consts::TAU * 1.6).sin() * 4.0;
            let bx = 16 + sway.round() as i32;
            let bl = 3 + (n % 3);
            let tx = bx + side * bl;
            line_px(&mut c, bx, y, tx, y - bl / 2, stem);
            // 叶：带尖心形（暗底 → 中间调 → 受光边 + 叶尖 + 叶柄缺口）
            let (lx, ly) = (tx + side, y - bl / 2 - 2);
            let r = 2 + (n % 2);
            ellipse(&mut c, lx, ly, r + 1, r, leaf_d);
            ellipse(&mut c, lx, ly, r, (r - 1).max(1), leaf_m);
            ellipse(&mut c, lx - side, ly - 1, (r - 1).max(1), 1, leaf_l);
            c.px(lx + side * r, ly + r - 1, leaf_d); // 叶尖
            c.px(lx + side * (r + 1), ly + r - 2, leaf_d);
            c.px(lx, ly - r - 1, leaf_m); // 叶尖朝上的一点
            c.px(lx - side, ly + r, shade(leaf_m, 0.86)); // 叶柄缺口
            // 卷须（1px 小钩）
            if n % 2 == 0 {
                c.px(tx + side * 2, y - bl / 2 + 1, stem_l);
                c.px(tx + side * 3, y - bl / 2, stem_l);
            }
            side = -side;
            n += 1;
            y += 6 + (n % 2);
        }
        debug_assert_prop_no_hard(&c, "climb");
        c
    }

    /// 麻袋 / 粮袋：鼓腹 + 布纹 + 束口麻绳 + 袋口翻边 + 底部暗影。
    /// 尺寸 **32×32**，透明底，枢轴 = **底边中心 (16, 32)**。
    pub fn sack() -> Canvas {
        let mut c = Canvas::new(32, 32);
        let burlap = Color::new(0.70, 0.60, 0.40, 1.0);
        let burlap_d = Color::new(0.52, 0.44, 0.28, 1.0);
        let burlap_l = Color::new(0.82, 0.72, 0.50, 1.0);
        let rope = Color::new(0.60, 0.47, 0.28, 1.0);
        // 接地暗影
        ellipse(&mut c, 16, 30, 11, 2, Color::new(0.0, 0.0, 0.0, 0.22));
        // 袋身：上窄下宽的鼓腹
        for y in 12..31 {
            let t = (y - 12) as f32 / 19.0;
            let hw = 6.0 + t * 5.0 - t * t * 1.5;
            let x0 = 16 - hw as i32;
            let w = (hw * 2.0) as i32;
            c.rect(x0, y, w.max(1), 1, burlap);
            c.px(x0, y, burlap_l);
            c.px(x0 + 1, y, mixc(burlap, burlap_l, 0.5));
            c.px(x0 + w - 1, y, burlap_d);
        }
        // 布纹：2px 交叉格 + 竖向褶皱
        for y in (13..31).step_by(2) {
            for x in (3..29).step_by(2) {
                if c.img.get_pixel(x as u32, y as u32).a > 0.5 {
                    c.px(x, y, mixc(burlap, burlap_d, 0.35));
                }
            }
        }
        for fx in [11i32, 16, 21] {
            c.rect(fx, 14, 1, 16, mixc(burlap, burlap_d, 0.55));
        }
        // 束口：收紧的颈部 + 翻边 + 麻绳两圈 + 绳头
        for y in 8..13 {
            let t = (y - 8) as f32 / 5.0;
            let hw = 4.0 + t * 3.0;
            let x0 = 16 - hw as i32;
            c.rect(x0, y, (hw * 2.0) as i32, 1, if y < 10 { burlap_l } else { burlap });
        }
        c.rect(10, 8, 13, 2, burlap_l); // 翻边
        c.rect(10, 10, 13, 1, burlap_d);
        c.rect(11, 11, 11, 2, rope);
        c.rect(11, 11, 11, 1, lighten(rope, 0.18));
        c.rect(11, 13, 11, 1, shade(rope, 0.78));
        c.px(22, 12, rope);
        c.px(23, 13, shade(rope, 0.86));
        c.px(22, 14, rope);
        // 袋口上方的一点内容物（粮粒感，不用纯白）
        c.rect(13, 7, 6, 1, Color::new(0.86, 0.78, 0.52, 1.0));
        c.px(14, 6, Color::new(0.80, 0.72, 0.46, 1.0));
        debug_assert_prop_no_hard(&c, "sack");
        c
    }

    /// 小木箱：更小、无角铁、只有上下两道箍（与 `crate_box` 区分）。
    /// 尺寸 **32×28**，透明底，枢轴 = **底边中心 (16, 28)**。
    pub fn crate_small() -> Canvas {
        let mut c = Canvas::new(32, 28);
        let plank = Color::new(0.66, 0.50, 0.30, 1.0);
        let plank_d = Color::new(0.44, 0.31, 0.18, 1.0);
        let plank_l = Color::new(0.80, 0.63, 0.40, 1.0);
        let band = Color::new(0.52, 0.40, 0.24, 1.0);
        ellipse(&mut c, 16, 26, 10, 2, Color::new(0.0, 0.0, 0.0, 0.20));
        // 箱体（3 条横板）
        c.rect(6, 5, 20, 21, plank_d);
        let mut y = 6;
        while y < 25 {
            let body = mixc(plank, plank_l, if (y / 6) % 2 == 0 { 0.16 } else { 0.02 });
            c.rect(6, y, 20, 5, body);
            c.rect(6, y, 20, 1, lighten(body, 0.18));
            c.rect(6, y + 4, 20, 1, shade(body, 0.66));
            c.rect(9, y + 2, 6, 1, mixc(body, plank_d, 0.40));
            y += 6;
        }
        // 左右边条
        c.rect(6, 5, 2, 21, plank_l);
        c.rect(24, 5, 2, 21, plank_d);
        // 上下两道箍（木条，不是铁）
        for by in [8i32, 20] {
            c.rect(5, by, 22, 2, band);
            c.rect(5, by, 22, 1, lighten(band, 0.16));
            c.rect(5, by + 1, 22, 1, shade(band, 0.80));
        }
        // 盖沿
        c.rect(5, 4, 22, 2, plank_l);
        c.rect(5, 4, 22, 1, Color::new(0.88, 0.72, 0.48, 1.0));
        debug_assert_prop_no_hard(&c, "crate_small");
        c
    }
}
