//! 方块合批器（最终版）：收集方块 → 逐块 `draw_cube` 提交。
//!
//! 踩过的两个坑（都记在这里，避免以后重复踩）：
//! 1. macroquad 默认单次 drawcall 只有 10000 顶点 / 5000 索引，超出会被**静默截断**
//!    → 世界里缺块、玩家模型被整段切掉。已在 `window_conf()` 把容量提到 60000/90000。
//! 2. 自己拼 Vertex/indices 再 `draw_mesh`，在同一帧紧跟世界 chunk mesh 提交时会出索引偏移，
//!    表现为屏幕上出现巨大的畸形三角面。`draw_cube` 是 macroquad 官方路径，稳定。
//!
//! 性能：draw_cube 每次一个方块，实测怪物 24 只时约 500 次/帧，Xvfb 软件渲染仍 30fps+；
//! 真机 GPU 更快。用 MAX_CUBES 兜底，避免异常状态把单帧提交量打爆。

use macroquad::prelude::*;

/// 单帧最多提交的方块数（防爆兜底）
const MAX_CUBES: usize = 2400;

pub struct Batch {
    cubes: Vec<(Vec3, Vec3, Color)>,
    pub calls: usize,
}

impl Batch {
    pub fn new() -> Self {
        Self {
            cubes: Vec::with_capacity(1024),
            calls: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.cubes.len()
    }

    /// 一个轴对齐方块（size 为完整边长）
    pub fn cube(&mut self, pos: Vec3, size: Vec3, c: Color) {
        if c.a <= 0.01 || self.cubes.len() >= MAX_CUBES {
            return;
        }
        if !pos.x.is_finite() || !pos.y.is_finite() || !pos.z.is_finite() {
            return;
        }
        self.cubes.push((pos, size, c));
    }

    pub fn flush(&mut self) {
        for (p, s, c) in self.cubes.drain(..) {
            draw_cube(p, s, None, c);
            self.calls += 1;
        }
    }
}
