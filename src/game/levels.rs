//! 关卡表 + 星级 + 解锁链（**纯逻辑**：无渲染、无 `Game` 依赖、零分配、不读 env）。
//!
//! 设计依据 `docs/PLAN-亡灵杀手.md` 的「1. 关卡」：
//! * **8 关**，每关一个群系主题，`3 波杂兵 + 1 只关底`；
//! * **星级**（0..=3）挂在结算面板上：★ 通关 / ★★ 血量 ≥70% / ★★★ 用时 ≤ 目标；
//! * **解锁**：第 N 关需要「第 N-1 关 ≥1 星」，首关恒开；
//! * 一关目标时长 90~150 秒（关卡制要"能连着打"，不是 10 分钟一局）。
//!
//! 为什么这份表是**常量**而不是配置：星级/解锁会被存档（第 21 段 `"33021000"`）引用，
//! `id` 一旦重排，老档的星级就会挂到别的关上。**id 顺序永不重排**，只许在末尾加关。

/// 关卡总数（存档第 21 段的位数就是它）。
pub const LEVEL_COUNT: usize = 9;
/// 每关三波（存档/结算/UI 都按这个数走）。
pub const WAVES: usize = 3;
/// 单关最高星级。
pub const STAR_MAX: u8 = 3;
/// ★★ 的血量阈值（**受伤后**的 `hp/hp_max` 比值，≥ 这个值才算"没怎么挨打"）。
pub const STAR_HP_FRAC: f32 = 0.7;

/// 一关的定义。
///
/// 字段刻意只有"能被结算面板直接消费"的五项：其余（刷什么怪、哪个群系、
/// 关底叫什么）由 `world`/`run` 侧按 `id` 自己决定，本文件不重复表达。
#[derive(Clone, Copy, Debug)]
pub struct LevelDef {
    /// 关卡 id：1..=8，**顺序即存档段序，永不重排**
    pub id: u8,
    /// 关名（结算面板 / 关卡选择列表直接显示）
    pub name: &'static str,
    /// 三波**各自**的杀敌目标（递增；三波都清完才出关底）
    pub kills: [u16; WAVES],
    /// ★★★ 的目标用时（秒）。`run_t <= par_time` 才给第 3 星。
    pub par_time: f32,
    /// 关底血量倍率（1.0 = 现有 BOSS 原血量）
    pub boss_hp_mul: f32,
    /// **首通奖励魂晶**（只在第一次拿到 ≥1 星时发一次，重复打不再发）。
    ///
    /// 为什么要它：实测一小关期望收入只有 kills×14% + 1（L1 ≈ 39 颗），而商店满级
    /// 要 4050、技能解锁要 2100 —— 首轮 8 关全通才 ~600 → 等于逼玩家把 8 关刷 10 轮。
    /// 用户 2026-12-10 定：**加首通奖励 150~800，重复不变**（不靠改掉率）。
    pub first_clear_shards: u32,
}

/// 8 关表。
///
/// 三波杀敌数 = 基表 `[70, 90, 110]` × 1.15^(id-1) 取整（逐关 +15%），
/// `par_time` 90→148 秒（单调递增，始终落在 90~150 的区间里），
/// 关底血量倍率 1.0→4.2（后段靠倍率而不是靠堆怪数拉难度，割草手感不掉）。
pub const LEVELS: [LevelDef; LEVEL_COUNT] = [
    LevelDef {
        id: 1,
        name: "青草原野",
        kills: [47, 60, 73],
        par_time: 90.0,
        boss_hp_mul: 1.00,
        first_clear_shards: 150,
    },
    LevelDef {
        id: 2,
        name: "黄沙荒径",
        kills: [53, 69, 84],
        par_time: 96.0,
        boss_hp_mul: 1.25,
        first_clear_shards: 200,
    },
    LevelDef {
        id: 3,
        name: "幽暗洞穴",
        kills: [61, 79, 97],
        par_time: 102.0,
        boss_hp_mul: 1.55,
        first_clear_shards: 260,
    },
    LevelDef {
        id: 4,
        name: "塔基回廊",
        kills: [71, 91, 111],
        par_time: 110.0,
        boss_hp_mul: 1.90,
        first_clear_shards: 320,
    },
    LevelDef {
        id: 5,
        name: "枯骨墓园",
        kills: [81, 104, 128],
        par_time: 118.0,
        boss_hp_mul: 2.35,
        first_clear_shards: 400,
    },
    LevelDef {
        id: 6,
        name: "熔岩裂谷",
        kills: [93, 120, 147],
        par_time: 126.0,
        boss_hp_mul: 2.90,
        first_clear_shards: 500,
    },
    LevelDef {
        id: 7,
        name: "霜封高塔",
        kills: [107, 138, 169],
        par_time: 136.0,
        boss_hp_mul: 3.50,
        first_clear_shards: 640,
    },
    LevelDef {
        id: 8,
        name: "亡者王座",
        kills: [123, 159, 195],
        par_time: 148.0,
        boss_hp_mul: 4.20,
        first_clear_shards: 800,
    },
    // ---- 2026-12-19 追加第 9 关（**只在末尾加，id 不重排**）----
    // 通关数值按同一套公式外推：杀数 ×1.15、关底 ×1.19、par 148→166。
    // par 166 是按「可持续击杀率」积分反解的：到 166s 累计可刷 ~685 只 vs 要求 548 → 1.25 倍余量
    // （与 L8 同档；再扣掉精英/宝箱的血池抬升 ~15% 还剩 ~9%）。
    LevelDef {
        id: 9,
        name: "灯下深渊",
        kills: [141, 183, 224],
        par_time: 166.0,
        boss_hp_mul: 5.00,
        first_clear_shards: 800,
    },
];

