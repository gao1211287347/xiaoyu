//! src/game/run.rs —— 「一局」的外壳（run 状态机 / 段奖励 / 本局统计）。
//!
//! 定调：**爽快割草 + 一局 10 分钟**。手感与数值（顿帧、白闪、连杀、小怪 1 下死、
//! 波次 4~8 只）都在别处，这里只补"一局"这个壳：
//!
//! ```text
//! 0:00  进洞（第 1 段开始）
//! 2:30  第 1 段完成 → 奖励（装备）+ 横幅「第 1 关完成」
//! 5:00  第 2 段完成 → 再给一次
//! 7:30  第 3 段完成 → 关底 BOSS
//! 9:00  BOSS 倒下 → 撤离 / 结算
//! 10:00 结算面板（战利品 / 连杀 / 用时）
//! ```
//!
//! **段进度用击杀数驱动**（打得快就推得快 = 爽快），计时只做兜底：
//! - 段内计时 > [`SEG_TIMEOUT`]（240s）→ 强制进下一段，防卡关；
//! - 全局 [`RUN_FORCE_BOSS_T`]（600s）→ 直接跳关底 BOSS。
//!   没有这一条的话「3 × 240s 兜底 + BOSS」会顶破 12 分钟预算，所以全局兜底把
//!   三段的总时长夹到 600s，给 BOSS 留 ~2 分钟。
//!
//! run 是**会话内**状态：不进存档（`src/save.rs` 一行没改）。玩家死了 / 退出就重开一局。
//!
//! `Cleared` 之后**不锁操作、不传送**：玩家可以继续逛，界面自己提示"本局已完成"。

use macroquad::prelude::*;

use super::{combat, dialogue, levels, monster, AiState, Game, ItemKind};

/// 一局分几段；第 3 段完成 = 关底 BOSS
pub const SEG_COUNT: u8 = 3;
/// 段内计时兜底（秒）：没打够也强制进下一段。
///
/// **必须满足 `SEG_COUNT × SEG_TIMEOUT < RUN_FORCE_BOSS_T`**（3 × 150 = 450 < 600），
/// 否则最后一段的兜底永远轮不到（旧值 240 → 720 > 600，第 3 段是被全局兜底硬拉过去的）。
pub const SEG_TIMEOUT: f32 = 150.0;
/// 全局兜底（秒）：到这里无论打没打够都直接进关底 BOSS
pub const RUN_FORCE_BOSS_T: f32 = 600.0;
/// 关底 BOSS 段硬超时（秒）：进入 `Boss` 后 BOSS **仍存活**且超过这个时间 → 本局按
/// "BOSS 未讨伐"收尾（进 `Cleared`，结算标 未通关）。
///
/// 没有这条就是**永久卡 phase=4**：BOSS 活着但玩家杀不到（刷在水里/墙里、跑出视野后
/// 重刷失败……）时，旧逻辑只有"实体不在了 → 3s 重刷"这一条，而实体"在"就什么都不做。
/// 120s = 一局 12 分钟预算里给 BOSS 留的那 2 分钟（见 [`BOSS_BUDGET_T`]）。
pub const BOSS_TIMEOUT: f32 = 120.0;
/// 战利品列表上限（UI 直接显示，只留最近的）
pub const LOOT_CAP: usize = 8;
/// 关底 BOSS 的时间预算（秒）：`RUN_FORCE_BOSS_T + BOSS_BUDGET_T` = 一局最长 12 分钟。
/// 只在单测里被断言用到（运行时不用它做强制：不锁操作是设计原则）。
#[cfg(test)]
const BOSS_BUDGET_T: f32 = 120.0;

/// 一局所处的阶段（`RunState::phase` 的语义真源）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunPhase {
    /// 未开局（`Game::new` 之后立刻进 `Seg(1)`；`Game::end_run` 收尾也回这里）
    Idle,
    /// 第 1..=3 段
    Seg(u8),
    /// 关底 BOSS 阶段
    Boss,
    /// 本局完成（BOSS 已倒下）：不锁操作，只是界面提示可以回村口开下一局
    Cleared,
}

impl RunPhase {
    /// 契约编码：0=Idle 1..3=Seg 4=Boss 5=Cleared
    pub fn code(self) -> u8 {
        match self {
            RunPhase::Idle => 0,
            RunPhase::Seg(n) => n.clamp(1, SEG_COUNT),
            RunPhase::Boss => 4,
            RunPhase::Cleared => 5,
        }
    }

    /// 当前段号（Idle=0，Boss/Cleared=最后一段，方便 UI 显示"第 N 关"）
    pub fn seg(self) -> u8 {
        match self {
            RunPhase::Idle => 0,
            RunPhase::Seg(n) => n.clamp(1, SEG_COUNT),
            RunPhase::Boss | RunPhase::Cleared => SEG_COUNT,
        }
    }
}

/// **与 `src/ui/**` 的契约**（另一个 agent 只读这个结构，不碰 game 内部字段）。
#[derive(Clone, Debug, Default)]
pub struct RunState {
    /// 0=Idle 1..3=Seg 4=Boss 5=Cleared
    pub phase: u8,
    /// 当前段
    pub seg: u8,
    pub seg_kill: u32,
    pub seg_need: u32,
    /// 本局已用时（秒）
    pub run_t: f32,
    pub kills: u32,
    pub combo_max: u32,
    /// 已获得战利品名（≤8 条，UI 直接显示）
    pub loot_names: Vec<String>,
}

/// 结算数据（战利品 / 连杀 / 用时 / 各段用时 + **历史最佳对比**）。
///
/// `best_*` 是**本局结算之后**的历史最佳（`Game::commit_best_records` 已经把本局
/// 折进去了）：破了纪录时 `best_combo == 本局 combo_max`，所以面板可以写
/// 「连杀 14（最佳 14 · 新纪录）」而不会出现"新纪录却比最佳小"的鬼话。
/// **限时悬赏**（关卡内随机事件）：不额外刷怪，只统计"本段内杀了多少"，
/// 达成给魂晶。**血量池 +0%** —— 所以完全不动 par（这是选它的原因）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounty {
    /// 需要杀多少只
    pub need: u32,
    /// 已经杀了多少只
    pub got: u32,
    /// 剩余时间（秒）
    pub left: f32,
    /// 达成奖励（魂晶）
    pub reward: u32,
}

/// 悬赏参数（**纯函数**）：按关卡给"杀多少 / 给多少"，随关卡线性增长。
/// L1 = 杀 18 给 4 晶，L8 = 杀 46 给 8 晶 —— 值得做但不白送。
pub fn bounty_for(level: u8) -> Bounty {
    let lv = level.max(1) as u32;
    Bounty {
        need: 14 + 4 * lv,
        got: 0,
        left: 75.0,
        reward: 3 + lv / 2 + 1,
    }
}

/// 悬赏推进（**纯函数**）：`Some(true)` = 刚达成，`Some(false)` = 刚超时，`None` = 进行中。
pub fn bounty_tick(b: &mut Bounty, dt: f32) -> Option<bool> {
    if b.got >= b.need {
        return Some(true);
    }
    b.left -= dt.max(0.0);
    if b.left <= 0.0 {
        b.left = 0.0;
        return Some(false);
    }
    None
}

/// **追赏**（纯函数）：悬赏达成后，按 `roll` 决定是否立刻给下一单。
///
/// - `chain` = 已经续过几次；**最多连 2 单**（第 3 单不再续，避免卡在悬赏里出不来）
/// - 每续一单：需求 **×1.5**、奖励 **+50%+1**、时限 60 秒（比首单短，必须马上动手）
/// - `roll < 0.45` 才会续（45%）
pub fn bounty_follow_up(prev: &Bounty, chain: u8, roll: f32) -> Option<Bounty> {
    if chain >= 2 || roll >= 0.45 {
        return None;
    }
    Some(Bounty {
        need: (prev.need as f32 * 1.5).ceil() as u32,
        got: 0,
        left: 60.0,
        reward: prev.reward + prev.reward / 2 + 1,
    })
}

#[derive(Clone, Debug, Default)]
pub struct RunSummary {
    /// BOSS 是否已倒下
    pub cleared: bool,
    pub run_t: f32,
    pub kills: u32,
    pub combo_max: u32,
    /// 各段用时（超时兜底/被全局兜底跳过的段记 0）
    pub seg_times: [f32; 3],
    pub loot: Vec<String>,
    /// 本局净得金币 / 魂晶（开局快照到现在；花掉的不算进去 —— 用 saturating_sub）
    pub gold_gain: u32,
    pub shards_gain: u32,
    /// 本局拿到的星级（0..=3；未通关 = 0）
    pub stars: u8,
    /// BOSS 阶段耗时（含接近时间）
    pub boss_t: f32,
    // ---- 历史最佳（跨会话；0 = 还没记录 → 面板显示 "—"）----
    /// 历史最高连杀（含本局）
    pub best_combo: u32,
    /// 历史最短通关用时（秒；**0 = 还没通关过**）
    pub best_run_t: f32,
    /// 历史最高单局击杀（含本局）
    pub best_kills: u32,
    /// 通关次数（含本局）
    pub runs_cleared: u32,
    /// 本局刷新了最高连杀
    pub new_combo_rec: bool,
    /// 本局刷新了最短通关用时（首次通关也算）
    pub new_time_rec: bool,
    /// 本局刷新了最高击杀
    pub new_kills_rec: bool,
    /// 本局是**首次通关**（历史最短通关用时原本为 0）
    pub first_clear: bool,
}

/// 本局是怎么结束的（[`RunEnd::reason`] 的取值）
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RunEndReason {
    /// 玩家死亡且没有复活额度 → 回村口重开一局
    Death,
    /// 关底 BOSS 段硬超时（BOSS 活着但讨伐不了）
    BossTimeout,
    /// 其它主动收尾（`end_run()` 直调）；`Default` 取值
    #[default]
    Manual,
}

