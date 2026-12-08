//! 剧情与 NPC 对话（**纯数据 + 纯逻辑**，不碰渲染、不碰存档）。
//!
//! 文案唯一来源：`docs/STORY-剧情与对话.md`。UI 里一个字都不许写死。
//!
//! 为什么这里另立一个 `NpcKind`（而不是直接给 `game::NpcKind` 加两个变体）：
//! `render2d.rs` 里对 `game::NpcKind` 做了**不带 `_` 兜底**的穷尽 match，而那份文件
//! 本批是禁改文件。直接在 `game::NpcKind` 上加 `Elder` / `Gravekeeper` 会把它打成
//! E0004（编译不过），所以 NPC 名册（4 位）独立成表，`game` 侧的两个实体走
//! [`From`] 映射过来。等 `render2d.rs` 解禁、村里真的站了 4 个人，再把这两张表合并。
//!
//! 音高映射（照文档）：voice 0=180Hz · 1=150Hz · 2=320Hz · 3=260Hz 之差，
//! 音效 id 统一 `20 + voice`（`web/index.html` 的 `__xsjSfx` 里 case 20..=23）。

// ─────────────────────────── ① 旁白（本批只定义，不接 UI）───────────────────────────

/// 8 关开场旁白，下标 = `level - 1`（第 1 关在 `[0]`）。
pub const STORY_OPENINGS: [&str; 8] = [
    "灰还没落到这里。草还在动，说明还有活物。",
    "沙子下面是旧年的麦田。有人把水脉挖断了。",
    "第一个倒下的人在这里。他不肯闭眼。",
    "塔是上一任守灯人砌的。他砌到一半就忘了为什么要砌。",
    "墓碑上没有名字 —— 名字都被灰吃掉了。",
    "灯要重新点上，得先从这里舀一勺火。",
    "最冷的地方，往往离灯最近。",
    "坐上去的人，要么点亮它，要么变成它。",
];

/// 通关结局（第 8 关 `Won` 打一次，之后不再重复）。多行用 `\n` 分段。
pub const STORY_WIN: &str = "灯亮了。灰往回缩。\n\
你想起自己是谁 —— 上一任守灯人。\n\
你死过一次，所以你能点它。这一次，灯芯还剩三年。";

/// 死亡结局（局内不计入剧情，只是提示）。
pub const STORY_LOSE: &str = "灯又暗了一寸。";

// ─────────────────────────── ② NPC 名册（4 位）───────────────────────────

/// 对话表里的 NPC 身份（4 位，顺序即 `talk_line` 的下标）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NpcKind {
    /// 铁匠 · 老闫（低，voice=0）
    Smith = 0,
    /// 守墓人 · 无名（最低，voice=1）
    Gravekeeper = 1,
    /// 行商 · 阿岚（中高，voice=2）
    Merchant = 2,
    /// 村长 · 阿婆（中，voice=3）
    Elder = 3,
}

/// 名册长度（`Game::talk_line` 的长度就是这个数）。
pub const NPC_COUNT: usize = 4;

/// 每位 NPC 的对话条数（轮换推进，取模用）。
pub const LINES_PER_NPC: usize = 4;

impl NpcKind {
    /// 名册下标 0..=3（`Game::talk_line` 的索引 / `Talk::kind_npc` 的取值）。
    pub fn index(self) -> u8 {
        self as u8
    }

    /// 下标的反向映射（越界一律回落到铁匠，绝不 panic）。
    pub fn from_index(i: u8) -> Self {
        match i {
            0 => NpcKind::Smith,
            1 => NpcKind::Gravekeeper,
            2 => NpcKind::Merchant,
            3 => NpcKind::Elder,
            _ => NpcKind::Smith,
        }
    }
}

impl From<super::npc::NpcKind> for NpcKind {
    fn from(k: super::npc::NpcKind) -> Self {
        match k {
            super::npc::NpcKind::Smith => NpcKind::Smith,
            super::npc::NpcKind::Merchant => NpcKind::Merchant,
        }
    }
}

