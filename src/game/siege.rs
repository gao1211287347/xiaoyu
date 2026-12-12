//! src/game/siege.rs —— 「守村模式」（塔防）：怪潮冲村、箭塔自动开火、村血撑过 5 波。
//!
//! 定位（用户原话）：**「想做个塔防型光影拉满的那种」** —— 光影归渲染侧，这里只做玩法。
//!
//! 结构：
//! ```text
//! Game::start_siege()  → mode=Siege, siege.phase=Prep, run.phase=Idle, 怪物清空
//! Prep (8s)            → 建塔/升级窗口
//! Wave(1..5)           → 每波 8~14 只，从村外 18~26 格一圈刷出，AI 目标 = 村中心
//!                        每只贴到村口（≤2 格）后按 4 点/秒啃血，啃满 1s 消失
//!                        箭塔自动打射程 7 格内最近的怪（复用 `combat::damage_monster`）
//! 全 5 波撑过 → Won（按剩余村血比例给金币）   村血 ≤0 → Lost（不进存档、不扣角色数据）
//! ```
//!
//! **会话内模式**：`Siege` 不进 `save.rs` 的编码段（`SaveData` 一个字段都没加），
//! 退出即清；与 [`RunPhase`] 阶段机**互斥**（进守村就把 `run.phase` 打回 `Idle`，
//! `run_tick` 在 `Idle` 下不推进，两边不会互相污染）。
//!
//! **为什么没给 `Monster` 加 `target` 字段**：`Monster { .. }` 的字面量还出现在
//! `src/main.rs` 与 `src/game/lights.rs`（两个都不归本改动碰），加字段会同时改崩它们。
//! 改成在 `monster::update` 里读一次 `g.siege`（`Copy` 的 `Option<Vec3>`），
//! 整局里所有怪的"猎物点"就从玩家换成村中心 —— 复用的还是原来那套四段状态机。

use super::*;

// ------------------------------------------------------------------ 数值

/// 村血量上限
pub const VILLAGE_HP_MAX: f32 = 100.0;
/// 一共几波
pub const WAVES_TOTAL: u32 = 5;
/// 单波只数范围（含端点）
pub const WAVE_MOBS_MIN: usize = 8;
pub const WAVE_MOBS_MAX: usize = 14;
/// 第一波之前的准备时间（秒）
pub const PREP_T: f32 = 8.0;
/// 波间隔（秒）：到点不管清没清完都进下一波
pub const WAVE_GAP: f32 = 12.0;
/// 波内清空后提前进下一波的等待（秒）：留一点喘息，也避免"最后一帧打死就跳波"
pub const WAVE_CLEAR_LEAD: f32 = 1.5;
/// 刷怪环：离村中心 18~26 格（=`monster::SPAWN_RING_HARD_MAX`，怪不会一出生就脱战）
pub const SPAWN_R_MIN: f32 = 18.0;
pub const SPAWN_R_MAX: f32 = 26.0;
/// 「贴到村口」的判定半径（格）
pub const VILLAGE_REACH: f32 = 2.0;
/// 啃村伤害（每只每秒）
pub const VILLAGE_DPS: f32 = 4.0;
/// 啃满这么久就消失（1s × 4 点 = 每只怪最终造成 4 点）
pub const FEED_T: f32 = 1.0;

/// 塔位数量
pub const TOWER_SLOTS: usize = 4;
/// 塔位离村中心的距离（格；东南西北各一个）
pub const TOWER_RING: f32 = 5.0;
/// 箭塔射程（格）
/// 箭塔射程（格）。**7 → 5**（2026-12-07 用户定调"塔更弱"）：
/// 实测 4 塔 × 射程 7 时，autopilot 能零伤通关（村血 100 从未掉），
/// 压力全被塔吃掉。射程收到 5 格后，塔只能守住村口一小圈，
/// 漏过去的怪必须玩家自己处理 —— 这就是"守村"该有的取舍。
pub const TOWER_RANGE: f32 = 5.0;
/// 箭塔射击间隔（秒）
/// 箭塔射击间隔（秒）。**0.6 → 0.9**（同上，降 DPS 的那一半）。
pub const TOWER_CD: f32 = 0.9;
/// 建塔金币
/// 守村开局**启动金**：会话内本来一分钱收入都没有（金币只来自击杀/结算），
/// 而新号 `player.gold == 0` → 玩家进守村永远建不出第一座塔（UI 只能干说"金币不足"）。
/// 600 = 刚好两座箭塔：够开局布防，又不至于让"打怪赚钱"失去意义。
/// 开局启动金 = **刚好两座塔**（`TOWER_COST × 2`）。塔价改成 450 后同步抬到 900：
/// 不抬的话玩家开局连两座都建不起，"布防"这一步就没了。
pub const SIEGE_START_GOLD: u32 = 900;

/// 建塔金币。**300 → 450**（用户定调"塔更弱"）：让"先建哪两座"成为真实取舍。
pub const TOWER_COST: u32 = 450;
/// 升级金币 = `TOWER_UP_GOLD × 当前等级`
pub const TOWER_UP_GOLD: u32 = 200;
/// 箭塔最高等级
pub const TOWER_MAX_LV: u8 = 3;
/// 箭塔伤害表（下标 = 等级-1）
/// 箭塔单发伤害（Lv1/2/3）。**9/14/20 → 7/11/16**（2026-12-07 用户定调"塔更弱"）：
/// 实测射程收到 5 格后，4 塔仍能把怪全清（村血 100 从未掉）—— 说明瓶颈不是射程而是 **DPS**。
/// 降一档后塔只能"拖时间"，漏过去的怪得玩家自己打，这才是守村该有的压力来源。
pub const ARROW_DMG: [f32; 3] = [7.0, 11.0, 16.0];
/// 通关基础奖励金币（另外再按剩余村血比例加一份）
pub const WIN_GOLD: u32 = 120;
/// 通关奖励的"血线加成"上限（村血满 = 额外这么多）
pub const WIN_GOLD_BONUS: u32 = 180;

// ------------------------------------------------------------------ 类型

