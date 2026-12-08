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
    },
    QuestStep {
        id: 2,
        title: "第一步",
        desc: "打通青草原野，让村子看见你还站着。",
        check: check_level1,
    },
    QuestStep {
        id: 3,
        title: "第一块铁",
        desc: "攒够魂晶，在魂晶商店买一次强化。",
        check: check_shop,
    },
    QuestStep {
        id: 4,
        title: "新的一手",
        desc: "学会一个新技能 —— 只会四招的人走不到王座。",
        check: check_skill,
    },
    QuestStep {
        id: 5,
        title: "幽暗洞穴",
        desc: "打通第 3 关。第一个倒下的人在那里等你。",
        check: check_level3,
    },
    QuestStep {
        id: 6,
        title: "局内补给",
        desc: "在局内补给台买一次补给，把这一局撑长。",
        check: check_buff,
    },
    QuestStep {
        id: 7,
        title: "守住灯",
        desc: "打赢一次守村，别让怪潮摸到村口。",
        check: check_siege,
    },
    QuestStep {
        id: 8,
        title: "亡者王座",
        desc: "打通第 8 关，把灯重新点上。",
        check: check_level8,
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
        assert_eq!(star(&g, 9), 0);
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