/// 4 句对话（**按顺序轮换**，不随机 —— 可复现、好测试）。
pub fn npc_lines(kind: NpcKind) -> &'static [&'static str] {
    match kind {
        NpcKind::Smith => &[
            "武器拿来。别问价，问就是魂晶。",
            "灰落进炉子里，火就发绿。绿火也能打。",
            "你这把刀……哪来的？算了，不问。",
            "打得再快也是死。可总得有人打。",
        ],
        NpcKind::Merchant => &[
            "补满？行。金币放这儿。",
            "我不问你去哪座塔，你也别问我从哪来。",
            "上次有人这么着急，再没回来过。",
            "灰里能捡到东西。真的，我不骗人。",
        ],
        NpcKind::Elder => &[
            "灯亮着，就别怕。灯要是暗了……你自己知道怎么办。",
            "你每死一次，灯就亮一分。这话我说了很多年了。",
            "去塔上看看。看完你就明白了。",
            "孩子，别记恨灯。它也在烧自己。",
        ],
        NpcKind::Gravekeeper => &[
            "……",
            "第七排，第三个。那个人在等你。",
            "名字？我没有名字。墓碑上也没有。",
            "你来了，我就少挖一个坑。",
        ],
    }
}

/// 音高档 0..=3（铁匠 0=180Hz · 守墓人 1=150Hz · 行商 2=320Hz · 村长 3=260Hz）。
pub fn npc_voice(kind: NpcKind) -> u8 {
    match kind {
        NpcKind::Smith => 0,
        NpcKind::Gravekeeper => 1,
        NpcKind::Merchant => 2,
        NpcKind::Elder => 3,
    }
}

/// 名字（UI 的 `【名字】` 里用的就是这四个：老闫 / 阿岚 / 阿婆 / 无名）。
pub fn npc_name(kind: NpcKind) -> &'static str {
    match kind {
        NpcKind::Smith => "老闫",
        NpcKind::Merchant => "阿岚",
        NpcKind::Elder => "阿婆",
        NpcKind::Gravekeeper => "无名",
    }
}

/// 说话音的 sfx id（`web/index.html` 里 `case 20..=23`）。
pub fn npc_sfx(kind: NpcKind) -> u32 {
    20 + npc_voice(kind) as u32
}

/// 轮换推进：`cur` 是"下次该说的第几句"，返回再下一位（到头回到 0）。
///
/// 交互一次 +1 取模，**不随机**：同一个存档、同一串操作永远得到同一句。
pub fn rotate_line(cur: u8, kind: NpcKind) -> u8 {
    let n = npc_lines(kind).len().max(1);
    ((cur as usize + 1) % n) as u8
}

// ─────────────────────────── ③ 打字机（纯逻辑，可单测）───────────────────────────

/// 默认吐字速度（字/秒）。
pub const DEFAULT_CPS: f32 = 24.0;

/// 一句正在进行中的对话。
///
/// 状态全在这里，**渲染层只读**：`Ui::update_and_draw` 拿 `&Game`，改不了它；
/// 推进由 `npc::update(dt)` 做，所以 UI 绘制帧率不影响吐字速度。
#[derive(Clone, Debug)]
pub struct Talk {
    /// 说话人（`NpcKind::index()` 的 0..=3）；存 u8 是为了 `Game` 侧零依赖。
    pub kind_npc: u8,
    /// 当前第几句（0..=3）
    pub line_i: usize,
    /// 已露出的**字符数**（不是字节数！中文一个 3 字节）
    pub shown: usize,
    /// 每秒露出几个字
    pub cps: f32,
    /// 打字机累计时间
    pub t: f32,
    /// 是否已全部露出
    pub done: bool,
}

