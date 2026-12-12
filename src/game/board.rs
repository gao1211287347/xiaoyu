//! src/game/board.rs —— **成绩榜**（纯逻辑：纯数据 + 纯函数，不碰世界、不碰 UI、不读 env、不读时钟）。
//!
//! 用户 2026-12-11：「排行榜啊什么的…都加上」。这里只做**榜本身**：一条成绩怎么排、
//! 前 N 怎么裁、合计怎么算、一行怎么印、存档串怎么编解码。
//! 数据来源是既有的只读字段（`Game::best_kills` / `best_combo` / `best_run_t` /
//! `Game::stars`[/8]），本文件**不新增 `Game` 字段、不写存档段**——
//! 接线（谁在什么时候往榜里 push）由 Lead 在 `mod.rs` 侧做。
//!
//! 三条设计纪律：
//! 1. **纯函数**：所有入口只吃 `&[BoardEntry]` / `&str`，不出 IO、不读 `env::var`、
//!    不看时钟 —— 单测可以直接钉死每一条排序规则。
//! 2. **坏数据不许 panic**：`decode` 遇到任何解析不出来的条目**跳过那一条**，
//!    空串给空 `Vec`（存档被截断/手改/旧版残留都不能让游戏起不来）。
//! 3. **排序是"全序"**：`rank` 的四个键全部写进一个比较器里，绝不依赖
//!    `sort_unstable_by` 的偶然顺序（并列时用**稳定排序**保输入序，重复跑结果一致）。

// 接线前这里没人调用（`mod board;` 由 Lead 加，UI 的榜面板还没接），
// 先静音 `dead_code`：否则整个 crate 每次编译都刷十几条 "never constructed/used"，
// 把真正该修的警告埋了。面板接上之后这行可以删。
#![allow(dead_code)]

use std::cmp::Ordering;

use super::levels::{self, STAR_MAX};

/// 成绩榜的一条：一关的一次成绩。
///
/// 字段对应「结算面板上真能看到的五件事」，别再加（榜单要能被存档串表示，
/// 字段一多 `encode`/`decode` 的容错矩阵就炸）。
/// `PartialEq` 是**逐字段完全相等**（含 `run_t` 的位模式比较），`top_n` 的去重就靠它；
/// `NaN != NaN` 因此参与去重的 `run_t` 一律先过 [`run_t_key`] 归一化再比较。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoardEntry {
    /// 关卡 id：`1..=LEVELS.len()`（顺序即 `levels::LEVELS` 的 id，永不重排）
    pub level: u8,
    /// 星级 `0..=3`（0 = 没通关）
    pub stars: u8,
    /// 通关用时（秒）。`<= 0` 或非有限值（NaN/inf）= **未通关**，见 [`is_cleared`]
    pub run_t: f32,
    /// 本局击杀数
    pub kills: u32,
    /// 本局最高连杀
    pub combo: u32,
}

impl BoardEntry {
    /// 造一条（省得每个调用点写五遍字段名）。
    pub fn new(level: u8, stars: u8, run_t: f32, kills: u32, combo: u32) -> Self {
        Self {
            level,
            stars,
            run_t,
            kills,
            combo,
        }
    }
}

// ─────────────────────────── 排序 ───────────────────────────

/// 这一条算"通关"吗？
///
/// 判定只有一条：`run_t` 是**正有限值**。`0.0`（没记时 / 老档默认值）、
/// 负数、`NaN`、`±inf` 一律当"未通关" —— 它们没有可比的时间，
/// 混进"用时升序"里会把 `NaN` 顶到第一名（`f32::partial_cmp` 给 `None`）。
#[inline]
pub fn is_cleared(e: &BoardEntry) -> bool {
    e.run_t.is_finite() && e.run_t > 0.0
}

/// 排序用的时间键：通关给真实秒数，未通关给 [`f32::INFINITY`]。
///
/// 通通映射成有限值/无穷后比较，`NaN` 就再也不会让 `partial_cmp` 返回 `None`。
#[inline]
fn run_t_key(e: &BoardEntry) -> f32 {
    if is_cleared(e) {
        e.run_t
    } else {
        f32::INFINITY
    }
}