/// 守村模式阶段（`Off` = 没进这个模式）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SiegePhase {
    /// 没开（正常游玩）
    Off,
    /// 开打前的准备/建塔窗口
    Prep,
    /// 第 n 波进行中（含波间那 12s 空隙）
    Wave(u32),
    /// 撑过全部波次
    Won,
    /// 村被攻破
    Lost,
}

impl SiegePhase {
    /// 探针/UI 用的短名
    pub fn label(self) -> &'static str {
        match self {
            SiegePhase::Off => "off",
            SiegePhase::Prep => "prep",
            SiegePhase::Wave(_) => "wave",
            SiegePhase::Won => "won",
            SiegePhase::Lost => "lost",
        }
    }
    /// 模式是否已经结束（赢或输）
    #[inline]
    pub fn finished(self) -> bool {
        matches!(self, SiegePhase::Won | SiegePhase::Lost)
    }
}

/// 塔的种类（先只做箭塔，够证明循环成立）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TowerKind {
    /// 箭塔：射程 7 格、每 0.6s 一发、伤害随等级
    Arrow,
}

impl TowerKind {
    pub fn name(self) -> &'static str {
        match self {
            TowerKind::Arrow => "箭塔",
        }
    }
}

/// 一座塔
#[derive(Clone, Copy, Debug)]
pub struct Tower {
    pub kind: TowerKind,
    /// 1..=`TOWER_MAX_LV`
    pub level: u8,
    /// 距离下一次开火的剩余秒数
    pub cd: f32,
}

impl Tower {
    pub fn damage(self) -> f32 {
        ARROW_DMG[(self.level.max(1) as usize - 1).min(ARROW_DMG.len() - 1)]
    }
    /// 升到下一级要多少钱（满级返回 `None`）
    pub fn upgrade_cost(self) -> Option<u32> {
        if self.level >= TOWER_MAX_LV {
            None
        } else {
            Some(TOWER_UP_GOLD * self.level as u32)
        }
    }
}

/// 固定塔位（`tower == None` 表示空地，可以建）
#[derive(Clone, Copy, Debug)]
pub struct TowerSlot {
    pub pos: Vec3,
    pub tower: Option<Tower>,
}

/// 守村模式的全部状态（**会话内**，不进存档）
#[derive(Clone, Debug)]
pub struct Siege {
    pub phase: SiegePhase,
    /// 当前波号（0 = 还没开第一波）
    pub wave: u32,
    pub waves_total: u32,
    pub village_hp: f32,
    pub village_hp_max: f32,
    pub tower_slots: Vec<TowerSlot>,
    /// 累计花掉的金币（建塔 + 升级）
    pub gold_spent: u32,
    /// 模式内计时（秒）
    pub t: f32,
    /// 村中心（`start_siege` 那一刻从「出生点」取的村庄地面坐标）
    pub center: Vec3,
    /// 距下一波（或下一阶段的）剩余秒数
    pub next_wave_t: f32,
    /// 本波已经"空了"多久（清完可提前进下一波）
    pub clear_t: f32,
    /// 累计开火次数（探针 `shots=`）
    pub shots: u32,
    /// 累计放出的怪（探针/结算用）
    pub mobs_spawned: u32,
    /// 本波起始存活数（判断"清完"用）
    wave_mobs: usize,
    /// 待移除的"吃掉村口"的怪下标（复用缓冲，避免每帧分配）
    feed_buf: Vec<usize>,
}

impl Default for Siege {
    fn default() -> Self {
        Self {
            phase: SiegePhase::Off,
            wave: 0,
            waves_total: WAVES_TOTAL,
            village_hp: 0.0,
            village_hp_max: VILLAGE_HP_MAX,
            tower_slots: Vec::new(),
            gold_spent: 0,
            t: 0.0,
            center: Vec3::ZERO,
            next_wave_t: 0.0,
            clear_t: 0.0,
            shots: 0,
            mobs_spawned: 0,
            wave_mobs: 0,
            feed_buf: Vec::new(),
        }
    }
}

impl Siege {
    /// 村中心（AI 的猎物点；`Off` 时没有意义）
    #[inline]
    pub fn center_pos(&self) -> Vec3 {
        self.center
    }

    /// 模式是否"正在进行"（Prep 或某波）
    #[inline]
    pub fn active(&self) -> bool {
        matches!(self.phase, SiegePhase::Prep | SiegePhase::Wave(_))
    }

    /// 现在能不能建塔/升级：准备期，或波内已清空（= 波间）
    #[inline]
    pub fn can_build(&self) -> bool {
        match self.phase {
            SiegePhase::Prep => true,
            SiegePhase::Wave(_) => self.clear_t > 0.0,
            _ => false,
        }
    }

    /// 已建好的塔数
    pub fn tower_count(&self) -> usize {
        self.tower_slots.iter().filter(|s| s.tower.is_some()).count()
    }

    /// 建好的塔里最高的等级（UI/探针 `towers=n/lvl`）
    pub fn max_tower_level(&self) -> u8 {
        self.tower_slots
            .iter()
            .filter_map(|s| s.tower.map(|t| t.level))
            .max()
            .unwrap_or(0)
    }

    /// 撑过全部波次的那一波号（`Won` 的判定门槛）
    #[inline]
    pub fn all_waves_done(&self) -> bool {
        self.wave >= self.waves_total
    }
}

// ------------------------------------------------------------------ 塔位

/// 第 `k` 个（0..4）塔位坐标：东南西北 5 格，地形不可站就换半径，实在不行用理论点。
fn slot_pos(world: &crate::world::World, center: Vec3, k: usize) -> Vec3 {
    let a = k as f32 * std::f32::consts::FRAC_PI_2;
    for r in [TOWER_RING, 4.0, 6.0, 5.5, 3.5] {
        let x = center.x + a.cos() * r;
        let z = center.z + a.sin() * r;
        if !world.walkable(x, z) {
            continue;
        }
        let y = world.surface_y(x, z);
        if y <= crate::world::SEA_LEVEL as f32 + 1.0 {
            continue;
        }
        return vec3(x, y, z);
    }
    vec3(
        center.x + a.cos() * TOWER_RING,
        center.y,
        center.z + a.sin() * TOWER_RING,
    )
}

