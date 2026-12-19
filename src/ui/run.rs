//! 一局的 HUD：段进度条（常驻）/ 段完成横幅 / 结算面板。
//!
//! 只读 `&Game`：所有"要改游戏状态"的动作都经 [`UiCmd`] 返回，走路/攻击/技能不受影响。
//! 三块内容的层次：
//!   * 段进度条 —— 左栏空隙（角色面板正下方），不碰摇杆 / 技能栏 / 血条；
//!   * 段横幅   —— 复用 `Ui::draw_banner_strip`（与 `Game::banner` 同一套几何与淡出）；
//!   * 结算面板 —— 居中模态，可关闭，关闭后立刻恢复操作。

use macroquad::prelude::*;

use super::theme;
use super::widgets;
use super::{Ui, UiCmd};
use crate::game::{BagDrop, Game, RunEnd, DROP_SRC_LOAD};

// ─────────────────────────── 契约视图 ───────────────────────────

/// `Game::run_state()` 的只读投影。**唯一**引用 `src/game` 契约结构的地方，
/// 契约变了只需要改这个 `of()`。
#[derive(Clone, Default)]
pub struct RunView {
    pub phase: u8,
    /// 当前第几关（1..=8）。**`seg` 是"段"不是"关"** —— 一关 3 段，
    /// 早先 HUD 把 `seg` 当关号显示，开局第 1 关就写成"第 2 关"（2026-12-13 截图抓到）。
    pub level: u8,
    pub seg: u8,
    pub seg_kill: u32,
    pub seg_need: u32,
    pub run_t: f32,
    pub kills: u32,
    pub combo_max: u32,
    pub loot: Vec<String>,
    /// 各段用时：**读 `Game::run_summary().seg_times`（官方账）**，不是 UI 自己记的。
    /// 官方账知道"超时兜底 / 被全局兜底跳过的段"，UI 侧的 wall-clock 记账不知道。
    pub seg_times: [f32; 3],
    /// 悬赏快照 `(已杀, 需要, 剩余秒)`；`None` = 本局没有悬赏
    pub bounty: Option<(u32, u32, f32)>,
    /// 本局净得金币 / 魂晶
    pub gold_gain: u32,
    pub shards_gain: u32,
    /// 本局拿到的星级（0..=3）与该关 ★★★ 的目标用时（说明用）
    pub stars: u8,
    pub par_time: f32,
    /// 已解锁到的最远关（决定结算面板有没有「下一关」按钮）
    pub next_level: u8,
    // ---- 历史最佳（跨会话；0 = 还没记录）。全部来自 `run_summary()`，UI 不自己算 ----
    pub best_combo: u32,
    pub best_run_t: f32,
    pub best_kills: u32,
    pub runs_cleared: u32,
    pub new_combo_rec: bool,
    pub new_time_rec: bool,
    pub new_kills_rec: bool,
    pub first_clear: bool,
}

impl RunView {
    fn of(g: &Game) -> Self {
        let s = g.run_state();
        // 同一帧第二份只读投影（`seg_times` 只在 `RunSummary` 里）。两者都是 clone 出来的
        // 快照，不碰 `&mut Game`，所以跟 `run_state()` 同帧共存没有副作用。
        let sum = g.run_summary();
        Self {
            phase: s.phase,
            // 正在打的这一关（`g.level`）—— 原来读 `current_level()`（= 解锁到的最远关），
            // 回打旧关时 HUD 会显示成最远关那关的编号 / par（2026-12-18 修）
            level: g.level,
            seg: s.seg,
            seg_kill: s.seg_kill,
            seg_need: s.seg_need,
            run_t: s.run_t,
            kills: s.kills,
            combo_max: s.combo_max,
            loot: s.loot_names,
            seg_times: sum.seg_times,
            bounty: g.bounty.map(|b| (b.got, b.need, b.left)),
            gold_gain: sum.gold_gain,
            shards_gain: sum.shards_gain,
            stars: sum.stars,
            par_time: crate::game::levels::level_def(g.level).map(|d| d.par_time).unwrap_or(90.0),
            next_level: g.next_level(),
            best_combo: sum.best_combo,
            best_run_t: sum.best_run_t,
            best_kills: sum.best_kills,
            runs_cleared: sum.runs_cleared,
            new_combo_rec: sum.new_combo_rec,
            new_time_rec: sum.new_time_rec,
            new_kills_rec: sum.new_kills_rec,
            first_clear: sum.first_clear,
        }
    }
}

/// 像素字体必须整数尺寸 + 整数坐标：414 宽竖屏下 `9.5px` 这种分数尺寸会把
/// 像素字形重采样成糊块（9px 的「连」直接看不清）。所有文字统一走这两个入口。
pub(super) fn ptext(ui: &Ui, txt: &str, x: f32, y: f32, size: f32, c: Color) {
    ui.text(txt, x.round(), y.round(), size.round().max(8.0), c);
}

pub(super) fn pwid(ui: &Ui, txt: &str, size: f32) -> f32 {
    ui.text_w(txt, size.round().max(8.0))
}

/// 成绩行右侧的「历史最佳」标签（`0` = 还没记录 → `—`）
///
/// 破纪录时**追加「· 新纪录」**，配合整行换色（见 [`draw_panel`]）——一句话说清
/// "这一局比历史最好还好"，这才是驱动玩家再打一局的那条信息。
fn best_num_tag(best: u32, rec: bool) -> String {
    let head = if best > 0 {
        format!("最佳 {best}")
    } else {
        "最佳 —".to_string()
    };
    if rec {
        format!("{head} · 新纪录")
    } else {
        head
    }
}

/// 用时行右侧标签：`best_run_t` = 0 表示**还没通关过**，不是"0 秒通关"
fn best_time_tag(best: f32, rec: bool, first_clear: bool) -> String {
    if first_clear {
        return "首次通关".to_string();
    }
    let head = if best > 0.0 {
        format!("最佳 {}", clock(best))
    } else {
        "最佳 —".to_string()
    };
    if rec {
        format!("{head} · 新纪录")
    } else {
        head
    }
}

/// `分:秒`
fn clock(t: f32) -> String {
    let t = t.max(0.0);
    format!("{}:{:02}", (t / 60.0) as u32, t as u32 % 60)
}

// ═══════════════════════ 事件接线：`BagDrop` / `RunEnd` ═══════════════════════
//
// 后端（`src/game/**`）只置位一次性事件，UI 每帧 `take_*()` 取走（取走即清）：
//   * [`BagDrop`]  —— 背包满丢旧件 / 读档截断：以前**静默**丢，玩家只看到"获得装备"却少东西；
//   * [`RunEnd`]   —— 本局结束快照：死亡局 `phase` 同帧被 `start_run()` 抹回 1，
//                     UI 从没看到过 5 → 结算面板永不弹（"死了看不到结算"的病根）。

/// 「本局结束」卡片刚弹出这段时间**不吃点击**：死亡 → 复活那一瞬玩家多半还按着摇杆/
/// 攻击键，那一下手滑会把刚弹出来的结算立刻关掉（等于没弹）。
const END_INPUT_DELAY: f32 = 0.35;

/// 「本局结束」卡片：`Game::last_run_end` 的只读投影，**只在非通关局弹**。
///
/// 为什么不复用 `phase==5` 的结算面板：死亡路径 `end_run_with(Death)` 之后**同帧**就
/// `start_run()`，`phase` 从没被 UI 看到过 5 —— 那张面板永远不会为死亡局弹出。
/// 通关局反过来：`run_on_kill` 直接把 `phase` 抹成 `Cleared` 且**不塞** `RunEnd`，
/// 原面板一个人负责，所以两条路不会双弹（单测 `no_double_settlement_panel` 盯着这条）。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EndCard {
    /// 标题：`RunEndReason::title()`（「本局结束 · 阵亡」/「本局结束 · BOSS 未讨伐」）
    pub title: String,
    /// 正文：`RunEnd::line()` **原样**（含用时 / 击杀（最佳）/ 最高连杀（最佳））
    pub line: String,
    /// 破纪录一行（空串 = 本局一项纪录都没破，卡片不画这一行）
    pub records: String,
    /// 本局用时（秒）/ 击杀 / 最高连杀（面板大字与单测都读这三个）
    pub run_t: f32,
    pub kills: u32,
    pub combo_max: u32,
    /// 本局净得金币 / 魂晶
    pub gold_gain: u32,
    pub shards_gain: u32,
}

