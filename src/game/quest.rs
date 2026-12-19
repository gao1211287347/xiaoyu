//! src/game/quest.rs —— **主线任务链**（纯逻辑：无 UI、不碰渲染、**不进存档**）。
//!
//! 用户原话：「任务有个指导，和指引什么的……指引的东西做得太少了」。
//! 这里给的是一条 8 步主线（T1..=T8），每步只有三件套：`id / title / desc` + 一个
//! **只读** 判定 [`QuestStep::check`]（`fn(&Game) -> bool`）。
//!
//! 三条设计纪律：
//! 1. **不写存档、不加 `Game` 字段**：进度每次按 `Game` 当前状态现算
//!    （`cursor = 第一个还没过的步`），存档格式一个字都不用动。
//! 2. **判定只读**：`check` 拿 `&Game`，绝不改游戏状态；UI 每帧调也不会出副作用。
//! 3. **需要"一次性事件"的步（说过话 / 用过补给 / 打赢守村）走会话内锁存**：
//!    `Game` 里没有这些计数（`siege.rs` 的编译期闸门钉死了字段集合，`run_buffs` 还是
//!    局末就清空的），所以用本模块的 [`latch`] 把"已经发生过一次"记住 ——
//!    **线程内、会话内，进程一重启就归零**，绝不写盘。
//!
//! UI 侧（常驻小卡 / 展开面板）见 `crate::ui::quest`；本文件不含任何坐标。

use super::dialogue;
use super::levels;
use super::Game;

/// 主线步数（8 关 + 3 个引导步；`ui` 的进度点与展开面板行数都读它）
pub const CHAIN_LEN: usize = 8;

/// 开局已解锁技能数（`skills::Skills::default()` = id 1..=4 解锁）。
/// T4「学会一个新技能」= `unlocked_count() > 这个数`。
pub const SKILLS_AT_START: u32 = 4;

// ─────────────────────────── 会话内锁存 ───────────────────────────
//
// 为什么是 thread_local 而不是 `static Atomic*`：单测是**多线程并行**跑的，
// 全局原子会被别的测试顺手置上，`current()` 就会随机跳过第 1 步（假红）。
// thread_local 让每个测试线程各有一份锁存 —— 线上只有主线程，语义不变。

thread_local! {
    static LATCH: std::cell::Cell<u32> = std::cell::Cell::new(0);
}

/// "说过一次话"锁存位
const BIT_TALKED: u32 = 1 << 0;
/// "买过一次局内补给"锁存位
const BIT_BUFF: u32 = 1 << 1;
/// "打赢过一次守村"锁存位
const BIT_SIEGE: u32 = 1 << 2;

/// 把 `on` 记进 `bit`，并返回"这一位曾经被置上过吗"。
///
/// **只置不清**：T6 的 `run_buffs` 会在 `start_run` / `end_run` 被清空，
/// 不锁存的话玩家买完补给、一局结束，任务条会自己退回上一步（看起来像 bug）。
#[inline]
fn latch(bit: u32, on: bool) -> bool {
    if on {
        LATCH.with(|c| c.set(c.get() | bit));
    }
    LATCH.with(|c| c.get() & bit != 0)
}

/// 清空会话内锁存（`new_game_in_slot` / 单测开头调用；**不写存档**）。
pub fn reset_session() {
    LATCH.with(|c| c.set(0));
}

/// 记一次「守村胜利」。
///
/// 接线建议：`main.rs` 在守村结算那一帧（`siege.phase == Won`）调一次即可；
/// 不调也不会漏 —— T7 的判定同时认 `siege.phase == Won`（见 [`siege_won`]）。
pub fn note_siege_win() {
    let _ = latch(BIT_SIEGE, true);
}

/// 本会话是否赢过守村（锁存位）。
pub fn siege_wins() -> u32 {
    if latch(BIT_SIEGE, false) {
        1
    } else {
        0
    }
}

// ─────────────────────────── 步 ───────────────────────────

/// 任务指引的**目标类型**（纯数据）。真正的坐标由 [`target_pos`] 解析 ——
/// 这样"任务文案"和"世界坐标"解耦：文案表不用知道地图怎么生成。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuestTarget {
    /// 找某个 NPC（按 `npc_name` 找最近的一个）
    Npc(&'static str),
    /// 回村口（世界原点）
    Village,
    /// 最近的洞穴入口
    Cave,
    /// 去打第 N 关（关卡在村口面板里选 → 指引也指向村口）
    Level(u8),
    /// 这一步没有具体地点（"随便打几只怪"这种）
    Anywhere,
}

