//! 光源采集层（供 GPU 2D 屏幕空间多光源使用）。
//!
//! 设计目标：**纯逻辑、零渲染调用、零额外依赖**。每帧从 `Game` 状态里重建一份紧凑的
//! 灯光列表（位置为世界像素坐标 = tile 坐标 × `art::TILE`），交给 shader 做最多
//! `MAX_LIGHTS` 盏灯的累加。
//!
//! 关键约束（防止每帧内存抖动）：
//! - `items` 在 `new()` 里一次 `with_capacity(MAX_LIGHTS)`，之后只 `clear()` + `push()`；
//! - 各类"最近 N 个"用栈上的 [`NearN`] 固定数组做插入排序，不额外分配；
//! - 总数硬上限 `MAX_LIGHTS`，`push` 里先判容量，末尾再截断一次兜底。
//!
//! 优先级（由前到后，`items[0]` 永远是玩家光）：
//! 1. 玩家随身光 2. 命中光爆（技能/暴击，0.18s） 3. 真实光源实体（村庄路灯 + 火把）
//! 4. BOSS 5. 投射物/技能弹 6. 传送门 7. 宝箱
//! 8. 夜间/洞穴补光 9. 怪物眼睛微光
//! 越靠后的越先被上限丢掉。
//!
//! 光源数据全部来自 `Game` 的真实实体（`g.torches` / `g.flashes` / `Monster::enraged`），
//! 不再有"按村庄中心猜窗户位置"的偏移表。

use macroquad::prelude::{vec2, Color, Vec2, Vec3};

use crate::art::TILE;
use crate::game::{AiState, Game, MonsterKind, ATK_ARROW, ATK_BOLT, ATK_HOLY};

/// 单帧最多交给 shader 的光源数
pub const MAX_LIGHTS: usize = 48;

/// 1 tile 对应的世界像素数
const TILE_PX: f32 = TILE as f32;

/// 一盏灯
#[derive(Clone, Copy, Debug)]
pub struct Light {
    /// 世界像素坐标
    pub pos: Vec2,
    /// 半径（世界像素）
    pub radius: f32,
    /// 颜色；`a` 当作强度，rgb 允许 > 1 表示过曝
    pub color: Color,
    /// 0..1 闪烁相位（shader 可直接做 `0.85 + 0.15 * flicker`）
    pub flicker: f32,
}

impl Light {
    #[inline]
    fn new(x: f32, z: f32, radius: f32, color: Color, flicker: f32) -> Light {
        Light {
            pos: vec2(x, z),
            radius,
            color,
            flicker,
        }
    }
}

/// 每帧交给渲染层的光照数据
pub struct Lights {
    pub items: Vec<Light>,
    pub ambient: Color,
    pub sun: Color,
    pub sun_dir: Vec2,
}

impl Default for Lights {
    fn default() -> Self {
        Self::new()
    }
}

impl Lights {
    pub fn new() -> Self {
        Self {
            items: Vec::with_capacity(MAX_LIGHTS),
            ambient: Self::ambient_for(0.25),
            sun: Color::new(1.0, 0.94, 0.80, 1.0),
            sun_dir: vec2(0.0, -1.0),
        }
    }