impl EndCard {
    pub fn of(ev: &RunEnd) -> Self {
        Self {
            title: ev.reason.title().to_string(),
            line: ev.line(),
            records: records_text(ev),
            run_t: ev.run_t,
            kills: ev.kills,
            combo_max: ev.combo_max,
            gold_gain: ev.gold_gain,
            shards_gain: ev.shards_gain,
        }
    }
}

/// 本局破了哪几项纪录（一项没破 → 空串）
fn records_text(ev: &RunEnd) -> String {
    let mut v: Vec<&str> = Vec::new();
    if ev.new_time_rec {
        v.push("最快用时");
    }
    if ev.new_kills_rec {
        v.push("最高击杀");
    }
    if ev.new_combo_rec {
        v.push("最高连杀");
    }
    if v.is_empty() {
        String::new()
    } else {
        format!("本局刷新纪录 · {}", v.join(" · "))
    }
}

/// `BagDrop` → toast 文案（`main::drain_events` 每帧调一次）。
///
/// * `"pickup"`（背包满换下旧件）：用 [`BagDrop::message()`] 的**同一句人话**，
///   文案里必须带着被丢的**名字**（"背包已满，丢弃 铁剑（攻+3）"），
///   玩家才知道自己少了哪一件；
/// * `"load"`（读档件数 > 容量被截断）：说清丢几件，并点出**可能是云端/旧版本存档**
///   导致的（否则玩家会以为装备自己蒸发了）。名字太多只列前三件 —— 一行塞不下。
pub fn bag_drop_toast_text(d: &BagDrop) -> String {
    if d.count == 0 {
        return String::new();
    }
    if d.source == DROP_SRC_LOAD {
        let head = match d.names.len() {
            0 => format!("背包超出容量，已丢 {} 件", d.count),
            1..=3 => format!("背包超出容量，已丢 {} 件：{}", d.count, d.names.join("、")),
            _ => format!(
                "背包超出容量，已丢 {} 件：{} 等",
                d.count,
                d.names.iter().take(3).cloned().collect::<Vec<_>>().join("、")
            ),
        };
        return format!("{head}\n可能是云端或旧版本存档导致；已按容量保留最好的件");
    }
    let msg = d.message();
    if msg.is_empty() {
        format!("背包已满，丢弃 {} 件", d.count)
    } else {
        msg
    }
}

/// 按宽度硬折行（中文没有词边界，逐字断；`\n` 强制换行）。
/// 面板正文与 HUD toast 共用这一份，两处的折行口径不会各自跑偏。
pub(crate) fn wrap_plain(ui: &Ui, text: &str, size: f32, max_w: f32) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for para in text.split('\n') {
        let mut cur = String::new();
        for ch in para.chars() {
            let mut test = cur.clone();
            test.push(ch);
            if !cur.is_empty() && pwid(ui, &test, size) > max_w {
                out.push(std::mem::take(&mut cur));
            }
            cur.push(ch);
        }
        out.push(cur);
    }
    out.retain(|l| !l.trim().is_empty());
    out
}

// ─────────────────────────── 状态 ───────────────────────────

#[derive(Default)]
pub struct RunHud {
    /// 结算面板是否展开（进入 Cleared 时弹一次；关掉后不会自己再弹）
    open: bool,
    /// 上一帧看到的 phase（用来判"刚进入 Cleared"）
    last_phase: u8,
    /// 上一帧的 run_t（回退 = 开新一局 → 清空本局的本地记账）
    last_t: f32,
    /// 正在跑的段号（1..=3；0 = 还没进过段）
    cur_seg: u8,
    /// 每段起点 run_t
    seg_from: [f32; 3],
    /// 每段耗时（段切换时冻结）
    seg_t: [f32; 3],
    /// 段完成横幅：(主标题, 副标题, 剩余秒)
    banner: Option<(String, String, f32)>,
    /// 已见过的战利品条数（判断"这一段刚拿到什么"）
    loot_seen: usize,
    /// 本帧结算面板矩形（x, y, w, h）—— 摇杆判定与"点外面关闭"共用
    rect: Option<(f32, f32, f32, f32)>,
    /// 三个按钮的命中矩形（`next_rect` 只在「下一关已解锁」时存在）
    next_rect: Option<(f32, f32, f32, f32)>,
    redo_rect: Option<(f32, f32, f32, f32)>,
    close_rect: Option<(f32, f32, f32, f32)>,
    /// 面板关掉后，进度条位置那行「本局已完成 · 点这里再来一局」的命中矩形
    done_rect: Option<(f32, f32, f32, f32)>,
    /// 死亡 / BOSS 超时的「本局结束」卡片（`Game::take_run_end` 的投影；`None` = 没弹或已关）
    end: Option<EndCard>,
    /// 卡片已经存在多久（秒）—— 弹出瞬间不吃手滑点击，见 [`END_INPUT_DELAY`]
    end_age: f32,
    /// 卡片矩形 + 「知道了」按钮矩形（`covers` 与绘制共用同一份，别再算第二套几何）
    end_rect: Option<(f32, f32, f32, f32)>,
    end_close_rect: Option<(f32, f32, f32, f32)>,
}

/// 这个点在不在这块矩形里
fn in_rect(r: Option<(f32, f32, f32, f32)>, x: f32, y: f32) -> bool {
    match r {
        Some((rx, ry, rw, rh)) => x >= rx && x <= rx + rw && y >= ry && y <= ry + rh,
        None => false,
    }
}

/// 两块矩形有没有交（分离轴测试的否定）
fn overlap(a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)) -> bool {
    !(a.0 + a.2 <= b.0 || b.0 + b.2 <= a.0 || a.1 + a.3 <= b.1 || b.1 + b.3 <= a.1)
}

impl RunHud {
    /// 结算面板是否吃掉这个屏幕点（吃掉的点不生成摇杆，避免"点按钮顺带走路"）
    pub fn covers(&self, x: f32, y: f32) -> bool {
        if self.open && in_rect(self.rect, x, y) {
            return true;
        }
        // 「本局结束」卡片同样吃点击：判据与上面同源（同一个 `end` + 同一份矩形）
        self.end.is_some() && (in_rect(self.end_rect, x, y) || in_rect(self.end_close_rect, x, y))
    }

    /// 模态是否开着（DOM 触控层用它决定摇杆热区还注不注册）
    pub fn modal_open(&self) -> bool {
        self.open || self.end.is_some()
    }

    /// 「本局结束」卡片是否开着
    pub fn end_open(&self) -> bool {
        self.end.is_some()
    }

    /// 接住一次「本局结束」事件（`main` 每帧把 `Game::take_run_end()` 的返回值喂进来）。
    ///
    /// * `cleared == true`（BOSS 已倒下）：**不弹卡片**，那张交给 `phase==5` 的结算面板；
    /// * 其余（阵亡 / BOSS 超时 / 主动收尾）：弹卡片，并把 `phase==5` 面板压住 ——
    ///   同一局只许有一张结算（`no_double_settlement_panel` 单测盯着这两条）。
    pub fn note_run_end(&mut self, ev: &RunEnd) {
        if ev.cleared {
            return;
        }
        self.end = Some(EndCard::of(ev));
        self.end_age = 0.0;
        self.end_rect = None;
        self.end_close_rect = None;
        self.open = false;
    }

    /// 关掉「本局结束」卡片（点卡片 / 点「知道了」/ Esc）
    pub fn close_end(&mut self) {
        self.end = None;
        self.end_rect = None;
        self.end_close_rect = None;
    }

    /// 卡片现在能不能被点掉（刚弹出的 [`END_INPUT_DELAY`] 内不吃手滑）
    fn end_closable(&self) -> bool {
        self.end.is_some() && self.end_age >= END_INPUT_DELAY
    }