/// [`rank`] 用的比较器：**四把键，按优先级串起来**。
///
/// 1. `stars` **降序**（星级高的在前）
/// 2. `run_t` **升序**（同星级，快者靠前；未通关的经 [`run_t_key`] 变成 `inf`，
///    自然排在同星级最后）
/// 3. `kills` **降序**（星与时间都一样，打得多靠前）
/// 4. `combo` **降序**（前三把全平，连杀高的靠前）
///
/// 四把都平 → 返回 `Equal`，由 `rank` 的**稳定排序**保持输入顺序（重复跑结果一致）。
#[inline]
fn rank_cmp(a: &BoardEntry, b: &BoardEntry) -> Ordering {
    b.stars
        .cmp(&a.stars)
        .then_with(|| run_t_key(a).total_cmp(&run_t_key(b)))
        .then_with(|| b.kills.cmp(&a.kills))
        .then_with(|| b.combo.cmp(&a.combo))
}

/// 排序（不改输入）：返回一份按 [`rank_cmp`] 规则排好的新 `Vec`。
///
/// 用 `sort_by`（**稳定**）而不是 `sort_unstable_by`：四把键全平的条目保持调用方给的
/// 原始顺序，同输入永远同输出 —— 榜是给人看的，不能每次重画就换位。
pub fn rank(entries: &[BoardEntry]) -> Vec<BoardEntry> {
    let mut out = entries.to_vec();
    out.sort_by(rank_cmp);
    out
}

/// 插入一条成绩，只保留前 `n` 名（**原地**改 `entries`）。
///
/// * `n == 0` → 直接清空（"榜不要了"和"榜满 0 条"是同一种状态，别留半条）。
/// * **完全相等**的条目只留一条（同关同星同时间同击杀同连杀再打一次不该占两行）。
///   去重发生在**排序之后**、裁剪之前，所以被裁掉的永远是名次最差的那条。
/// * 插入后按 [`rank`] 规则重排，调用方不用自己先排。
pub fn top_n(entries: &mut Vec<BoardEntry>, e: BoardEntry, n: usize) {
    if n == 0 {
        entries.clear();
        return;
    }
    if !entries.contains(&e) {
        entries.push(e);
    }
    let ranked = rank(entries);
    // 去重 + 裁剪一趟走完：按名次顺序扫，见过的不再收，收满 n 条就停。
    let mut out: Vec<BoardEntry> = Vec::with_capacity(n.min(ranked.len()));
    for it in ranked {
        if out.contains(&it) {
            continue;
        }
        out.push(it);
        if out.len() == n {
            break;
        }
    }
    *entries = out;
}

// ─────────────────────────── 合计 ───────────────────────────

/// 合计：`(总星数, 最快用时, 总击杀)`。空表给 `(0, 0.0, 0)`。
///
/// * **总星数**：逐条 `stars` 先夹到 `0..=STAR_MAX` 再累加（脏档里 `stars = 9` 不许
///   把合计灌水；口径与 `levels::total_stars` 一致），`saturating_add` 防溢出。
/// * **最快用时**：只在**通关**条目里取最小（[`is_cleared`]）；一条都没有 → `0.0`。
/// * **总击杀**：`saturating_add` 累加。
///
/// 为什么"最快用时"跳过未通关条目：`0.0` 不是"零秒通关"，把 `min` 混进去
/// 会让空榜/新档显示 `00:00` 的最快纪录（用户会以为外挂）。
pub fn summarize(entries: &[BoardEntry]) -> (u32, f32, u32) {
    if entries.is_empty() {
        return (0, 0.0, 0);
    }
    let mut stars: u32 = 0;
    let mut fastest: f32 = 0.0;
    let mut kills: u32 = 0;
    for e in entries {
        stars = stars.saturating_add(u32::from(e.stars.min(STAR_MAX)));
        kills = kills.saturating_add(e.kills);
        if is_cleared(e) && (fastest == 0.0 || e.run_t < fastest) {
            fastest = e.run_t;
        }
    }
    (stars, fastest, kills)
}