/// 目标的世界坐标（**纯函数**：只读 `Game` 的现成字段，不改任何状态）。
///
/// 用户 2026-12-11：「任务最好是点一下然后引导跟着走，或者直接自己移动到目标」。
/// 这一版先做**指引**（箭头 + 距离），不做自动移动 —— 自动移动要先解决"走过去被怪围住"
/// 这类问题，不是一行能定的。
pub fn target_pos(g: &Game, t: QuestTarget) -> Option<(f32, f32)> {
    match t {
        QuestTarget::Anywhere => None,
        QuestTarget::Village => Some((0.0, 0.0)),
        // 关卡要从村口的面板里选 → 指引指向村口（不伪造成"地图上有个关卡门"）
        QuestTarget::Level(_) => Some((0.0, 0.0)),
        QuestTarget::Npc(name) => {
            let mut best: Option<((f32, f32), f32)> = None;
            for n in g.npcs.iter() {
                if n.name() != name {
                    continue;
                }
                let d = (n.pos.x - g.player.pos.x).powi(2) + (n.pos.z - g.player.pos.z).powi(2);
                if best.is_none_or(|b| d < b.1) {
                    best = Some(((n.pos.x, n.pos.z), d));
                }
            }
            best.map(|b| b.0)
        }
        QuestTarget::Cave => g
            .world
            .cave_near(g.player.pos.x, g.player.pos.z)
            .map(|c| (c.mouth.0 as f32, c.mouth.1 as f32)),
    }
}

/// 主线的一步。`Copy` 是为了让 [`current`] 能直接返回（`fn` 指针本来就 `Copy`）。
#[derive(Clone, Copy, Debug)]
pub struct QuestStep {
    /// 1..=8（与 `dialogue::quest_hint` 的下标一致）
    pub id: u8,
    /// 小卡 / 展开面板里的短标题（≤8 字，横屏小卡放得下）
    pub title: &'static str,
    /// 一句话说明（"要做什么"，不是"做了什么"）
    pub desc: &'static str,
    /// **只读**判定：`true` = 这步过了
    pub check: fn(&Game) -> bool,
    /// 指引目标（UI 画箭头/距离用；`Anywhere` = 不指方向）
    pub target: QuestTarget,
}

impl QuestStep {
    /// 这步过了吗（转发给 [`QuestStep::check`]，给 UI 少写一层括号）
    pub fn done(&self, g: &Game) -> bool {
        (self.check)(g)
    }

    /// 这步的玩家提示（文案真源在 `dialogue::quest_hint`）
    pub fn hint(&self) -> &'static str {
        dialogue::quest_hint(self.id)
    }
}

/// 第 `level`（1..=8）关的历史最高星；越界一律 0（不 panic）。
pub fn star(g: &Game, level: u8) -> u8 {
    if level == 0 || level as usize > levels::LEVEL_COUNT {
        return 0;
    }
    g.stars[level as usize - 1].min(levels::STAR_MAX)
}

/// 是否**跟任一 NPC 说过话**（T1 的判据）。
///
/// `Game::talk_line` 是"下一位该说第几句"，交互一次 +1 取模 —— 所以
/// "任一槽非 0" = 至少聊过一次；再叠上"正在说话"（`g.talk.is_some()`）兜住
/// 那唯一一种漏判：聊满一圈回到 0 的那一瞬。
pub fn talked_any(g: &Game) -> bool {
    g.talk.is_some() || g.talk_line.iter().any(|&l| l != 0)
}

fn check_talked(g: &Game) -> bool {
    latch(BIT_TALKED, talked_any(g))
}

fn check_level1(g: &Game) -> bool {
    star(g, 1) >= 1
}

fn check_shop(g: &Game) -> bool {
    // 商店任一强化 ≥1 级；**或**铁匠那把武器已经强化过（老路径：`weapon_lv`）
    g.shop.iter().any(|&lv| lv >= 1) || g.player.weapon_lv >= 1
}

fn check_skill(g: &Game) -> bool {
    g.skills.unlocked_count() > SKILLS_AT_START
}

fn check_level3(g: &Game) -> bool {
    star(g, 3) >= 1
}

fn check_buff(g: &Game) -> bool {
    latch(BIT_BUFF, g.run_buffs.iter().any(|&b| b))
}

fn check_siege(g: &Game) -> bool {
    let won_now = matches!(g.siege.phase, super::siege::SiegePhase::Won);
    latch(BIT_SIEGE, won_now)
}

fn check_level8(g: &Game) -> bool {
    star(g, 8) >= 1
}