    /// DOM 摇杆热区该不该**注销**：判据与 [`RunHud::covers`] 同源——模态开着，且面板矩形
    /// 与这块热区有交（或面板矩形还没量出来的那一帧）→ 这块热区让给面板，不注册。
    /// 移动端 DOM 触控层的 `#stick-zone` 是无条件盖在左下 46%×46% 上的，
    /// 结算面板的「再来一局」正好落在里面：不注销就会"点按钮顺带拖摇杆走路"。
    pub fn zone_blocked(&self, x: f32, y: f32, w: f32, h: f32) -> bool {
        let zone = (x, y, w, h);
        if self.open {
            match self.rect {
                // 有交（分离轴测试的否定）→ 挡住
                Some(r) => {
                    if overlap(r, zone) {
                        return true;
                    }
                }
                // open 刚生效、面板几何还没算出来：保守挡住（宁可一两帧不能走，也不能点按钮顺带走）
                None => return true,
            }
        }
        // 「本局结束」卡片同理（它通常在中上部，414×896 下不与摇杆热区相交 → 不误伤操作）
        if self.end.is_some() {
            if let Some(r) = self.end_rect {
                return overlap(r, zone);
            }
        }
        false
    }

    /// 新一局开始时清本局的**本地记账**。
    ///
    /// **刻意不清 `end`（「本局结束」卡片）**：死亡 → `respawn` 里 `end_run_with(Death)`
    /// 之后同帧就 `start_run()`，`run_t` 回退会立刻走到这里。要是把卡片一起清掉，
    /// 玩家还是看不到结算 —— 那正是这次要修的 bug。卡片归玩家关（点一下 / Esc），
    /// 下一次本局结束再覆盖成新的那份。
    fn reset_run(&mut self) {
        self.open = false;
        self.last_t = 0.0;
        self.cur_seg = 0;
        self.seg_from = [0.0; 3];
        self.seg_t = [0.0; 3];
        self.banner = None;
        self.loot_seen = 0;
        self.done_rect = None;
    }

    /// 每帧记账：分段计时、段完成横幅、进入结算
    pub fn observe(&mut self, v: &RunView, dt: f32) {
        // 新一局：run_t 回退（或从结算回到开局）→ 全部清零
        if v.run_t + 0.05 < self.last_t || (v.phase <= 1 && self.last_phase >= 5) {
            self.reset_run();
        }
        self.last_t = v.run_t;

        // 分段计时：段号变化时把上一段耗时冻结（当前段用 run_t - 起点 实时算）
        if (1..=3).contains(&v.phase) && (1..=3).contains(&v.seg) && self.cur_seg != v.seg {
            let prev = self.cur_seg;
            if (1..=3).contains(&prev) {
                let j = (prev - 1) as usize;
                if self.seg_t[j] <= 0.0 {
                    self.seg_t[j] = (v.run_t - self.seg_from[j]).max(0.0);
                }
            }
            let i = (v.seg - 1) as usize;
            self.seg_from[i] = v.run_t;
            self.cur_seg = v.seg;
            if prev >= 1 && v.seg > prev {
                // 段完成：一句横幅，带这一段的奖励名
                let reward = if v.loot.len() > self.loot_seen {
                    v.loot.last().cloned().unwrap_or_default()
                } else {
                    String::new()
                };
                let sub = if reward.is_empty() {
                    "整备片刻，下一段怪物更强".to_string()
                } else {
                    format!("获得 {}", reward)
                };
                self.banner = Some((format!("第 {} 关完成", prev), sub, 1.5));
            }
        }
        self.loot_seen = v.loot.len();

        // 横幅淡出（1.5s，与 `Game::banner` 同样的计时口径）
        if let Some((_, _, life)) = &mut self.banner {
            *life -= dt;
            if *life <= 0.0 {
                self.banner = None;
            }
        }

        // 结算面板：只在"刚进入 Cleared"那一下弹一次
        // 「本局结束」卡片在时让位（同局只许一张：BOSS 超时既 `end_run_with` 又进 Cleared）
        if v.phase == 5 && self.last_phase != 5 && self.end.is_none() {
            self.open = true;
        }
        if v.phase != 5 || self.end.is_some() {
            self.open = false;
        }
        // 卡片计时（弹出瞬间不吃手滑点击，见 [`END_INPUT_DELAY`]）
        if self.end.is_some() {
            self.end_age += dt;
        }
        self.last_phase = v.phase;
    }

    /// 结算面板的两个按钮（点面板内空白不关、点面板外关、按钮各自一个动作）
    /// + 面板关掉后进度条位置那行「点这里再来一局」。
    pub fn input(&mut self, cmd: &mut UiCmd, v: &RunView) {
        // ---- 「本局结束」卡片：点卡片任意处（或「知道了」）关掉 ----
        // 卡片外的手滑**不关**：死亡复活那几秒玩家还在拖摇杆/点攻击，点哪儿都算数的话
        // 刚弹出来的结算会被第一下手滑抹掉。明确抓手在卡片自己身上（+ Esc / 底部小字提示）。
        if self.end.is_some() {
            self.done_rect = None; // 底下那行「点这里再来一局」被卡片压着，不许响应
            let Some(p) = click_point() else { return };
            if self.end_closable() && self.covers(p.x, p.y) {
                self.close_end();
            }
            return;
        }
        // 不在完成态：把上一局的残留命中矩形作废，免得在沉默区随机吃到点击
        if v.phase != 5 {
            self.done_rect = None;
        }
        if !self.open {
            // 面板已关 + 本局已完成 → 那行小字等价于「再来一局」（玩家不用去送死开新局）
            let Some(p) = click_point() else { return };
            if let Some((x, y, w, h)) = self.done_rect {
                if p.x >= x && p.x <= x + w && p.y >= y && p.y <= y + h {
                    *cmd = UiCmd::StartRun;
                }
            }
            return;
        }
        let Some(p) = click_point() else { return };
        if let Some((x, y, w, h)) = self.next_rect {
            if p.x >= x && p.x <= x + w && p.y >= y && p.y <= y + h {
                *cmd = UiCmd::PickLevel(v.level.saturating_add(1));
                self.open = false;
                return;
            }
        }
        if let Some((x, y, w, h)) = self.redo_rect {
            if p.x >= x && p.x <= x + w && p.y >= y && p.y <= y + h {
                *cmd = UiCmd::StartRun;
                self.open = false;
                return;
            }
        }
        if let Some((x, y, w, h)) = self.close_rect {
            if p.x >= x && p.x <= x + w && p.y >= y && p.y <= y + h {
                self.open = false;
                return;
            }
        }
        // 点面板外面：关掉（顺手把这一下还给摇杆/攻击，不吞输入）
        if !self.covers(p.x, p.y) {
            self.open = false;
        }
    }

    /// 某一段的用时：**官方账优先**（`Game::run_summary().seg_times`），
    /// 只有官方还没这一段数（0 = 没进过/被跳过）时才退回本地记账。
    fn seg_time(&self, i: usize, v: &RunView) -> f32 {
        if v.seg_times[i] > 0.0 {
            return v.seg_times[i];
        }
        if self.seg_t[i] > 0.0 {
            self.seg_t[i]
        } else if self.cur_seg as usize == i + 1 {
            (v.run_t - self.seg_from[i]).max(0.0) // 当前段：实时
        } else {
            0.0
        }
    }

    /// 显示用："—" 表示这一段本局没走（不给玩家一个编出来的 0:07）
    fn seg_disp(&self, i: usize, v: &RunView) -> String {
        let t = self.seg_time(i, v);
        if t <= 0.0 {
            "—".to_string()
        } else {
            clock(t)
        }
    }
}