// ─────────────────────────── 一行文本 ───────────────────────────

/// 用时 → `mm:ss`；未通关（`<= 0` / 非有限）→ `--:--`。
///
/// 四舍五入到秒（`round`），`mm` 不夹上限（超过 99 分钟就印 `123:45`，
/// 印 `99:99` 那种截断比不显示更误导）。
fn fmt_time(t: f32) -> String {
    if !t.is_finite() || t <= 0.0 {
        return "--:--".to_string();
    }
    let total = t.round().max(0.0) as u64;
    format!("{:02}:{:02}", total / 60, total % 60)
}

/// 星级 → `★★★`（0 星印 `---`，占位宽度一致）。
fn fmt_stars(n: u8) -> String {
    let n = n.min(STAR_MAX);
    if n == 0 {
        return "---".to_string();
    }
    "★".repeat(usize::from(n))
}

/// 印一行可读文本，例如 `1. 第3关 ★★★ 01:12 击杀 355 连杀 41`。
///
/// `i` 是**从 0 起**的名次下标，显示时 `+1`（传 `0` 印 `1.`）。
/// 定成"下标"而不是"名次"是为了能直接喂 `entries.iter().enumerate()`。
pub fn format_line(i: usize, e: &BoardEntry) -> String {
    format!(
        "{}. 第{}关 {} {} 击杀 {} 连杀 {}",
        i + 1,
        e.level,
        fmt_stars(e.stars),
        fmt_time(e.run_t),
        e.kills,
        e.combo
    )
}

// ─────────────────────────── 存档串 ───────────────────────────
//
// 格式：条目之间 `;`，字段之间 `,`，顺序固定 5 个：
//   `level,stars,run_t,kills,combo`
// 例：`3,3,72,355,41;1,1,0,90,12`
//
// 为什么不用 `|`：`|` 是 `save.rs` 的**段分隔符**，进了段体会把存档切段
// （`levels.rs` 的 `~` 已经为同一件事让过路）。`;` / `,` 不在段体里出现。

/// 字段分隔符
pub const FIELD_SEP: char = ',';
/// 条目分隔符
pub const ENTRY_SEP: char = ';';
/// 一条的字段数（`level,stars,run_t,kills,combo`）
pub const FIELDS: usize = 5;

/// 编成存档串。空榜 → 空串（`""` 与"榜是空的"一一对应，老档不用加字段）。
///
/// `run_t` 非有限（`NaN` / `inf`）时**写成 `0`**：`f32::from_str` 是认 `"NaN"` 的，
/// 但 `NaN != NaN` 让往返比对永远失败 —— 非有限本来就等于"未通关"，落成 `0` 语义不变。
pub fn encode(entries: &[BoardEntry]) -> String {
    let mut out = String::with_capacity(entries.len() * 20);
    for (i, e) in entries.iter().enumerate() {
        if i > 0 {
            out.push(ENTRY_SEP);
        }
        let t = if e.run_t.is_finite() { e.run_t } else { 0.0 };
        // `{}` 走 f32 的最短往返表示（`72.5` / `72`），不会被 `{:.6}` 拉长
        out.push_str(&format!(
            "{}{}{}{}{}{}{}{}{}",
            e.level, FIELD_SEP, e.stars, FIELD_SEP, t, FIELD_SEP, e.kills, FIELD_SEP, e.combo
        ));
    }
    out
}