/// 主线全表（顺序 = 玩家该走的顺序；`id` = 下标 + 1）。
static CHAIN: [QuestStep; CHAIN_LEN] = [
    QuestStep {
        id: 1,
        title: "唤灯",
        desc: "去找村长阿婆说话 —— 她知道灯芯还剩多少。",
        check: check_talked,
        target: QuestTarget::Village,
    },
    QuestStep {
        id: 2,
        title: "第一步",
        desc: "打通青草原野，让村子看见你还站着。",
        check: check_level1,
        target: QuestTarget::Npc("老闫"),
    },
    QuestStep {
        id: 3,
        title: "第一块铁",
        desc: "攒够魂晶，在魂晶商店买一次强化。",
        check: check_shop,
        target: QuestTarget::Npc("老闫"),
    },
    QuestStep {
        id: 4,
        title: "新的一手",
        desc: "学会一个新技能 —— 只会四招的人走不到王座。",
        check: check_skill,
        target: QuestTarget::Level(1),
    },
    QuestStep {
        id: 5,
        title: "幽暗洞穴",
        desc: "打通第 3 关。第一个倒下的人在那里等你。",
        check: check_level3,
        target: QuestTarget::Cave,
    },
    QuestStep {
        id: 6,
        title: "局内补给",
        desc: "在局内补给台买一次补给，把这一局撑长。",
        check: check_buff,
        target: QuestTarget::Village,
    },
    QuestStep {
        id: 7,
        title: "守住灯",
        desc: "打赢一次守村，别让怪潮摸到村口。",
        check: check_siege,
        target: QuestTarget::Village,
    },
    QuestStep {
        id: 8,
        title: "亡者王座",
        desc: "打通第 8 关，把灯重新点上。",
        check: check_level8,
        target: QuestTarget::Level(8),
    },
];

/// 全表（只读）。
pub fn all() -> &'static [QuestStep] {
    &CHAIN
}

/// 第 `id`（1..=8）步；越界 `None`。
pub fn step(id: u8) -> Option<QuestStep> {
    if id == 0 || id as usize > CHAIN_LEN {
        return None;
    }
    Some(CHAIN[id as usize - 1])
}

/// **当前该做的那一步** = 第一个还没通过的步。全过 = `None`（主线完成）。
///
/// 注意：这是"第一个未完成"，不是"下一个连续已完成之后" ——
/// 玩家先买了技能再补第 1 关时，任务条不会卡在中间不动。
pub fn current(g: &Game) -> Option<QuestStep> {
    CHAIN.iter().copied().find(|s| !(s.check)(g))
}

/// (`已完成步数`, `总步数`) —— 小卡右下角那个 `2/8`。
pub fn progress(g: &Game) -> (usize, usize) {
    (
        CHAIN.iter().filter(|s| (s.check)(g)).count(),
        CHAIN_LEN,
    )
}

/// 主线是否全部完成（8/8）。
pub fn is_complete(g: &Game) -> bool {
    current(g).is_none()
}

/// 一句能直接贴到 HUD 上的提示（当前步的 `quest_hint`；全完成时给结尾那句）。
pub fn hint(g: &Game) -> &'static str {
    match current(g) {
        Some(s) => s.hint(),
        None => dialogue::quest_hint(0),
    }
}

// ─────────────────────────── 奖励表 ───────────────────────────
//
// 纪律：**只描述"给多少"**，怎么进账由 `Game::claim_quest_rewards` 决定
// （金币走唯一入账口 `add_gold`，魂晶走 `player.shards`，回血走 `player.hp`）。
// 数值克制：一关大约 100 金量级（商店一级强化 ~200 晶），主线奖励不能顶替刷图收益。

/// 一步的奖励。`heal == true` = 顺带回满血（只有 T8 有）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reward {
    /// 金币（经 [`Game::add_gold`] 入账，吃猎人小屋加成）
    pub gold: u32,
    /// 魂晶（直接加 `player.shards`，**不**吃任何加成）
    pub shards: u32,
    /// 是否回满血（`hp = hp_max_eff()`）
    pub heal: bool,
}

const NO_REWARD: Reward = Reward { gold: 0, shards: 0, heal: false };