impl RunEndReason {
    /// 稳定字符串码（UI / 日志用；不参与存档）
    pub fn code(self) -> &'static str {
        match self {
            RunEndReason::Death => "death",
            RunEndReason::BossTimeout => "boss_timeout",
            RunEndReason::Manual => "manual",
        }
    }
    /// 结算面板标题（UI 下一批直接用这个，别自己拼）
    pub fn title(self) -> &'static str {
        match self {
            RunEndReason::Death => "本局结束 · 阵亡",
            RunEndReason::BossTimeout => "本局结束 · BOSS 未讨伐",
            RunEndReason::Manual => "本局结束",
        }
    }
}

/// 一次「本局结束」的可观测事件（C8）。
///
/// 以前死亡结算是**隐形**的：`player::respawn` 里 `end_run()` 之后同帧就 `start_run()`，
/// 于是 `run.phase` 从没被 UI 看到过 `5`（Cleared）→ 死亡局的结算面板永远不弹，
/// 只有 BOSS 超时的 `abort_run` 会弹。`end_run` 现在把这份快照留在
/// [`Game::last_run_end`] 上，UI 读 [`Game::take_run_end`] 取走（取走即清，只弹一次）。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RunEnd {
    /// 为什么结束
    pub reason: RunEndReason,
    /// 是否通关（BOSS 已倒下）
    pub cleared: bool,
    /// 本局用时（秒）/ 击杀 / 最高连杀 / BOSS 段耗时
    pub run_t: f32,
    pub kills: u32,
    pub combo_max: u32,
    pub boss_t: f32,
    /// 结算之后的历史最佳（含本局）；面板写「本局 X（最佳 Y）」用这四个
    pub best_combo: u32,
    pub best_kills: u32,
    pub best_run_t: f32,
    pub runs_cleared: u32,
    /// 本局破了哪几项纪录
    pub new_combo_rec: bool,
    pub new_kills_rec: bool,
    pub new_time_rec: bool,
    /// 本局拿到的星级（0..=3；0 = 没通关。已按 max 写进存档第 21 段）
    pub stars: u8,
    /// 本局净得金币 / 魂晶（结算卡显示用）
    pub gold_gain: u32,
    pub shards_gain: u32,
}

impl RunEnd {
    /// 一行给人看的结算文案（面板副标题 / 日志共用）
    pub fn line(&self) -> String {
        format!(
            "{}：用时 {:.1}s · 击杀 {}（最佳 {}）· 最高连杀 {}（最佳 {}）",
            self.reason.title(),
            self.run_t,
            self.kills,
            self.best_kills,
            self.combo_max,
            self.best_combo
        )
    }
}

/// 一局的全部内部状态。
///
/// `Default` = `Idle`（未开局）；`Game::new` / `reset_world_state` / `start_run` 会推进到 `Seg(1)`。
#[derive(Clone, Debug)]
pub(crate) struct RunTrack {
    pub(crate) phase: RunPhase,
    pub(crate) seg_kill: u32,
    pub(crate) seg_need: u32,
    /// 当前段已用时（段内计时，兜底判定用）
    pub(crate) seg_t: f32,
    /// 本局总击杀
    pub(crate) kills: u32,
    /// 各段用时
    pub(crate) seg_times: [f32; 3],
    /// 已获得战利品名（≤ [`LOOT_CAP`]）
    pub(crate) loot: Vec<String>,
    /// 关底 BOSS 的实体 id（死了 → 本局完成；被"跑太远回收"了 → 重新叫出来）
    pub(crate) boss_id: Option<u32>,
    /// BOSS 阶段**累计**用时（单调，重刷不清零）—— 结算面板与 [`BOSS_TIMEOUT`] 判据都读它
    pub(crate) boss_t: f32,
    /// BOSS 被回收后的重刷倒计时（秒）：到 3s 静默重刷一只；BOSS 活着时一直清零
    pub(crate) boss_respawn_t: f32,
    /// 关底 BOSS 是否被打死
    pub(crate) boss_down: bool,
    /// 通关那一瞬间冻结的本局用时（0 = 还没通关）。
    /// 为什么需要它：进入 `Cleared` 后玩家还能继续逛，`run_t` 会一直涨，
    /// 结算面板的"用时"就会从 3:21 一路涨到 5:00 —— 玩家看到的是"我明明 3:21 打完的"。
    pub(crate) cleared_t: f32,
    /// 本局的个人最佳是否已经结算过（一局只 commit 一次；`start_run` 经 `Default` 复位）
    pub(crate) best_committed: bool,
    /// 本局刷新了最高连杀（结算面板高亮用）
    pub(crate) new_combo_rec: bool,
    /// 本局刷新了最短通关用时（首次通关也算）
    pub(crate) new_time_rec: bool,
    /// 本局刷新了最高击杀
    pub(crate) new_kills_rec: bool,
    /// 本局是首次通关（历史最短通关用时原本为 0）
    pub(crate) first_clear: bool,
    /// 本局拿到的星级（0..=3；`settle_level_stars` 写一次，`RunEnd` 直接读）
    pub(crate) level_stars: u8,
    /// 本局的星级是否已经结算过（一局只算一次：BOSS 倒下那帧 + `end_run` 幂等）
    pub(crate) level_settled: bool,
    /// **本帧是否已经推进过一段**（`run_tick` 与 `run_on_kill` 两处都会推进，同帧 AoE 多杀
    /// 一次跨两段会让被跨过的段 `seg_times` 记 0）。每帧开头清零，`finish_segment` 置位。
    pub(crate) seg_advanced_frame: bool,
}

impl Default for RunTrack {
    fn default() -> Self {
        Self {
            phase: RunPhase::Idle,
            seg_kill: 0,
            seg_need: seg_need(1),
            seg_t: 0.0,
            kills: 0,
            seg_times: [0.0; 3],
            loot: Vec::new(),
            boss_id: None,
            boss_t: 0.0,
            boss_respawn_t: 0.0,
            boss_down: false,
            best_committed: false,
            cleared_t: 0.0,
            new_combo_rec: false,
            new_time_rec: false,
            new_kills_rec: false,
            first_clear: false,
            level_stars: 0,
            level_settled: false,
            seg_advanced_frame: false,
        }
    }
}

// ------------------------------------------------------------------ 段需求

/// 每段击杀需求：12 / 16 / 20。
///
/// 按 10 分钟一局的预算反推：一局三段共 48 只。前期一波 4~8 只、间隔 6.0→2.2s，
/// 实机约 2.4 只/秒（含跑位），48 只 ≈ 2.5~3 分钟清完三段，剩下时间给 BOSS 与逛图；
/// 打得更快的玩家会更快推段（正是"爽快"要的），打得慢的由 240s 段内兜底 + 600s 全局兜底兜住。
/// 每段"打得快就提前过关"的击杀门槛。
///
/// **为什么要从 12/16/20 提到 100/120/140**：实测刷怪供给约 **1.2 只/秒**（6 只/波 ÷ 5.7~4.9s 间隔），
/// 原来的 12/16/20 让**每段只要 11~13 秒**就过关 → 一局总时长只有 ~45 秒，和"一局 10 分钟"完全不符
/// （这是用户"感觉不对"的头号来源）。按 1.2 只/秒换算：
///   100 杀 ≈ 83s、120 杀 ≈ 100s、140 杀 ≈ 117s → 三段约 300s（5 分钟）跑得快的人；
///   加上关底 BOSS（60~120s）≈ 6~7 分钟；不主动打怪时靠下面的 `SEG_TIMEOUT`（150s×3=450s）
///   + BOSS ≈ 9.5 分钟兜底。两头都落在"一局 8~10 分钟"的目标区间内。
pub fn seg_need(seg: u8) -> u32 {
    match seg {
        0 | 1 => 100,
        2 => 120,
        _ => 140,
    }
}

/// 段需求按画质档（`monster_target` = 同屏基础怪数）微调：低档同屏怪少 → 击杀慢，
/// 需求降 3，避免低配机上一局被拖过 12 分钟；高档不抬（打得已经够快，抬需求只会拖长）。
/// 段需求（**已不再按画质档打折**）。
///
/// 2026-12-12：原来低画质档（`monster_target ≤ 14`）每波 −3，理由是"低档同屏怪少 → 击杀慢"。
/// **实测推翻**：波 6~10 只、间隔 2.4→1.1s 时，`cap=23`（低档）与 `cap=34`（标准档）在玩家
/// 1.5/2.5/3.5 杀/秒三档下 90 秒击杀数**完全相同（132/220/305）** —— cap 远大于单波，
/// **刷怪闸门在玩家杀不过来之前根本不会触发**，所以"怪少 → 慢"这个前提不成立。
/// user 2026-12-12 点头删掉这 −3：两档同需求。（`monster_target` 参数保留，调用点不用改。）
pub fn seg_need_for(seg: u8, _monster_target: usize) -> u32 {
    seg_need(seg)
}

/// 第 `level` 关第 `seg` 段的三波击杀需求 —— **从 [`levels::LEVELS`] 表读**，run 里不再写死。
///
/// B 批把 8 关表（`kills: [u16; 3]`）做完了，但一局还在用 `seg_need()` 那组常量；
/// 这里就是那条接线的唯一入口：`run.rs` 只认"关卡表"，表里第 N 关的三波杀数就是它。
/// 越界关（0/9）兜底第 1 关，绝不 panic（UI/存档都会喂脏值）。
pub fn seg_need_at(level: u8, seg: u8) -> u32 {
    let Some(def) = levels::level_def(level) else {
        // 表外（0/9 这种脏关卡号）：退回旧常量组，行为与接线前一字不差
        return seg_need_for(seg, usize::MAX);
    };
    def.kills[(seg.clamp(1, SEG_COUNT) as usize) - 1] as u32
}

// ------------------------------------------------------------------ Game 侧实现

impl Game {
    /// 当前关（`Game::level`）这一段的击杀需求：**关卡表 × 画质档修正**。
    ///
    /// 档位修正沿用 [`seg_need_for`] 的老规矩（`monster_target <= 14` 降 3，下限 6）：
    /// 低配机同屏怪少 → 击杀慢，需求不降就会把一局拖过 12 分钟。
    pub(crate) fn seg_need_now(&self, seg: u8) -> u32 {
        // 不再按画质档打折（理由见 `seg_need_for` 的注释：实测证明闸门不会先触发）
        seg_need_at(self.level, seg)
    }