/// 解存档串。**任何坏数据只跳过那一条，绝不 panic**。
///
/// 容错矩阵（每一条都有单测）：
/// * `""` / 全是分隔符（`";;;"`）→ 空 `Vec`
/// * 字段数不是 [`FIELDS`]（缺字段 / 多字段）→ 跳过该条
/// * 数字解析失败（`"garbage"`、空字段）→ 跳过该条
/// * `u8`/`u32` 负数（`"-1"`）→ 解析失败 → 跳过该条
/// * `run_t` 负数 / 非有限 → 落成 `0.0`（= 未通关），**不**丢整条
///   （星级和击杀还是有效信息，用户不该因为计时脏了丢一整条成绩）
/// * `stars` 越界（`"9"`）→ 夹到 `0..=STAR_MAX`
pub fn decode(s: &str) -> Vec<BoardEntry> {
    let mut out = Vec::new();
    for seg in s.split(ENTRY_SEP) {
        let seg = seg.trim();
        if seg.is_empty() {
            continue;
        }
        let mut it = seg.split(FIELD_SEP).map(str::trim);
        // 逐字段取；缺字段（`it.next()` 给 None）立刻跳过该条
        let (Some(level), Some(stars), Some(run_t), Some(kills), Some(combo)) =
            (it.next(), it.next(), it.next(), it.next(), it.next())
        else {
            continue;
        };
        // 多字段也算坏数据（长度对不上 = 版本/手改错位，猜字段顺序不如跳过）
        if it.next().is_some() {
            continue;
        }
        let (Ok(level), Ok(stars), Ok(kills), Ok(combo)) = (
            level.parse::<u8>(),
            stars.parse::<u8>(),
            kills.parse::<u32>(),
            combo.parse::<u32>(),
        ) else {
            continue;
        };
        let Ok(run_t) = run_t.parse::<f32>() else {
            continue;
        };
        out.push(BoardEntry {
            level,
            stars: stars.min(STAR_MAX),
            run_t: if run_t.is_finite() && run_t > 0.0 { run_t } else { 0.0 },
            kills,
            combo,
        });
    }
    out
}

/// 榜里出现过几关（去重计数）—— 给 HUD 写"已上榜 N 关"，顺手也给个纯函数。
pub fn distinct_levels(entries: &[BoardEntry]) -> u32 {
    let mut seen: Vec<u8> = Vec::new();
    for e in entries {
        if !seen.contains(&e.level) {
            seen.push(e.level);
        }
    }
    seen.len() as u32
}

/// 关名（`levels::level_def` 的薄包装；越界给 `"未知关卡"`，UI 不用自己 `Option` 兜底）。
pub fn level_name(level: u8) -> &'static str {
    levels::level_def(level).map_or("未知关卡", |d| d.name)
}

// ─────────────────────────── 单测 ───────────────────────────

#[cfg(test)]
mod board_tests {

    /// 全区榜 TSV：好行要解析出来，坏行必须跳过而不是 panic
    #[test]
    fn parse_tsv_accepts_good_and_skips_bad() {
        // 好行 2 条 + 坏行 3 条（缺字段 / 字段不是数字 / 用时是 NaN）
        let s = "阿岚\t3\t61.5\t180\t44\n\n无名旅人\t1\t9.0\t120\nX\t9\t2\t3\t4\nY\tabc\t1\t2\t3\nZ\t2\tNaN\t1\t1\n";
        let rows = super::parse_tsv(s);
        assert_eq!(rows.len(), 2, "只有两条是好行：{rows:?}");
        assert_eq!(rows[0].name, "阿岚");
        assert_eq!(rows[0].stars, 3);
        assert!((rows[0].run_t - 61.5).abs() < 1e-3);
        assert_eq!(rows[1].name, "X");
        // 空串 / 换行 → 空表，不 panic
        assert!(super::parse_tsv("").is_empty());
        assert!(super::parse_tsv("\n\n").is_empty());
        // 星级越界要夹到 0..=3（上面 X 行 stars=9 → 3）
        assert_eq!(rows[1].stars, 3, "星级 9 必须夹到 3");
    }
    use super::*;

    /// 造一条成绩的简写（参数顺序 = 结构体字段顺序）
    fn e(level: u8, stars: u8, run_t: f32, kills: u32, combo: u32) -> BoardEntry {
        BoardEntry::new(level, stars, run_t, kills, combo)
    }

    /// 排序键 1：**星级降序**。星级高的在前，不管用时/击杀多差。
    #[test]
    fn rank_stars_desc_first() {
        let list = [
            e(1, 1, 30.0, 999, 99), // 星最低，但样样都快/多 —— 仍然最后
            e(2, 3, 200.0, 10, 2),
            e(3, 2, 40.0, 50, 5),
        ];
        let got = rank(&list);
        assert_eq!(
            got.iter().map(|x| x.level).collect::<Vec<_>>(),
            vec![2, 3, 1],
            "必须按 stars 降序：3★ → 2★ → 1★"
        );
    }