    /// 每帧重建灯光列表（不分配新内存）
    pub fn collect(&mut self, g: &Game) {
        self.items.clear();

        let pp = g.player.pos;
        let px = pp.x * TILE_PX;
        let pz = pp.z * TILE_PX;
        let daylight = g.daylight();
        // 夜晚强度 0..1（白天为 0）
        // 分母是"1 − 地板"（地板抬到 0.27 后若仍除 0.82，午夜灯会白掉 11%）
        let night_k = ((1.0 - daylight) / (1.0 - super::DAYLIGHT_FLOOR)).clamp(0.0, 1.0);
        // 路灯专用亮度：黄昏开始点、天亮熄灭（阈值比 night_k 松，日落后几秒就该亮）
        let lamp_k = ((0.78 - daylight) / 0.30).clamp(0.0, 1.0);
        let t = g.time;

        // ---- 环境光 / 太阳 ----
        self.ambient = Self::ambient_for(g.day);
        self.sun = Color::new(daylight, 0.94 * daylight, 0.80 * daylight, 1.0);
        let sun_ang = (g.day - 0.25) * std::f32::consts::TAU;
        let sd = vec2(sun_ang.cos() * 0.8, sun_ang.sin() * 0.45);
        self.sun_dir = if sd.length() > 0.001 {
            sd.normalize()
        } else {
            vec2(0.0, -1.0)
        };

        // ---- 槽 0：玩家随身光（暖白，半径随武器等级微增）----
        let wl = g.player.weapon_lv.min(12) as f32;
        let tint = g.player.class.color();
        self.push(Light::new(
            px,
            pz,
            5.2 * TILE_PX + wl * 0.25 * TILE_PX,
            Color::new(1.05 + tint.r * 0.10, 0.98 + tint.g * 0.06, 0.86 + tint.b * 0.10, 1.0),
            flick(t, 1),
        ));

        // ---- 槽 1..：命中光爆（技能/普攻，0.18s，radius 2 → 9 格扩张 + 强度衰减）----
        // 暴击会额外叠一层白光（`strong`，强度 1.6），走同一套 shader。
        // 光爆白天也要可见（它是"打击感"，不是照明），所以不按昼夜筛选。
        let flash_max_d2 = sq(40.0 * TILE_PX);
        for (i, f) in g.flashes.iter().enumerate() {
            if dist2(f.pos, pp) > flash_max_d2 {
                continue;
            }
            let ft = f.t();
            if ft >= 1.0 {
                continue;
            }
            // 2 → 9 格扩张；强度按 (1-t)^1.5 衰减，暴击层基础强度 1.6
            let radius = (2.0 + 7.0 * ft) * TILE_PX;
            let k = (1.0 - ft).powf(1.5);
            let base = if f.strong { 1.6 } else { 1.0 };
            self.push(Light::new(
                f.pos.x * TILE_PX,
                f.pos.z * TILE_PX,
                radius,
                Color::new(
                    (f.color.r * base * k).min(2.4),
                    (f.color.g * base * k).min(2.4),
                    (f.color.b * base * k).min(2.4),
                    (f.color.a * base * k).clamp(0.0, 1.0),
                ),
                flick(t, 900 + i as u32),
            ));
        }

        // ---- 真实光源实体：村庄路灯（夜间亮/白天灭）+ 玩家火把（最近 10 盏）----
        // 位置来自 `g.torches`（确定性布局 / 玩家放置），不再靠窗户偏移表猜。
        {
            let mut near_torch = NearN::new(10, 40.0, 30.0);
            for (i, tr) in g.torches.iter().enumerate() {
                if tr.lamp && lamp_k <= 0.02 {
                    continue; // 白天路灯熄灭
                }
                near_torch.offer(dist2(tr.pos, pp), i);
            }
            for k in 0..near_torch.len() {
                let idx = near_torch.get(k);
                let tr = &g.torches[idx];
                let fuel = tr.fuel();
                let warm = 1.0 - tr.tint_k();
                // 路灯：1.0 强度只在夜里；火把：越烧越弱（fuel 1 → 0.35 底噪）
                let power = if tr.lamp {
                    0.95 * lamp_k
                } else {
                    (0.42 + 0.58 * fuel) * (0.55 + 0.45 * night_k).max(0.35)
                };
                if power <= 0.02 {
                    continue;
                }
                let radius = if tr.lamp { 3.0 } else { 2.6 + 0.5 * fuel } * TILE_PX;
                self.push(Light::new(
                    tr.pos.x * TILE_PX,
                    tr.pos.z * TILE_PX,
                    radius,
                    Color::new(
                        (1.30 * warm + 0.55 * (1.0 - warm)) * power,
                        (0.80 * warm + 0.85 * (1.0 - warm)) * power,
                        (0.36 * warm + 1.15 * (1.0 - warm)) * power,
                        (0.55 + 0.45 * lamp_k.max(night_k)) * if tr.lamp { 1.0 } else { 0.95 },
                    ),
                    flick(t, tr.seed),
                ));
            }
        }

        // ---- BOSS：红色强光，狂暴（真实字段 `enraged`）更亮更红更大 ----
        let boss_max_d2 = sq(60.0 * TILE_PX);
        for m in g.monsters.iter() {
            if m.kind != MonsterKind::Boss || m.state == AiState::Dead {
                continue;
            }
            if dist2(m.pos, pp) > boss_max_d2 {
                continue;
            }
            let enraged = m.enraged;
            let scale = (m.size / 2.1).clamp(0.8, 1.8);
            self.push(Light::new(
                m.pos.x * TILE_PX,
                m.pos.z * TILE_PX,
                (if enraged { 11.0 } else { 7.5 }) * TILE_PX * scale,
                if enraged {
                    Color::new(1.75, 0.30, 0.20, 1.0)
                } else {
                    Color::new(0.95, 0.28, 0.26, 0.85)
                },
                flick(t, m.id),
            ));
        }

        // ---- 投射物：火球橙 / 箭矢淡 / 法术弹蓝 / 圣光金（最多 12）----
        let mut n_proj = 0usize;
        let proj_max_d2 = sq(52.0 * TILE_PX);
        for p in g.projectiles.iter() {
            if n_proj >= 12 {
                break;
            }
            if dist2(p.pos, pp) > proj_max_d2 {
                continue;
            }
            let (radius, color) = match p.kind {
                ATK_ARROW => (1.0, Color::new(0.90, 0.95, 0.78, 0.45)),
                ATK_BOLT => (2.1, Color::new(0.42, 0.62, 1.20, 0.80)),
                ATK_HOLY => (2.4, Color::new(1.15, 1.02, 0.62, 0.85)),
                // 0 = 敌方火球
                _ => (2.3, Color::new(1.25, 0.58, 0.22, 0.90)),
            };
            self.push(Light::new(
                p.pos.x * TILE_PX,
                p.pos.z * TILE_PX,
                radius * TILE_PX,
                color,
                flick(t, 700 + n_proj as u32),
            ));
            n_proj += 1;
        }

        // ---- 传送门：紫色强光（全部，最多 4）----
        let portal_max_d2 = sq(70.0 * TILE_PX);
        let mut n_portal = 0usize;
        for p in g.portals.iter() {
            if n_portal >= 4 || dist2(p.pos, pp) > portal_max_d2 {
                continue;
            }
            self.push(Light::new(
                p.pos.x * TILE_PX,
                p.pos.z * TILE_PX,
                5.0 * TILE_PX,
                Color::new(0.72, 0.34, 1.35, 0.95),
                flick(t, 400 + n_portal as u32),
            ));
            n_portal += 1;
        }

        // ---- 宝箱（未开，金色微光，最近 6）----
        let mut near_chest = NearN::new(6, 40.0, 32.0);
        for (i, c) in g.chests.iter().enumerate() {
            if c.opened {
                continue;
            }
            near_chest.offer(dist2(c.pos, pp), i);
        }
        for k in 0..near_chest.len() {
            let c = &g.chests[near_chest.get(k)];
            self.push(Light::new(
                c.pos.x * TILE_PX,
                c.pos.z * TILE_PX,
                2.4 * TILE_PX,
                Color::new(1.20, 0.88, 0.32, 0.55),
                flick(t, 300 + k as u32),
            ));
        }

        // ---- 洞里的矿脉（未采，青蓝冷光，最近 6）----
        // 洞穴环境光很暗，矿脉本体是洞壁上的 Crystal/Glow 方块：不给光就几乎看不见。
        // 这盏光是"洞里能一眼看到矿"的主要手段（渲染路径不需要额外动手）。
        let mut near_lode = NearN::new(6, 40.0, 30.0);
        for (i, l) in g.lodes.iter().enumerate() {
            near_lode.offer(dist2(l.pos, pp), i);
        }
        for k in 0..near_lode.len() {
            let l = &g.lodes[near_lode.get(k)];
            self.push(Light::new(
                l.pos.x * TILE_PX,
                l.pos.z * TILE_PX,
                3.4 * TILE_PX,
                Color::new(0.55, 1.10, 1.65, 1.00),
                flick(t, 800 + k as u32),
            ));
        }

        // ---- 夜间 / 洞穴补光 ----
        if night_k > 0.05 {
            self.push(Light::new(
                px,
                pz,
                9.0 * TILE_PX,
                Color::new(0.30, 0.42, 0.85, 0.42 * night_k),
                flick(t, 11),
            ));
        }
        // 头顶被实心方块压住 ≈ 洞穴/室内
        let head_y = (pp.y + 2.2) as i32;
        let in_cave = g
            .world
            .block(pp.x.floor() as i32, head_y, pp.z.floor() as i32)
            .solid();
        if in_cave {
            self.push(Light::new(
                px,
                pz,
                6.0 * TILE_PX,
                Color::new(0.24, 0.34, 0.72, 0.55),
                flick(t, 13),
            ));
        }

        // ---- 怪物眼睛微光（最近 6 只，强度低）----
        let mut near_eye = NearN::new(6, 26.0, 18.0);
        for (i, m) in g.monsters.iter().enumerate() {
            if m.state == AiState::Dead {
                continue;
            }
            near_eye.offer(dist2(m.pos, pp), i);
        }
        for k in 0..near_eye.len() {
            let m = &g.monsters[near_eye.get(k)];
            let base = m.kind.color();
            self.push(Light::new(
                m.pos.x * TILE_PX,
                m.pos.z * TILE_PX,
                0.85 * TILE_PX * (0.8 + m.size * 0.2),
                Color::new(
                    (base.r * 0.6 + 0.55).min(1.6),
                    (base.g * 0.4 + 0.12).min(1.6),
                    (base.b * 0.4 + 0.10).min(1.6),
                    0.22,
                ),
                flick(t, 500 + k as u32),
            ));
        }

        // 兜底截断（正常情况下 push 已经卡住容量，这里只是双保险）
        if self.items.len() > MAX_LIGHTS {
            self.items.truncate(MAX_LIGHTS);
        }
    }