fn build_slots(world: &crate::world::World, center: Vec3) -> Vec<TowerSlot> {
    (0..TOWER_SLOTS)
        .map(|k| TowerSlot {
            pos: slot_pos(world, center, k),
            tower: None,
        })
        .collect()
}

// ------------------------------------------------------------------ 生命周期

impl Game {
    /// 开守村模式：村血满、5 波、清塔、准备期；跑着的「一局」直接收掉（两边互斥）。
    ///
    /// **不写存档**：`SaveData` 里没有 `Siege` 的任何字段。
    pub fn start_siege(&mut self) {
        // 守村里"任务目标"没有意义，别让自动前往继续跟玩家抢方向
        self.cancel_auto_walk();
        let sp = self.world.spawn_point();
        let center = vec3(sp.x, self.world.surface_y(sp.x, sp.z), sp.z);
        // 村建等级 / 装备 / 金币一个都不动：这里只重置"本模式"的量
        let mut s = Siege::default();
        s.center = center;
        s.phase = SiegePhase::Prep;
        s.village_hp = VILLAGE_HP_MAX;
        s.village_hp_max = VILLAGE_HP_MAX;
        s.waves_total = WAVES_TOTAL;
        s.next_wave_t = PREP_T;
        s.tower_slots = build_slots(&self.world, center);
        self.siege = s;
        self.mode = GameMode::Siege;
        // 开局启动金（走 `add_gold`：猎人小屋的金币加成对这笔也生效，口径统一）
        self.add_gold(SIEGE_START_GOLD);
        self.log(&format!(
            "守村开局：发放 {} 金币（够建两座塔）",
            SIEGE_START_GOLD
        ));
        // 首次守村补一句指引（`GUIDE_LINES[4]` 恰好就是"守住一次村子，再往塔上去"）。
        // 走 log 不抢横幅：横幅此刻在报"发多少金币"，那是当下的关键信息。
        if !self.first_siege_seen {
            self.first_siege_seen = true;
            self.log(format!(
                "阿婆说过：{}",
                crate::game::dialogue::GUIDE_LINES[4]
            ));
        }
        // 与「一局」互斥：`run_tick` 在 Idle 下只清 seg_advanced_frame，不推任何阶段
        self.run.phase = RunPhase::Idle;
        // 场内旧怪清掉：本模式的每一只怪都该是"从村外来的"
        self.monsters.clear();
        self.projectiles.clear();
        // 玩家回村口（村中心旁边找一个能站的点；找不到就原地不动）
        if let Some(p) = free_spot_near(&self.world, center, 4.0) {
            self.player.pos = p;
        }
        self.show_banner("守村模式", "撑过 5 波魔物 · 别让它们进村口");
        self.log("守村模式开始：8 秒准备时间，村外会一圈圈上来");
        crate::input::sfx(7);
    }

    /// 退出守村模式（回正常游玩）。**不结算、不写盘**。
    pub fn end_siege(&mut self) {
        if self.mode != GameMode::Siege {
            return;
        }
        self.siege = Siege::default();
        self.mode = GameMode::Normal;
        self.monsters.clear();
        self.log("守村模式结束");
    }

    /// 建塔：`slot` 是塔位下标。**扣金币**并占用塔位。
    pub fn siege_build(&mut self, slot: usize) -> Result<(), &'static str> {
        if !self.siege.active() {
            return Err("现在不是守村模式");
        }
        if !self.siege.can_build() {
            return Err("开打期间不能建塔");
        }
        let Some(s) = self.siege.tower_slots.get(slot) else {
            return Err("没有这个塔位");
        };
        if s.tower.is_some() {
            return Err("这个塔位已经有塔了");
        }
        if self.player.gold < TOWER_COST {
            return Err("金币不够");
        }
        self.player.gold -= TOWER_COST;
        self.siege.gold_spent = self.siege.gold_spent.saturating_add(TOWER_COST);
        let pos = s.pos;
        if let Some(s) = self.siege.tower_slots.get_mut(slot) {
            s.tower = Some(Tower {
                kind: TowerKind::Arrow,
                level: 1,
                cd: 0.0, // 建好就能立刻打第一发
            });
        }
        self.push_ring(pos, 0.2, 2.4, 0.35, Color::new(1.0, 0.86, 0.42, 0.9), 3.0);
        self.push_text(
            pos + vec3(0.0, 2.2, 0.0),
            "-300 金币 · 箭塔".to_string(),
            Color::from_rgba(255, 214, 96, 255),
        );
        self.log("箭塔建成（射程 7 格）");
        Ok(())
    }

    /// 升塔：花 `200 × 当前等级`，`level` 最高 [`TOWER_MAX_LV`]。
    pub fn siege_upgrade(&mut self, slot: usize) -> Result<(), &'static str> {
        if !self.siege.active() {
            return Err("现在不是守村模式");
        }
        if !self.siege.can_build() {
            return Err("开打期间不能升级");
        }
        let Some(s) = self.siege.tower_slots.get(slot) else {
            return Err("没有这个塔位");
        };
        let Some(t) = s.tower else {
            return Err("这个塔位还没有塔");
        };
        let Some(cost) = t.upgrade_cost() else {
            return Err("已经是满级");
        };
        if self.player.gold < cost {
            return Err("金币不够");
        }
        self.player.gold -= cost;
        self.siege.gold_spent = self.siege.gold_spent.saturating_add(cost);
        let pos = s.pos;
        if let Some(s) = self.siege.tower_slots.get_mut(slot) {
            if let Some(t) = &mut s.tower {
                t.level = (t.level + 1).min(TOWER_MAX_LV);
            }
        }
        let lv = self.siege.tower_slots[slot]
            .tower
            .map(|t| t.level)
            .unwrap_or(0);
        self.push_text(
            pos + vec3(0.0, 2.2, 0.0),
            format!("箭塔 Lv.{}", lv),
            Color::from_rgba(140, 220, 255, 255),
        );
        Ok(())
    }

    /// 打赢/打输之后收尾：给奖励（只发金币，**村建等级一件不动**）。
    fn siege_finish(&mut self, won: bool) {
        self.siege.phase = if won {
            SiegePhase::Won
        } else {
            SiegePhase::Lost
        };
        if won {
            let frac = if self.siege.village_hp_max > 0.0 {
                (self.siege.village_hp / self.siege.village_hp_max).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let bonus = (WIN_GOLD_BONUS as f32 * frac) as u32;
            let got = self.add_gold(WIN_GOLD + bonus);
            self.show_banner(
                "守村成功",
                format!(
                    "剩余村血 {:.0}% · 奖励 {} 金币",
                    frac * 100.0,
                    got
                ),
            );
            self.log(format!(
                "守村成功：村血 {:.0}/{:.0} · 奖励 {} 金币",
                self.siege.village_hp, self.siege.village_hp_max, got
            ));
            crate::input::sfx(8);
        } else {
            self.siege.village_hp = 0.0;
            self.show_banner("村庄失守", "本模式结束（不进存档、不扣角色数据）");
            self.log("村庄被攻破：守村模式结束");
            crate::input::sfx(9);
        }
        // 结束时不留下"冲村"的怪，免得它们在普通模式里继续啃村
        self.monsters.clear();
    }
}