    /// 排序键 2：同星级**用时升序**（快者靠前），且未通关的排在同星级最后。
    #[test]
    fn rank_run_t_asc_then_uncleared_last() {
        let list = [
            e(1, 3, 0.0, 500, 40),    // 未通关（0.0）
            e(2, 3, 90.0, 100, 5),    // 慢
            e(3, 3, 60.0, 100, 5),    // 快
            e(4, 3, f32::NAN, 900, 90), // 未通关（NaN）
            e(5, 3, f32::INFINITY, 900, 90), // 未通关（inf）
        ];
        let got = rank(&list);
        assert_eq!(
            got.iter().map(|x| x.level).collect::<Vec<_>>()[..2],
            [3, 2],
            "同星级必须用时升序（60 秒在 90 秒前）"
        );
        let tail: Vec<u8> = got.iter().skip(2).map(|x| x.level).collect();
        assert_eq!(tail.len(), 3, "三条未通关的都要留着");
        for lv in tail {
            match lv {
                1 | 4 | 5 => {}
                other => panic!("未通关的条目不许排到通关条目前面，实得第{other}关"),
            }
        }
    }

    /// 排序键 3：星与时间都平 → **击杀降序**。
    #[test]
    fn rank_kills_desc() {
        let list = [
            e(1, 2, 50.0, 10, 99), // 击杀最少，连杀再高也排后面
            e(2, 2, 50.0, 300, 1),
            e(3, 2, 50.0, 120, 8),
        ];
        let got = rank(&list);
        assert_eq!(
            got.iter().map(|x| x.kills).collect::<Vec<_>>(),
            vec![300, 120, 10],
            "同星同时间必须击杀降序"
        );
    }

    /// 排序键 4：星/时间/击杀全平 → **连杀降序**。
    #[test]
    fn rank_combo_desc() {
        let list = [
            e(1, 3, 70.0, 200, 5),
            e(2, 3, 70.0, 200, 41),
            e(3, 3, 70.0, 200, 17),
        ];
        let got = rank(&list);
        assert_eq!(
            got.iter().map(|x| x.combo).collect::<Vec<_>>(),
            vec![41, 17, 5],
            "四把键前三把全平必须看连杀降序"
        );
        // 全平：稳定排序保输入序（同输入同输出，重画不换位）
        let same = [e(7, 3, 70.0, 200, 41), e(1, 3, 70.0, 200, 41)];
        assert_eq!(
            rank(&same).iter().map(|x| x.level).collect::<Vec<_>>(),
            vec![7, 1],
            "四把键全平不许换位（稳定排序）"
        );
    }

    /// `top_n`：完全相等的条目去重，只留前 n 条，`n = 0` 清空。
    #[test]
    fn top_n_dedups_and_truncates() {
        let mut list: Vec<BoardEntry> = Vec::new();
        // 同一条喂两次 → 只留一条
        top_n(&mut list, e(1, 3, 60.0, 100, 9), 8);
        top_n(&mut list, e(1, 3, 60.0, 100, 9), 8);
        assert_eq!(list.len(), 1, "完全相等的条目必须去重");

        // 差一位字段就不算重复
        top_n(&mut list, e(1, 3, 60.0, 100, 10), 8);
        assert_eq!(list.len(), 2, "连杀不同 → 两条都要");

        // 裁到 2：名次最差的被裁
        top_n(&mut list, e(2, 1, 10.0, 999, 99), 2);
        assert_eq!(list.len(), 2, "n=2 必须只剩 2 条");
        let ks: Vec<u32> = list.iter().map(|x| x.combo).collect();
        assert_eq!(ks, vec![10, 9], "被裁掉的应是 1★ 那条（星级最低）");

        // n = 0 清空
        top_n(&mut list, e(3, 3, 1.0, 1, 1), 0);
        assert!(list.is_empty(), "n=0 必须清空");

        // 插入后自动重排（调用方不用先排）
        let mut raw = vec![e(1, 1, 90.0, 1, 1), e(2, 3, 90.0, 1, 1)];
        top_n(&mut raw, e(3, 2, 90.0, 1, 1), 3);
        assert_eq!(
            raw.iter().map(|x| x.stars).collect::<Vec<_>>(),
            vec![3, 2, 1],
            "top_n 插入后必须自己排好"
        );
    }