    /// 昼夜相位 0..1 → 环境光（夜：深蓝；晨昏：紫棕；白天：近白）
    pub fn ambient_for(day_phase: f32) -> Color {
        let p = if day_phase.is_finite() {
            day_phase.rem_euclid(1.0)
        } else {
            0.25
        };
        // 与 Game::daylight() 同一曲线（地板读 crate::game::DAYLIGHT_FLOOR），保证逻辑/渲染一致
        let s = (p * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2).sin();
        let d = (super::DAYLIGHT_FLOOR + (1.0 - super::DAYLIGHT_FLOOR) * ((s + 1.0) * 0.5))
            .clamp(0.0, 1.0);

        const NIGHT: [f32; 3] = [0.13, 0.17, 0.32];
        const DUSK: [f32; 3] = [0.52, 0.40, 0.42];
        const DAY: [f32; 3] = [0.86, 0.90, 0.98];
        let (a, b, k) = if d < 0.5 {
            (NIGHT, DUSK, d / 0.5)
        } else {
            (DUSK, DAY, (d - 0.5) / 0.5)
        };
        Color::new(
            a[0] + (b[0] - a[0]) * k,
            a[1] + (b[1] - a[1]) * k,
            a[2] + (b[2] - a[2]) * k,
            1.0,
        )
    }