/// 本帧的点击点（触屏 Start 优先，其次鼠标按下）——与技能栏同一份输入口径
pub(super) fn click_point() -> Option<Vec2> {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(p) = probe_click() {
        return Some(p);
    }
    // **手机优先走坐标桥**：`touches()` 在部分手机 WebView 里恒空、合成鼠标事件也不
    // 一定进引擎 → 画在 canvas 里的按钮/面板行全都点不到（真机反馈 2026-12-11）。
    // 桥是 DOM pointerdown 的原始坐标，最可靠；桌面/网页鼠标端它恒为 None，不干扰。
    if let Some(p) = crate::input::tap_point() {
        return Some(p);
    }
    let ts = touches();
    if !ts.is_empty() {
        return ts
            .iter()
            .find(|t| t.phase == TouchPhase::Started)
            .map(|t| t.position);
    }
    if is_mouse_button_pressed(MouseButton::Left) {
        let (mx, my) = mouse_position();
        return Some(vec2(mx, my));
    }
    None
}

/// native 链路取证探针：`XSJ_CLICK_AT="x,y"`（可选 `XSJ_CLICK_FRAME=n`，默认第 30 帧）
/// 在第 n 帧注入一次"左键按在这个点"。注入点选在**输入入口**，之后的路径
/// （按钮矩形命中 → `UiCmd::StartRun` → `main` 的 match → `Game::start_run`）全是真实代码，
/// 所以它证明的是整条链路，不是"我在 main 里塞了一行"。
#[cfg(not(target_arch = "wasm32"))]
fn probe_click() -> Option<Vec2> {
    use std::sync::atomic::{AtomicBool, Ordering};
    static FIRED: [AtomicBool; 8] = [
        AtomicBool::new(false), AtomicBool::new(false), AtomicBool::new(false), AtomicBool::new(false),
        AtomicBool::new(false), AtomicBool::new(false), AtomicBool::new(false), AtomicBool::new(false),
    ];
    let spec = std::env::var("XSJ_CLICK_AT").ok()?;
    let default_frame: u32 = std::env::var("XSJ_CLICK_FRAME")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(30);
    // 支持**多点**：`"x,y@60;x2,y2@120"`（不写 `@帧` 就用 `XSJ_CLICK_FRAME`）。
    // 为什么需要：验"开面板 → 点面板外关掉"这类两步链路，单点探针没有第二下。
    let now = crate::input::frame_no();
    for (i, part) in spec.split(';').take(8).enumerate() {
        let mut seg = part.split('@');
        let xy = seg.next()?.trim();
        let frame = seg
            .next()
            .and_then(|v| v.trim().parse::<u32>().ok())
            .unwrap_or(default_frame);
        if now != frame {
            continue;
        }
        let mut it = xy.split(',');
        let x: f32 = it.next()?.trim().parse().ok()?;
        let y: f32 = it.next()?.trim().parse().ok()?;
        // `FIRED` 只用来**去重打印**，绝不能用来挡住后续调用者：
        // 真实点击（`touches()` / `tap_point()`）在**同一帧对每个消费者都可见**，
        // 早先这里用 `FIRED` 直接 `continue` → 只有本帧第一个问的控件能拿到点击，
        // 于是"注入点按钮没反应"是**探针的假阴性**（2026-12-13 连查三次才定位）。
        if !FIRED[i].swap(true, Ordering::Relaxed) {
            println!("[run-chain] inject LMB click #{i} at ({x:.1},{y:.1}) frame={frame}");
        }
        return Some(vec2(x, y));
    }
    None
}

/// 两个颜色线性混（`Color` 没有自带 lerp，别为此改 theme）
fn mix(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    Color::new(
        a.r + (b.r - a.r) * t,
        a.g + (b.g - a.g) * t,
        a.b + (b.b - a.b) * t,
        a.a + (b.a - a.a) * t,
    )
}

// ─────────────────────────── ① 段进度条 ───────────────────────────

/// 进度条几何（`(x, y, w, h)`）——不带 phase 判定，所以"已完成"那一行和
/// 横幅避让都能复用同一份坐标（别再造第二套几何）。
pub(crate) fn bar_geom(s: f32) -> (f32, f32, f32, f32) {
    // 小屏下限：414 宽竖屏 s=0.5，纯 s 会让字缩到 5px 看不清（与 BOSS 血条同口径）
    let ps = s.max(0.85);
    // 左边缘与角色面板对齐（面板 x = 18*s）；纵向紧贴面板底边（面板底 = 112*s）
    (18.0 * s, 112.0 * s + 6.0 * ps, 286.0 * ps, 26.0 * ps)
}

/// 段横幅的顶边下限：压到进度条下方（横屏 896×414 时横幅原来在 y76~114，
/// 正好盖住 y61~83 的进度条）。29 宽屏竖屏下这个下限比自然位置低，不生效。
pub(crate) fn banner_min_top(s: f32) -> f32 {
    let (_, y, _, h) = bar_geom(s);
    y + h + 8.0 // = 进度条底 + 8 ≥ 进度条顶 + 30
}

fn draw_bar(ui: &mut Ui, hud: &mut RunHud, v: &RunView) {
    // Idle 完全隐藏
    if v.phase == 0 {
        hud.done_rect = None;
        return;
    }
    let s = ui.s();
    let ps = s.max(0.85);
    let (x, y, w, h) = bar_geom(s);

    // Cleared：面板关掉之后这里不能空。换成一行可点的小字（等价「再来一局」），
    // 玩家靠屏幕上的东西就能开下一局，不用去送死。
    if v.phase == 5 {
        let pulse = (get_time() as f32 * 2.4).sin() * 0.5 + 0.5;
        widgets::pixel_frame(x, y, w, h, theme::night(), theme::gold_dark(), 1.5 * s);
        draw_rectangle(x + 2.0 * ps, y + 2.0 * ps, 3.0 * ps, h - 4.0 * ps, theme::gold());
        let full = "本局已完成 · 点这里再来一局";
        let short = "本局已完成 · 再来一局";
        let mut txt = full;
        let mut size = 11.0 * ps;
        let mut tw = pwid(ui, txt, size);
        if tw > w - 20.0 * ps {
            txt = short;
            tw = pwid(ui, txt, size);
        }
        while tw > w - 20.0 * ps && size > 9.0 {
            size -= 1.0;
            tw = pwid(ui, txt, size);
        }
        let c = mix(theme::gold(), theme::paper(), 0.25 + 0.45 * pulse);
        ptext(ui, txt, x + (w - tw) * 0.5, y + h * 0.5 + size * 0.5, size, c);
        hud.done_rect = Some((x, y, w, h));
        return;
    }
    hud.done_rect = None;
    let boss = v.phase == 4;

    if boss {
        // 红色警示条：脉冲呼吸，不看文字也知道"关底了"
        let pulse = (get_time() as f32 * 5.0).sin() * 0.5 + 0.5;
        widgets::pixel_frame(x, y, w, h, theme::blood_dark(), theme::blood(), 2.0 * s);
        draw_rectangle(
            x + 2.0 * ps,
            y + 2.0 * ps,
            (w - 4.0 * ps) * (0.25 + 0.15 * pulse),
            h - 4.0 * ps,
            Color::new(0.85, 0.16, 0.12, 0.55),
        );
        ptext(ui, "关底 BOSS", x + 8.0 * ps, y + 17.0 * ps, 13.0 * ps, theme::paper());
        // 和普通段同一口径：已用时 / 3★ 目标 —— 关底这一段也在吃时间（超时变灰）
        let t = format!("{} / {} {}", clock(v.run_t), clock(v.par_time), "3星");
        let tw = pwid(ui, &t, 11.0 * ps);
        let tc = if v.run_t <= v.par_time {
            Color::new(1.0, 0.9, 0.82, 1.0)
        } else {
            theme::paper_dim()
        };
        ptext(ui, &t, x + w - tw - 8.0 * ps, y + 17.0 * ps, 11.0 * ps, tc);
        return;
    }

    // 普通段：第 N 关 · 击杀进度 · 计时 · 细进度条
    widgets::pixel_frame(x, y, w, h, theme::night(), theme::ink(), 1.5 * s);
    draw_rectangle(x + 2.0 * ps, y + 2.0 * ps, 3.0 * ps, h - 4.0 * ps, theme::gold());

    let head = format!("第 {} 关 · 第 {} 段", v.level.max(1), v.seg.max(1));
    ptext(ui, &head, x + 10.0 * ps, y + 12.0 * ps, 11.0 * ps, theme::gold());
    let prog = format!("{}/{}", v.seg_kill, v.seg_need.max(v.seg_kill));
    let pw = pwid(ui, &prog, 11.0 * ps);
    ptext(ui, &prog, x + w * 0.5 - pw * 0.5, y + 12.0 * ps, 11.0 * ps, theme::paper());
    // 跑条右侧：已用时 / 3★ 目标（超时变色 —— 追三星的玩家一眼知道还来不来得及）
    let t = format!("{} / {} {}", clock(v.run_t), clock(v.par_time), "3星");
    let tw = pwid(ui, &t, 11.0 * ps);
    let on_pace = v.run_t <= v.par_time;
    let tc = if on_pace { theme::mint() } else { theme::paper_dim() };
    ptext(ui, &t, x + w - tw - 10.0 * ps, y + 12.0 * ps, 11.0 * ps, tc);

    let r = if v.seg_need > 0 {
        v.seg_kill as f32 / v.seg_need as f32
    } else {
        0.0
    };
    widgets::chunk_bar(
        x + 10.0 * ps,
        y + 16.0 * ps,
        w - 20.0 * ps,
        6.0 * ps,
        r,
        theme::mint(),
        theme::night_soft(),
    );

    // 悬赏：条下面一行「悬赏 12/18 · 41s」（只在有悬赏时出现）
    if let Some((got, need, left)) = v.bounty {
        let fs = (9.0 * ps).max(9.0);
        let line = format!("悬赏 {}/{} · {:.0}s", got, need, left.max(0.0));
        let lw = pwid(ui, &line, fs);
        let lx = x + (w - lw) * 0.5;
        let ly = y + h + 12.0 * ps;
        // 底色条：叠在地面上也能看清
        widgets::pixel_frame(
            lx - 4.0 * ps,
            ly - fs,
            lw + 8.0 * ps,
            fs + 5.0 * ps,
            Color::new(0.06, 0.05, 0.09, 0.72),
            theme::gold_dark(),
            1.0 * ps,
        );
        ptext(ui, &line, lx, ly - 1.0 * ps, fs, theme::gold());
    }
}