/// 第 `step_id`（1..=8）步的奖励；越界一律空奖励（不 panic、不漏发）。
pub fn reward_of(step_id: u8) -> Reward {
    match step_id {
        1 => Reward { gold: 80, ..NO_REWARD },
        2 => Reward { gold: 120, shards: 3, ..NO_REWARD },
        3 => Reward { gold: 150, ..NO_REWARD },
        4 => Reward { shards: 5, ..NO_REWARD },
        5 => Reward { gold: 200, shards: 5, ..NO_REWARD },
        6 => Reward { gold: 200, ..NO_REWARD },
        7 => Reward { gold: 300, shards: 8, ..NO_REWARD },
        8 => Reward { gold: 500, shards: 20, heal: true },
        _ => NO_REWARD,
    }
}

// ─────────────────────────── 领取状态（会话内） ───────────────────────────
//
// **不进存档**：`Claimed` 只是本进程的"哪几步已经发过奖"位图。
// 为什么必须记：`QuestStep::check` 是**只读判定**（比如"第 1 关有过星"），
// 一旦置上就永远为真 —— 不记已领的话每帧都会重复发奖。

/// 已领奖励的位图（bit `id-1` = 第 `id` 步）。`Game` 里一份，进程重启归零。
#[derive(Clone, Copy, Debug, Default)]
pub struct Claimed {
    mask: u32,
}

/// 第 `id` 步在 `Claimed.mask` 里的位；越界返回 0（调用方先校验）。
#[inline]
fn claim_bit(id: u8) -> u32 {
    if id == 0 || id as usize > CHAIN_LEN {
        0
    } else {
        1 << (id - 1)
    }
}

impl Claimed {
    /// 全新（一步都没领）。
    pub fn new() -> Self {
        Self { mask: 0 }
    }

    /// 第 `id` 步领过吗？越界一律 `false`。
    pub fn is_claimed(&self, id: u8) -> bool {
        let b = claim_bit(id);
        b != 0 && self.mask & b != 0
    }

    /// 标成已领。返回 **true = 这次是新的**（首次领取），`false` = 早就领过 / 脏 id。
    ///
    /// 幂等的唯一入口：`Game::claim_quest_rewards` 只有拿到 `true` 才发奖，
    /// 所以连调 N 次只会到账一次。
    pub fn mark(&mut self, id: u8) -> bool {
        let b = claim_bit(id);
        if b == 0 || self.mask & b != 0 {
            return false;
        }
        self.mask |= b;
        true
    }

    /// 原始位图（探针 / 单测用）。
    pub fn mask(&self) -> u32 {
        self.mask
    }
}

/// **已完成但还没领**的步 id（升序）。
///
/// 只看"判定过没过 + 领没领"，所以玩家一次补完好几步时同一帧能把积压的全领了。
pub fn pending_claims(g: &Game, c: &Claimed) -> Vec<u8> {
    CHAIN
        .iter()
        .filter(|s| (s.check)(g) && !c.is_claimed(s.id))
        .map(|s| s.id)
        .collect()
}

/// `[quest]` 探针的一行文本（**纯函数**，native/wasm 都能编译，单测可直接断言）。
pub fn probe_line(g: &Game, c: &Claimed) -> String {
    let cur = current(g).map(|s| s.id).unwrap_or(0);
    let (done, total) = progress(g);
    format!(
        "[quest] cur={} done={}/{} claimed={:#010b} gold={} shards={}",
        cur,
        done,
        total,
        c.mask(),
        g.player.gold,
        g.player.shards
    )
}

// ─────────────────────────── 单测 ───────────────────────────

#[cfg(test)]
mod quest_chain_tests {
    use super::*;

    fn fresh() -> Game {
        reset_session();
        Game::new(0x5EED_2026)
    }

    /// 把 T1..=T8 全部置成"已过"的 `Game`（只改既有字段，不加字段）
    fn all_done_game() -> Game {
        let mut g = fresh();
        g.talk_line[0] = 1; // T1：跟铁匠聊过一句
        g.stars = [1; levels::LEVEL_COUNT]; // T2/T5/T8：八关各 1 星
        g.shop[0] = 1; // T3：商店买过一次
        g.skills.unlocked_mask |= 1 << 5; // T4：多解锁一个（id 6）
        g.run_buffs[0] = true; // T6：买过一次局内补给
        note_siege_win(); // T7：赢过一次守村
        g
    }