impl Talk {
    /// 开始某一句（`line_i` 越界按句数取模，不 panic）。
    pub fn start(kind: NpcKind, line_i: usize) -> Self {
        let n = npc_lines(kind).len();
        let line_i = if n == 0 { 0 } else { line_i % n };
        Self {
            kind_npc: kind.index(),
            line_i,
            shown: 0,
            cps: DEFAULT_CPS,
            t: 0.0,
            done: false,
        }
    }

    /// 说话人身份
    pub fn kind(&self) -> NpcKind {
        NpcKind::from_index(self.kind_npc)
    }

    /// 名字（`【老闫】`）
    pub fn name(&self) -> &'static str {
        npc_name(self.kind())
    }

    /// 音高档 0..=3
    pub fn voice(&self) -> u8 {
        npc_voice(self.kind())
    }

    /// 说话音的 sfx id（20 + voice）
    pub fn sfx_id(&self) -> u32 {
        20 + self.voice() as u32
    }

    /// 这一帧的总字数（`char` 数，不是 `len()`）
    fn total_chars(&self) -> usize {
        self.full_text().chars().count()
    }

    /// 整句原文
    pub fn full_text(&self) -> &'static str {
        let lines = npc_lines(self.kind());
        if lines.is_empty() {
            return "";
        }
        lines[self.line_i.min(lines.len() - 1)]
    }

    /// 把时间往前推 `dt`，返回**本帧新露出几个字**（调用方据此发声音）。
    ///
    /// 返回值可能是 0（一帧不到一个字）—— 发声方自己按"每 2 个字一声"去抖。
    pub fn advance(&mut self, dt: f32) -> usize {
        if self.done {
            return 0;
        }
        let total = self.total_chars();
        if dt.is_finite() && dt > 0.0 {
            self.t += dt;
        }
        let cps = if self.cps.is_finite() && self.cps > 0.0 {
            self.cps
        } else {
            DEFAULT_CPS
        };
        // 第 1 个字在 1/cps 秒后出现（不会"点下去一个字都没有"）
        let want = ((self.t * cps).floor() as usize).min(total);
        if want <= self.shown {
            if self.shown >= total {
                self.done = true;
            }
            return 0;
        }
        let n = want - self.shown;
        self.shown = want;
        if self.shown >= total {
            self.done = true;
        }
        n
    }

    /// 立刻全显（跳过打字；`Esc` / 再按一次交互键都走这里）。
    pub fn skip(&mut self) {
        self.shown = self.total_chars();
        self.done = true;
        // 把时间也补齐，防止 `skip` 之后又 `advance` 出现负数语义
        let cps = if self.cps > 0.0 { self.cps } else { DEFAULT_CPS };
        self.t = self.shown as f32 / cps;
    }

    /// 按 `shown` 截断的可见文本。
    pub fn visible_text(&self) -> &str {
        truncate_chars(self.full_text(), self.shown)
    }
}

/// 取 `s` 的前 `n` **个字符**。
///
/// **必须按 char 边界切**：中文一个 3 字节、emoji 4 字节，按字节 `&s[..n]`
/// 落在多字节中间会直接 panic（wasm 上就是整局崩掉）。`n` 超过长度时返回整串。
pub fn truncate_chars(s: &str, n: usize) -> &str {
    match s.char_indices().nth(n) {
        Some((byte, _)) => &s[..byte],
        None => s,
    }
}