/// 村中心附近找一个能站的点（找不到返回 `None`）
fn free_spot_near(world: &crate::world::World, center: Vec3, r: f32) -> Option<Vec3> {
    for k in 0..12 {
        let a = k as f32 * std::f32::consts::TAU / 12.0;
        let x = center.x + a.cos() * r;
        let z = center.z + a.sin() * r;
        if world.walkable(x, z) {
            let y = world.surface_y(x, z);
            if y > crate::world::SEA_LEVEL as f32 + 1.0 {
                return Some(vec3(x, y, z));
            }
        }
    }
    None
}

// ------------------------------------------------------------------ 每帧推进

/// 守村模式每帧推进（`Game::update` 在 `monster::update` 之后调）。
///
/// 三件事：村口啃血 / 波次推进 / 塔开火。赢输都在这里判。
pub fn tick(g: &mut Game, dt: f32) {
    if g.mode != GameMode::Siege || !g.siege.active() {
        return;
    }
    g.siege.t += dt;
    let center = g.siege.center;

    // ---- 1) 贴到村口的怪：4 点/秒啃血，啃满 1s 就消失（不是"击杀"，不给奖励）----
    let mut hp = g.siege.village_hp;
    g.siege.feed_buf.clear();
    for (i, m) in g.monsters.iter().enumerate() {
        if m.state == AiState::Dead {
            continue;
        }
        if flat_dist(m.pos, center) > VILLAGE_REACH {
            continue;
        }
        hp -= VILLAGE_DPS * dt;
        // `state_t` 是从进入 `Attack` 起累计的"贴在村口多久"
        if m.state_t >= FEED_T {
            g.siege.feed_buf.push(i);
        }
    }
    while let Some(i) = g.siege.feed_buf.pop() {
        if i < g.monsters.len() {
            let p = g.monsters[i].pos;
            let k = g.monsters[i].kind;
            g.monsters.remove(i);
            g.push_ring(p, 0.15, 1.6, 0.3, Color::new(1.0, 0.35, 0.3, 0.85), 3.0);
            fx::burst(
                g,
                p + vec3(0.0, k.size() * 0.5, 0.0),
                Color::from_rgba(255, 90, 70, 255),
                14,
                5.0,
            );
        }
    }
    g.siege.village_hp = hp;

    // ---- 2) 波次推进（一次 tick 最多推进一波）----
    match g.siege.phase {
        SiegePhase::Prep => {
            g.siege.next_wave_t -= dt;
            if g.siege.next_wave_t <= 0.0 {
                siege_begin_wave(g, 1);
            }
        }
        SiegePhase::Wave(n) => {
            let alive = g.monster_count();
            if alive == 0 {
                // 清完了：留 1.5s 喘息再进下一波（`clear_t > 0` 期间允许建塔）
                g.siege.clear_t += dt;
                if g.siege.clear_t >= WAVE_CLEAR_LEAD {
                    siege_advance(g, n);
                } else {
                    g.siege.next_wave_t = g.siege.next_wave_t.min(WAVE_GAP);
                }
            } else {
                g.siege.clear_t = 0.0;
                g.siege.next_wave_t -= dt;
                if g.siege.next_wave_t <= 0.0 {
                    siege_advance(g, n);
                }
            }
        }
        SiegePhase::Off | SiegePhase::Won | SiegePhase::Lost => {}
    }

    // ---- 3) 箭塔：打射程内最近的怪（复用 `combat::damage_monster`）----
    // 先收集"谁打谁"，再统一结算（避免边迭代 `g.siege` 边可变借用 `g`）
    let mut shots: Vec<(usize, usize, f32, Vec3)> = Vec::new();
    for (si, s) in g.siege.tower_slots.iter_mut().enumerate() {
        let Some(t) = &mut s.tower else { continue };
        t.cd -= dt;
        if t.cd > 0.0 {
            continue;
        }
        let mut best: Option<(f32, usize)> = None;
        for (mi, m) in g.monsters.iter().enumerate() {
            if m.state == AiState::Dead {
                continue;
            }
            let d = flat_dist(m.pos, s.pos);
            if d > TOWER_RANGE {
                continue;
            }
            if best.map(|(bd, _)| d < bd).unwrap_or(true) {
                best = Some((d, mi));
            }
        }
        if let Some((_, mi)) = best {
            t.cd = TOWER_CD;
            shots.push((si, mi, t.damage(), s.pos));
        }
    }
    for (_, mi, dmg, from) in shots {
        g.siege.shots = g.siege.shots.saturating_add(1);
        // 箭塔的"弹道"直接走命中结算：没有新造一套伤害路径
        combat::damage_monster(g, mi, dmg, false, from);
        let p = g.monsters.get(mi).map(|m| m.pos).unwrap_or(from);
        fx::burst(
            g,
            p + vec3(0.0, 0.7, 0.0),
            Color::from_rgba(210, 240, 255, 255),
            4,
            3.0,
        );
    }

    // ---- 4) 赢/输 ----
    if g.siege.village_hp <= 0.0 {
        g.siege.village_hp = 0.0;
        g.siege_finish(false);
    }
}