    /// 压入一盏灯（超过上限直接丢弃 = 丢最不重要的）
    #[inline]
    fn push(&mut self, l: Light) {
        if self.items.len() < MAX_LIGHTS {
            self.items.push(l);
        }
    }

    /// 已有灯数
    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

// ------------------------------------------------------------------ 工具

#[inline]
fn sq(v: f32) -> f32 {
    v * v
}

/// XZ 平方距离（tile 单位，避免 sqrt）
#[inline]
fn dist2(a: Vec3, b: Vec3) -> f32 {
    let (dx, dz) = (a.x - b.x, a.z - b.z);
    dx * dx + dz * dz
}

/// 确定性闪烁相位 0..1（同 seed 同一时刻结果一致，便于确定性回放/截图对比）
#[inline]
fn flick(t: f32, seed: u32) -> f32 {
    let s = seed as f32;
    let phase = (s * 0.618_034).rem_euclid(1.0) * std::f32::consts::TAU;
    let speed = 2.0 + ((seed % 7) as f32) * 0.31;
    ((t * speed + phase).sin() * 0.5 + 0.5).clamp(0.0, 1.0)
}

/// 栈上的「最近 N 个」选择器（插入排序，零分配）
struct NearN {
    cap: usize,
    n: usize,
    d2: [f32; 16],
    idx: [usize; 16],
    max_d2: f32,
}

impl NearN {
    /// `cap` 最多 16；`max_dist`/`soft_dist` 为 tile 单位（soft 只是语义提示，不参与筛选）
    fn new(cap: usize, max_dist: f32, _soft_dist: f32) -> Self {
        let cap = cap.clamp(1, 16);
        let max_d2 = sq(max_dist);
        Self {
            cap,
            n: 0,
            d2: [f32::MAX; 16],
            idx: [0; 16],
            max_d2,
        }
    }