/// **结局关**：第 8 关 `亡者王座` 通关播 `STORY_WIN`（灯重新点上）。
/// 第 9 关是"终章之后"的追加关（它的过关旁白走 `STORY_CLEARS[8]`）。
pub const ENDING_LEVEL: u8 = 8;

/// 按 id（1..=8）取定义；越界给 `None`（**不许 panic**：UI/存档都会喂脏值进来）。
pub fn level_def(id: u8) -> Option<&'static LevelDef> {
    if id == 0 || id as usize > LEVEL_COUNT {
        return None;
    }
    LEVELS.get(id as usize - 1)
}

/// 第 `id` 关的**首通奖励魂晶**（越界给 0）。发放点只有 `Game::record_level_result` 一处。
pub fn first_clear_shards(id: u8) -> u32 {
    level_def(id).map(|d| d.first_clear_shards).unwrap_or(0)
}

/// 一关的星级（0..=3）。
///
/// * `cleared == false` → **0 星**（没通关，血量/用时再好也不算）；
/// * 通关 → 至少 1 星；
/// * `hp_frac >= 0.7` → 第 2 星；
/// * `run_t <= def.par_time` → 第 3 星。
///
/// 两条加分**互相独立**（不是"先看血再看时间"的阶梯），所以理论上存在
/// "血满但超时" = 2 星、"残血但飞快" = 2 星 —— 面板上要能让玩家看出差在哪一条。
/// `NaN`/负数一律按"没达标"处理（比较自然为 false），不会给出 3 星。
pub fn stars_for(def: &LevelDef, cleared: bool, hp_frac: f32, run_t: f32) -> u8 {
    if !cleared {
        return 0;
    }
    let mut s: u8 = 1;
    if hp_frac >= STAR_HP_FRAC {
        s += 1;
    }
    if run_t <= def.par_time {
        s += 1;
    }
    s.min(STAR_MAX)
}

/// 最高可玩的关卡 id（1..=8）：**首关恒开**，第 N 关要求第 N-1 关 ≥1 星。
///
/// 这是"解锁链"的唯一实现，返回的是**当前能进的那一关**（刚通关 3 关 → 返回 4）。
/// 全 0 星 → 1；通关链传到最后 → 8（8 关之后没有第 9 关）。
pub fn unlocked_level(max_star_of: &[u8; LEVEL_COUNT]) -> u8 {
    let mut id: u8 = 1;
    while (id as usize) < LEVEL_COUNT && max_star_of[id as usize - 1] >= 1 {
        id += 1;
    }
    id
}

/// 8 关星级合计（技能/商店的"星数门槛"就是读它）。
pub fn total_stars(max_star_of: &[u8; LEVEL_COUNT]) -> u8 {
    max_star_of
        .iter()
        .map(|&s| s.min(STAR_MAX))
        .fold(0u8, |a, b| a.saturating_add(b))
}

/// 已通关（≥1 星）的关数。
pub fn cleared_count(max_star_of: &[u8; LEVEL_COUNT]) -> u8 {
    max_star_of.iter().filter(|&&s| s >= 1).count() as u8
}

// ------------------------------------------------ 第 21 段尾部子字段：当前关