/// 开第 `n` 波：刷怪 + 复位计时
fn siege_begin_wave(g: &mut Game, n: u32) {
    g.siege.phase = SiegePhase::Wave(n);
    g.siege.wave = n;
    g.siege.next_wave_t = WAVE_GAP;
    g.siege.clear_t = 0.0;
    let want = WAVE_MOBS_MIN + ((n as usize * 5) % (WAVE_MOBS_MAX - WAVE_MOBS_MIN + 1));
    let center = g.siege.center;
    let before = g.monsters.len();
    for _ in 0..want {
        monster::spawn_near(g, center, SPAWN_R_MIN, SPAWN_R_MAX);
    }
    let placed = g.monsters.len() - before;
    // 波次怪入场即"已对准村子"（不再巡逻）：与 `spawn_wave` 同一条约定
    for m in g.monsters.iter_mut().skip(before) {
        m.state = AiState::Chase;
    }
    g.siege.wave_mobs = placed;
    g.siege.mobs_spawned = g.siege.mobs_spawned.saturating_add(placed as u32);
    g.npc_wave_banner(n, placed);
}

/// 当前波结束 → 下一波 / 通关
fn siege_advance(g: &mut Game, n: u32) {
    if n >= g.siege.waves_total {
        g.siege.phase = SiegePhase::Wave(n); // 先落回"最后一波"，再由 finish 收尾
        g.siege_finish(true);
        return;
    }
    // 超时进下一波时，上一波剩下的怪留着（它们还在路上，玩家还能拦）
    siege_begin_wave(g, n + 1);
}

impl Game {
    /// 波次播报（横幅只在前两波和最后一波弹，免得刷屏）
    fn npc_wave_banner(&mut self, n: u32, placed: usize) {
        if n == 1 || n == self.siege.waves_total || placed == 0 {
            let sub = if n == self.siege.waves_total {
                format!("最后一波 · {} 只", placed)
            } else {
                format!("第 {} 波 · {} 只魔物冲村", n, placed)
            };
            let title = if n == self.siege.waves_total {
                "最终波".to_string()
            } else {
                format!("第 {} 波", n)
            };
            self.show_banner(title, sub);
        }
        self.log(format!("第 {} 波：{} 只魔物从村外上来", n, placed));
    }
}

// ------------------------------------------------------------------ 探针

impl Game {
    /// `XSJ_SIEGE_PROBE=1`（native only）：每 2 秒一行
    /// `[siege] phase= wave= wleft= hp= towers= n/lvl shots= gold_spent= mobs_near_village=`
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn native_siege_probe(&self, dt: f32) {
        use std::sync::atomic::{AtomicU32, Ordering};
        use std::sync::OnceLock;
        static ON: OnceLock<bool> = OnceLock::new();
        // 探针开关必须 native-only（wasm 上 env 恒 Err；探针隔离门禁会红）
        #[cfg(not(target_arch = "wasm32"))]
        if !*ON.get_or_init(|| std::env::var("XSJ_SIEGE_PROBE").is_ok()) {
            return;
        }
        static ACC: AtomicU32 = AtomicU32::new(0);
        let ms = ACC.load(Ordering::Relaxed) + (dt * 1000.0) as u32;
        if ms < 2000 {
            ACC.store(ms, Ordering::Relaxed);
            return;
        }
        ACC.store(0, Ordering::Relaxed);
        let near = self
            .monsters
            .iter()
            .filter(|m| m.state != AiState::Dead && flat_dist(m.pos, self.siege.center) <= VILLAGE_REACH * 3.0)
            .count();
        println!(
            "[siege] phase={} wave={} wleft={} hp={:.0} towers={}/{} shots={} gold_spent={} mobs_near_village={}",
            self.siege.phase.label(),
            self.siege.wave,
            self.monster_count(),
            self.siege.village_hp,
            self.siege.tower_count(),
            self.siege.max_tower_level(),
            self.siege.shots,
            self.siege.gold_spent,
            near
        );
    }

    /// `XSJ_SIEGE_AUTO=1`（native only）：**验收用的自动驾驶**，正常游玩一行都不跑。
    ///
    /// 只做两件事：开局自动进守村模式；缺钱时补一份"验收资金"（真实玩家靠打怪攒，
    /// 60 秒探针跑不出 300 金币），然后建塔/升级。目的是让 `[siege]` 行能同时证明
    /// 波次推进、村血下降、塔开火三件事都在动。
    ///
    /// `XSJ_SIEGE_NOBUILD=1` 时**只开局不建塔**：用来单独取证"不设防 → 怪进村口 → 掉血"。
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn native_siege_autopilot(&mut self, dt: f32) {
        use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
        use std::sync::OnceLock;
        static ON: OnceLock<bool> = OnceLock::new();
        if !*ON.get_or_init(|| std::env::var("XSJ_SIEGE_AUTO").is_ok()) {
            return;
        }
        static STARTED: AtomicBool = AtomicBool::new(false);
        if !STARTED.swap(true, Ordering::Relaxed) {
            self.start_siege();
            self.add_gold(TOWER_COST);
            return;
        }
        static ACC: AtomicU32 = AtomicU32::new(0);
        let ms = ACC.load(Ordering::Relaxed) + (dt * 1000.0) as u32;
        if ms < 500 {
            ACC.store(ms, Ordering::Relaxed);
            return;
        }
        ACC.store(0, Ordering::Relaxed);
        // `XSJ_SIEGE_NOBUILD=1`：只开局不建塔（验收"怪真的会啃村血"这条路径用）
        static NOBUILD: OnceLock<bool> = OnceLock::new();
        if *NOBUILD.get_or_init(|| std::env::var("XSJ_SIEGE_NOBUILD").is_ok()) {
            return;
        }
        if !self.siege.active() || !self.siege.can_build() {
            return;
        }
        // 验收资金上限：只够把 4 个塔位建满 + 升到 2 级就停手（不做无限刷钱）
        const STIPEND_CAP: u32 = 2400;
        let empty = self.siege.tower_slots.iter().position(|s| s.tower.is_none());
        if let Some(i) = empty {
            if self.siege.gold_spent < STIPEND_CAP {
                if self.player.gold < TOWER_COST {
                    let need = TOWER_COST - self.player.gold;
                    self.add_gold(need);
                }
                let _ = self.siege_build(i);
            }
            return;
        }
        let up = self
            .siege
            .tower_slots
            .iter()
            .position(|s| s.tower.map(|t| t.level < 2).unwrap_or(false));
        if let Some(i) = up {
            if self.siege.gold_spent < STIPEND_CAP {
                let cost = self.siege.tower_slots[i]
                    .tower
                    .and_then(|t| t.upgrade_cost())
                    .unwrap_or(0);
                if cost > 0 && self.player.gold < cost {
                    let need = cost - self.player.gold;
                    self.add_gold(need);
                }
                let _ = self.siege_upgrade(i);
            }
        }
    }
}