    fn offer(&mut self, d2: f32, idx: usize) {
        if !d2.is_finite() || d2 > self.max_d2 {
            return;
        }
        if self.n == self.cap && d2 >= self.d2[self.cap - 1] {
            return;
        }
        let mut pos = if self.n < self.cap { self.n } else { self.cap - 1 };
        while pos > 0 && self.d2[pos - 1] > d2 {
            if pos < self.cap {
                self.d2[pos] = self.d2[pos - 1];
                self.idx[pos] = self.idx[pos - 1];
            }
            pos -= 1;
        }
        self.d2[pos] = d2;
        self.idx[pos] = idx;
        if self.n < self.cap {
            self.n += 1;
        }
    }

    #[inline]
    fn len(&self) -> usize {
        self.n
    }

    #[inline]
    fn get(&self, k: usize) -> usize {
        self.idx[k]
    }
}

// ------------------------------------------------------------------ 自检

/// 编译期自检（不参与运行时）：用一个真实 `Game` 验证采集不变量。
/// 只保证能编过；需要跑的话在测试环境里直接调用即可。
#[allow(dead_code)]
pub fn selftest() {
    let g = Game::new(0x5EED_2026);
    let mut lights = Lights::new();
    let cap = lights.items.capacity();

    lights.collect(&g);
    assert!(lights.len() >= 1, "至少要有玩家光");
    assert!(lights.len() <= MAX_LIGHTS, "灯数必须 <= MAX_LIGHTS");

    // 0 号槽必须是玩家光
    let want = vec2(g.player.pos.x * TILE_PX, g.player.pos.z * TILE_PX);
    assert!((lights.items[0].pos - want).length() < 0.01, "items[0] 必须是玩家光");

    // 连跑几帧：数量不增长、容量不抖动
    for _ in 0..4 {
        lights.collect(&g);
        assert!(lights.len() <= MAX_LIGHTS);
    }
    assert_eq!(lights.items.capacity(), cap, "不允许每帧扩容");

    // 夜间环境光必须比白天暗
    let day = Lights::ambient_for(0.25);
    let night = Lights::ambient_for(0.85);
    let lum = |c: Color| c.r + c.g + c.b;
    assert!(lum(night) < lum(day), "夜间 ambient 必须比白天暗");

    // 太阳方向必须是单位向量
    assert!((lights.sun_dir.length() - 1.0).abs() < 0.01, "sun_dir 必须归一化");
}

// ------------------------------------------------------------------ 测试

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::{Monster, MonsterKind, AiState, TORCH_CAP, TORCH_LIFE};
    use macroquad::prelude::vec3;

    fn game(seed: u64) -> Game {
        Game::new(seed)
    }