// ─────────────────────────── ④ 单测 ───────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn story_openings_are_eight() {
        assert_eq!(STORY_OPENINGS.len(), 8);
        for (i, s) in STORY_OPENINGS.iter().enumerate() {
            assert!(!s.trim().is_empty(), "第 {} 关旁白为空", i + 1);
            // 旁白是"画面上方一行"，太长会被裁掉 —— 30 字以内是硬约束
            assert!(s.chars().count() <= 30, "第 {} 关旁白过长: {}", i + 1, s);
        }
        assert!(!STORY_WIN.is_empty());
        assert!(!STORY_LOSE.is_empty());
        // 不重复：8 关不能有同一句（否则查文案时看不出来）
        for i in 0..STORY_OPENINGS.len() {
            for j in (i + 1)..STORY_OPENINGS.len() {
                assert_ne!(STORY_OPENINGS[i], STORY_OPENINGS[j]);
            }
        }
    }

    #[test]
    fn npc_lines_are_four_each() {
        let all = [
            NpcKind::Smith,
            NpcKind::Merchant,
            NpcKind::Elder,
            NpcKind::Gravekeeper,
        ];
        assert_eq!(all.len(), NPC_COUNT);
        for k in all {
            let l = npc_lines(k);
            assert_eq!(l.len(), LINES_PER_NPC, "{:?} 的对话不是 4 句", k);
            for s in l {
                assert!(!s.trim().is_empty(), "{:?} 有空句", k);
            }
        }
    }

    #[test]
    fn voice_and_name_map() {
        assert_eq!(npc_name(NpcKind::Smith), "老闫");
        assert_eq!(npc_name(NpcKind::Merchant), "阿岚");
        assert_eq!(npc_name(NpcKind::Elder), "阿婆");
        assert_eq!(npc_name(NpcKind::Gravekeeper), "无名");
        // 文档的音高表：铁匠低 0 / 守墓人最低 1 / 行商中高 2 / 村长中 3
        assert_eq!(npc_voice(NpcKind::Smith), 0);
        assert_eq!(npc_voice(NpcKind::Gravekeeper), 1);
        assert_eq!(npc_voice(NpcKind::Merchant), 2);
        assert_eq!(npc_voice(NpcKind::Elder), 3);
        // 4 个 voice 互不相同且都在 case 20..=23 的范围里
        let mut vs: Vec<u8> = [NpcKind::Smith, NpcKind::Merchant, NpcKind::Elder, NpcKind::Gravekeeper]
            .iter()
            .map(|k| npc_voice(*k))
            .collect();
        vs.sort_unstable();
        assert_eq!(vs, vec![0, 1, 2, 3]);
        for k in [NpcKind::Smith, NpcKind::Merchant, NpcKind::Elder, NpcKind::Gravekeeper] {
            let id = npc_sfx(k);
            assert!((20..=23).contains(&id), "sfx id 越界: {}", id);
        }
        // 下标双向一致
        for i in 0..NPC_COUNT as u8 {
            assert_eq!(NpcKind::from_index(i).index(), i);
        }
    }

    #[test]
    fn talk_advances_by_cps() {
        let mut t = Talk::start(NpcKind::Smith, 0);
        assert_eq!(t.shown, 0);
        assert!(!t.done);
        // 24 字/秒 → 0.125s 露出 3 个字
        let n = t.advance(0.125);
        assert_eq!(n, 3, "0.125s @24cps 应露 3 字");
        assert_eq!(t.shown, 3);
        // 不足一个字的帧返回 0（这是"防空放"的依据）
        assert_eq!(t.advance(0.01), 0);
        assert_eq!(t.shown, 3);
        // 返回值累计 == shown（调用方靠它决定这一帧发不发声）
        let mut sum = 3;
        for _ in 0..5 {
            sum += t.advance(0.0417);
        }
        assert_eq!(sum, t.shown);
        // 负 dt / NaN 不许回退、不许 panic
        let before = t.shown;
        assert_eq!(t.advance(-1.0), 0);
        assert_eq!(t.advance(f32::NAN), 0);
        assert_eq!(t.shown, before);
    }

    #[test]
    fn talk_skip_shows_all() {
        let mut t = Talk::start(NpcKind::Elder, 0);
        t.advance(0.05);
        assert!(!t.done);
        t.skip();
        assert!(t.done);
        assert_eq!(t.shown, t.full_text().chars().count());
        assert_eq!(t.visible_text(), t.full_text());
        // done 之后再 advance 不再吐字（也不重复发声）
        assert_eq!(t.advance(1.0), 0);
        // 已 done 的再 skip 也不变
        t.skip();
        assert_eq!(t.visible_text(), t.full_text());
    }

    #[test]
    fn visible_text_is_char_safe() {
        // 中文 / 省略号 / emoji / 混合，逐个 char 边界切一遍，不许 panic
        let samples = [
            "武器拿来。别问价，问就是魂晶。",
            "灯亮着，就别怕。灯要是暗了……你自己知道怎么办。",
            "灰里能捡到东西🔥真的💀我不骗人。",
            "……",
        ];
        for s in samples {
            let total = s.chars().count();
            // 逐个截断长度核对（不依赖 cps，把所有 char 边界都踩一遍）
            for n in 0..=total + 3 {
                let v = truncate_chars(s, n);
                assert_eq!(v.chars().count(), n.min(total), "n={} 截断长度不对", n);
                assert!(s.starts_with(v), "n={} 不是前缀", n);
                assert!(v.is_char_boundary(v.len()));
                assert_eq!(v.len(), v.chars().map(|c| c.len_utf8()).sum::<usize>());
            }
            // 再验一遍"真的逐字吐"：每次 advance 之后都必须落在合法边界上
            let mut t2 = Talk::start(NpcKind::Smith, 0);
            let mut last = 0;
            for _ in 0..200 {
                t2.advance(0.02);
                let v = t2.visible_text();
                assert!(v.chars().count() >= last);
                last = v.chars().count();
                assert!(t2.full_text().starts_with(v));
                if t2.done {
                    break;
                }
            }
            assert!(t2.done);
            assert_eq!(t2.visible_text(), t2.full_text());
        }
    }

    #[test]
    fn talk_done_after_full() {
        let mut t = Talk::start(NpcKind::Gravekeeper, 0);
        assert!(!t.done, "刚开场不该是 done");
        // 一秒多一定够吐完最短那句
        let mut guard = 0;
        while !t.done && guard < 100 {
            t.advance(0.05);
            guard += 1;
        }
        assert!(t.done, "5s 内没吐完 4 个字: {:?}", t);
        assert_eq!(t.shown, t.total_chars());
        assert_eq!(t.visible_text().chars().count(), t.total_chars());
        // done 之后再推进不变
        let s = t.shown;
        t.advance(10.0);
        assert_eq!(t.shown, s);
        assert!(t.done);
        // 每一位 NPC 的最长一句都能在 5s 内吐完（24cps × 5s = 120 字，远够）
        for k in [NpcKind::Smith, NpcKind::Merchant, NpcKind::Elder, NpcKind::Gravekeeper] {
            for i in 0..LINES_PER_NPC {
                let mut t = Talk::start(k, i);
                for _ in 0..100 {
                    t.advance(0.05);
                }
                assert!(t.done, "{:?} 第 {} 句没吐完", k, i);
            }
        }
    }

    #[test]
    fn line_rotation_advances_and_wraps() {
        for k in [NpcKind::Smith, NpcKind::Merchant, NpcKind::Elder, NpcKind::Gravekeeper] {
            let mut cur: u8 = 0;
            // 0→1→2→3→0：四步一圈
            for want in [1u8, 2, 3, 0, 1, 2, 3, 0] {
                cur = rotate_line(cur, k);
                assert_eq!(cur, want, "{:?} 轮换错位", k);
            }
            // 越界输入也不许 panic（老存档里可能读到脏值）
            assert_eq!(rotate_line(200, k), 1);
        }
        // start 的 line_i 越界要**取模收敛**（不 panic），且 4 句都取得到
        let t = Talk::start(NpcKind::Merchant, 99);
        assert_eq!(t.line_i, 99 % LINES_PER_NPC);
        assert!(t.line_i < LINES_PER_NPC);
        for i in 0..LINES_PER_NPC {
            let t = Talk::start(NpcKind::Merchant, i);
            assert_eq!(t.full_text(), npc_lines(NpcKind::Merchant)[i]);
            assert_eq!(t.name(), "阿岚");
            assert_eq!(t.kind(), NpcKind::Merchant);
            assert_eq!(t.sfx_id(), 22);
        }
    }
}