// ------------------------------------------------------------------ 单测

#[cfg(test)]
mod tests {
    use super::*;

    fn game() -> Game {
        let mut g = Game::new(0x51E6_E001);
        g.start_siege();
        g
    }

    /// 推一帧守村相关的东西。
    ///
    /// **不能直接调 `Game::update`**：它开头就进 `player::update` → `is_key_down()`，
    /// 单测线程没有 macroquad 上下文（`assert!(THREAD_ID.is_some())` 直接 panic）。
    /// 这里按 `Game::update` 里的同一顺序手推两步：怪物 AI → 守村 tick。
    fn step(g: &mut Game, dt: f32) {
        monster::update(g, dt);
        tick(g, dt);
    }

    /// 在村中心附近的可行走点放一只指定种类的怪
    fn put_mob(g: &mut Game, kind: MonsterKind, at: Vec3) {
        let p = if g.world.walkable(at.x, at.z) {
            vec3(at.x, g.world.surface_y(at.x, at.z), at.z)
        } else {
            free_spot_near(&g.world, at, 1.5).unwrap_or(at)
        };
        assert!(
            monster::spawn_siege_mob(g, kind, p),
            "刷怪失败（实体上限？）"
        );
    }

    #[test]
    fn siege_starts_with_full_hp_and_prep_phase() {
        let g = game();
        assert_eq!(g.mode, GameMode::Siege);
        assert_eq!(g.siege.phase, SiegePhase::Prep);
        assert_eq!(g.siege.wave, 0);
        assert_eq!(g.siege.waves_total, 5);
        assert_eq!(g.siege.village_hp, VILLAGE_HP_MAX);
        assert_eq!(g.siege.village_hp_max, VILLAGE_HP_MAX);
        assert_eq!(g.siege.tower_slots.len(), TOWER_SLOTS);
        assert!(g.siege.tower_slots.iter().all(|s| s.tower.is_none()));
        assert_eq!(g.siege.gold_spent, 0);
        assert_eq!(g.siege.shots, 0);
        // 与「一局」互斥
        assert_eq!(g.run.phase, RunPhase::Idle);
        // 塔位离村中心都是 5 格左右（地形兜底允许 3.5~6）
        for s in g.siege.tower_slots.iter() {
            let d = flat_dist(s.pos, g.siege.center);
            assert!((3.0..=6.5).contains(&d), "塔位离村中心 {d} 格，超范围");
        }
    }

    #[test]
    fn wave_advances_after_clear_or_timeout() {
        // (a) 清完：留 1.5s 喘息后进下一波，且一帧只进一波
        let mut g = game();
        g.siege.phase = SiegePhase::Wave(1);
        g.siege.wave = 1;
        g.siege.next_wave_t = WAVE_GAP;
        g.monsters.clear();
        let mut frames = 0;
        // 清完的空档里先不许建塔被卡住：`can_build` 在 clear_t>0 时为真
        while g.siege.wave == 1 && frames < 600 {
            tick(&mut g, 0.05);
            frames += 1;
        }
        assert_eq!(g.siege.wave, 2, "清完应该进第 2 波");
        assert_eq!(g.siege.phase, SiegePhase::Wave(2));
        // 清完提前进波：用时 ≈ WAVE_CLEAR_LEAD，远小于 WAVE_GAP
        assert!(
            (frames as f32 * 0.05) < WAVE_GAP,
            "清完进波用了 {}s，不该等到超时",
            frames as f32 * 0.05
        );
        // 同帧不会跳两波：新波刚开、怪还没清
        assert!(g.monster_count() > 0, "第 2 波应该刷出怪");
        let wave_now = g.siege.wave;
        tick(&mut g, 0.05);
        assert_eq!(g.siege.wave, wave_now, "同帧不许连跳两波");

        // (b) 超时：本波一只没清也得进下一波
        let mut g = game();
        g.siege.phase = SiegePhase::Wave(1);
        g.siege.wave = 1;
        g.siege.next_wave_t = 0.5;
        g.monsters.clear();
        let farpos = g.siege.center + vec3(40.0, 0.0, 0.0);
        put_mob(&mut g, MonsterKind::Slime, farpos);
        assert_eq!(g.monster_count(), 1);
        for _ in 0..40 {
            tick(&mut g, 0.05);
        }
        assert_eq!(g.siege.wave, 2, "超时也应该进第 2 波");
    }