// ─────────────────────────── ③ 结算面板 ───────────────────────────

fn draw_panel(ui: &mut Ui, hud: &mut RunHud, v: &RunView) {
    if !hud.open {
        hud.rect = None;
        hud.redo_rect = None;
        hud.close_rect = None;
        hud.next_rect = None;
        return;
    }
    let s = ui.s();
    let ps = s.max(0.95);
    let (sw, sh) = (screen_width(), screen_height());
    let loot_n = v.loot.len().min(8);
    let cols = if loot_n > 4 { 2 } else { 1 };
    let loot_rows = (loot_n + cols - 1) / cols.max(1);
    // 内容高度（ps 单位）：标题 + **三行成绩** + 分隔 + 各段用时 + 分隔 + 战利品 + 按钮
    // 汇总从"一行三列"改成"三行"，每行右侧挂历史最佳 —— 竖屏 414 宽下
    // 「连杀 9（最佳 14 · 新纪录）」放进 87px 的单列必然溢出，三行是唯一放得下的写法，
    // 顺便把行距压到 13（原汇总块 26 → 39，面板总高只涨 7ps，896 高竖屏毫无压力）。
    let units = 38.0          // 标题 + 通关次数
        + 8.0                 // 分隔线
        + 13.0 * 4.0          // 用时 / 击杀 / 连杀 / 星级 各一行
        + 13.0                // 本局收获（金币 +N · 魂晶 +M）
        + 8.0                 // 分隔线
        + 16.0                // 各段用时
        + 8.0                 // 分隔线
        + 16.0                // 战利品小标题
        + 16.0 * loot_rows as f32
        + 14.0
        + 30.0                // 按钮
        + 10.0;               // 底边留白
    // 竖屏放得下就别缩；横屏（414 高）自动缩到屏幕内
    let ps = ps.min((sh - 26.0) / units).max(0.55);
    let pw = (300.0 * ps).min(sw - 24.0);
    let ph = (units * ps).min(sh - 26.0);
    let x = (sw - pw) * 0.5;
    let y = (sh - ph) * 0.5;

    draw_rectangle(0.0, 0.0, sw, sh, Color::new(0.03, 0.02, 0.05, 0.58));
    widgets::pixel_frame(x, y, pw, ph, theme::night_solid(), theme::ink(), 2.0 * s);
    widgets::corner_marks(x, y, pw, ph, theme::gold(), 12.0 * ps);
    hud.rect = Some((x, y, pw, ph));

    let mut cy = y + 22.0 * ps;
    let title = "一局结算";
    let tw = pwid(ui, title, 15.0 * ps);
    ptext(ui, title, x + (pw - tw) * 0.5, cy, 15.0 * ps, theme::gold());
    // 标题右侧：第 N 次通关 / 首次通关（"第 N 次"给老玩家进度感，首次给里程碑感）
    let clear_tag = if v.first_clear {
        Some("首次通关".to_string())
    } else if v.runs_cleared > 0 {
        Some(format!("第 {} 次通关", v.runs_cleared))
    } else {
        None
    };
    if let Some(tag) = clear_tag {
        let tag = fit_text(ui, &tag, 9.0 * ps, pw * 0.4);
        let tagw = pwid(ui, &tag, 9.0 * ps);
        let c = if v.first_clear { theme::gold() } else { theme::paper_dim() };
        ptext(ui, &tag, x + pw - 12.0 * ps - tagw, cy, 9.0 * ps, c);
    }
    cy += 12.0 * ps;
    draw_line(x + 12.0 * ps, cy, x + pw - 12.0 * ps, cy, 1.5 * ps, theme::gold_dark());
    cy += 16.0 * ps;

    // 三行：本局成绩 + **历史最佳**（审计结论：没有对比，玩家不知道自己打得好不好）
    // 刷新纪录的那一行整行换色 + 右侧挂「· 新纪录」；首次通关单独写「首次通关」。
    let rows: [(&str, String, String, bool); 4] = [
        (
            "用时",
            clock(v.run_t),
            best_time_tag(v.best_run_t, v.new_time_rec, v.first_clear),
            v.new_time_rec,
        ),
        (
            "击杀",
            format!("{}", v.kills),
            best_num_tag(v.best_kills, v.new_kills_rec),
            v.new_kills_rec,
        ),
        (
            "连杀",
            format!("{}", v.combo_max),
            best_num_tag(v.best_combo, v.new_combo_rec),
            v.new_combo_rec,
        ),
        (
            "星级",
            format!(
                "{}{}",
                "*".repeat(v.stars.min(3) as usize),
                "-".repeat(3 - v.stars.min(3) as usize)
            ),
            format!("3星 用时<={:.0}s · 2星 血>=70%", v.par_time),
            v.stars >= 3,
        ),
    ];
    for (i, (k, val, tag, rec)) in rows.iter().enumerate() {
        let ry = cy + 13.0 * ps * i as f32;
        // 换色：破纪录 → 标签金色 + 数值薄荷；没破 → 常规灰白（对比一眼就看出来）
        let kc = if *rec { theme::gold() } else { theme::paper_dim() };
        let vc = if *rec { theme::mint() } else { theme::paper() };
        ptext(ui, k, x + 12.0 * ps, ry, 9.0 * ps, kc);
        let val = fit_text(ui, val, 12.0 * ps, 44.0 * ps);
        ptext(ui, &val, x + 34.0 * ps, ry, 12.0 * ps, vc);
        // 右侧标签：先按剩余宽度截断，再右对齐（窄屏/巨大历史值都不许顶出面板）
        let tag = fit_text(ui, tag, 9.0 * ps, pw - 66.0 * ps);
        let tagw = pwid(ui, &tag, 9.0 * ps);
        let tc = if *rec { theme::gold() } else { theme::paper_dim() };
        ptext(ui, &tag, x + pw - 12.0 * ps - tagw, ry, 9.0 * ps, tc);
    }
    cy += 13.0 * ps * 4.0;

    // 本局收获：金币 / 魂晶净得（开局快照到现在，花掉的不算）
    {
        let kc = theme::paper_dim();
        ptext(ui, "收获", x + 12.0 * ps, cy, 9.0 * ps, kc);
        let gain = format!("金币 +{}  ·  魂晶 +{}", v.gold_gain, v.shards_gain);
        let gain = fit_text(ui, &gain, 10.0 * ps, pw - 60.0 * ps);
        let gw = pwid(ui, &gain, 10.0 * ps);
        ptext(ui, &gain, x + pw - 12.0 * ps - gw, cy, 10.0 * ps, theme::mint());
        cy += 13.0 * ps;
    }

    // 三段各自用时（官方账 `Game::run_summary().seg_times`，见 `seg_time`）
    draw_line(x + 12.0 * ps, cy, x + pw - 12.0 * ps, cy, 1.0 * ps, theme::night_soft());
    cy += 14.0 * ps;
    ptext(ui, "各段用时", x + 12.0 * ps, cy, 9.0 * ps, theme::paper_dim());
    let segs: Vec<String> = (0..3)
        .map(|i| format!("{}关 {}", i + 1, hud.seg_disp(i, v)))
        .collect();
    let segs = segs.join("   ");
    let segw = pwid(ui, &segs, 9.0 * ps);
    ptext(ui, &segs, x + pw - 12.0 * ps - segw, cy, 9.0 * ps, theme::mint());
    cy += 16.0 * ps;

    // 战利品（最多 8 条，一行 1~2 列）
    draw_line(x + 12.0 * ps, cy, x + pw - 12.0 * ps, cy, 1.0 * ps, theme::night_soft());
    cy += 14.0 * ps;
    let head = if v.loot.is_empty() {
        "本局没有战利品".to_string()
    } else {
        format!("战利品 {}", loot_n)
    };
    ptext(ui, &head, x + 12.0 * ps, cy, 9.0 * ps, theme::gold());
    cy += 13.0 * ps;
    if v.loot.is_empty() {
        ptext(ui, "—", x + 12.0 * ps, cy, 9.0 * ps, theme::paper_dim());
    } else {
        let colw = (pw - 24.0 * ps) / cols as f32;
        for (i, name) in v.loot.iter().take(8).enumerate() {
            let c = i % cols;
            let r = i / cols;
            let tx = x + 12.0 * ps + colw * c as f32;
            let ty = cy + 12.0 * ps * r as f32;
            let line = fit_text(ui, name, 9.0 * ps, colw - 6.0 * ps);
            ptext(ui, &line, tx, ty, 9.0 * ps, theme::paper());
        }
    }

    // 底部按钮：下一关已解锁时给三颗（下一关 / 再来一局 / 回大厅），否则两颗
    let has_next = (v.level as usize) < crate::game::levels::LEVEL_COUNT && v.next_level > v.level;
    let by = y + ph - 36.0 * ps;
    let bh = 24.0 * ps;
    let n_btn = if has_next { 3.0 } else { 2.0 };
    let gap = 6.0 * ps;
    let bw = ((pw - 24.0 * ps - gap * (n_btn - 1.0)) / n_btn).max(30.0);
    let bx1 = x + 12.0 * ps;
    hud.next_rect = None;
    if has_next {
        // 下一关：金色主按钮（刚通关最想点的就是它）
        widgets::pixel_frame(bx1, by, bw, bh, theme::gold_dark(), theme::gold(), 1.5 * s);
        let tn = format!("下一关 {}", v.level.saturating_add(1));
        let wn = pwid(ui, &tn, 10.0 * ps);
        ptext(ui, &tn, bx1 + (bw - wn) * 0.5, by + 16.0 * ps, 10.0 * ps, theme::paper());
        hud.next_rect = Some((bx1, by, bw, bh));
    }
    let bx_redo = if has_next { bx1 + bw + gap } else { bx1 };
    let bx_close = bx_redo + bw + gap;
    widgets::pixel_frame(bx_redo, by, bw, bh, theme::blood_dark(), theme::blood(), 1.5 * s);
    widgets::pixel_frame(bx_close, by, bw, bh, theme::night_soft(), theme::gold_dark(), 1.5 * s);
    let t1 = "再来一局";
    let fs = if has_next { 10.0 * ps } else { 11.0 * ps };
    let w1 = pwid(ui, t1, fs);
    ptext(ui, t1, bx_redo + (bw - w1) * 0.5, by + 16.0 * ps, fs, theme::paper());
    let t2 = "回大厅";
    let w2 = pwid(ui, t2, fs);
    ptext(ui, t2, bx_close + (bw - w2) * 0.5, by + 16.0 * ps, fs, theme::gold());
    hud.redo_rect = Some((bx_redo, by, bw, bh));
    hud.close_rect = Some((bx_close, by, bw, bh));
}