/// 存档第 21 段里"当前关"**子字段**的分隔符：`"33021000~3"`。
///
/// **为什么不是 `|`**：`|` 是 `save.rs` 的**段分隔符**（`blob.split('|')`），把它塞进第 21 段
/// 会被切成两段 —— 22 段变 23 段，`SEG_SHOP` 直接读错（B 批在技能段已经踩过同一次坑，
/// 那时的解法是把 `|` 换成 `~`）。所以子字段沿用 `~`：段数不变、老档同形。
pub const LEVEL_SUB_SEP: char = '~';

/// 给第 21 段的**段体**追加当前关：`"33021000"` + `3` → `"33021000~3"`。
///
/// `level <= 1` 原样返回：**老档（没有这个子字段）读出来就是第 1 关**，
/// 而没有子字段 ⟺ 第 1 关 —— 两种表示只留一种，新档/老档字节数一致。
pub fn stars_seg_with_level(body: &str, level: u8) -> String {
    let lv = level.clamp(1, LEVEL_COUNT as u8);
    if lv <= 1 {
        return body.to_string();
    }
    let mut out = String::with_capacity(body.len() + 2);
    out.push_str(body);
    out.push(LEVEL_SUB_SEP);
    // 一位一关：`1..=8`，`b'0' + 值`
    out.push((b'0' + lv) as char);
    out
}

/// 从第 21 段的段体取当前关：无 `~L` 子字段 → **1**；脏值夹到 `1..=LEVEL_COUNT`。
///
/// 容错与星级解析同一套：`""` / `"-"` / `"~"` / `"33021000~x"` 一律退回 1（绝不 panic）。
pub fn level_from_stars_seg(body: &str) -> u8 {
    let Some((_, tail)) = body.split_once(LEVEL_SUB_SEP) else {
        return 1;
    };
    let mut n: u32 = 0;
    let mut got = false;
    for c in tail.chars() {
        match c.to_digit(10) {
            Some(d) => {
                n = n.saturating_mul(10).saturating_add(d);
                got = true;
            }
            // 数字后面还有脏字符（`"33021000~3x"`）就停：前缀已经解析出来了
            None => {
                if got {
                    break;
                }
            }
        }
    }
    if !got {
        return 1;
    }
    n.clamp(1, LEVEL_COUNT as u32) as u8
}

#[cfg(test)]
mod levels_tests {
    use super::*;

    /// 首通奖励：8 关都在用户给的 150~800 区间、单调不减、越界按 0
    #[test]
    fn first_clear_shards_in_band_and_monotone() {
        let mut prev = 0;
        for id in 1..=LEVEL_COUNT as u8 {
            let v = first_clear_shards(id);
            assert!((150..=800).contains(&v), "第 {id} 关首通奖励 {v} 越出 150~800");
            assert!(v >= prev, "第 {id} 关首通奖励 {v} 比上一关 {prev} 还少");
            prev = v;
        }
        assert_eq!(first_clear_shards(1), 150, "第 1 关应 150");
        assert_eq!(first_clear_shards(LEVEL_COUNT as u8), 800, "最后一关应 800");
        assert_eq!(first_clear_shards(0), 0);
        assert_eq!(first_clear_shards(LEVEL_COUNT as u8 + 1), 0);
    }

    #[test]
    fn eight_levels_are_well_formed() {
        assert_eq!(LEVELS.len(), LEVEL_COUNT, "关卡数必须等于 LEVEL_COUNT");
        for (i, d) in LEVELS.iter().enumerate() {
            let id = i as u8 + 1;
            assert_eq!(d.id, id, "第 {id} 关的 id 必须等于 {id}（顺序即存档段序）");
            assert!(!d.name.trim().is_empty(), "第 {id} 关要有名字");
            assert!(
                (90.0..=166.0).contains(&d.par_time),
                "第 {id} 关目标时长 {} 秒必须落在 90~166（第 9 关 166 是按可刷怪量积分反解的）",
                d.par_time
            );
            assert!(d.boss_hp_mul >= 1.0, "第 {id} 关关底倍率不许低于原 BOSS");
            // 三波递增（同一关内），且逐关严格涨（不然"第 N 关"没有意义）
            assert!(
                d.kills[0] < d.kills[1] && d.kills[1] < d.kills[2],
                "第 {id} 关三波杀敌数必须递增，实得 {:?}",
                d.kills
            );
            if i > 0 {
                let prev = LEVELS[i - 1];
                assert!(
                    d.kills[0] > prev.kills[0],
                    "第 {id} 关第一波 {} 必须严格多于第 {} 关的 {}",
                    d.kills[0],
                    prev.id,
                    prev.kills[0]
                );
                assert!(d.par_time > prev.par_time, "目标时长要随关卡放宽");
                assert!(d.boss_hp_mul > prev.boss_hp_mul, "关底要越打越硬");
            }
        }
        // 越界取定义：给 None，不许 panic
        assert!(level_def(0).is_none());
        assert!(level_def(LEVEL_COUNT as u8 + 1).is_none());
        assert_eq!(level_def(1).map(|d| d.name), Some("青草原野"));
    }