    /// 村庄路灯：3~5 盏，同种子布局完全一致
    #[test]
    fn village_lamps_deterministic() {
        let a = game(0x5EED_2026);
        let b = game(0x5EED_2026);
        let la: Vec<_> = a.torches.iter().filter(|t| t.lamp).collect();
        let lb: Vec<_> = b.torches.iter().filter(|t| t.lamp).collect();
        assert!(la.len() >= 3 && la.len() <= 5, "路灯数量应为 3..=5，实得 {}", la.len());
        for t in la.iter() {
            let above = a.world.block(t.pos.x.floor() as i32, t.pos.y as i32 + 2, t.pos.z.floor() as i32);
            assert!(!above.solid(), "路灯必须露天（头顶实心块会把它埋进房子）");
        }
        println!("[lamp] {:?}", la.iter().map(|t| (t.pos.x, t.pos.z)).collect::<Vec<_>>());
        assert_eq!(la.len(), lb.len());
        for (x, y) in la.iter().zip(lb.iter()) {
            assert!((x.pos.x - y.pos.x).abs() < 1e-4 && (x.pos.z - y.pos.z).abs() < 1e-4, "同种子必须同布局");
        }
        // 不同种子 → 布局不同（至少不超过 1 盏完全同位置）
        let c = game(0x1122_3344);
        let lc: Vec<_> = c.torches.iter().filter(|t| t.lamp).collect();
        let same = la
            .iter()
            .filter(|x| lc.iter().any(|y| (x.pos.x - y.pos.x).abs() < 1e-4 && (x.pos.z - y.pos.z).abs() < 1e-4))
            .count();
        assert!(same <= 1, "不同种子的路灯布局不该重合（重合 {same} 盏）");
    }

    /// 硬上限 24 盏（含路灯），可放置，且 90 秒后熄灭
    #[test]
    fn torch_cap_and_life() {
        let mut g = game(0x5EED_2026);
        let p = g.player.pos;
        for i in 0..60 {
            // 一圈圈往外放，确保落点可站
            let a = i as f32 * 0.4;
            g.place_torch(vec2(p.x + a.cos() * (1.0 + i as f32 * 0.3), p.z + a.sin() * (1.0 + i as f32 * 0.3)));
        }
        assert!(g.torches.len() <= TORCH_CAP, "火把数必须 <= {}，实得 {}", TORCH_CAP, g.torches.len());
        assert!(g.torches.iter().filter(|t| !t.lamp).count() > 0, "至少放下了一根");
        // 90 秒后全灭
        for _ in 0..(TORCH_LIFE as u32 + 2) {
            g.tick_torches(1.0);
        }
        assert_eq!(g.torches.iter().filter(|t| !t.lamp).count(), 0, "90 秒后火把应全灭");
        assert!(g.torches.iter().any(|t| t.lamp), "路灯不会熄灭");
    }

    /// 传送走之后：超距火把回收，不泄漏；路灯保留
    #[test]
    fn torches_reclaimed_after_teleport() {
        let mut g = game(0x5EED_2026);
        let p = g.player.pos;
        for i in 0..6 {
            g.place_torch(vec2(p.x + i as f32, p.z));
        }
        let lamps = g.torches.iter().filter(|t| t.lamp).count();
        let placed = g.torches.iter().filter(|t| !t.lamp).count();
        assert!(placed > 0);
        g.player.pos = p + vec3(400.0, 0.0, 400.0);
        g.tick_torches(0.016);
        assert_eq!(g.torches.iter().filter(|t| !t.lamp).count(), 0, "超距火把必须回收");
        assert_eq!(g.torches.iter().filter(|t| t.lamp).count(), lamps, "路灯不该被回收");
    }

    /// 路灯夜间点亮 / 白天熄灭：灯的条目数必须不同
    #[test]
    fn lamps_only_at_night() {
        let mut g = game(0x5EED_2026);
        let mut lights = Lights::new();
        g.day = 0.50; // 正午（daylight = 1.0）
        lights.collect(&g);
        let day_n = lights.len();
        let day_has_lamp = lights
            .items
            .iter()
            .any(|l| g.torches.iter().any(|t| t.lamp && (t.pos.x * TILE_PX - l.pos.x).abs() < 0.01));
        assert!(!day_has_lamp, "白天路灯必须熄灭（不出现在光照列表）");

        g.day = 0.85; // 深夜
        lights.collect(&g);
        let night_n = lights.len();
        let night_has_lamp = lights
            .items
            .iter()
            .any(|l| g.torches.iter().any(|t| t.lamp && (t.pos.x * TILE_PX - l.pos.x).abs() < 0.01));
        assert!(night_has_lamp, "夜间路灯必须点着");
        assert!(night_n > day_n, "夜间灯数({night_n}) 应多于白天({day_n})");
        println!("[torch] day_lights={day_n} night_lights={night_n} lamps={}", g.torches.iter().filter(|t| t.lamp).count());
    }