// ─────────────────────────── ④ 「本局结束」卡片 ───────────────────────────

/// 死亡 / BOSS 超时的本局结算卡片（`RunHud::end` 的投影）。
///
/// 位置：横向居中、纵向上半屏居中。414×896 下卡片底边约 y≈0.47h，
/// 摇杆热区（y > 0.54h）、技能栏（底部）、攻击键都在它下面 —— 不压操作区。
fn draw_end_card(ui: &mut Ui, hud: &mut RunHud) {
    let Some(card) = hud.end.clone() else {
        hud.end_rect = None;
        hud.end_close_rect = None;
        return;
    };
    let s = ui.s();
    // 小屏下限（与进度条/结算面板同口径）：414 宽 s=0.6 时纯 s 会让字缩到 6px
    let ps = s.max(0.9);
    let (sw, sh) = (screen_width(), screen_height());
    let pad = 12.0 * ps;
    let pw = (330.0 * ps).min(sw - 24.0);
    let body_sz = 10.0 * ps;
    let mut lines = wrap_plain(ui, &card.line, body_sz, pw - pad * 2.0);
    if lines.is_empty() {
        lines.push(String::new());
    }
    // 极端窄屏兜底：最多 5 行，多的折进省略号（卡片不许长成一屏字）
    if lines.len() > 5 {
        lines.truncate(5);
        if let Some(last) = lines.last_mut() {
            last.push('…');
        }
    }
    let has_rec = !card.records.is_empty();
    let body_n = lines.len();
    // 高度（ps 单位）：标题 20 + 分隔 12 + 正文 13/行 + 纪录 14 + 提示 12 + 按钮 22 + 底 8
    let units = 20.0 + 12.0 + 13.0 * body_n as f32 + if has_rec { 14.0 } else { 0.0 } + 13.0 + 12.0 + 22.0 + 8.0;
    let ph = (units * ps).min(sh - 24.0);
    let x = (sw - pw) * 0.5;
    // 纵向上半屏居中（避开顶部的段进度条与 0.24h 的横幅），并兜住横屏不要顶出屏幕
    let y = (sh * 0.42 - ph * 0.5).clamp(sh * 0.16, (sh - ph - 12.0 * s).max(sh * 0.16));

    // 弹出淡入（0.15s）：避免"啪一下"出现
    let a = (hud.end_age / 0.15).clamp(0.0, 1.0);
    widgets::pixel_frame(
        x,
        y,
        pw,
        ph,
        Color::new(theme::night_solid().r, theme::night_solid().g, theme::night_solid().b, 0.94 * a + 0.06),
        theme::ink(),
        2.0 * s,
    );
    widgets::corner_marks(x, y, pw, ph, theme::gold(), 12.0 * ps);
    hud.end_rect = Some((x, y, pw, ph));

    // 标题：本局结束 · 阵亡 / BOSS 未讨伐 / 本局结束
    let mut cy = y + 20.0 * ps;
    let title = fit_text(ui, &card.title, 14.0 * ps, pw - pad * 2.0);
    let tw = pwid(ui, &title, 14.0 * ps);
    ptext(ui, &title, x + (pw - tw) * 0.5, cy, 14.0 * ps, theme::gold());
    cy += 8.0 * ps;
    draw_line(x + pad, cy, x + pw - pad, cy, 1.5 * ps, theme::gold_dark());
    cy += 15.0 * ps;

    // 正文：`RunEnd::line()` 原样折行（用时 / 击杀（最佳）/ 最高连杀（最佳））
    for l in lines.iter() {
        ptext(ui, l, x + pad, cy, body_sz, theme::paper());
        cy += 13.0 * ps;
    }

    // 破纪录一行（一项没破就没有这一行）
    if has_rec {
        let rec = fit_text(ui, &card.records, 9.0 * ps, pw - pad * 2.0);
        ptext(ui, &rec, x + pad, cy + 2.0 * ps, 9.0 * ps, theme::mint());
    }

    // 本局收获（金币 / 魂晶净得；破纪录那行下面）
    {
        let gy = cy + if has_rec { 14.0 * ps } else { 0.0 };
        let g = format!("收获 金币 +{} · 魂晶 +{}", card.gold_gain, card.shards_gain);
        let g = fit_text(ui, &g, 9.0 * ps, pw - pad * 2.0);
        ptext(ui, &g, x + pad, gy + 2.0 * ps, 9.0 * ps, theme::mint());
    }

    // 「知道了」按钮（整张卡片点哪儿都能关，按钮是给玩家一个明确抓手）
    let bh = 22.0 * ps;
    let bw = (pw - pad * 2.0).min(132.0 * ps);
    let bx = x + (pw - bw) * 0.5;
    let by = y + ph - bh - 8.0 * ps;
    widgets::pixel_frame(bx, by, bw, bh, theme::night_soft(), theme::gold_dark(), 1.5 * s);
    let t = "知道了";
    let t1 = pwid(ui, t, 11.0 * ps);
    ptext(ui, t, bx + (bw - t1) * 0.5, by + bh * 0.5 + 11.0 * ps * 0.5 - 2.0 * ps, 11.0 * ps, theme::gold());
    hud.end_close_rect = Some((bx, by, bw, bh));

    // 关闭方式提示（紧贴按钮上沿，不压正文）
    let hint = "点卡片 / Esc 关闭";
    let hw = pwid(ui, hint, 8.0 * ps);
    ptext(
        ui,
        hint,
        x + (pw - hw) * 0.5,
        by - 4.0 * ps,
        8.0 * ps,
        theme::paper_dim(),
    );
}

