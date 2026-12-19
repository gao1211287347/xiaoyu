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

/// 全部关卡开场旁白（9 关），下标 = `level - 1`（第 1 关在 `[0]`）。
pub const STORY_OPENINGS: [&str; 9] = [
    "灰还没落到这里。草还在动，说明还有活物。",
    "沙子下面是旧年的麦田。有人把水脉挖断了。",
    "第一个倒下的人在这里。他不肯闭眼。",
    "塔是上一任守灯人砌的。他砌到一半就忘了为什么要砌。",
    "墓碑上没有名字 —— 名字都被灰吃掉了。",
    "灯要重新点上，得先从这里舀一勺火。",
    "最冷的地方，往往离灯最近。",
    "坐上去的人，要么点亮它，要么变成它。",
    "灯亮了三年。灰又落回来了 —— 这一次，没有前任可问。",
];

/// 每关的**背景小传**（关卡面板里选中那关时显示，2 行以内）。
///
/// 与"开场旁白"分工不同：旁白是进门那一刻的一句话，小传是**站在村口读的说明**，
/// 讲这地方以前是什么样、为什么会变成现在这样。
pub const STORY_LEVEL_LORE: [&str; 9] = [
    "村东的草坡。灰还没到，草籽还能粘在裤脚上。野狗比怪多。",
    "旧年的麦田。水脉被人从上游挖断，沙子把渠填了 —— 谁挖的，没人说。",
    "第一个倒下的人在这儿。他不肯闭眼，所以这洞一直亮着一点点绿。",
    "上一任守灯人砌的塔基。砌到一半他忘了为什么要砌，就住下了。",
    "墓碑上没有名字。灰把字吃掉之前，村里人已经先忘了自己姓什么。",
    "裂谷的水是甜的。喝过的人都说好喝，然后就没有然后了。",
    "最冷的地方。门没锁 —— 因为里面的人出不来，外面的人不想进。",
    "王座不是石头，是一口井。井底有灯芯，也有过很多人。",
    "王座下面还有一层。上一任守灯人走到这里就回头了 —— 他怕的不是黑，是灯照不到的地方。",
];