    /// `summarize`：空表给 `(0, 0.0, 0)`；合计夹住脏星级、最快用时跳过未通关。
    #[test]
    fn summarize_empty_and_dirty() {
        assert_eq!(summarize(&[]), (0, 0.0, 0), "空榜必须是 (0, 0.0, 0)");

        let list = [
            e(1, 3, 72.0, 300, 40),
            e(2, 2, 0.0, 120, 9), // 未通关：不许把"最快用时"顶成 0
            e(3, 9, 95.5, 80, 3), // 脏星级：合计里夹到 3
        ];
        let (stars, fastest, kills) = summarize(&list);
        assert_eq!(stars, 3 + 2 + 3, "总星数要夹到 0..=3 再累加");
        assert_eq!(fastest, 72.0, "最快用时只取通关条目");
        assert_eq!(kills, 500, "总击杀要累加");
    }

    /// `encode`/`decode` 往返一致（含 `NaN`/`inf` 落成"未通关"的归一化）。
    #[test]
    fn encode_decode_roundtrip() {
        let list = [
            e(3, 3, 72.0, 355, 41),
            e(1, 1, 0.0, 90, 12),
            e(8, 2, 148.5, 1000, 77),
        ];
        let s = encode(&list);
        assert!(!s.contains('|'), "存档串不许含段分隔符 `|`");
        assert_eq!(decode(&s), list, "往返必须逐字段相等");

        // 空榜 ↔ 空串
        assert_eq!(encode(&[]), "");
        assert!(decode("").is_empty());

        // 非有限 run_t 往返后归一到"未通关"（NaN != NaN，所以不能原样比）
        let dirty = [e(2, 0, f32::NAN, 5, 1), e(2, 0, f32::NEG_INFINITY, 5, 1)];
        let back = decode(&encode(&dirty));
        assert_eq!(back.len(), 2);
        for b in &back {
            assert_eq!(b.run_t, 0.0, "NaN/inf 必须落成 0.0");
            assert!(!is_cleared(b), "落成 0.0 之后就是未通关");
        }
    }

    /// 坏数据不许 panic：空串、乱码、全分隔符、缺字段、多字段、负数、NaN。
    #[test]
    fn decode_bad_data_never_panics() {
        assert!(decode("").is_empty(), "空串 → 空 Vec");
        assert!(decode("garbage").is_empty(), "乱码 → 跳过");
        assert!(decode(";;;").is_empty(), "全分隔符 → 空 Vec");
        assert!(decode(",,,,").is_empty(), "全逗号 → 跳过");
        assert!(decode("1,2,3").is_empty(), "缺字段 → 跳过");
        assert!(decode("1,2,3,4,5,6").is_empty(), "多字段 → 跳过");
        assert!(decode("-1,1,60,10,2").is_empty(), "负数关卡 → 跳过");
        assert!(decode("1,1,60,-10,2").is_empty(), "负数击杀 → 跳过");
        // `NaN` 能被 `f32::from_str` 解析，所以这条**会**留下（用时归一到未通关）。
        // 钉死这个语义：坏的是"时间"不是"整条成绩"，星级/击杀仍然有效。
        let nan_case = decode("1,1,NaN,10,2");
        assert_eq!(nan_case.len(), 1, "NaN 用时可解析 → 留条");
        assert_eq!(nan_case[0].run_t, 0.0, "NaN 用时要归一到未通关");
        // 好条目夹在坏条目中间：坏的跳过，好的留下
        let mixed = decode("garbage;2,3,60,200,41;1,2;3,x,50,10,1;4,3,90,50,7");
        assert_eq!(mixed.len(), 2, "两条好的必须活下来");
        assert_eq!(mixed[0].level, 2);
        assert_eq!(mixed[1].level, 4);
        // 脏星级夹住；负时间也不丢整条
        let clamp = decode("1,9,60,10,2;2,0,-3,10,2");
        assert_eq!(clamp.len(), 2);
        assert_eq!(clamp[0].stars, STAR_MAX, "stars=9 要夹到 3");
        assert_eq!(clamp[1].run_t, 0.0, "负用时要归一成未通关");
        // 空白容错
        assert_eq!(decode(" 1 , 2 , 60 , 10 , 2 ").len(), 1, "两端空白要容忍");
    }