/// 超宽就逐字截断（加省略号），保证窄屏不溢出面板
pub(super) fn fit_text(ui: &Ui, text: &str, size: f32, max_w: f32) -> String {
    if pwid(ui, text, size) <= max_w {
        return text.to_string();
    }
    let mut out = String::new();
    for ch in text.chars() {
        let mut test = out.clone();
        test.push(ch);
        test.push('…');
        if pwid(ui, &test, size) > max_w {
            break;
        }
        out.push(ch);
    }
    out.push('…');
    out
}

// ─────────────────────────── 入口 ───────────────────────────

impl Ui {
    /// 一局 HUD 一帧：记账 → 结算面板输入 → 进度条/横幅/面板绘制。
    /// 放在 `draw_banner` 之后、`draw_death` 之前调用（面板压住 HUD，死亡遮罩压住它）。
    pub(crate) fn run_hud_update(&mut self, g: &Game, cmd: &mut UiCmd) {
        let dt = get_frame_time();
        let mut v = RunView::of(g);
        #[cfg(not(target_arch = "wasm32"))]
        let probe = std::env::var("XSJ_RUN_PROBE").ok();
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(mode) = probe.as_deref() {
            probe_patch(&mut v, mode);
        }

        // 把 hud 取出来用，绕开 "&mut self.run + &mut self" 的双借用
        let mut hud = std::mem::take(&mut self.run);
        hud.observe(&v, dt);
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(mode) = probe.as_deref() {
            if mode == "panel" {
                // 注意：这里**不再**每帧强开面板（那会让"点了再来一局"在下一帧被重新弹开，
                // 链路取证就成了假的）。面板由 observe 的"刚进入 5"打开一次，之后听输入的。
                hud.seg_from = [0.0, 62.0, 136.0];
                hud.seg_t = [62.0, 74.0, 65.0];
                hud.cur_seg = 3;
            }
            if mode == "done" {
                // 面板已关、本局完成 → 进度条位置那行「点这里再来一局」的截图态
                hud.open = false;
            }
            if mode == "banner" {
                hud.banner = Some((
                    "第 1 关完成".to_string(),
                    "获得 铁剑（攻+3）".to_string(),
                    9.0,
                ));
            }
        }
        hud.input(cmd, &v);

        draw_bar(self, &mut hud, &v);
        // 段横幅：与 `Game::banner` 抢同一个位置时让位给游戏自己的横幅
        // （game 侧 `finish_segment` 也会 show_banner，两行字叠一起＝糊成一片）。
        // 探针 `banner` 模式例外：取证要看的就是这一条。
        #[cfg(not(target_arch = "wasm32"))]
        let force_banner = probe.as_deref() == Some("banner");
        #[cfg(target_arch = "wasm32")]
        let force_banner = false;
        if force_banner || g.banner.as_ref().map(|b| b.2 <= 0.0).unwrap_or(true) {
            if let Some((title, sub, life)) = hud.banner.clone() {
                self.draw_banner_strip(&title, &sub, life, banner_min_top(self.s()));
            }
        }
        draw_panel(self, &mut hud, &v);
        // 「本局结束」卡片画在最上层（死亡/超时局的结算；通关局由上面的面板负责）
        draw_end_card(self, &mut hud);

        self.run = hud;
    }
}

/// native 验收探针：`XSJ_RUN_PROBE=bar|boss|panel|done|banner|empty|first` 喂一份合成状态（只在截图时用）
#[cfg(not(target_arch = "wasm32"))]
fn probe_patch(v: &mut RunView, mode: &str) {
    v.phase = match mode {
        "panel" | "done" | "first" => 5,
        "boss" => 4,
        _ => 2,
    };
    v.seg = if matches!(mode, "panel" | "done" | "first") { 3 } else { 2 };
    v.seg_kill = 7;
    v.seg_need = 12;
    v.run_t = 201.0;
    v.kills = 58;
    v.combo_max = 9;
    v.stars = 2;                 // 截图取证：2 星（★ 通关 + ★★ 血量 ≥70%）
    v.par_time = 90.0;
    v.next_level = 2;            // 取证：下一关已解锁 → 面板出「下一关 2」按钮
    // 故意与 UI 本地记账（62/74/65）**不一致**：第 3 段官方账是 0（被跳过/没进过），
    // 面板必须显示「3关 —」。这一条就是"④ 面板读的是 run_summary().seg_times"的可视证据。
    v.seg_times = [62.0, 74.0, 0.0];
    // 历史最佳（第 18 段）三种状态的取证：
    //   panel → 用时破纪录（最佳=本局）＋ 击杀/连杀只是"接近最佳"（不换色）
    //   first → 首次通关（best_run_t 原本 0 → 「首次通关」，顶部标题挂里程碑）
    match mode {
        "first" => {
            v.run_t = 588.0;
            v.kills = 58;
            v.combo_max = 9;
            v.best_combo = 14;
            v.best_kills = 0;
            v.best_run_t = 588.0;
            v.runs_cleared = 1;
            v.new_time_rec = true;
            v.first_clear = true;
        }
        _ => {
            v.best_combo = 14;
            v.best_run_t = 201.0;
            v.best_kills = 72;
            v.runs_cleared = 3;
            v.new_time_rec = true;
        }
    }
    v.loot = match mode {
        "empty" => Vec::new(),
        _ => vec![
            "铁剑（攻+3）".to_string(),
            "皮甲（防+2）".to_string(),
            "铜戒（暴+1）".to_string(),
            "狼牙项链（攻+2）".to_string(),
            "硬弓（攻+5）".to_string(),
            "重盾（防+6）".to_string(),
            "魂晶×12".to_string(),
            "金币×140".to_string(),
            "+9 白装".to_string(),
        ],
    };
}