/// 每关**过关**一句（第 8 关走 [`STORY_WIN`]，不打这一句）：进门一句、出门一句，
/// 玩家在两个关卡之间不会只看到一串数字。**下标 = level − 1**。
pub const STORY_CLEARS: [&str; 9] = [
    "草还在动。下一处灰更厚。",
    "麦田下面还有水声。它在往下流。",
    "他终于闭眼了。塔基就在前面。",
    "砌到一半的墙，比完整的更像人干的。",
    "名字没了，坑还在。往西的火光就是裂谷。",
    "舀到火了。手是烫的，灯还冷着。",
    "最冷的地方，门没有锁。",
    "灯亮了。",                      // [7] 第 8 关：这格实际被 STORY_WIN 顶掉（留作占位/对齐）
    "灯又亮了一次。这一次，烧的是你自己的三年。", // [8] 第 9 关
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

// ─────────────────────────── ②b 扩充台词表（8 句）───────────────────────────
//
// 为什么是**新表**而不是把上面 `npc_lines` 直接改成 8 条：
// `npc_lines` 的 4 句 × `rotate_line` 的 4 周期被老单测 `line_rotation_advances_and_wraps`
// 钉死了（它断言 0→1→2→3→0 这条序列）。把老表改成 8 条会让那条单测变红，
// 所以老函数**一个字节都不动**，扩写落在下面这张 8 句表上 ——
// **前 4 句与原表逐字相同**（下标 0..=3 完全对齐，轮换不会错位），后 4 句是新增剧情。

/// 每位 NPC 的台词条数（扩充后 = 8；老表 `LINES_PER_NPC` 仍是 4，语义是"基础 4 句"）
pub const NPC_LINES_EXT: usize = 12;

/// 12 句台词表：**前 4 句 = [`npc_lines`] 原样**，后 8 句是新增（同一人设往下讲）。
pub fn npc_lines_ext(kind: NpcKind) -> &'static [&'static str] {
    match kind {
        NpcKind::Smith => &[
            // ---- 原有 4 句（逐字保留，顺序不动）----
            "武器拿来。别问价，问就是魂晶。",
            "灰落进炉子里，火就发绿。绿火也能打。",
            "你这把刀……哪来的？算了，不问。",
            "打得再快也是死。可总得有人打。",
            // ---- 新增 4 句 ----
            "上一任守灯人的刀，我打过一把。后来他死了。",
            "钉子是给坟用的，刀是给活人用的。你拿着。",
            "炉子半夜自己响过。我没敢开门。",
            "要打就打快点。灰快到我脚边了。",
            "塔里那把锁，是我爹打的。打完结了三天没说话。",
            "有人拿骨灰来打刀。我没接 —— 那样的刀不认主人。",
            "炉灰每天扫一遍，第二天又满。像谁在那儿烧东西。",
            "你要真上到顶，回来告诉我上面冷不冷。",
        ],
        NpcKind::Merchant => &[
            "补满？行。金币放这儿。",
            "我不问你去哪座塔，你也别问我从哪来。",
            "上次有人这么着急，再没回来过。",
            "灰里能捡到东西。真的，我不骗人。",
            // ---- 新增 4 句 ----
            "我从第三座塔那边过来的。那边现在没人了。",
            "你身上有灯味。跟阿婆身上一样。",
            "魂晶涨价了。不是我贪 —— 是没人再挖了。",
            "要走就趁天亮。天黑以后路上的东西会数你的脚步。",
            "有人卖过我一枚铜牌，说能进王座。后来我把牌子熔了。",
            "路上遇见一个数脚步的人。他没有影子。",
            "我的货一半是从死人身上收的。别问哪一半。",
            "你去过裂谷没有？那儿的水是甜的。别喝。",
        ],
        NpcKind::Elder => &[
            "灯亮着，就别怕。灯要是暗了……你自己知道怎么办。",
            "你每死一次，灯就亮一分。这话我说了很多年了。",
            "去塔上看看。看完你就明白了。",
            "孩子，别记恨灯。它也在烧自己。",
            // ---- 新增 4 句 ----
            "灯芯只剩一寸。你数着步走，别数着夜走。",
            "王座不是椅子，是一口井。坐上去的人往下看。",
            "上一任守灯人也问过我同样的话。我说：去吧。",
            "回来的时候，把这盏灯的火带一寸给我看看。",
            "我年轻时候编过草鞋。编到第七双就不编了。",
            "村里还有人吗？我数过 —— 十一个。你是第十二个。",
            "灯灭那天我没在。所以我活下来了。",
            "别问灯为什么烧自己。问了它也不答。",
        ],
        NpcKind::Gravekeeper => &[
            "……",
            "第七排，第三个。那个人在等你。",
            "名字？我没有名字。墓碑上也没有。",
            "你来了，我就少挖一个坑。",
            // ---- 新增 4 句 ----
            "坑挖到第七排就够了。再往下是水。",
            "夜里有人替我填坑。我不问是谁。",
            "你走路的声音，我听过一次。很久以前。",
            "灯亮了，我就不用再挖了。",
            "第七排第三个人，昨天还坐着。今天躺下了。",
            "我数坑不数人。人太会动了。",
            "有人半夜来刨。我没拦。那也算他的活。",
            "你要是最后一个死，我就不用再挖了。",
        ],
    }
}

/// 扩充表的轮换（`cur` = 下次该说第几句）：到头回到 0，不随机。
pub fn rotate_line_ext(cur: u8, kind: NpcKind) -> u8 {
    let n = npc_lines_ext(kind).len().max(1);
    ((cur as usize + 1) % n) as u8
}

/// 8 句表里第 `i` 句（越界夹到末句，不 panic）—— 给"想直接取一句"的 UI 用。
pub fn npc_line_at(kind: NpcKind, i: usize) -> &'static str {
    let l = npc_lines_ext(kind);
    l[i.min(l.len().saturating_sub(1))]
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

// ─────────────────────── ②c 指引旁白 + 任务提示（"指引做得太少"的补丁）───────────────────────

/// 指引旁白（6 条，**一句话一条**，旁白腔：只说方向与下一步，不解释规则）。
///
/// 用法建议：开局/换关/长时间没进展时，按 `guide_line(seq)` 轮播一条。
/// 长度硬约束 ≤ 34 字（画面上一行放得下，见单测）。
pub const GUIDE_LINES: [&str; 6] = [
    "灯芯只剩一寸。往东走，第一座塔在草坡后面。",
    "打不过就退回来。村里有人肯跟你说话。",
    "魂晶别攒着。攒着的东西，最后都是别人的。",
    "死了不算结束 —— 你每死一次，灯就亮一分。",
    "守住一次村子，再往塔上去。身后空着，前面就不算赢。",
    "王座上只有一个人。坐上去之前，把该问的都问了。",
];