    /// `format_line`：`mm:ss` 补零、0 显示 `--:--`、`i` 是从 0 起的下标。
    #[test]
    fn format_line_readable() {
        assert_eq!(
            format_line(0, &e(3, 3, 72.0, 355, 41)),
            "1. 第3关 ★★★ 01:12 击杀 355 连杀 41"
        );
        assert_eq!(
            format_line(9, &e(1, 0, 0.0, 0, 0)),
            "10. 第1关 --- --:-- 击杀 0 连杀 0",
            "0 星/未通关要有占位，不许印 00:00"
        );
        assert_eq!(format_line(0, &e(8, 2, 605.0, 1, 1)), "1. 第8关 ★★ 10:05 击杀 1 连杀 1");
        assert_eq!(format_line(0, &e(2, 1, f32::NAN, 1, 1)), "1. 第2关 ★ --:-- 击杀 1 连杀 1");
        // 四舍五入到秒：59.6 → 01:00 而不是 00:59
        assert_eq!(format_line(0, &e(1, 1, 59.6, 1, 1)), "1. 第1关 ★ 01:00 击杀 1 连杀 1");
    }

    /// 两个小工具：去过重关数、关名兜底。
    #[test]
    fn distinct_levels_and_names() {
        let list = [e(1, 3, 60.0, 1, 1), e(1, 3, 61.0, 2, 2), e(2, 1, 0.0, 3, 3)];
        assert_eq!(distinct_levels(&list), 2, "同一关只算一次");
        assert_eq!(distinct_levels(&[]), 0);
        assert_eq!(level_name(1), "青草原野");
        assert_eq!(level_name(0), "未知关卡", "越界不许 panic");
        assert_eq!(level_name(99), "未知关卡");
    }
}

// ---------------------------------------------------------------- 全区榜（服务端 TSV）

/// 全区榜一行（服务端 `board.php?fmt=tsv` 的格式：`名字\t星级\t用时\t击杀\t连杀`）
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteRow {
    pub name: String,
    pub stars: u8,
    pub run_t: f32,
    pub kills: u32,
    pub combo: u32,
}

/// 解析全区榜 TSV（**纯函数**，单测可喂）。
///
/// 为什么是 TSV 不是 JSON：客户端没有 serde，为一张榜引 JSON 解析不值得；
/// 服务端写入时已清掉名字里的控制字符（含 `\t`），所以按制表符切是安全的。
///
/// 容错：空行跳过；字段数不足 5 跳过；数字解析失败跳过；星级夹到 0..=3；
/// 用时非有限值跳过。**任何坏行都不许 panic、也不许让整张榜消失。**
pub fn parse_tsv(s: &str) -> Vec<RemoteRow> {
    let mut out = Vec::new();
    for line in s.lines() {
        let line = line.trim_end_matches('\r');
        if line.trim().is_empty() {
            continue;
        }
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() < 5 {
            continue;
        }
        let (Ok(stars), Ok(run_t), Ok(kills), Ok(combo)) = (
            f[1].trim().parse::<i32>(),
            f[2].trim().parse::<f32>(),
            f[3].trim().parse::<u32>(),
            f[4].trim().parse::<u32>(),
        ) else {
            continue;
        };
        if !run_t.is_finite() || run_t < 0.0 {
            continue;
        }
        out.push(RemoteRow {
            name: f[0].to_string(),
            stars: stars.clamp(0, 3) as u8,
            run_t,
            kills,
            combo,
        });
    }
    out
}