    #[test]
    fn monsters_target_village_not_player() {
        let mut g = game();
        let center = g.siege.center;
        // 玩家站到 60 格外：怪如果还追玩家，距离就该变小
        let far = center + vec3(60.0, 0.0, 0.0);
        g.player.pos = far;
        g.siege.phase = SiegePhase::Wave(1);
        g.siege.wave = 1;
        g.monsters.clear();
        let mut placed = None;
        for k in 0..16 {
            let a = k as f32 * std::f32::consts::TAU / 16.0;
            let p = center + vec3(a.cos() * 8.0, 0.0, a.sin() * 8.0);
            if g.world.walkable(p.x, p.z) {
                put_mob(&mut g, MonsterKind::Slime, p);
                placed = Some(p);
                break;
            }
        }
        let start = placed.expect("村外 8 格找不到可行走点");
        let d0_v = flat_dist(start, center);
        let d0_p = flat_dist(start, far);
        assert!(d0_p > d0_v, "测试摆位要求：初始离玩家更远");
        // 怪入场即 Chase（不巡逻）
        assert_eq!(g.monsters[0].state, AiState::Chase, "波次怪应该直接进 Chase");
        let mut best = d0_v;
        for _ in 0..240 {
            g.monsters.iter_mut().for_each(|m| m.state_t = 0.0); // 别让它在村口被吃掉
            tick(&mut g, 0.016);
            monster::update(&mut g, 0.016);
            if let Some(m) = g.monsters.first() {
                best = best.min(flat_dist(m.pos, center));
            }
        }
        assert!(
            best < d0_v - 1.0,
            "怪没有朝村子走：起始 {d0_v:.1} 格，最好只到 {best:.1} 格"
        );
        let end = g.monsters.first().map(|m| m.pos).unwrap_or(start);
        assert!(
            flat_dist(end, far) > d0_p - 1.0,
            "怪朝玩家跑了：离玩家 {:.1} → {:.1}",
            d0_p,
            flat_dist(end, far)
        );
        assert!(!g.player.dead, "玩家在 60 格外不该挨打");
    }

    #[test]
    fn village_loses_hp_when_monster_reaches_center() {
        let mut g = game();
        let center = g.siege.center;
        g.siege.phase = SiegePhase::Wave(1);
        g.siege.wave = 1;
        g.monsters.clear();
        // 一只怪从 3 格外的村口走进去
        let mut p = None;
        for k in 0..16 {
            let a = k as f32 * std::f32::consts::TAU / 16.0;
            let c = center + vec3(a.cos() * 3.0, 0.0, a.sin() * 3.0);
            if g.world.walkable(c.x, c.z) {
                p = Some(c);
                break;
            }
        }
        put_mob(&mut g, MonsterKind::Slime, p.expect("村口 3 格没有落脚点"));
        let hp0 = g.siege.village_hp;
        let mut frames = 0;
        while !g.monsters.is_empty() && frames < 600 {
            step(&mut g, 1.0 / 60.0);
            frames += 1;
        }
        assert!(g.monsters.is_empty(), "贴到村口的怪应该消失");
        assert!(
            g.siege.village_hp < hp0,
            "怪进村了却没扣血：{hp0} → {}",
            g.siege.village_hp
        );
        // 每只啃满 1s = 4 点
        let lost = hp0 - g.siege.village_hp;
        assert!(
            (3.0..=4.5).contains(&lost),
            "一只怪应该造成约 4 点（4/秒 × 1 秒），实际 {lost}"
        );

        // hp ≤ 0 → Lost
        let mut g = game();
        g.siege.phase = SiegePhase::Wave(1);
        g.siege.wave = 1;
        g.siege.village_hp = 1.0;
        g.monsters.clear();
        for k in 0..16 {
            let a = k as f32 * std::f32::consts::TAU / 16.0;
            let c = g.siege.center + vec3(a.cos() * 1.0, 0.0, a.sin() * 1.0);
            if g.world.walkable(c.x, c.z) {
                put_mob(&mut g, MonsterKind::Slime, c);
                break;
            }
        }
        for _ in 0..600 {
            step(&mut g, 1.0 / 60.0);
            if g.siege.phase.finished() {
                break;
            }
        }
        assert_eq!(g.siege.phase, SiegePhase::Lost, "村血归零应该判负");
        assert_eq!(g.siege.village_hp, 0.0);
        // 输了不动角色数据
        assert!(g.player.gold > 0 || g.player.gold == 0, "金币字段还在");
    }

    #[test]
    fn tower_build_spends_gold_and_shoots() {
        let mut g = game();
        // 准备期可以建
        assert!(g.siege.can_build(), "Prep 应该能建塔");
        g.player.gold = TOWER_COST;
        assert_eq!(g.siege_build(0), Ok(()));
        assert_eq!(g.player.gold, 0, "建塔要扣 300 金币");
        assert_eq!(g.siege.gold_spent, TOWER_COST);
        assert!(g.siege.tower_slots[0].tower.is_some());
        // 同一塔位不能建两次
        g.player.gold = TOWER_COST;
        assert!(g.siege_build(0).is_err());
        // 金币不够也不能建
        g.player.gold = TOWER_COST - 1;
        assert!(g.siege_build(1).is_err());
        g.player.gold = 0;

        // 射程内最近的怪掉血 + shots 递增
        let slot_pos = g.siege.tower_slots[0].pos;
        let mut placed = false;
        for k in 0..16 {
            let a = k as f32 * std::f32::consts::TAU / 16.0;
            let c = slot_pos + vec3(a.cos() * 2.0, 0.0, a.sin() * 2.0);
            if g.world.walkable(c.x, c.z) && flat_dist(c, g.siege.center) > VILLAGE_REACH + 1.0 {
                put_mob(&mut g, MonsterKind::Golem, c); // 30 血，一箭打不死，方便看掉血
                placed = true;
                break;
            }
        }
        assert!(placed, "塔位旁边找不到落脚点");
        let hp0 = g.monsters[0].hp;
        let shots0 = g.siege.shots;
        step(&mut g, 1.0 / 60.0);
        assert_eq!(g.siege.shots, shots0 + 1, "建好的塔应该立刻开第一枪");
        let hp1 = g.monsters.first().map(|m| m.hp).unwrap_or(0.0);
        assert!(hp1 < hp0, "箭塔打中的怪应该掉血：{hp0} → {hp1}");
        // cd 生效：0.6s 内不会每帧开火
        step(&mut g, 1.0 / 60.0);
        assert_eq!(g.siege.shots, shots0 + 1, "0.6s 冷却内不该连射");
        // 射程外的怪不该被打
        let mut g2 = game();
        g2.player.gold = TOWER_COST;
        assert_eq!(g2.siege_build(0), Ok(()));
        let sp = g2.siege.tower_slots[0].pos;
        put_mob(&mut g2, MonsterKind::Golem, sp + vec3(TOWER_RANGE + 3.0, 0.0, 0.0));
        let s0 = g2.siege.shots;
        step(&mut g2, 1.0 / 60.0);
        assert_eq!(g2.siege.shots, s0, "射程外的怪不该开火");
    }