    #[test]
    fn quest_chain_has_eight_steps() {
        let all = all();
        assert_eq!(all.len(), CHAIN_LEN, "主线步数不对");
        assert_eq!(CHAIN_LEN, 8);
        for (i, s) in all.iter().enumerate() {
            assert_eq!(s.id as usize, i + 1, "第 {} 步的 id 与下标不一致", i + 1);
            assert!(!s.title.trim().is_empty(), "第 {} 步没有标题", i + 1);
            assert!(!s.desc.trim().is_empty(), "第 {} 步没有说明", i + 1);
            // 小卡只有 150px 宽（最小缩放 0.5 → 75px），标题按 8 字上限压
            assert!(
                s.title.chars().count() <= 8,
                "第 {} 步标题过长: {}",
                i + 1,
                s.title
            );
            assert_eq!(step(s.id).map(|x| x.id), Some(s.id));
            assert_eq!(s.hint(), dialogue::quest_hint(s.id));
        }
        // 越界一律 None（老存档/脏 id 不许 panic）
        assert!(step(0).is_none());
        assert!(step(9).is_none());
        assert!(step(255).is_none());
        // 标题不重复（展开面板里靠标题认步，重名会看糊）
        for i in 0..all.len() {
            for j in (i + 1)..all.len() {
                assert_ne!(all[i].title, all[j].title, "第 {} 与 {} 步标题重复", i + 1, j + 1);
            }
        }
    }

    #[test]
    fn current_advances_only_when_check_passes() {
        let mut g = fresh();
        // 新档：第一步就是「去说话」
        assert_eq!(current(&g).map(|s| s.id), Some(1), "新档第一步应是 T1");
        // 只把第 2 关的星点亮也没用 —— T1 还没过，不许跳
        g.stars[0] = 1;
        assert_eq!(current(&g).map(|s| s.id), Some(1), "T1 没过时不许跳到 T2");
        // 说过一句话 → T1 过 → T2（stars[0]=1 已满足）→ 直接落到 T3
        g.talk_line[1] = 1;
        assert_eq!(current(&g).map(|s| s.id), Some(3), "T1/T2 都过之后应停在 T3");
        // 买一次强化 → T3 过 → T4
        g.shop[2] = 1;
        assert_eq!(current(&g).map(|s| s.id), Some(4), "T3 过之后应停在 T4");
        // 解锁一个技能 → T4 过；但第 3 关还没星 → 停在 T5
        g.skills.unlocked_mask |= 1 << 4;
        assert_eq!(current(&g).map(|s| s.id), Some(5), "T4 过之后应停在 T5");
        // 第 3 关 1 星 → T5 过；补给没买 → 停在 T6
        g.stars[2] = 1;
        assert_eq!(current(&g).map(|s| s.id), Some(6), "T5 过之后应停在 T6");
        // 补给买过（锁存）→ T6 过；守村没赢 → T7
        g.run_buffs[1] = true;
        assert_eq!(current(&g).map(|s| s.id), Some(7), "T6 过之后应停在 T7");
        // **局末清空 run_buffs 不许把任务条打回去**（锁存的全部意义）
        g.run_buffs = [false; super::super::shop::BUFF_SLOTS];
        assert_eq!(current(&g).map(|s| s.id), Some(7), "补给锁存丢了吗");
        // 守村赢一场 → T7 过；第 8 关没打通 → T8
        note_siege_win();
        assert_eq!(current(&g).map(|s| s.id), Some(8), "T7 过之后应停在 T8");
        // 第 8 关 1 星 → 全通
        g.stars[7] = 1;
        assert!(current(&g).is_none(), "T8 过后应是 None");
        assert!(is_complete(&g));
    }

    #[test]
    fn all_done_returns_none() {
        let g = all_done_game();
        assert!(current(&g).is_none(), "全过的档 current 必须是 None");
        assert!(is_complete(&g));
        assert_eq!(progress(&g), (CHAIN_LEN, CHAIN_LEN));
        // 全过时 hint 落到底（不 panic、不是空串）
        assert!(!hint(&g).trim().is_empty());
        // 每一行的 check 都独立为 true（不是靠运气短路）
        for s in all() {
            assert!(s.done(&g), "第 {} 步判定没通过: {}", s.id, s.title);
        }
    }

    #[test]
    fn progress_counts_done() {
        // 新档：0/8
        let mut g = fresh();
        assert_eq!(progress(&g), (0, CHAIN_LEN));
        // 半路：星星全给满 → T2/T5/T8 自己就过了（3 步），其余仍欠
        g.stars = [1; levels::LEVEL_COUNT];
        let (done, total) = progress(&g);
        assert_eq!(total, CHAIN_LEN);
        assert_eq!(done, 3, "只给星星时应恰好 3 步（T2/T5/T8）");
        // 脏值也不许 panic / 越界（锁存会被上面的用例影响，这里先清零再算）
        reset_session();
        g.stars = [9; levels::LEVEL_COUNT];
        assert_eq!(progress(&g).0, 3, "脏星级不该影响步数");
        assert_eq!(star(&g, 1), levels::STAR_MAX, "星级要夹到 STAR_MAX");
        assert_eq!(star(&g, 0), 0);
        assert_eq!(star(&g, levels::LEVEL_COUNT as u8 + 1), 0, "越界关卡 → 0");
        // 补齐剩下的 5 步
        let g2 = all_done_game();
        assert_eq!(progress(&g2).0, 8);
        // progress 单调性：完成更多步不许让计数变小
        assert!(progress(&g2).0 >= done);
    }