    /// 本关关底血量倍率（`levels::LevelDef::boss_hp_mul`；越界关兜底 1.0 = 原血量）
    pub(crate) fn boss_hp_mul_now(&self) -> f32 {
        levels::level_def(self.level).map(|d| d.boss_hp_mul).unwrap_or(1.0)
    }

    /// 把刚刷出来的关底 BOSS 血量乘上本关倍率，**不改 `monster::boss_hp_for_game` 的公式本体**
    /// （那个公式负责"按玩家 DPS 反推 25 秒 TTK"，本批只在它上面乘系数）。
    fn scale_run_boss(&mut self, id: Option<u32>) -> Option<u32> {
        let mul = self.boss_hp_mul_now();
        if let Some(id) = id {
            if mul > 1.0 {
                for m in self.monsters.iter_mut() {
                    if m.id == id {
                        m.hp *= mul;
                        m.hp_max *= mul;
                    }
                }
            }
        }
        id
    }

    /// 本局结算关卡星级（**一局只算一次**）：算 `levels::stars_for` → 取 max 写档 → 打一行日志。
    ///
    /// 调用点：BOSS 倒下那一帧（[`Game::run_on_kill`]）与一局收尾（[`Game::end_run_with`]）。
    /// 幂等：`run.level_settled` 一置位就不再算，避免"赢了之后 end_run 又结算一次"把
    /// 血量/用时口径换成通关后逛图的那一遍（那时 hp 已经回满、run_t 也在涨）。
    pub(crate) fn settle_level_stars(&mut self) -> u8 {
        if self.run.level_settled {
            return self.run.level_stars;
        }
        self.run.level_settled = true;
        let cleared = self.run.boss_down;
        let hp_frac = self.star_hp_frac();
        // 用时取"通关定格值"（clear 之后 `run_t` 还会涨，不能拿它算第 3 星）
        let t = if self.run.cleared_t > 0.0 {
            self.run.cleared_t
        } else {
            self.run_t
        };
        let s = self.record_level_result(self.level, cleared, hp_frac, t);
        self.run.level_stars = s;
        if s > 0 {
            self.log(format!("第 {} 关 {}", self.level, "★".repeat(s as usize)));
        }
        s
    }