    /// 技能命中光爆：进入 lights，暴击多一层，0.18s 后消失
    #[test]
    fn hit_flash_lighting() {
        let mut g = game(0x5EED_2026);
        g.day = 0.25;
        let mut lights = Lights::new();
        lights.collect(&g);
        let base = lights.len();

        let p = g.player.pos;
        g.flash_hit(p, Color::new(1.0, 0.5, 0.3, 0.95), false);
        lights.collect(&g);
        assert_eq!(lights.len(), base + 1, "普通命中应 +1 盏光爆");

        g.flash_hit(p, Color::new(1.0, 0.5, 0.3, 0.95), true);
        lights.collect(&g);
        assert_eq!(lights.len(), base + 3, "暴击应再叠一层白光（+2）");
        // 白光强度 1.6
        assert!(
            lights.items.iter().any(|l| l.color.r > 1.4 && l.color.g > 1.4 && l.color.b > 1.4),
            "暴击白光应有过曝分量"
        );
        // 半径从 2 格开始扩张
        assert!(lights.items.iter().any(|l| l.radius >= 2.0 * TILE_PX && l.radius < 9.0 * TILE_PX));

        for _ in 0..20 {
            g.tick_flashes(0.016);
        }
        lights.collect(&g);
        assert_eq!(lights.len(), base, "0.18s 后光爆应消失");
    }

    /// BOSS 狂暴读真实字段（不是 size 推断）
    #[test]
    fn boss_enraged_field() {
        let mut g = game(0x5EED_2026);
        let p = g.player.pos;
        let mut m = Monster {
            id: 9999,
            kind: MonsterKind::Boss,
            pos: vec3(p.x + 5.0, p.y, p.z),
            hp: 100.0,
            hp_max: 620.0,
            elite: false,
            treasure: false,
            state: AiState::Chase,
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
            flash: 0.0,
            leg: 0,
            frenzy: false,
            wave_cd: 0.0,
            wave_warn: 0.0,
            flee_cd: 0.0,
        };
        m.hp = 620.0 * 0.40; // 40% 血：只触发二阶段狂暴（<20% 会直接进狂乱，size 变 3.4）
        g.monsters.push(m);
        assert!(!g.boss_enraged(), "初始不该狂暴");
        super::super::monster::update(&mut g, 0.016);
        assert!(g.boss_enraged(), "血量过半后必须狂暴");
        let boss = g.monsters.iter().find(|m| m.kind == MonsterKind::Boss).unwrap();
        assert!(boss.enraged && (boss.size - 3.0).abs() < 1e-4, "狂暴时体型同步放大");

        // 狂暴后灯光更亮更大
        g.day = 0.25;
        let mut lights = Lights::new();
        lights.collect(&g);
        let bl = lights
            .items
            .iter()
            .find(|l| (l.pos.x - boss.pos.x * TILE_PX).abs() < 0.01 && (l.pos.y - boss.pos.z * TILE_PX).abs() < 0.01);
        let bl = bl.expect("BOSS 应有灯");
        assert!(bl.color.r > 1.5, "狂暴 BOSS 灯更红更亮");
        assert!(bl.radius > 9.0 * TILE_PX, "狂暴 BOSS 灯更大（实得 {} 像素）", bl.radius);
    }

    /// 每帧不扩容（回归 old bug：collect 里堆分配）
    #[test]
    fn collect_never_allocates() {
        let g = game(0x5EED_2026);
        let mut lights = Lights::new();
        let cap = lights.items.capacity();
        for _ in 0..120 {
            lights.collect(&g);
        }
        assert_eq!(lights.items.capacity(), cap, "collect 不允许扩容");
        assert!(lights.len() <= MAX_LIGHTS);
        assert!(g.torches.capacity() >= TORCH_CAP);
    }
}