    #[test]
    fn siege_win_is_session_only_and_sticky() {
        reset_session();
        let mut g = Game::new(0x5EED_2026);
        assert_eq!(siege_wins(), 0);
        g.siege.phase = super::super::siege::SiegePhase::Won;
        assert!(check_siege(&g), "phase == Won 时 T7 立刻算过");
        // 离开守村（phase 打回 Off）后，锁存仍然记得赢过
        g.siege.phase = super::super::siege::SiegePhase::Off;
        assert!(check_siege(&g), "守村赢场必须锁存，不许随着 phase 清掉");
        // reset_session 之后归零（= 新开一局/重开进程）
        reset_session();
        assert_eq!(siege_wins(), 0);
        assert!(!check_siege(&g));
        // Lost 不算赢
        note_siege_win();
        g.siege.phase = super::super::siege::SiegePhase::Lost;
        assert!(siege_wins() > 0);
    }
}

// ─────────────────────────── 奖励 / 领取 单测 ───────────────────────────

#[cfg(test)]
mod quest_reward_tests {
    use super::*;

    fn fresh() -> Game {
        reset_session();
        Game::new(0x5EED_2026)
    }

    /// T1..=T7 全过、T8 还没过（第 8 关没星）
    fn up_to_t7_game() -> Game {
        let mut g = fresh();
        g.talk_line[0] = 1; // T1
        g.stars[0] = 1; // T2（第 1 关）
        g.shop[0] = 1; // T3
        g.skills.unlocked_mask |= 1 << 5; // T4
        g.stars[2] = 1; // T5（第 3 关）
        g.run_buffs[0] = true; // T6
        note_siege_win(); // T7
        g
    }

    /// T1..=T8 全过
    fn all_done_game() -> Game {
        let mut g = up_to_t7_game();
        g.stars = [1; levels::LEVEL_COUNT]; // T2/T5/T8 + 顺手补齐
        g
    }

    #[test]
    fn reward_table_has_eight_entries() {
        assert_eq!(all().len(), 8);
        let mut gold = 0u32;
        let mut shards = 0u32;
        for s in all() {
            let r = reward_of(s.id);
            assert!(
                r.gold > 0 || r.shards > 0,
                "第 {} 步的奖励是空的：{}",
                s.id,
                s.title
            );
            // 回血只有最后一步有（T8 = 把灯点上）
            assert_eq!(r.heal, s.id == 8, "只有 T8 该带回血，第 {} 步不符", s.id);
            gold += r.gold;
            shards += r.shards;
        }
        // 总量克制：8 步合计 1550 金 / 41 魂晶（一局刷图收益的 10~20 倍区间内）
        assert_eq!(gold, 1550, "主线金币总量漂了");
        assert_eq!(shards, 41, "主线魂晶总量漂了");
        // 越界/脏 id：空奖励，不 panic
        for bad in [0u8, 9, 200, 255] {
            let r = reward_of(bad);
            assert_eq!((r.gold, r.shards, r.heal), (0, 0, false), "脏 id {} 该是空奖励", bad);
        }
    }

    #[test]
    fn claimed_mark_is_idempotent() {
        let mut c = Claimed::new();
        assert_eq!(c.mask(), 0);
        for id in 1..=8u8 {
            assert!(!c.is_claimed(id), "全新 Claimed 里第 {} 步不该是已领", id);
        }
        // 首次 mark = true，之后永远 false
        assert!(c.mark(3));
        assert!(c.is_claimed(3));
        assert_eq!(c.mask(), 0b0000_0100);
        for _ in 0..5 {
            assert!(!c.mark(3), "重复 mark 必须返回 false");
        }
        assert_eq!(c.mask(), 0b0000_0100, "重复 mark 不许改位图");
        // 其它步不受影响
        assert!(!c.is_claimed(2) && !c.is_claimed(4));
        assert!(c.mark(8));
        assert_eq!(c.mask(), 0b1000_0100);
        // 脏 id：拒绝，且不污染位图
        for bad in [0u8, 9, 255] {
            assert!(!c.mark(bad), "脏 id {} 不许 mark", bad);
            assert!(!c.is_claimed(bad));
        }
        assert_eq!(c.mask(), 0b1000_0100);
    }