// ─────────────────────────── 单测（纯逻辑，不碰 GPU） ───────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn view(phase: u8, seg_times: [f32; 3], run_t: f32) -> RunView {
        RunView {
            phase,
            level: 1,
            seg: 2,
            seg_kill: 3,
            seg_need: 12,
            run_t,
            kills: 9,
            combo_max: 4,
            loot: Vec::new(),
            seg_times,
            bounty: None,
            gold_gain: 0,
            shards_gain: 0,
            stars: 0,
            par_time: 90.0,
            next_level: 1,
            best_combo: 0,
            best_run_t: 0.0,
            best_kills: 0,
            runs_cleared: 0,
            new_combo_rec: false,
            new_time_rec: false,
            new_kills_rec: false,
            first_clear: false,
        }
    }

    /// HUD 的关卡号 / par 读「正在打的这一关」（`g.level`），不是「解锁到的最远关」
    #[test]
    fn run_view_level_follows_playing_level() {
        let mut g = Game::new(0x5EED_2026);
        g.record_level_result(1, true, 1.0, 10.0); // 解锁第 2 关
        g.set_level(1);
        let v = RunView::of(&g);
        assert_eq!(v.level, 1, "回打第 1 关时 HUD 必须显示第 1 关");
        assert_eq!(v.par_time, 90.0, "par 也该是第 1 关的");
        g.set_level(2);
        let v2 = RunView::of(&g);
        assert_eq!(v2.level, 2);
        assert_eq!(v2.par_time, 96.0, "第 2 关 par=96");
    }

    /// ④ 各段用时必须来自 `Game::run_summary().seg_times`，UI 本地记账只是兜底
    #[test]
    fn seg_time_prefers_official_summary() {
        let mut hud = RunHud::default();
        hud.seg_t = [62.0, 74.0, 65.0]; // UI 自己的账（原来显示的就是这份）
        hud.cur_seg = 3;
        // 官方账：第 3 段是 0（被跳过/没进过），且第 1 段与本地记账故意不同
        let v = view(5, [30.0, 0.0, 0.0], 201.0);
        assert_eq!(hud.seg_time(0, &v), 30.0, "官方账优先，不能被本地 62 覆盖");
        // 官方 0 → 退回本地冻结值（74），不是"编出来的"实时值
        assert_eq!(hud.seg_time(1, &v), 74.0);
        // 官方 0（被跳过/没进过）但 UI 自己记过 65s → 用本地冻结值，显示 "1:05"，不编造实时数
        assert_eq!(hud.seg_disp(2, &v), clock(65.0));
        let v2 = view(5, [62.0, 74.0, 65.0], 201.0);
        assert_eq!(hud.seg_disp(2, &v2), clock(65.0));
    }

    /// 「本局结束」卡片：非通关的结束要弹、通关不弹（避免与 phase==5 结算面板双弹）
    #[test]
    fn run_end_card_opens_only_for_uncleared() {
        use crate::game::run::RunEndReason;
        let mut hud = RunHud::default();
        let mk = |cleared: bool, reason: RunEndReason| crate::game::RunEnd {
            reason,
            cleared,
            run_t: 321.0,
            kills: 58,
            combo_max: 9,
            boss_t: 0.0,
            best_combo: 14,
            best_kills: 72,
            best_run_t: 400.0,
            runs_cleared: 3,
            ..Default::default()
        };
        // 通关（BOSS 倒下）→ 不弹卡片，交给 phase==5 的结算面板
        hud.note_run_end(&mk(true, RunEndReason::BossTimeout));
        assert!(!hud.end_open(), "通关不许再弹一张卡片（会和结算面板双弹）");
        // 死亡 → 弹
        hud.note_run_end(&mk(false, RunEndReason::Death));
        assert!(hud.end_open(), "死亡结束必须让玩家看到本局成绩");
        hud.close_end();
        assert!(!hud.end_open(), "关掉后不再弹（取走即清）");
    }

    /// ③ 手机 DOM 摇杆热区的判据：模态开着且与面板有交 → 不注册
    #[test]
    fn stick_zone_blocked_by_modal_panel() {
        let mut hud = RunHud::default();
        // 414×896 竖屏下摇杆热区
        let zone = (0.0, 896.0 * 0.54, 414.0 * 0.46, 896.0 * 0.46);
        hud.open = false;
        hud.rect = Some((57.0, 300.0, 300.0, 400.0));
        assert!(!hud.zone_blocked(zone.0, zone.1, zone.2, zone.3), "面板没开：热区照常注册");
        hud.open = true;
        assert!(hud.zone_blocked(zone.0, zone.1, zone.2, zone.3), "面板盖住热区：必须注销");
        // open 刚生效、矩形还没量出来那一帧：保守挡住
        hud.rect = None;
        assert!(hud.zone_blocked(zone.0, zone.1, zone.2, zone.3));
        // 面板完全不与热区相交（例如贴右上角）：可以留着
        hud.rect = Some((700.0, 10.0, 90.0, 60.0));
        assert!(!hud.zone_blocked(zone.0, zone.1, zone.2, zone.3));
    }

    /// 面板矩形内的点不能生成摇杆（原生触摸路径用的就是这条）
    #[test]
    fn covers_only_inside_panel_when_open() {
        let mut hud = RunHud::default();
        hud.rect = Some((76.0, 400.0, 260.0, 260.0));
        hud.open = true;
        assert!(hud.covers(140.0, 540.0), "「再来一局」按钮中心必须被吃掉");
        assert!(!hud.covers(20.0, 540.0), "面板外仍然可以走路");
        hud.open = false;
        assert!(!hud.covers(140.0, 540.0));
    }

    /// ⑥ 成绩行标签三态：没记录 → `最佳 —`；破纪录 → `· 新纪录`；首次通关 → `首次通关`
    #[test]
    fn best_record_tags_cover_three_states() {
        assert_eq!(best_num_tag(0, false), "最佳 —", "历史 0 = 还没记录");
        assert_eq!(best_num_tag(14, false), "最佳 14");
        assert_eq!(best_num_tag(14, true), "最佳 14 · 新纪录", "破纪录必须写明");
        assert_eq!(best_time_tag(0.0, false, false), "最佳 —", "没通关过 → 最佳 —");
        assert_eq!(best_time_tag(480.0, false, false), format!("最佳 {}", clock(480.0)));
        assert_eq!(best_time_tag(400.0, true, false), format!("最佳 {} · 新纪录", clock(400.0)));
        // 首次通关优先于"新纪录"文案（`best_run_t` 从 0 变成任何值都算纪录，但第一次要单独说）
        assert_eq!(best_time_tag(588.0, true, true), "首次通关");
        // 竖屏 414 宽时这一串放得下（面板内容宽 = 300*0.95 - 24 ≈ 261）
        let tag = best_num_tag(12345, true);
        assert!(tag.chars().count() * 9 < 200, "标签「{tag}」在 9px 下必须远窄于面板内容宽");
    }

    /// ⑤ 横屏 896×414：横幅顶边必须落到进度条下方（≥ 进度条顶 + 30）
    #[test]
    fn banner_clears_progress_bar_in_landscape() {
        let sizes: [(f32, f32); 3] = [(896.0, 414.0), (414.0, 896.0), (1024.0, 600.0)];
        for (w, h) in sizes {
            // 与 theme::ui_scale 同口径
            let s = ((w.min(h) / 720.0).clamp(0.60, 2.2) * 4.0).round() / 4.0;
            let (_, by, _, bh) = bar_geom(s);
            let min_top = banner_min_top(s);
            assert!(
                min_top >= by + 30.0,
                "{}x{}: 横幅顶 {} 必须 ≥ 进度条顶 {} + 30",
                w,
                h,
                min_top,
                by
            );
            assert!(
                min_top <= by + bh + 10.0,
                "{}x{}: 下限别离进度条太远（{} vs {}）",
                w,
                h,
                min_top,
                by + bh
            );
            // 竖屏下这个下限不该把横幅推到屏幕中间之外
            assert!(min_top < h * 0.5, "{}x{}: 下限 {} 不该超过半屏", w, h, min_top);
        }
    }
}