    /// 第 2 星用的血量比例：**按真实上限** `hp_max_eff()`（含商店「坚韧」/局内补给的血量加成）算。
    ///
    /// 原来除的是基础字段 `hp_max` —— 买了坚韧（上限 ×1.4）后 hp 可以涨到 1.4×base，
    /// 于是 `hp/hp_max` 恒 >1 → clamp 成 1 → **2 星白送**（2026-12-18 抓到的）。
    pub(crate) fn star_hp_frac(&self) -> f32 {
        let max = self.player.hp_max_eff();
        if max > 0.0 {
            (self.player.hp / max).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// 契约：UI 只读这个。
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    /// 对外显示的"本局用时"：通关后定格在 `cleared_t`，否则实时 `run_t`。
    /// （玩家在结算面板上看到的时间必须等于他纪录进排行榜的那个时间。）
    fn shown_run_t(&self) -> f32 {
        if self.run.phase == RunPhase::Cleared && self.run.cleared_t > 0.0 {
            self.run.cleared_t
        } else {
            self.run_t
        }
    }

    pub fn run_state(&self) -> RunState {
        let r = &self.run;
        RunState {
            phase: r.phase.code(),
            seg: r.phase.seg(),
            seg_kill: r.seg_kill,
            seg_need: r.seg_need,
            run_t: self.shown_run_t(),
            kills: r.kills,
            combo_max: self.combo_max,
            loot_names: r.loot.clone(),
        }
    }

    /// 结算面板数据（`src/ui/**` 读；本文件内 `end_run` 也在读）。
    pub fn run_summary(&self) -> RunSummary {
        RunSummary {
            cleared: self.run.boss_down,
            run_t: self.shown_run_t(),
            kills: self.run.kills,
            combo_max: self.combo_max,
            seg_times: self.run.seg_times,
            loot: self.run.loot.clone(),
            gold_gain: self.player.gold.saturating_sub(self.run_gold0),
            shards_gain: self.player.shards.saturating_sub(self.run_shards0),
            boss_t: self.run.boss_t,
            best_combo: self.best_combo,
            best_run_t: self.best_run_t,
            best_kills: self.best_kills,
            runs_cleared: self.runs_cleared,
            new_combo_rec: self.run.new_combo_rec,
            new_time_rec: self.run.new_time_rec,
            new_kills_rec: self.run.new_kills_rec,
            first_clear: self.run.first_clear,
            stars: self.run.level_stars,
        }
    }

    /// **一局的个人最佳结算**（幂等：一局只算一次）。
    ///
    /// 规则（结算面板的"对手"就是这么来的）：
    /// * `best_combo / best_kills`：**任何收尾都更新**（死在半路也是成绩）；
    /// * `best_run_t / runs_cleared`：**只有"真正通关"（BOSS 倒下）才更新** ——
    ///   被 BOSS 拖到超时、或玩家阵亡，都不许把"最短通关用时"刷成一次没通关的用时；
    /// * `best_run_t` 用 `min`，`0` 视为"还没通关过"（无穷大），所以第一次通关必然刷新；
    /// * 首次通关额外置 `first_clear` —— 面板要写「首次通关」而不是「新纪录」。
    ///
    /// 调用点：BOSS 倒下那一刻（[`Game::run_on_kill`]）与一局收尾（[`Game::end_run`]）。
    /// **`start_run` 绝不清这四项**（它们挂在 `Game` 上，不进 `RunTrack`）。
    pub(crate) fn commit_best_records(&mut self) {
        if self.run.best_committed {
            return;
        }
        self.run.best_committed = true;
        let (combo, kills) = (self.combo_max, self.run.kills);
        if combo > self.best_combo {
            self.best_combo = combo;
            self.run.new_combo_rec = true;
        }
        if kills > self.best_kills {
            self.best_kills = kills;
            self.run.new_kills_rec = true;
        }
        if self.run.boss_down {
            self.runs_cleared = self.runs_cleared.saturating_add(1);
            let t = if self.run_t.is_finite() { self.run_t.max(0.0) } else { 0.0 };
            if self.best_run_t <= 0.0 {
                // 首次通关：0 视为无穷大，这一局必然成为纪录
                self.best_run_t = t;
                self.run.first_clear = true;
                self.run.new_time_rec = true;
            } else if t < self.best_run_t {
                self.best_run_t = t;
                self.run.new_time_rec = true;
            }
        }
    }

    /// 重开一局：段计数 / 本局统计 / 连杀全清；**角色等级与背包一件不动**（不进存档）。
    ///
    /// **村庄设施等级也一件不动**（跨局永久）：这里只把「本局」的量重置 ——
    /// 祭坛给的复活次数 = 祭坛等级（0~3）。设施等级本身由 `Game::village` 持有，进存档。
    pub fn start_run(&mut self) {
        self.run = RunTrack::default();
        // 本局收获的基线（结算显示「金币 +N / 魂晶 +M」= 现在 − 这个快照）
        self.run_gold0 = self.player.gold;
        self.run_shards0 = self.player.shards;
        // E5：**本局补给一局一清**（新的一局必须重新买 —— 否则上一局的战意会白送过来）
        self.clear_run_buffs();
        // 本局复活次数 = 祭坛等级（每局重置；跨局买到的等级不清）
        let shrine_lv = self.village.level(crate::game::Facility::Shrine);
        self.village.set_revives_left(shrine_lv);
        self.sync_village_bonus();
        self.run.phase = RunPhase::Seg(1);
        // 关卡表：三波杀数 / 目标时长 / 关底倍率都从 `levels::LEVELS` 取（见 `seg_need_at`）
        let def = levels::level_def(self.level).unwrap_or(&levels::LEVELS[0]);
        self.run.seg_need = self.seg_need_now(1);
        // 本局时钟归零：波次节奏（monster::wave_interval）跟着从"稀疏"重新起步
        self.run_t = 0.0;
        self.run.cleared_t = 0.0;
        self.wave_t = 0.0;
        self.combo_kill = 0;
        self.combo_win = 0.0;
        self.combo_max = 0;
        self.first_clear_shards_got = 0; // 上一局的首通奖励不许漏到这一局的横幅里
        // 悬赏：35% 概率本局有（**不刷怪**，只是额外目标 → 不影响血量池与 par）
        self.bounty = if fastrand::f32() < 0.35 {
            Some(bounty_for(self.level))
        } else {
            None
        };
        self.bounty_chain = 0;
        self.banner = None;
        let need = self.run.seg_need;
        // 开场旁白：第 N 关一句（文案唯一源在 `game/dialogue.rs` 的 `STORY_OPENINGS`）。
        // 横幅第一行仍给"第N关·名字"（可读性），第二行换成剧情旁白 —— 目标秒数进 log。
        let opening = dialogue::STORY_OPENINGS
            .get((def.id as usize).saturating_sub(1))
            .copied()
            .unwrap_or("");
        self.show_banner(
            format!("第 {} 关 · {}", def.id, def.name),
            opening,
        );
        self.log(format!(
            "一局开始：第 {} 关「{}」（{} 只 · 目标 {:.0}s · 关底 x{:.2}）",
            def.id, def.name, need, def.par_time, def.boss_hp_mul
        ));
    }

    /// 结束本局（回村口 / 弹出结算）：记录结算数据并进 `Cleared`。
    /// **不传送、不锁操作**——玩家想继续逛就继续逛。
    ///
    /// **C8**：收尾的同时把一份快照挂到 [`Game::last_run_end`]（一次性可观测事件），
    /// 因为死亡路径下一帧就 `start_run()` 把 `phase` 抹回 `Seg(1)`，UI 看不到 `5`。
    /// **native 诊断探针用**：把当前局快进到「关底 BOSS 被打死」= 通关（只给 `XSJ_SIM_CLEAR` 用）。
    #[cfg(not(target_arch = "wasm32"))]
    pub fn debug_force_clear(&mut self) {
        self.start_run();
        self.run.phase = RunPhase::Boss;
        let Some(id) = monster::spawn_boss_near(self, 4.0, 8.0) else { return };
        self.run.boss_id = Some(id);
        self.run_on_kill(id);
    }

    pub fn end_run(&mut self) {
        self.end_run_with(RunEndReason::Manual);
    }

    /// 带原因的收尾（死亡 / BOSS 超时 / 其它）：结算逻辑全在 [`Game::end_run`]，
    /// 这里只多一件事 —— 把 `reason` 记进 [`Game::last_run_end`]，让 UI 下一批能弹面板。
    pub fn end_run_with(&mut self, reason: RunEndReason) {
        // 先结算个人最佳，再取 summary —— 顺序反了面板会显示"旧最佳 + 本局成绩"，
        // 破纪录时就会出现「连杀 14（最佳 9）」这种自相矛盾。
        self.commit_best_records();
        // 没通关的收尾直接 0 星（`record_level_result` 不写档）；已通关的这次是幂等 no-op
        let stars = self.settle_level_stars();
        let s = self.run_summary();
        let state = if s.cleared { "通关" } else { "未通关" };
        let loot_n = s.loot.len();
        self.log(format!(
            "本局结算（{}）：用时 {:.1}s / 击杀 {} / 最高连杀 {} / BOSS {:.1}s / 各段 {:.0}+{:.0}+{:.0}s / 战利品 {} 件",
            state,
            s.run_t,
            s.kills,
            s.combo_max,
            s.boss_t,
            s.seg_times[0],
            s.seg_times[1],
            s.seg_times[2],
            loot_n
        ));
        if self.run.cleared_t <= 0.0 {
            self.run.cleared_t = self.run_t;   // 通关那一刻定格（幂等：只记第一次）
        }
        self.run.phase = RunPhase::Cleared;
        // C8：一次性事件快照。**`start_run()` 不清它**（它是"上一局"的事实，
        // 归 UI 消费；[`Game::take_run_end`] 取走即清），否则死亡局又变回隐形结算。
        self.last_run_end = Some(RunEnd {
            reason,
            cleared: s.cleared,
            run_t: s.run_t,
            kills: s.kills,
            combo_max: s.combo_max,
            boss_t: s.boss_t,
            best_combo: s.best_combo,
            best_kills: s.best_kills,
            best_run_t: s.best_run_t,
            runs_cleared: s.runs_cleared,
            new_combo_rec: s.new_combo_rec,
            new_kills_rec: s.new_kills_rec,
            new_time_rec: s.new_time_rec,
            stars,
            gold_gain: s.gold_gain,
            shards_gain: s.shards_gain,
        });
        let ev = self.last_run_end.clone().unwrap_or_default();
        self.log(ev.line());
        // E5：**收尾即清补给**（结算面板读的是上面那份快照，与补给无关）。
        // 与 `start_run()` 双向清零：任一条路径漏掉都不会出现"下一局白拿"。
        self.clear_run_buffs();

        // 过关旁白：第 1~7 关通关各一句（第 8 关走结局旁白，见下）。
        // 与开局旁白成对：进门一句、出门一句，关卡之间不再只剩数字。
        if ev.cleared && self.level != levels::ENDING_LEVEL {
            let line = dialogue::STORY_CLEARS
                .get((self.level as usize).saturating_sub(1))
                .copied()
                .unwrap_or("");
            if !line.is_empty() {
                self.show_banner(format!("第 {} 关 · 已过", self.level), line);
            }
        }
        // 结局旁白：**第 8 关通关**这一次才播（一次性，靠 `story_end_shown` 记住）。
        // 文案唯一源 `dialogue::STORY_WIN`；没打通只记 log，不打断玩家。
        if ev.cleared && self.level == levels::ENDING_LEVEL && !self.story_end_shown {
            self.story_end_shown = true;
            self.show_banner("镇魂灯 · 重燃", dialogue::STORY_WIN);
        }
    }

    /// 每帧推进一局（`Game::update` 里调，**在 `player::update` 之前**）：本局时钟 /
    /// 段内兜底 / BOSS 存活检查。
    pub(crate) fn run_tick(&mut self, dt: f32) {
        // 悬赏超时：只在"局内"计时（大厅/时停都不掉时间）
        if self.run.phase == RunPhase::Seg(1)
            || matches!(self.run.phase, RunPhase::Seg(_))
            || self.run.phase == RunPhase::Boss
        {
            if let Some(b) = self.bounty.as_mut() {
                if bounty_tick(b, dt) == Some(false) {
                    self.bounty = None;
                    self.log("悬赏超时");
                }
            }
        }
        // 每帧只许推进一段：`run_tick`（本函数）与 `run_on_kill`（combat 里）都会调
        // `finish_segment`，同帧 AoE 多杀 + 兜底同时成立时旧版会一次跨两段、被跨过的段记 0 秒。
        self.run.seg_advanced_frame = false;
        if self.run.phase != RunPhase::Idle {
            // 本局时钟（波次密度 `monster::wave_interval` 也读它）
            self.run_t += dt;
        }
        match self.run.phase {
            RunPhase::Seg(seg) => {
                self.run.seg_t += dt;
                if self.run.seg_kill == 0 {
                    // 还没开张：需求跟着当前画质档刷新（换档/换机都不吃亏）
                    self.run.seg_need = self.seg_need_now(seg);
                }
                let timeout = self.run.seg_t >= SEG_TIMEOUT;
                let force = self.run_t >= RUN_FORCE_BOSS_T;
                if (timeout || force) && !self.run.seg_advanced_frame {
                    self.finish_segment(seg, force);
                }
            }
            RunPhase::Boss => {
                self.run.boss_t += dt;
                // BOSS 被"跑出视野回收"（不是被打死）：3 秒后在附近静默再叫出来，
                // 否则这局卡死在 Boss 段。**重刷不播报**（旧版每 3s 弹一次 banner + sfx 刷屏）。
                let alive = match self.run.boss_id {
                    Some(id) => self
                        .monsters
                        .iter()
                        .any(|m| m.id == id && m.state != AiState::Dead),
                    None => false,
                };
                if alive {
                    self.run.boss_respawn_t = 0.0;
                    // 硬超时：BOSS 活着但玩家讨伐不了 → 收尾，**绝不允许永久停在 phase=4**
                    if self.run.boss_t >= BOSS_TIMEOUT {
                        self.abort_run("BOSS 未讨伐：超时");
                    }
                } else {
                    self.run.boss_respawn_t += dt;
                    if self.run.boss_respawn_t >= 3.0 {
                        self.run.boss_respawn_t = 0.0;
                        self.spawn_run_boss_silent();
                    }
                }
            }
            RunPhase::Idle | RunPhase::Cleared => {}
        }
    }

    /// BOSS 段硬超时收尾：本局按"未通关"结算并进 `Cleared`（不传送、不锁操作）。
    /// 与 [`Game::end_run`] 的区别只是多一条横幅 + 日志说明为什么结束。
    fn abort_run(&mut self, reason: &str) {
        self.run.boss_down = false;
        self.show_banner(
            "本局结束 · BOSS 未讨伐",
            format!("{} · 用时 {:.0}s（回村口可开下一局）", reason, self.run_t),
        );
        self.log(format!("本局结束：{}", reason));
        self.end_run_with(RunEndReason::BossTimeout);
    }

    /// 击杀钩子（`combat::kill_monster` 末尾调）。段进度靠它推进，关底 BOSS 倒下也在这里收尾。
    /// 击杀 → 推进悬赏（所有击杀都会经过 `run_on_kill`，挂这里最省事）
    fn bounty_on_kill(&mut self) {
        let Some(b) = self.bounty.as_mut() else { return };
        if b.got < b.need {
            b.got += 1;
        }
        if b.got < b.need {
            return;
        }
        let prev = *b;
        self.bounty = None;
        let reward = prev.reward;
        self.player.shards = self.player.shards.saturating_add(reward);
        crate::input::sfx(2);
        // 追赏：达成后有 45% 概率立刻给下一单（最多连 2 单 → 单个悬赏事件最多拿 3 单的奖励）
        let chain = self.bounty_chain;
        match bounty_follow_up(&prev, chain, fastrand::f32()) {
            Some(next) => {
                self.bounty = Some(next);
                self.bounty_chain = chain.saturating_add(1);
                self.show_banner(
                    "悬赏达成 · 追赏！",
                    format!("+{reward} 魂晶 · 再杀 {} 只再给 {}", next.need, next.reward),
                );
                self.log(format!(
                    "悬赏达成：魂晶 +{reward}（追赏 {}/{} 只 → +{}）",
                    next.need, next.need, next.reward
                ));
            }
            None => {
                self.show_banner("悬赏达成", format!("魂晶 +{reward}"));
                self.log(format!("悬赏达成：魂晶 +{reward}"));
            }
        }
    }

    pub(crate) fn run_on_kill(&mut self, id: u32) {
        self.bounty_on_kill();
        self.run.kills = self.run.kills.saturating_add(1);
        match self.run.phase {
            RunPhase::Seg(seg) => {
                self.run.seg_kill = self.run.seg_kill.saturating_add(1);
                if self.run.seg_kill >= self.run.seg_need && !self.run.seg_advanced_frame {
                    let force = self.run_t >= RUN_FORCE_BOSS_T;
                    self.finish_segment(seg, force);
                }
            }
            RunPhase::Boss => {
                if self.run.boss_id == Some(id) {
                    self.run.boss_down = true;
                    if self.run.cleared_t <= 0.0 {
                        self.run.cleared_t = self.run_t;
                    }
                    self.run.phase = RunPhase::Cleared;
                    // 通关的这一瞬间就结算个人最佳（**不是等 end_run**：赢了之后
                    // `end_run` 根本不会被调用，玩家直接点「再来一局」）。
                    // 也正因为此处结算，`best_run_t` 取的是通关那一刻的用时，
                    // 而不是玩家在 Cleared 状态里继续逛的时间。
                    self.commit_best_records();
                    // 星级**在通关这一帧**就记账（与个人最佳同一个理由：赢了之后
                    // `end_run` 不会被调用，玩家直接点「再来一局」）
                    self.settle_level_stars();
                    let (t, k, c, bt) =
                        (self.run_t, self.run.kills, self.combo_max, self.run.boss_t);
                    // 首通奖励必须出现在**横幅**里（奖励可视性 > 剧情：这条规矩来自
                    // 首杀 BOSS 那次 —— 只有文案没有发放、或发放了但玩家看不见，都算假数字）
                    let bonus = self.first_clear_shards_got;
                    let sub = if bonus > 0 {
                        format!(
                            "用时 {:.1}s · 击杀 {} · 最高连杀 {} · BOSS {:.1}s · **首通 +{} 魂晶**",
                            t, k, c, bt, bonus
                        )
                    } else {
                        format!(
                            "用时 {:.1}s · 击杀 {} · 最高连杀 {} · BOSS {:.1}s",
                            t, k, c, bt
                        )
                    };
                    self.show_banner("本局完成 · 撤离", sub.clone());
                    self.log(format!("本局完成：{}（回村口可开下一局）", sub));
                    crate::input::sfx(8);
                }
            }
            RunPhase::Idle | RunPhase::Cleared => {}
        }
    }

    /// 刷关底 BOSS：**直接用现有 `monster::spawn_boss_near`**（血量走 `boss_hp_for(level)`，
    /// 与野外"深渊领主"同一套数值，不另写一套），距离 16~24 格 —— 玩家 3~4 秒就能接上，
    /// 不会因为"BOSS 在 44 格外"把 2 分钟的 BOSS 预算耗在跑路上。**首次**刷出会播报。
    fn spawn_run_boss(&mut self) {
        let id = monster::spawn_boss_near(self, 16.0, 24.0);
        // 关底血量 = 原公式（按玩家 DPS 反推 25s TTK）× 本关倍率（第 8 关 ×4.2）
        self.run.boss_id = self.scale_run_boss(id);
    }

    /// 重刷（BOSS 被回收后）：静默版本 —— 不弹 banner、不打日志、不放音效。
    fn spawn_run_boss_silent(&mut self) {
        let id = monster::spawn_boss_near_quiet(self, 16.0, 24.0);
        self.run.boss_id = self.scale_run_boss(id);
    }

    /// 段完成：记用时 → 发奖励 → 进下一段 / 刷关底 BOSS。
    ///
    /// `force_boss` = 被全局兜底（600s）拉上来的：剩下没打够的段一并跳过。
    /// 开头置 `seg_advanced_frame` → 本帧不许再推进一段（同帧 AoE 多杀/兜底只认第一次）。
    fn finish_segment(&mut self, seg: u8, force_boss: bool) {
        self.run.seg_advanced_frame = true;
        let seg = seg.clamp(1, SEG_COUNT);
        let idx = seg as usize - 1;
        self.run.seg_times[idx] = self.run.seg_t;
        let (kills, need) = (self.run.seg_kill, self.run.seg_need);
        self.run.seg_kill = 0;
        self.run.seg_t = 0.0;
        // 每段奖励：直接装备一件更强的（复用现有掉落数值 + 词条系统）
        let loot = self.grant_segment_reward(seg);

        if seg >= SEG_COUNT || force_boss {
            if seg < SEG_COUNT {
                // 被全局兜底一并跳过的段：它们没有自己的游玩时间，但"本局已经过去的时间"是真实的
                // —— 把还没被任何段记录的那部分均分给它们，结算面板里不再出现一笔假的 0 秒。
                let recorded: f32 = self.run.seg_times[..seg as usize].iter().sum();
                let spill = (self.run_t - recorded).max(0.0);
                let n = (SEG_COUNT - seg) as f32;
                for i in seg as usize..SEG_COUNT as usize {
                    self.run.seg_times[i] = spill / n;
                }
            }
            self.run.phase = RunPhase::Boss;
            self.run.boss_t = 0.0;
            self.run.boss_respawn_t = 0.0;
            self.run.boss_down = false;
            self.spawn_run_boss();
            let sub = format!("击杀 {} / {} · 奖励 {} · 干掉它就能撤离", kills, need, loot);
            self.show_banner(format!("第 {} 关完成 · 关底 BOSS", seg), sub.clone());
            self.log(format!("第 {} 关完成（{}）—— 关底 BOSS 出现", seg, sub));
            crate::input::sfx(8);
        } else {
            let next = seg + 1;
            self.run.phase = RunPhase::Seg(next);
            self.run.seg_need = self.seg_need_now(next);
            let need_next = self.run.seg_need;
            self.show_banner(
                format!("第 {} 关完成", seg),
                format!("奖励 {} · 下一关 {} 只", loot, need_next),
            );
            self.log(format!("第 {} 关完成：{}（下一关 {} 只）", seg, loot, need_next));
            crate::input::sfx(7);
        }
    }

    /// 段奖励：**立刻装备一件比身上强的**（品质按段递进：第 1/2 段稀有、第 3 段传说）。
    ///
    /// 数值不另造一套：走 `combat::roll_gear_item`（掉落拾取同一个公式），
    /// 只加一个"比当前该部位强 25%"的下限，保证"立刻能感觉到变强"。
    /// 名字进战利品表（≤ [`LOOT_CAP`] 条，留最近的）。
    pub(crate) fn grant_segment_reward(&mut self, seg: u8) -> String {
        let kind = match seg {
            1 => ItemKind::Weapon,
            2 => ItemKind::Armor,
            _ => ItemKind::Trinket,
        };
        // 品质下限 = max(本段基准, 铁匠铺等级)：
        // 段 1/2 基准 1（稀有）、关底基准 2（传说）；铁匠铺 L1/L2/L3 → 至少 1/2/3。
        // 3 级给到「史诗」（品质 3 档），这是村庄层唯一的"掉落品质"红利。
        let base_q = if seg >= SEG_COUNT { 2 } else { 1 };
        let quality = base_q.max(self.forge_quality_floor());
        let cur = match kind {
            ItemKind::Weapon => self.player.eq_weapon.as_ref(),
            ItemKind::Armor => self.player.eq_armor.as_ref(),
            ItemKind::Trinket => self.player.eq_trinket.as_ref(),
        }
        .map(|it| it.power)
        .unwrap_or(0.0);
        let mut item = combat::roll_gear_item(kind, quality, cur * 1.25 + 0.5);
        // 铁匠铺：段奖励装备强度 +10%/级（L1 就能感觉到；品质下限单靠"稀有"在 L1 无感）
        let forge_mul = self.forge_power_mul();
        if forge_mul > 1.0 {
            item.power *= forge_mul;
        }
        let affix = item
            .affixes
            .iter()
            .flatten()
            .next()
            .map(|a| a.text())
            .unwrap_or_default();
        let label = if affix.is_empty() {
            format!("{} {} {}", item.quality_name(), item.name, kind.label())
        } else {
            format!("{} {} {}（{}）", item.quality_name(), item.name, kind.label(), affix)
        };
        let col = item.color();
        self.acquire_item(item); // 更强就自动穿上 → 数值立刻生效（包满丢旧件会记日志，A2）
        let pos = self.player.pos + vec3(0.0, 3.2, 0.0);
        self.push_text(pos, label.clone(), col);
        if self.run.loot.len() >= LOOT_CAP {
            self.run.loot.remove(0);
        }
        self.run.loot.push(label.clone());
        crate::input::sfx(5);
        label
    }

    /// 探针：`XSJ_RUN_PROBE=1` 每 10 秒打一行 `[run]`（native-only，wasm 不编译进来）。
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn native_run_probe(&self, dt: f32) {
        use std::sync::atomic::{AtomicU32, Ordering};
        use std::sync::OnceLock;
        static ON: OnceLock<bool> = OnceLock::new();
        if !*ON.get_or_init(|| std::env::var("XSJ_RUN_PROBE").is_ok()) {
            return;
        }
        static ACC: AtomicU32 = AtomicU32::new(0);
        // 阶段切换那一帧立刻打一行（否则 10s 一行会漏掉"第 1 关完成"这种关键时刻）
        static LAST: AtomicU32 = AtomicU32::new(u32::MAX);
        let s = self.run_state();
        let stamp = ((s.phase as u32) << 16) | s.seg as u32;
        let changed = LAST.swap(stamp, Ordering::Relaxed) != stamp;
        let ms = ACC.load(Ordering::Relaxed) + (dt * 1000.0) as u32;
        if ms < 10_000 && !changed {
            ACC.store(ms, Ordering::Relaxed);
            return;
        }
        ACC.store(0, Ordering::Relaxed);
        println!(
            "[run] phase={} seg={} kill={} need={} t={:.1} kills={} combo_max={}",
            s.phase, s.seg, s.seg_kill, s.seg_need, s.run_t, s.kills, s.combo_max
        );
    }
}

// ------------------------------------------------------------------ 单测

#[cfg(test)]
mod run_tests {
    use super::*;
    use crate::game::{combat, monster, AiState, MonsterKind};
    use macroquad::prelude::vec3;

    /// 造一只怪并把玩家 1 下打死（走真实 `damage_monster` → `kill_monster` → `run_on_kill` 链）
    fn kill_n(g: &mut Game, n: usize) {
        for _ in 0..n {
            let pp = g.player.pos;
            let id = g.next_id;
            g.next_id += 1;
            let mut m = monster::make_for_test(MonsterKind::Bat, pp + vec3(1.0, 0.0, 0.0), id);
            m.state = AiState::Chase;
            g.monsters.push(m);
            let idx = g.monsters.len() - 1;
            combat::damage_monster(g, idx, 1.0e4, false, pp);
            assert_eq!(g.monsters[idx].state, AiState::Dead, "这一下必须打死，否则测的不是击杀链");
        }
    }

    // ============================================ B2：关卡接线（8 关表 → 一局）

    /// 把一局推过关底并让 BOSS 倒下（走真实伤害链），返回被啃死的 BOSS 下标
    fn clear_run(g: &mut Game) {
        for _ in 1..=SEG_COUNT {
            let need = g.run_state().seg_need as usize;
            kill_n(g, need);
            g.run_tick(0.01);
        }
        assert_eq!(g.run_state().phase, 4, "三段打完必须进 Boss 段");
        let boss_id = g.run.boss_id.expect("关底 BOSS 必须刷出来");
        let bi = g
            .monsters
            .iter()
            .position(|m| m.id == boss_id && m.kind == MonsterKind::Boss)
            .expect("BOSS 实体在场");
        let pp = g.player.pos;
        combat::damage_monster(g, bi, 1.0e9, false, pp);
        assert_eq!(g.run_state().phase, 5, "BOSS 倒下 → Cleared");
    }

    /// ① 三波杀数**从 8 关表读**（第 3 关必须是 [61,79,97]，而不是那份常量组）
    #[test]
    fn run_reads_level_kills_from_table() {
        use crate::game::levels;
        let mut g = Game::new(0x5EED_2026);
        g.set_level(3);
        assert_eq!(g.monster_target, 22, "这条测试按「标准画质档」跑（>14 不做 -3 修正）");
        assert_eq!(levels::level_def(3).unwrap().kills, [61, 79, 97], "表原文");
        g.start_run();
        assert_eq!(g.run_state().seg_need, 61, "第 3 关第 1 波 = 表里的 61（节奏批 ÷1.5）");
        // 逐波走过去，三段需求必须与表逐字对齐
        for want in [79u32, 97u32] {
            let need = g.run_state().seg_need as usize;
            kill_n(&mut g, need);
            g.run_tick(0.01);
            assert_eq!(g.run_state().seg_need, want, "下一波需求要等于表里的 {want}");
        }
        // 第 1 关是表里的另一组（47/60/73）：接线错了这里就一样短
        let mut g1 = Game::new(0x5EED_2026);
        g1.start_run();
        assert_eq!(g1.run_state().seg_need, 47, "第 1 关第 1 波 = 47（节奏批 ÷1.5）");
        assert_ne!(g.run_state().seg_need, g1.run_state().seg_need, "关卡不同需求必须不同");
    }

    /// ② 关底血量 = 原公式 × 本关倍率（**公式本体不改**，只在刷出来之后乘系数）
    #[test]
    fn boss_hp_scales_with_level_mul() {
        // 两个同种子的全新实例（玩家数值一字不差）→ `boss_hp_for_game` 的基准相同
        let mut g1 = Game::new(0x5EED_2026);
        g1.set_level(1);
        g1.start_run();
        let mut g8 = Game::new(0x5EED_2026);
        g8.set_level(8);
        g8.start_run();
        let base1 = monster::boss_hp_for_game(&g1);
        let base8 = monster::boss_hp_for_game(&g8);
        assert!((base1 - base8).abs() < 0.01, "同一个玩家 → 基准血量一致");

        g1.spawn_run_boss();
        g8.spawn_run_boss();
        let hp_of = |g: &Game| {
            let id = g.run.boss_id.expect("BOSS 必须刷出来");
            g.monsters
                .iter()
                .find(|m| m.id == id && m.kind == MonsterKind::Boss)
                .map(|m| (m.hp, m.hp_max))
                .expect("BOSS 实体在场")
        };
        let (hp1, max1) = hp_of(&g1);
        let (hp8, max8) = hp_of(&g8);
        assert!((hp1 - base1).abs() < 0.01, "第 1 关倍率 1.0 → 与公式原值一致");
        assert!(
            (hp8 / base1 - 4.20).abs() < 0.01,
            "第 8 关必须乘 4.2（实得 {:.3}）",
            hp8 / base1
        );
        assert!(hp8 > hp1 * 3.0, "第 8 关关底要明显厚于第 1 关（{hp8:.0} vs {hp1:.0}）");
        assert!((max8 - hp8).abs() < 0.01, "hp_max 也要跟着乘（血条比例不变）");
        assert!((max1 - hp1).abs() < 0.01);
    }

    /// ③ 通关 → 星级写进存档（取 max），并随 `RunEnd` 交给结算面板
    #[test]
    fn stars_written_to_save_on_clear() {
        let mut g = Game::new(0x5EED_2026);
        g.set_level(2);
        g.start_run();
        assert_eq!(g.stars[1], 0, "开局没星");
        clear_run(&mut g); // 满血 + 用时 < par → 3 星
        assert_eq!(g.stars[1], 3, "满血 + 达标用时 → 第 2 关 3 星");
        let logged = g
            .log
            .iter()
            .any(|(l, _)| l.contains("第 2 关") && l.contains("★★★"));
        assert!(logged, "结算要打一行「第 N 关 ★x」，实际日志 {:?}", g.log);
        // 存档往返（走真实槽位，不是比内存）
        assert!(g.save_to_slot(1));
        let d = crate::save::load_slot(1).expect("槽 1 有档");
        assert_eq!(d.stars[1], 3, "星级进第 21 段");
        // RunEnd 里带本局星级
        g.end_run();
        let ev = g.take_run_end().expect("结算事件");
        assert_eq!(ev.stars, 3, "RunEnd.stars = 本局星级");
    }

    /// ④ 星级只升不降：打通一次 3 星之后，再打一局稀烂也不许抹掉
    #[test]
    fn stars_never_downgrade() {
        let mut g = Game::new(0x5EED_2026);
        g.set_level(1);
        g.start_run();
        clear_run(&mut g);
        assert_eq!(g.stars[0], 3);
        // 第二局：没通关（BOSS 超时收尾）+ 残血 + 巨慢
        g.start_run();
        g.run.boss_down = false;
        g.player.hp = 1.0;
        g.run_t = 999.0;
        g.abort_run("BOSS 未讨伐：超时");
        assert_eq!(g.stars[0], 3, "打得差也不许把 3 星降下来");
        // 再记一次更差的成绩（残血 + 超时 = 1 星）：取 max，历史 3 星不动。
        // 注意这里走**结算入口**而不是再打一局 —— 击杀/BOSS 死亡会触发升级回血，
        // 手写 hp 会被冲掉，测出来的"残血"是假的。
        let worse = crate::game::levels::stars_for(
            crate::game::levels::level_def(1).unwrap(),
            true,
            0.1,
            500.0,
        );
        assert_eq!(worse, 1, "残血 + 超时这一局只值 1 星");
        // 入口返回的是"该关当前星级"（= 存下来的 3），不是本局的 1
        assert_eq!(g.record_level_result(1, true, 0.1, 500.0), 3, "返回的是历史最好成绩");
        assert_eq!(g.stars[0], 3, "历史最好成绩不被覆盖");
    }

    /// 一局时长估算（单测专用）：给定击杀速度 / BOSS 等级 / 玩家 DPS，返回估算秒数。
    ///
    /// - 段用时 = `max(需求/击杀速度, SEG_TRAVEL_EST)`，再被 240s 兜底截断；
    /// - 三段累计被全局 600s 兜底截断；
    /// - 加 BOSS：`boss_hp_for(level) / dps` + 接近时间。
    fn estimate_run_seconds(kill_rate: f32, boss_level: u32, boss_dps: f32) -> f32 {
        /// 换段/等刷怪/跑位的估算时间（不靠击杀速率推导的"真实手感下限"）
        const SEG_TRAVEL_EST: f32 = 20.0;
        /// BOSS 从 16~24 格外走到脸上 + 走位
        const BOSS_APPROACH_EST: f32 = 12.0;
        let rate = kill_rate.max(0.05);
        let mut seg_total = 0.0;
        for seg in 1..=SEG_COUNT {
            let t = (seg_need_at(1, seg) as f32 / rate)
                .max(SEG_TRAVEL_EST)
                .min(SEG_TIMEOUT);
            seg_total += t;
        }
        let seg_total = seg_total.min(RUN_FORCE_BOSS_T);
        let boss = monster::boss_hp_for(boss_level) / boss_dps.max(1.0) + BOSS_APPROACH_EST;
        seg_total + boss
    }

    /// 打到 seg_need 就进下一段（击杀驱动，不看时间）
    #[test]
    fn segment_advances_on_kill_quota() {
        let mut g = Game::new(0x5EED_2026);
        g.start_run();
        let s0 = g.run_state();
        assert_eq!(s0.phase, 1, "开局就在第 1 段");
        // ⚠ 别把段需求写死：它现在**由关卡表（`levels::LEVELS`）给出**（第 1 关 = 70/90/110），
        // 写死具体数字会让"调节奏/调关卡表"必然打挂测试。
        // B2：需求不再是 `seg_need(1)` 那组常量，而是关卡表第 1 关的第一波（70 只）
        let need = seg_need_at(1, 1) as usize;
        assert_eq!(s0.seg_need as usize, need, "第 1 段需求 {} 只", need);
        assert_eq!(s0.seg_kill, 0);

        kill_n(&mut g, need - 1);
        assert_eq!(g.run_state().phase, 1, "差 1 只还没过关");
        assert_eq!(g.run_state().seg_kill as usize, need - 1);

        kill_n(&mut g, 1); // 第 need 只
        g.run_tick(0.01);  // 段推进收敛在 run_tick
        let s1 = g.run_state();
        assert_eq!(s1.phase, 2, "打满 {} 只 → 第 2 段", need);
        assert_eq!(s1.seg, 2);
        assert_eq!(s1.seg_kill, 0, "新段计数从 0 开始");
        assert_eq!(
            s1.seg_need as usize,
            seg_need_at(1, 2) as usize,
            "第 2 段需求随关卡表走"
        );
        assert_eq!(s1.kills as usize, need, "本局总击杀累计");
        assert_eq!(s1.loot_names.len(), 1, "段完成必须给 1 件战利品");
        assert!(s1.run_t < 1.0, "全程不到 1 秒（击杀驱动，不是计时驱动）");
    }

    /// 段内 240s 兜底：一直不打怪也能推进（玩家发呆不该卡关）
    #[test]
    fn segment_advances_on_timeout() {
        let mut g = Game::new(0x5EED_2026);
        g.start_run();
        // 一次都不打，只推进段内计时（1s 一步，便于断言兜底时刻）
        let mut t = 0.0f32;
        while g.run_state().phase == 1 && t < 300.0 {
            g.run_tick(1.0);
            t += 1.0;
        }
        let s = g.run_state();
        assert_eq!(s.phase, 2, "240s 没打够也要进第 2 段");
        assert_eq!(s.seg_kill, 0, "一只没杀");
        assert!(t >= SEG_TIMEOUT, "兜底不能早于 240s（实际 {:.0}s）", t);
        assert!(t <= SEG_TIMEOUT + 2.0, "兜底不能晚太多（实际 {:.0}s）", t);
        assert!((s.run_t - t).abs() < 0.01, "本局时钟与推进步数一致");
        assert_eq!(s.loot_names.len(), 1, "超时过关也给奖励（不惩罚发呆）");
    }

    /// 第 3 段完成 → 刷关底 BOSS（血量走 `boss_hp_for`）→ BOSS 死 → Cleared
    #[test]
    fn third_segment_spawns_boss_then_cleared() {
        let mut g = Game::new(0x5EED_2026);
        g.start_run();
        for seg in 1..=SEG_COUNT {
            assert_eq!(g.run_state().seg, seg);
            let need = g.run_state().seg_need as usize;
            kill_n(&mut g, need);
            // 段推进收敛在 `run_tick`（击杀只记账，不自己切段）—— 必须走一小步才会推进
            g.run_tick(0.01);
        }
        let s = g.run_state();
        assert_eq!(s.phase, 4, "第 3 段完成 → Boss 阶段");
        let total: u32 = (1..=SEG_COUNT).map(|x| seg_need_at(1, x as u8)).sum();
        assert_eq!(s.kills, total, "三段共 {} 只（别写死，段需求是可调数值）", total);
        assert_eq!(s.loot_names.len(), 3, "每段一件战利品");

        // 关底 BOSS 真的刷出来了，血量 = boss_hp_for_game（按当前 DPS 反推，≥ 等级地板）
        let boss_id = g.run.boss_id.expect("关底 BOSS 必须刷出来");
        let bi = g
            .monsters
            .iter()
            .position(|m| m.id == boss_id && m.kind == MonsterKind::Boss)
            .expect("BOSS 实体在场");
        let want = monster::boss_hp_for_game(&g);
        let floor = monster::boss_hp_for(g.player.level);
        assert!(
            (g.monsters[bi].hp - want).abs() < 0.01,
            "BOSS 血量走 boss_hp_for_game（{:.0} vs {:.0}）",
            g.monsters[bi].hp,
            want
        );
        assert!(
            g.monsters[bi].hp >= floor,
            "BOSS 血量不许低于等级地板（{:.0} < {:.0}）",
            g.monsters[bi].hp,
            floor
        );

        // 打死 BOSS → Cleared（不锁操作：phase 只是变 5）
        let pp = g.player.pos;
        combat::damage_monster(&mut g, bi, 1.0e9, false, pp);
        let s = g.run_state();
        assert_eq!(s.phase, 5, "BOSS 倒下 → Cleared");
        assert_eq!(s.kills, total + 1, "BOSS 也算击杀（三段 {} + 1）", total);
        assert!(g.run_summary().cleared, "结算标记通关");
        // 通关后还能继续打：再来一只照样计数（不锁世界）
        kill_n(&mut g, 1);
        assert_eq!(g.run_state().phase, 5, "Cleared 后不强行改阶段");
        assert_eq!(g.run_state().kills, total + 2, "继续逛也继续计数");
    }

    /// 通关后结算面板的"用时"必须定格：玩家还能继续逛，但显示的时间不许再涨。
    #[test]
    fn cleared_time_is_frozen() {
        let mut g = Game::new(0x5EED_2026);
        g.start_run();
        // 直接推到 Boss 阶段并让 BOSS 倒下
        for _ in 1..=SEG_COUNT {
            let need = g.run_state().seg_need as usize;
            kill_n(&mut g, need);
            g.run_tick(0.01);
        }
        let boss_id = g.run.boss_id.expect("BOSS 必须刷出来");
        let bi = g
            .monsters
            .iter()
            .position(|m| m.id == boss_id && m.kind == MonsterKind::Boss)
            .expect("BOSS 实体在列表里");
        let pp = g.player.pos;
        combat::damage_monster(&mut g, bi, 1.0e9, false, pp);
        let t_at_clear = g.run_state().run_t;
        assert!(t_at_clear > 0.0, "通关时用时应 > 0（实际 {t_at_clear}）");
        // 通关后继续逛 30 秒：显示的用时**一毫秒都不许涨**
        for _ in 0..1800 {
            g.run_tick(1.0 / 60.0);
        }
        let s = g.run_state();
        assert_eq!(s.phase, 5, "仍是通关态");
        assert!(
            (s.run_t - t_at_clear).abs() < 1e-3,
            "通关后显示用时被涨了：{t_at_clear} → {}（玩家会看到 3:21 一直涨到 3:51）",
            s.run_t
        );
        // 但内部时钟（波次密度等要用）继续走 —— 只是不再对外暴露
        assert!(g.run_summary().run_t == s.run_t, "run_summary 与 run_state 口径一致");
    }

    /// `start_run` 只重置段/统计/连杀，角色等级与背包一件不动
    #[test]
    fn start_run_resets_counters_not_character() {
        let mut g = Game::new(0x5EED_2026);
        g.start_run();
        kill_n(&mut g, seg_need_at(1, 1) as usize); // 过一段：拿一件奖励装备
        g.run_tick(0.01);
        let lv = g.player.level;
        let (items, weapon, armor, trinket) = (
            g.player.items.len(),
            g.player.eq_weapon.is_some(),
            g.player.eq_armor.is_some(),
            g.player.eq_trinket.is_some(),
        );
        let atk = g.player.atk_power();
        assert!(g.run_state().combo_max > 0, "连杀已经攒起来");
        assert!(g.run_state().loot_names.len() >= 1);

        g.start_run();
        let s = g.run_state();
        assert_eq!(s.phase, 1);
        assert_eq!(s.seg, 1);
        assert_eq!(s.seg_kill, 0);
        assert_eq!(s.seg_need as usize, seg_need_at(1, 1) as usize);
        assert_eq!(s.kills, 0, "本局统计清零");
        assert_eq!(s.combo_max, 0, "最高连杀清零");
        assert!(s.run_t < 0.01, "本局时钟清零");
        assert!(s.loot_names.is_empty(), "战利品清单清空");

        assert_eq!(g.player.level, lv, "角色等级不重置");
        assert_eq!(g.player.items.len(), items, "背包不重置");
        assert_eq!(
            (g.player.eq_weapon.is_some(), g.player.eq_armor.is_some(), g.player.eq_trinket.is_some()),
            (weapon, armor, trinket),
            "装备槽不重置"
        );
        assert!((g.player.atk_power() - atk).abs() < 0.01, "数值不重置");
        assert_eq!(g.run.seg_times, [0.0; 3], "各段用时清零");
    }

    /// ③ 一局收尾时个人最佳的更新规则（**确定性**：全部靠手工置数，不掷骰子）
    ///
    /// 剧本：历史 combo 12 / 最短通关 480s / 通关 2 次。
    ///   第 1 局 combo 14 + 用时 500s（通关）→ 只更新 combo（500 > 480，时间不许变差）
    ///   第 2 局 combo 11 + 用时 620s（通关）→ 一个都不更新
    ///   第 3 局 combo 14 + 用时 400s（通关）→ 用时更新成 400，combo 持平不算新纪录
    #[test]
    fn cleared_updates_best_combo_and_time() {
        let mut g = Game::new(0x5EED_2026);
        g.start_run();
        // 历史成绩（等价于"上一局之前"的存档状态）
        g.best_combo = 12;
        g.best_run_t = 480.0;
        g.best_kills = 30;
        g.runs_cleared = 2;

        // ---- 第 1 局：combo 14（破）/ 用时 500s（不破）----
        g.combo_max = 14;
        g.run.kills = 40;
        g.run_t = 500.0;
        g.run.boss_down = true; // 真正通关
        g.end_run();
        assert_eq!(g.best_combo, 14, "本局 combo 14 > 历史 12 → 必须更新");
        assert_eq!(g.best_kills, 40, "本局击杀 40 > 历史 30 → 必须更新");
        assert_eq!(g.best_run_t, 480.0, "本局 500s 比历史 480s 慢 → **不许**更新最短用时");
        assert_eq!(g.runs_cleared, 3, "通关次数 +1");
        assert!(!g.run_summary().new_time_rec, "用时没破纪录");
        assert!(!g.run_summary().first_clear, "不是首次通关");
        let s = g.run_summary();
        assert!(s.new_combo_rec && s.new_kills_rec, "两匹纪录要能被面板高亮");
        assert_eq!((s.best_combo, s.best_kills), (14, 40), "面板读到的最佳 = 含本局的最佳");

        // ---- 第 2 局：combo 11 / 用时 620s → 一个都不更新 ----
        g.start_run();
        assert!(!g.run.new_combo_rec && !g.run.new_time_rec, "新一局纪录标记要复位");
        g.combo_max = 11;
        g.run.kills = 20;
        g.run_t = 620.0;
        g.run.boss_down = true;
        g.end_run();
        let s = g.run_summary();
        assert_eq!((s.best_combo, s.best_kills, s.best_run_t), (14, 40, 480.0), "三匹纪录都不许动");
        assert!(s.new_combo_rec == false && s.new_time_rec == false && s.new_kills_rec == false);
        assert_eq!(s.runs_cleared, 4, "通关了就计数（哪怕打得差）");

        // ---- 第 3 局：combo 14（持平，不算破）/ 用时 400s（破）----
        g.start_run();
        g.combo_max = 14;
        g.run.kills = 25;
        g.run_t = 400.0;
        g.run.boss_down = true;
        g.end_run();
        let s = g.run_summary();
        assert_eq!(s.best_run_t, 400.0, "本局 400s < 历史 480s → 最短用时必须更新");
        assert!(s.new_time_rec, "用时破纪录要能被面板高亮");
        assert!(!s.new_combo_rec, "combo 14 与历史持平 → 不算新纪录");
        assert_eq!(s.best_combo, 14);
        assert_eq!(s.runs_cleared, 5);

        // ---- 没通关（BOSS 超时收尾）：只记 combo/击杀，**不许**刷"最短通关用时" ----
        g.start_run();
        g.combo_max = 20;
        g.run.kills = 90;
        g.run_t = 300.0; // 比 400s 还快，但这局没通关
        g.run.boss_down = false;
        g.abort_run("BOSS 未讨伐：超时");
        let s = g.run_summary();
        assert_eq!(s.best_combo, 20, "死在半路也是成绩：combo 要记");
        assert_eq!(s.best_kills, 90, "击杀要记");
        assert_eq!(s.best_run_t, 400.0, "**没通关不许污染最短通关用时**（300s 不算数）");
        assert_eq!(s.runs_cleared, 5, "没通关不计数");
        assert!(!s.new_time_rec);
    }

    /// ③b BOSS 倒下**那一帧**就结算个人最佳（不是等 `end_run`：赢下来之后 `end_run`
    /// 根本不会被调用，玩家直接点「再来一局」），且一局只结算一次。
    #[test]
    fn boss_death_commits_best_records_immediately() {
        let mut g = Game::new(0x5EED_2026);
        g.start_run();
        // 从没通关过（best_run_t = 0）+ 有连杀历史
        g.best_combo = 3;
        g.best_run_t = 0.0;
        g.best_kills = 5;
        g.runs_cleared = 0;

        // 真实链路推到关底 BOSS（三段击杀配额）
        for seg in 1..=SEG_COUNT {
            assert_eq!(g.run_state().seg, seg);
            let need = g.run_state().seg_need as usize;
            kill_n(&mut g, need);
            g.run_tick(0.01);
        }
        assert_eq!(g.run_state().phase, 4, "应已进入 Boss 阶段");
        let boss_id = g.run.boss_id.expect("关底 BOSS 必须刷出来");
        let bi = g
            .monsters
            .iter()
            .position(|m| m.id == boss_id)
            .expect("BOSS 实体在场");

        // 本局成绩：连杀 9（破 3）/ 用时 700s
        g.combo_max = 9;
        g.run_t = 700.0;
        let pp = g.player.pos;
        combat::damage_monster(&mut g, bi, 1.0e9, false, pp); // ← BOSS 倒下
        assert_eq!(g.run_state().phase, 5, "BOSS 倒下 → Cleared");

        assert!(g.run.first_clear, "best_run_t 原本是 0 → 这一局是首次通关");
        assert_eq!(g.best_run_t, 700.0, "通关那一刻的用时立刻成为最短用时");
        assert_eq!(g.runs_cleared, 1, "通关次数 +1（此刻就加，不等 end_run）");
        assert!(g.best_combo >= 9, "最高连杀要记（实际 {}）", g.best_combo);
        assert!(g.best_kills > 5, "最高击杀要记（实际 {}）", g.best_kills);
        let s = g.run_summary();
        assert!(
            s.new_time_rec && s.first_clear,
            "面板要能在这一帧就看出「首次通关」"
        );

        // 幂等：同一局再结算一次不许把通关次数加两回
        g.commit_best_records();
        assert_eq!(g.runs_cleared, 1, "一局只结算一次");
        // 通关后在 Cleared 里继续逛（run_t 继续涨）不许把纪录改坏
        g.run_t = 900.0;
        g.commit_best_records();
        assert_eq!(g.best_run_t, 700.0, "最短通关用时一旦写下就只由**下一次通关**改写");
    }

    /// ④ `start_run()` 只清本局，**历史最佳一个都不许动**（否则"纪录"毫无意义）
    #[test]
    fn start_run_keeps_best_records() {
        let mut g = Game::new(0x5EED_2026);
        g.start_run();
        g.best_combo = 23;
        g.best_run_t = 372.5;
        g.best_kills = 88;
        g.runs_cleared = 7;
        let snap = (g.best_combo, g.best_run_t, g.best_kills, g.runs_cleared);

        // 打完一局（拿战利品 → 升级/换装），再重开
        kill_n(&mut g, seg_need(1) as usize);
        g.run_tick(0.01);
        g.combo_max = 30; // 本局"看起来要破纪录"，但没走结算 → 历史值不该被改
        g.start_run();
        assert_eq!(
            (g.best_combo, g.best_run_t, g.best_kills, g.runs_cleared),
            snap,
            "start_run 必须原样保留历史最佳"
        );
        let s = g.run_state();
        assert_eq!(s.combo_max, 0, "本局连杀清零（与历史最佳是两回事）");
        assert_eq!(s.run_t, 0.0, "本局时钟清零");
        // 结算面板读到的仍是历史值（本局还没收尾，所以标记全是 false）
        let sum = g.run_summary();
        assert_eq!((sum.best_combo, sum.best_run_t, sum.best_kills, sum.runs_cleared), snap);
        assert!(!sum.new_combo_rec && !sum.new_time_rec && !sum.first_clear);
    }

    /// 两个极端（几乎打不动 / 刷怪上限速度）估算的一局时长都 ≤ 12 分钟
    #[test]
    fn run_lasts_under_12_minutes() {
        // 最慢极端：基本打不动（50 秒才 1 只）→ 每段都吃满 240s 段内兜底
        let slow = estimate_run_seconds(0.02, 8, 20.0);
        // 最快极端：撞上刷怪上限（一波 8 只 / 2.2s ≈ 3.6 只/秒）
        let fast = estimate_run_seconds(3.6, 8, 200.0);
        assert!(slow <= 720.0, "最慢估 {:.0}s 必须 ≤ 720s", slow);
        assert!(fast <= 720.0, "最快估 {:.0}s 必须 ≤ 720s", fast);
        assert!(slow > fast, "慢的不能比快的还短（{:.0}s vs {:.0}s）", slow, fast);
        // 也不是"30 秒一局"：就算玩家是刷怪上限速度，三段也有跑位/等怪下限
        assert!(fast >= 60.0, "最快估 {:.0}s 不该短于一局的合理下限", fast);

        // 关键：没有全局兜底的话，"三段都吃满 240s 段内兜底" = 720s，加 BOSS 直接破 12 分钟。
        // 全局兜底（600s 直接进 BOSS）就是为这条准备的，所以必须断言它真的被用上。
        let seg_only: f32 = (1..=SEG_COUNT)
            .map(|s| (seg_need_at(1, s) as f32 / 0.02).max(20.0).min(SEG_TIMEOUT))
            .sum();
        // 设计：段内兜底要能在全局兜底之前自然走完 —— 3 × SEG_TIMEOUT 必须 < RUN_FORCE_BOSS_T，
        // 否则第三段的段内兜底永远轮不到（历史 bug：3×240=720 > 600）。
        assert!(
            seg_only <= RUN_FORCE_BOSS_T,
            "三段段内兜底共 {:.0}s 必须 ≤ 全局兜底 {:.0}s，否则第三段的兜底永远不触发",
            seg_only,
            RUN_FORCE_BOSS_T
        );
        assert!(
            (slow - (RUN_FORCE_BOSS_T + BOSS_BUDGET_T)).abs() < 1.0 || slow < RUN_FORCE_BOSS_T + BOSS_BUDGET_T,
            "最慢估 {:.0}s 应该在 600s+ 这个量级",
            slow
        );
    }
}

#[cfg(test)]
mod bounty_tests {
    use super::*;

    /// 参数随关卡线性增长，且"值得做但不白送"
    #[test]
    fn bounty_params_scale_with_level() {
        let l1 = bounty_for(1);
        let l8 = bounty_for(8);
        assert_eq!((l1.need, l1.reward), (18, 4), "L1 应为 杀18/给4晶，实际 {l1:?}");
        assert_eq!((l8.need, l8.reward), (46, 8), "L8 应为 杀46/给8晶，实际 {l8:?}");
        assert!(l8.need > l1.need && l8.reward > l1.reward, "必须单调增长");
        assert!(l1.left > 0.0, "计时必须从正数开始");
        // 0 关（脏输入）按第 1 关算
        assert_eq!(bounty_for(0).need, l1.need);
    }

    /// 追赏：45% 概率、最多连 2 单、需求 ×1.5、奖励 +50%+1、时限 60s
    #[test]
    fn bounty_follow_up_rules() {
        let l1 = bounty_for(1); // need 18 / reward 4
        let a = bounty_follow_up(&l1, 0, 0.0).expect("roll=0 必续");
        assert_eq!(a.need, 27, "18 × 1.5 = 27");
        assert_eq!(a.reward, 4 + 2 + 1, "奖励 +50%+1");
        assert_eq!(a.left, 60.0, "追赏时限 60 秒");
        assert_eq!((a.got, a.left), (0, 60.0));
        // 再续一单：27 → 41（ceil）
        let b = bounty_follow_up(&a, 1, 0.0).expect("第 2 单还能续");
        assert_eq!(b.need, 41, "27 × 1.5 = 40.5 → 向上取整 41");
        assert_eq!(b.reward, a.reward + a.reward / 2 + 1);
        // 已经续过 2 次 → 再也不续（防止无限连）
        assert!(bounty_follow_up(&b, 2, 0.0).is_none(), "连 2 单后停止");
        // 概率门槛：45%
        assert!(bounty_follow_up(&l1, 0, 0.44).is_some());
        assert!(bounty_follow_up(&l1, 0, 0.45).is_none(), "0.45 及以上不续");
    }

    /// 推进：未满足不倒计时结束；达成/超时各只报一次
    #[test]
    fn bounty_tick_states() {
        let mut b = Bounty { need: 3, got: 0, left: 2.0, reward: 5 };
        assert_eq!(bounty_tick(&mut b, 0.5), None, "进行中应返回 None");
        assert!((b.left - 1.5).abs() < 1e-6);
        b.got = 3;
        assert_eq!(bounty_tick(&mut b, 0.01), Some(true), "满足条件立刻达成");
        // 超时
        let mut c = Bounty { need: 99, got: 0, left: 0.3, reward: 1 };
        assert_eq!(bounty_tick(&mut c, 0.5), Some(false), "时间耗尽应报超时");
        assert_eq!(c.left, 0.0, "剩余时间夹到 0，不许变负");
    }
}