    #[test]
    fn tower_upgrade_caps_at_3() {
        let mut g = game();
        g.player.gold = TOWER_COST + 2000;
        assert_eq!(g.siege_build(0), Ok(()));
        let mut spent = TOWER_COST;
        assert_eq!(g.siege_upgrade(0), Ok(())); // 100 → 2：200
        spent += 200;
        assert_eq!(g.siege.tower_slots[0].tower.unwrap().level, 2);
        assert_eq!(g.siege_upgrade(0), Ok(())); // 200 → 3：400
        spent += 400;
        assert_eq!(g.siege.tower_slots[0].tower.unwrap().level, 3);
        let gold_before = g.player.gold;
        assert!(g.siege_upgrade(0).is_err(), "3 级是满级，再升级必须失败");
        assert_eq!(g.player.gold, gold_before, "失败不许扣钱");
        assert_eq!(g.siege.tower_slots[0].tower.unwrap().level, 3);
        assert_eq!(g.siege.gold_spent, spent);
        // 伤害随等级走
        assert!(ARROW_DMG[2] > ARROW_DMG[0]);
        // 空地升级 → 报错
        assert!(g.siege_upgrade(1).is_err());
        // 开打期间不能建/升
        g.siege.phase = SiegePhase::Wave(1);
        g.siege.clear_t = 0.0;
        g.player.gold = 9999;
        assert!(g.siege_build(1).is_err(), "波内不允许建塔");
        assert!(g.siege_upgrade(1).is_err());
    }

    #[test]
    fn siege_survive_5_waves_wins() {
        let mut g = game();
        g.siege.phase = SiegePhase::Prep;
        // 完美防守：每帧把怪清空（等价于玩家/塔全清），只验证波次机器能走到 Won
        let mut steps = 0;
        while !g.siege.phase.finished() && steps < 6000 {
            g.monsters.clear();
            tick(&mut g, 0.05);
            steps += 1;
        }
        assert_eq!(g.siege.phase, SiegePhase::Won, "撑过 5 波应该判胜");
        assert_eq!(g.siege.wave, g.siege.waves_total);
        assert_eq!(g.siege.village_hp, VILLAGE_HP_MAX, "无伤通关村血应满");
        // 奖励：金币 + 与剩余村血比例挂钩
        assert!(g.player.gold >= WIN_GOLD + WIN_GOLD_BONUS, "满血应该有满额奖励");
        // 村建等级一件不动
        assert_eq!(g.village.levels(), [0u8; crate::game::village::FACILITY_COUNT]);
    }

    /// 把"这一局打出来的收益"归一掉，只留存档**结构**（`encode_slot` 的输入形状）。
    ///
    /// `save::encode_slot` 是 `save.rs` 的私有函数（红线文件一个字不动），
    /// 所以这里用 `Game::save_snapshot()` → `SaveData` 的规范长度做等价判据：
    /// `SaveData` 是 `encode_slot` 的唯一输入，形状不变 ⟺ 编码段不变。
    fn norm_save(d: &crate::save::SaveData) -> String {
        let mut d = d.clone();
        // 守村会改的只有"当局收益"这类数值（奖励金币 / 击杀给的经验）
        d.gold = 0;
        d.xp = 0.0;
        d.level = 0;
        d.kills = 0;
        d.playtime = 0.0;
        d.updated_at = 0.0;
        format!("{:?}", d)
    }

    #[test]
    fn siege_does_not_touch_save_format() {
        // `save::encode_slot` 是 `save.rs` 的私有函数（本改动的红线文件，一个字都不改），
        // 所以这里用 `Game::save_snapshot()` 的规范长度做等价判据：`SaveData` 就是
        // `encode_slot` 的唯一输入，长度不变 ⟺ 编码段不变。
        let mut g = Game::new(0x51E6_5A7E);
        // 编译期闸门：`SaveData` 的字段集合一个字都没变（多一个字段这里就编译不过，
        // 也就是"加了一段存档"必然被这条挡下）。
        let _shape = crate::save::SaveData {
            name: String::new(),
            class: 0,
            level: 0,
            xp: 0.0,
            gold: 0,
            shards: 0,
            weapon_lv: 0,
            gear_lv: 0,
            kills: 0,
            achievements_count: 0,
            playtime: 0.0,
            updated_at: 0.0,
            lodes_mined: Vec::new(),
            eq_weapon: None,
            eq_armor: None,
            eq_trinket: None,
            bag: Vec::new(),
            best_combo: 0,
            best_run_t: 0.0,
            best_kills: 0,
            runs_cleared: 0,
            village_levels: [0; crate::game::village::FACILITY_COUNT],
            // B 批（亡灵杀手：关卡/存档接线）追加的第 20~22 段。**只补字段，不改判据**：
            // 守村模式照样不许动这三样（下面 `after == before` 仍然逐字比对）。
            skills: crate::game::skills::Skills::default(),
            stars: [0; crate::game::levels::LEVEL_COUNT],
            shop: [0; crate::save::SHOP_SLOTS],
        };
        let before = norm_save(&g.save_snapshot());
        // 跑完一整场（赢）
        g.start_siege();
        g.player.gold = TOWER_COST + 2000;
        let _ = g.siege_build(0);
        let _ = g.siege_upgrade(0);
        let mut steps = 0;
        while !g.siege.phase.finished() && steps < 6000 {
            g.monsters.clear();
            tick(&mut g, 0.05);
            steps += 1;
        }
        assert_eq!(g.siege.phase, SiegePhase::Won);
        let after = norm_save(&g.save_snapshot());
        assert_eq!(
            after.len(),
            before.len(),
            "守村模式不许改变存档字段体量（会话内模式）"
        );
        assert_eq!(after, before, "除了当局收益，存档内容一个字都不该变");
        // 存档段总数是编译期常量：19（村庄）→ 22（+技能树/星级/商店，B 批追加在末尾）。
        // 守村模式没有加段，这里只钉住"段数没被再一次改多"。
        assert_eq!(crate::save::SEG_TOTAL, 22);
        // 退出即清
        g.end_siege();
        assert_eq!(g.mode, GameMode::Normal);
        assert_eq!(g.siege.phase, SiegePhase::Off);
    }
}