    #[test]
    fn stars_need_clear_first() {
        let d = LEVELS[0];
        assert_eq!(stars_for(&d, false, 1.0, 0.0), 0, "没通关 → 0 星（血满+极快也不行）");
        assert_eq!(stars_for(&d, true, 0.0, 9999.0), 1, "通关保底 1 星");
    }

    #[test]
    fn stars_hp_threshold_at_70pct() {
        let d = LEVELS[0];
        // 超时（不给第 3 星）单独看血量阈值这一条
        assert_eq!(stars_for(&d, true, 0.69, 9999.0), 1, "0.69 < 70% → 没第 2 星");
        assert_eq!(stars_for(&d, true, 0.70, 9999.0), 2, "恰好 70% → 第 2 星");
        assert_eq!(stars_for(&d, true, 1.00, 9999.0), 2, "满血也最多到这里（时间没达标）");
        // NaN / 负数不许白送
        assert_eq!(stars_for(&d, true, f32::NAN, 9999.0), 1, "NaN 血量不许算达标");
        assert_eq!(stars_for(&d, true, -1.0, 9999.0), 1, "负数血量不许算达标");
    }

    #[test]
    fn stars_par_time_boundary() {
        let d = LEVELS[0]; // par_time = 90.0
        assert_eq!(stars_for(&d, true, 0.5, 90.0), 2, "恰好等于目标时间 → 拿第 3 星");
        assert_eq!(stars_for(&d, true, 0.5, 90.01), 1, "超一点点 → 不给第 3 星");
        assert_eq!(stars_for(&d, true, 0.5, f32::NAN), 1, "NaN 用时不许算达标");
        // 时间与血量两条独立：血满 + 超时 = 2 星；残血 + 飞快 = 2 星
        assert_eq!(stars_for(&d, true, 1.0, 9999.0), 2);
        assert_eq!(stars_for(&d, true, 0.1, 1.0), 2);
    }

    #[test]
    fn stars_max_is_three() {
        let d = LEVELS[7];
        assert_eq!(stars_for(&d, true, 1.0, 0.0), 3, "最优解就是 3 星");
        // 脏输入也不许越过上限
        for hp in [1.0, 2.5, 99.0] {
            for t in [0.0, -5.0] {
                assert!(stars_for(&d, true, hp, t) <= STAR_MAX, "星级不许超过 3");
            }
        }
        // 8 关挨个走一遍：满血 + 刚好达标时间 → 全是 3 星
        for d in LEVELS.iter() {
            assert_eq!(stars_for(d, true, 1.0, d.par_time), 3, "第 {} 关 3 星", d.id);
        }
    }

    #[test]
    fn unlock_chain_requires_prev_star() {
        let mut s = [0u8; LEVEL_COUNT];
        assert_eq!(unlocked_level(&s), 1, "首关恒开");
        // 第 2 关开了也不够：第 1 关得有星
        s[0] = 1;
        assert_eq!(unlocked_level(&s), 2, "第 1 关 1 星 → 第 2 关开");
        s[1] = 1;
        assert_eq!(unlocked_level(&s), 3);
        // 断链：第 4 关有星但第 3 关没星 → 仍然只能到 3
        s[2] = 0;
        s[3] = 3;
        assert_eq!(unlocked_level(&s), 3, "断链不许跳关");
        // 全通 → 停在最后一关（没有更后面的关）
        let mut all = [3u8; LEVEL_COUNT];
        assert_eq!(unlocked_level(&all), LEVEL_COUNT as u8);
        all[LEVEL_COUNT - 1] = 0;
        assert_eq!(unlocked_level(&all), LEVEL_COUNT as u8, "最后一关打没打通都不越界");
        // 合计/通关数
        assert_eq!(total_stars(&[3, 3, 2, 1, 0, 0, 0, 0, 0]), 9);
        assert_eq!(cleared_count(&[3, 3, 2, 1, 0, 0, 0, 0, 0]), 4);
        // 脏值（>3）在合计里要夹住
        assert_eq!(total_stars(&[9, 0, 0, 0, 0, 0, 0, 0, 0]), 3);
    }
}