    #[test]
    fn pending_only_completed_unclaimed() {
        // 新档：一步都没过 → 没有待领
        let g = fresh();
        let mut c = Claimed::new();
        assert!(pending_claims(&g, &c).is_empty());
        // 只过 T1、过 T2 → 待领 [1,2]
        let mut g = fresh();
        g.talk_line[0] = 1;
        g.stars[0] = 1;
        assert_eq!(pending_claims(&g, &c), vec![1, 2], "待领应只含已完成的步");
        // 领掉第 1 步 → 只剩 [2]
        assert!(c.mark(1));
        assert_eq!(pending_claims(&g, &c), vec![2]);
        // 已经领过但判定又变假的步：不重复、也不倒退
        c.mark(2);
        assert!(pending_claims(&g, &c).is_empty());
        // 全完成 → 全部 8 步待领（顺序 = 链序）
        let g2 = all_done_game();
        assert_eq!(pending_claims(&g2, &Claimed::new()), vec![1, 2, 3, 4, 5, 6, 7, 8]);
        // 未完成的步（T8 没星）永远不在待领里
        let g3 = up_to_t7_game();
        assert!(!pending_claims(&g3, &Claimed::new()).contains(&8));
    }

    #[test]
    fn claim_adds_gold_once() {
        let mut g = fresh();
        g.talk_line[0] = 1; // 只过 T1（+80 金）
        let gold0 = g.player.gold;
        let shards0 = g.player.shards;
        assert_eq!(g.claim_quest_rewards(), 1, "T1 该发一次");
        // 默认村庄没有金币加成 → 到账 = 表上的数
        assert_eq!(g.player.gold, gold0 + reward_of(1).gold, "金币没到账");
        assert_eq!(g.player.shards, shards0, "T1 不该给魂晶");
        assert!(g.quest_claimed.is_claimed(1));
        // 幂等：再连调三次，一字节都不多发
        for _ in 0..3 {
            assert_eq!(g.claim_quest_rewards(), 0, "已领过的步不许重复发奖");
        }
        assert_eq!(g.player.gold, gold0 + reward_of(1).gold, "金币被重复发了吗");
        // 一次补完多步：金/魂晶各加一次（顺序按链序）
        let mut g2 = up_to_t7_game();
        let (g0, s0) = (g2.player.gold, g2.player.shards);
        let n = g2.claim_quest_rewards();
        assert_eq!(n, 7, "T1..=T7 应一次发 7 步");
        let (mut gold, mut shards) = (0u32, 0u32);
        for id in 1..=7u8 {
            gold += reward_of(id).gold;
            shards += reward_of(id).shards;
        }
        assert_eq!(g2.player.gold, g0 + gold, "多步金币合计不对");
        assert_eq!(g2.player.shards, s0 + shards, "多步魂晶合计不对");
        assert_eq!(g2.claim_quest_rewards(), 0);
    }

    #[test]
    fn claim_heals_only_on_t8() {
        // T1..=T7 全过（含 T7 = 300 金 + 8 魂晶）：**不回血**
        let mut g = up_to_t7_game();
        g.player.hp = 1.0;
        let hp_cap = g.player.hp_max_eff();
        assert!(hp_cap > 1.0);
        assert_eq!(g.claim_quest_rewards(), 7);
        assert_eq!(g.player.hp, 1.0, "T7 不该回血");
        assert!(!g.quest_claimed.is_claimed(8), "T8 还没完成，不许先领");
        // 补上第 8 关 → 只剩 T8 待领 → 满血
        g.stars[7] = 1;
        g.player.hp = 1.0;
        assert_eq!(g.claim_quest_rewards(), 1, "T8 该发一次");
        assert!(g.quest_claimed.is_claimed(8));
        assert_eq!(g.player.hp, g.player.hp_max_eff(), "T8 必须回满血");
        // 已经满血 + 已领过：再调不动任何东西
        let hp = g.player.hp;
        g.player.hp = 2.0;
        assert_eq!(g.claim_quest_rewards(), 0);
        assert_eq!(g.player.hp, 2.0, "已领过的步不许再回血");
        assert!(hp >= 2.0);
    }