/// 第 `seq` 条指引旁白（取模轮播，越界不 panic）。
pub fn guide_line(seq: usize) -> &'static str {
    GUIDE_LINES[seq % GUIDE_LINES.len()]
}

/// 主线每一步的**玩家提示**（`step_id` 1..=8，与 `crate::game::quest` 的 `id` 对齐）。
///
/// 与 [`GUIDE_LINES`] 的分工：
/// * `GUIDE_LINES` = 氛围/方向（旁白腔，随时可播）；
/// * `quest_hint` = "这一步具体做什么"（任务卡展开、点了任务卡时显示）。
///
/// `0` 与越界值给"主线已完成"的那句 —— 永不返回空串（UI 直接贴，不判空）。
pub fn quest_hint(step_id: u8) -> &'static str {
    match step_id {
        1 => "去村口找阿婆说话。她守着灯芯，灯还剩多少只有她知道。",
        2 => "从传送门进第 1 关：青草原野。打通它，村子才会认你。",
        3 => "魂晶商店（魂晶 K）买一级强化，价格 60 起的任意一项都算。",
        4 => "技能面板（技能 C）里解锁第 5 个技能：要星要魂晶，条件写在行上。",
        5 => "第 3 关是幽暗洞穴。第一个倒下的人还在里面，他不肯闭眼。",
        6 => "进一局后打开局内补给（商店 · 补给页），买任意一项。",
        7 => "村口按「守村 G」，撑过全部波次 —— 村血不能掉到 0。",
        8 => "第 8 关是亡者王座。打穿它，把灯重新点上。",
        _ => "主线走完了。灯亮着 —— 剩下的路，你自己挑。",
    }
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
    ///
    /// 句数取 **8 句扩充表**（[`npc_lines_ext`]）的长度：前 4 句与老表逐字相同，
    /// 所以老存档/老 `talk_line`（0..=3）显示内容一个字不变；想用到后 4 句，
    /// 接线侧把 `talk_line` 用 [`rotate_line_ext`] 推就行。
    pub fn start(kind: NpcKind, line_i: usize) -> Self {
        let n = npc_lines_ext(kind).len();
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

    /// 整句原文（取 8 句扩充表；前 4 句 = 老表原样）
    pub fn full_text(&self) -> &'static str {
        let lines = npc_lines_ext(self.kind());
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
        assert_eq!(STORY_OPENINGS.len(), 9, "9 关（含终章之后的第 9 关）");
        for (i, s) in STORY_OPENINGS.iter().enumerate() {
            assert!(!s.trim().is_empty(), "第 {} 关旁白为空", i + 1);
            // 旁白是"画面上方一行"，太长会被裁掉 —— 30 字以内是硬约束
            assert!(s.chars().count() <= 30, "第 {} 关旁白过长: {}", i + 1, s);
        }
        assert!(!STORY_WIN.is_empty());
        assert!(!STORY_LOSE.is_empty());
        // 不重复：各关不能有同一句（否则查文案时看不出来）
        for i in 0..STORY_OPENINGS.len() {
            for j in (i + 1)..STORY_OPENINGS.len() {
                assert_ne!(STORY_OPENINGS[i], STORY_OPENINGS[j]);
            }
        }
    }

    #[test]
    fn npc_lines_are_eight_and_keep_first_four() {
        let all = [
            NpcKind::Smith,
            NpcKind::Merchant,
            NpcKind::Elder,
            NpcKind::Gravekeeper,
        ];
        for k in all {
            let ext = npc_lines_ext(k);
            assert_eq!(ext.len(), NPC_LINES_EXT, "{:?} 扩充后不是 12 句", k);
            assert_eq!(NPC_LINES_EXT, 12, "扩充表长度是硬约束（9~12 句是传闻段）");
            // 原有 4 句必须**逐字**留在前 4 位（否则轮换错位、老存档看到别的台词）
            for i in 0..LINES_PER_NPC {
                assert_eq!(
                    ext[i],
                    npc_lines(k)[i],
                    "{:?} 第 {} 句被改动了（原文必须原样保留）",
                    k,
                    i
                );
            }
            // 新增 4 句不许空、不许与老 4 句重复
            for i in LINES_PER_NPC..NPC_LINES_EXT {
                assert!(!ext[i].trim().is_empty(), "{:?} 新增第 {} 句是空的", k, i);
                for j in 0..ext.len() {
                    if j != i {
                        assert_ne!(ext[i], ext[j], "{:?} 第 {} 与 {} 句重复", k, i, j);
                    }
                }
            }
        }
        // 12 句轮换：0→1→…→11→0
        for k in all {
            let mut cur: u8 = 0;
            for want in [1u8, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 0] {
                cur = rotate_line_ext(cur, k);
                assert_eq!(cur, want, "{:?} 12 句轮换错位", k);
            }
            assert_eq!(rotate_line_ext(200, k), 201 % NPC_LINES_EXT as u8);
        }
        // `npc_line_at` 越界夹到末句，不 panic
        assert_eq!(npc_line_at(NpcKind::Elder, 0), npc_lines(NpcKind::Elder)[0]);
        assert_eq!(
            npc_line_at(NpcKind::Elder, 999),
            npc_lines_ext(NpcKind::Elder)[NPC_LINES_EXT - 1]
        );
        // 打字机走的是 8 句表：第 5..8 句也吐得完（前 4 句内容不变）
        for k in all {
            for i in 0..NPC_LINES_EXT {
                let mut t = Talk::start(k, i);
                for _ in 0..120 {
                    t.advance(0.05);
                }
                assert!(t.done, "{:?} 扩充第 {} 句没吐完", k, i);
                assert_eq!(t.full_text(), npc_lines_ext(k)[i]);
            }
            // 老 4 句的内容不许被扩充表顶掉
            for i in 0..LINES_PER_NPC {
                assert_eq!(Talk::start(k, i).full_text(), npc_lines(k)[i]);
            }
        }
    }

    #[test]
    fn quest_hint_is_non_empty_for_every_step() {
        // 8 步 + 0/越界（"主线完成"那句）全都要有字，UI 直接贴不必判空
        for id in 0..=9u8 {
            let h = quest_hint(id);
            assert!(!h.trim().is_empty(), "step {} 的 quest_hint 是空的", id);
            assert!(h.chars().count() <= 40, "step {} 的提示过长: {}", id, h);
        }
        assert_eq!(quest_hint(0), quest_hint(9), "0 与越界应给同一句收尾");
        assert_eq!(quest_hint(255), quest_hint(0), "脏 id 不许 panic");
        // 每一步的提示互不相同（否则看不出"该做下一步了"）
        for a in 1..=8u8 {
            for b in (a + 1)..=8u8 {
                assert_ne!(quest_hint(a), quest_hint(b), "step {} 与 {} 提示重复", a, b);
            }
        }
        // 指引旁白 6 条：非空、≤34 字、不重复、轮播取模
        assert_eq!(GUIDE_LINES.len(), 6);
        for (i, s) in GUIDE_LINES.iter().enumerate() {
            assert!(!s.trim().is_empty(), "第 {} 条指引空", i);
            assert!(s.chars().count() <= 34, "第 {} 条指引过长: {}", i, s);
        }
        for i in 0..GUIDE_LINES.len() {
            for j in (i + 1)..GUIDE_LINES.len() {
                assert_ne!(GUIDE_LINES[i], GUIDE_LINES[j], "指引 {} 与 {} 重复", i, j);
            }
        }
        assert_eq!(guide_line(0), GUIDE_LINES[0]);
        assert_eq!(guide_line(6), GUIDE_LINES[0]);
        assert_eq!(guide_line(13), GUIDE_LINES[1]);
        // 与 quest 的步数对齐：每一步都能查到自己的提示
        for s in crate::game::quest::all() {
            assert_eq!(s.hint(), quest_hint(s.id));
        }
        // 主线步数是 8（与台词表长度**无关** —— 之前这条断言把两个不相干的表绑在一起，
        // 台词扩到 12 句时它就假红了。改成各自钉自己的数）
        assert_eq!(crate::game::quest::all().len(), 8, "主线必须是 8 步");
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