    #[test]
    fn claim_logs_and_banners_once() {
        let mut g = fresh();
        g.talk_line[0] = 1; // T1：+80 金
        // 只数"任务完成"条目：领奖顺带的成就解锁/升级也会写日志，不能按总条数硬钉
        let marks0 = g.log.iter().filter(|(s, _)| s.starts_with("任务完成：")).count();
        assert_eq!(g.claim_quest_rewards(), 1);
        let marks1 = g.log.iter().filter(|(s, _)| s.starts_with("任务完成：")).count();
        assert_eq!(marks1, marks0 + 1, "领奖该恰好写 1 条任务完成日志");
        let last = g.log.last().map(|(s, _)| s.as_str()).unwrap_or("");
        assert!(last.contains("唤灯"), "日志该带步标题，实际: {last}");
        assert!(last.contains("+80金"), "日志该带金币，实际: {last}");
        let (title, sub, _) = g.banner.clone().expect("领奖该弹横幅");
        assert_eq!(title, "任务完成");
        assert!(sub.contains("唤灯") && sub.contains("+80金"), "横幅副标题: {sub}");
        // 再调：日志不加、横幅不变（幂等）
        let banner = g.banner.clone();
        let logs1 = g.log.len();
        for _ in 0..3 {
            assert_eq!(g.claim_quest_rewards(), 0);
        }
        assert_eq!(g.log.len(), logs1, "已领过的步不许再写日志");
        assert_eq!(g.banner, banner, "已领过的步不许再弹横幅");
        // 一次补多步：每步一条日志（全部 8 步 = 8 条）
        let mut g2 = all_done_game();
        let n0 = g2.log.iter().filter(|(s, _)| s.starts_with("任务完成：")).count();
        assert_eq!(g2.claim_quest_rewards(), 8);
        let n1 = g2.log.iter().filter(|(s, _)| s.starts_with("任务完成：")).count();
        assert_eq!(n1, n0 + 8, "8 步该写 8 条任务完成日志");
        // 探针行格式钉死（列义漂了，`XSJ_QUEST_PROBE` 的取证就白跑）
        let line = probe_line(&g2, &g2.quest_claimed);
        assert_eq!(
            line,
            format!(
                "[quest] cur=0 done=8/8 claimed={:#010b} gold={} shards={}",
                g2.quest_claimed.mask(),
                g2.player.gold,
                g2.player.shards
            )
        );
        assert!(line.starts_with("[quest] cur=0 done=8/8 claimed=0b11111111 "), "探针行: {line}");
    }
}

#[cfg(test)]
mod quest_target_tests {
    use super::*;

    /// 8 步都必须写明指引目标（`Anywhere` 只允许用在真的没地点的那一步 ——
    /// 现在一步都没有，所以这里断言"每步都有具体地点"）
    #[test]
    fn every_step_declares_a_concrete_target() {
        for st in all().iter() {
            assert!(
                !matches!(st.target, QuestTarget::Anywhere),
                "第 {} 步「{}」没写指引目标",
                st.id,
                st.title
            );
        }
        assert_eq!(all().len(), CHAIN_LEN);
    }

    /// 村口/关卡这两类必须解析到世界原点（关卡在村口面板里选）
    #[test]
    fn village_and_level_targets_resolve_to_origin() {
        let g = Game::new(0x5EED_2026);
        assert_eq!(target_pos(&g, QuestTarget::Village), Some((0.0, 0.0)));
        assert_eq!(target_pos(&g, QuestTarget::Level(8)), Some((0.0, 0.0)));
        assert_eq!(target_pos(&g, QuestTarget::Anywhere), None);
    }

    /// 找 NPC：解析结果必须**正好等于**那个 NPC 的坐标；名字不存在 → None
    #[test]
    fn npc_target_resolves_to_that_npc() {
        let g = Game::new(0x5EED_2026);
        if g.npcs.is_empty() {
            return; // 没有 NPC 的世界里这条无从验，不伪造
        }
        let first = &g.npcs[0];
        let name = first.name();
        let got = target_pos(&g, QuestTarget::Npc(name));
        assert!(got.is_some(), "存在的 NPC「{}」必须解析出坐标", name);
        let (x, z) = got.unwrap();
        // 允许同名多个：解析的是"最近的一个"，所以只要求它确实是某个同名 NPC 的坐标
        assert!(
            g.npcs
                .iter()
                .any(|n| n.name() == name && (n.pos.x - x).abs() < 1e-3 && (n.pos.z - z).abs() < 1e-3),
            "解析出的坐标不属于任何一个「{}」",
            name
        );
        assert_eq!(target_pos(&g, QuestTarget::Npc("不存在的人")), None);
    }
}
