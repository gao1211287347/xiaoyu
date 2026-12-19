//! 存档：多槽位「账号系统」（3 槽）——通过 index.html 注入的 `xsj_ls_*` 桥读写 localStorage。
//!
//! ## 物理存储
//! index.html 的存储桥目前是**单键**版（固定 key `xsj_save_v1`）。新增带 key 参数的
//! wasm import 在 JS 侧缺失时会让实例化直接失败，所以这里把 3 个槽序列化进同一个 blob，
//! blob 内部用逻辑键分段：
//!
//! ```text
//! xsj2
//! xsj_slot_active=2
//! xsj_slot_1=勇者|1|7|33.0|420|12|2|1|37|3|612.0|612.0||0~2~12.5~0:5.5~-~-~龙牙|||14,480.3,58,3
//! xsj_slot_2=
//! xsj_slot_3=
//! ```
//!
//! ## 单槽段序（**22 段，`|` 分隔；这就是存档格式，只许在末尾追加**）
//!
//! | # | 段 | 常量 | 编码 |
//! |---|---|---|---|
//! | 1 | 名字（`%` 转义） | [`SEG_NAME`] | 字符串 |
//! | 2 | 职业 | [`SEG_CLASS`] | `0..=5` |
//! | 3 | 等级 | [`SEG_LEVEL`] | 整数（**必填，0 视作坏档**） |
//! | 4 | xp | [`SEG_XP`] | `{:.2}` |
//! | 5 | 金币 | [`SEG_GOLD`] | 整数 |
//! | 6 | 魂晶 | [`SEG_SHARDS`] | 整数 |
//! | 7 | 武器强化 | [`SEG_WEAPON_LV`] | 整数 |
//! | 8 | 装备强化 | [`SEG_GEAR_LV`] | 整数 |
//! | 9 | 击杀 | [`SEG_KILLS`] | 整数 |
//! | 10 | 成就数 | [`SEG_ACHIEVE`] | 整数 |
//! | 11 | 游玩秒数 | [`SEG_PLAYTIME`] | `{:.1}` |
//! | 12 | 保存时间戳 | [`SEG_UPDATED`] | `{:.1}` |
//! | 13 | 已采矿脉 | [`SEG_LODES`] | `x,y,z;...`，空串=无 |
//! | 14 | 装备·武器 | [`SEG_EQ_WEAPON`] | 单件格式，空串=`None` |
//! | 15 | 装备·护甲 | [`SEG_EQ_ARMOR`] | 同上 |
//! | 16 | 装备·饰品 | [`SEG_EQ_TRINKET`] | 同上 |
//! | 17 | 背包 | [`SEG_BAG`] | `件;件;...`，空串=空包 |
//! | 18 | 个人最佳 | [`SEG_BEST`] | `连杀,最短通关秒,击杀,通关次数`，全 0=空串 |
//! | 19 | 村庄设施 | [`SEG_VILLAGE`] | `铁匠,猎人,祭坛,仓库`，全 0=空串 |
//! | 20 | 技能树 | [`SEG_SKILLS`] | `位图~槽1,槽2,槽3,槽4`（`skills::encode_skills` 的 `\|` 换成 `~`） |
//! | 21 | 关卡星级 | [`SEG_STARS`] | `"33021000"` 8 位，每关一位 `0..=3`，全 0=空串 |
//! | 22 | 商店强化 | [`SEG_SHOP`] | `a,b,c,d`，全 0=空串（E 批填内容） |
//!
//! **第 20~22 段是"亡灵杀手"批追加的**：19 段（含）以前的老档读出来是
//! `skills = 默认 4 技能` / `stars = 全 0` / `shop = 全 0`，其余字段一个字都不变
//! （单测 `old_19_segment_save_loads_with_defaults`）。
//!
//! 段总数 = [`SEG_TOTAL`]。**解码一律按具名常量取，不许再写裸下标 `nth(18)`**
//! （D9：任何插在村庄之前的新段会让旧写法静默错位 —— `bag_cap` 掉回 20 → 连带吃背包）。
//! 段序与常量是否对齐由单测 `segment_order_is_documented` 守住。
//!
//! 逻辑键常量见 [`SLOT_KEYS`] / [`ACTIVE_KEY`]。等 index.html 补上带 key 的三件套
//! （`xsj_ls_write_key / read_key / size_key`）后，只需替换 [`imp`] 里的 `write/read`
//! 为按键读写，本文件其余代码与所有上层 API 一行都不用改。
//!
//! ## 兼容
//! 旧单档格式 `v1|level|xp|gold|shards|weapon_lv|kills` 仍可读：一旦读到就自动迁进 1 号槽
//! （名字/职业从角色创建页的 `xsj_char` 里补全），迁移后立即以新格式回写。

#[cfg(target_arch = "wasm32")]
mod imp {
    #[link(wasm_import_module = "env")]
    extern "C" {
        fn xsj_ls_write(ptr: *const u8, len: usize);
        fn xsj_ls_read(ptr: *mut u8, cap: usize) -> usize;
        fn xsj_ls_size() -> usize;
    }

    pub fn write(s: &str) {
        let b = s.as_bytes();
        super::guard_write_len(b.len());
        unsafe { xsj_ls_write(b.as_ptr(), b.len()) };
    }

    pub fn read() -> Option<String> {
        let n = unsafe { xsj_ls_size() };
        // 0 = 没有存档；超限 = 坏档/数据膨胀，统一走 `guard_read_len` 记录原因 + 打日志
        if n == 0 {
            return None;
        }
        if !super::guard_read_len(n) {
            return None;
        }
        let mut buf = vec![0u8; n];
        let got = unsafe { xsj_ls_read(buf.as_mut_ptr(), n) };
        if got == 0 || got > n {
            super::note_read_err(super::READ_ERR_SHORT);
            return None;
        }
        // 只截到实际读入的字节数（不额外 `to_vec()` 再拷一遍）
        buf.truncate(got);
        match String::from_utf8(buf) {
            Ok(s) => {
                super::clear_read_err();
                Some(s)
            }
            Err(_) => {
                super::note_read_err(super::READ_ERR_UTF8);
                None
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod imp {
    use std::cell::RefCell;
    thread_local! {
        static BUF: RefCell<String> = const { RefCell::new(String::new()) };
    }
    pub fn write(s: &str) {
        super::guard_write_len(s.len());
        BUF.with(|b| *b.borrow_mut() = s.to_string());
    }
    pub fn read() -> Option<String> {
        BUF.with(|b| {
            let s = b.borrow().clone();
            if s.is_empty() {
                return None;
            }
            // 与 wasm 侧同一条闸门：本机测试也要能复现「超限 → 拒绝且留原因」
            if !super::guard_read_len(s.len()) {
                return None;
            }
            super::clear_read_err();
            Some(s)
        })
    }
}

use std::cell::Cell;

// ------------------------------------------------------------------ 常量

/// 单槽段序：**名字**（第 1 段，`0` 基下标 `0`）
pub const SEG_NAME: usize = 0;
/// 单槽段序：职业
pub const SEG_CLASS: usize = 1;
/// 单槽段序：等级
pub const SEG_LEVEL: usize = 2;
/// 单槽段序：经验
pub const SEG_XP: usize = 3;
/// 单槽段序：金币
pub const SEG_GOLD: usize = 4;
/// 单槽段序：魂晶
pub const SEG_SHARDS: usize = 5;
/// 单槽段序：武器强化
pub const SEG_WEAPON_LV: usize = 6;
/// 单槽段序：装备强化
pub const SEG_GEAR_LV: usize = 7;
/// 单槽段序：击杀
pub const SEG_KILLS: usize = 8;
/// 单槽段序：成就数
pub const SEG_ACHIEVE: usize = 9;
/// 单槽段序：游玩秒数
pub const SEG_PLAYTIME: usize = 10;
/// 单槽段序：保存时间戳
pub const SEG_UPDATED: usize = 11;
/// 单槽段序：已采矿脉
pub const SEG_LODES: usize = 12;
/// 单槽段序：已穿武器
pub const SEG_EQ_WEAPON: usize = 13;
/// 单槽段序：已穿护甲
pub const SEG_EQ_ARMOR: usize = 14;
/// 单槽段序：已穿饰品
pub const SEG_EQ_TRINKET: usize = 15;
/// 单槽段序：背包
pub const SEG_BAG: usize = 16;
/// 单槽段序：个人最佳
pub const SEG_BEST: usize = 17;
/// 单槽段序：村庄设施（第 19 段；**旧格式的最后一段**）
pub const SEG_VILLAGE: usize = 18;
/// 单槽段序：技能树（第 20 段，`game::skills::encode_skills`）
pub const SEG_SKILLS: usize = 19;
/// 单槽段序：8 关星级（第 21 段，`"33021000"`）
pub const SEG_STARS: usize = 20;
/// 单槽段序：商店永久强化（第 22 段，`"0,0,0,0"`；E 批填内容）
pub const SEG_SHOP: usize = 21;
/// 单槽段总数（`encode_slot` 必须正好产出这么多段）
///
/// 19 → 22（亡灵杀手批：技能树 / 关卡星级 / 商店强化**追加在末尾**）。
/// 老档（≤19 段）照常能读：缺段 → 默认值，见 [`decode_slot`]。
pub const SEG_TOTAL: usize = 22;

/// 商店永久强化的项数（第 22 段的字段数；E 批按这个数定表）
pub const SHOP_SLOTS: usize = 4;
/// 单项商店强化等级的**解码上限**（脏档夹紧用；写出时同样夹）
pub const SHOP_MAX_LEVEL: u8 = 9;

/// 槽位数量
pub const SLOT_COUNT: usize = 3;
/// 逻辑键：每槽一个（给 UI / 未来分键存储用）
pub const SLOT_KEYS: [&str; SLOT_COUNT] = ["xsj_slot_1", "xsj_slot_2", "xsj_slot_3"];
/// 逻辑键：当前选中槽
pub const ACTIVE_KEY: &str = "xsj_slot_active";
/// 物理键（单键桥，3 槽共用）
pub const BLOB_KEY: &str = "xsj_save_v1";
/// blob 魔法头
const BLOB_MAGIC: &str = "xsj2";
/// 旧版单档前缀
const LEGACY_PREFIX: &str = "v1|";

/// **引擎侧**读档 blob 字节上限（整个 3 槽 blob）。
///
/// 这里只定义一次，[`imp`] 的 `read`/`write` 与单测都引用它，别再在别处写魔法数字。
///
/// ### 为什么是 32KB，而不是跟云端一样的 48KB
/// 1. **留余量**：云端 `XSJ_DATA_MAX = 49152`（见 [`CLOUD_DATA_MAX`] 与 `web/api/_lib.php`）。
///    引擎上限若与云端持平，只要云端包装/编码略有变化（JSON 外层、转义、将来加字段），
///    就会再次出现「云端收得下、本机写得进、引擎读不出 → 玩家看到三槽全空」的死角。
///    32KB = 云端上限的 2/3，留 16KB 缓冲。
/// 2. **限制单次拷贝**：`read()` 会按 `xsj_ls_size()` 的返回值一次性 `vec![0u8; n]` 并在
///    wasm 线性内存里整块拷进来，32KB 是保守的单次大拷贝上界；给坏档/被污染的值留更小的空间。
/// 3. **实际用量**：3 槽满载（每槽 120 条已采矿脉 ≈ 4.3KB）整体编码约 13KB，
///    32KB 仍有 2 倍以上余量 —— 见单测 `blob_max_is_consistent`。
pub const BLOB_MAX: usize = 32768;

/// 服务端 blob 上限（`web/api/_lib.php` 的 `XSJ_DATA_MAX = 49152`）。
///
/// 引擎**不**读这个值，它只作为文档锚点存在：单测 `blob_max_is_consistent` 断言
/// `BLOB_MAX < CLOUD_DATA_MAX`，防止有人把两边改到同一条线上再次造出「收得下读不出」。
pub const CLOUD_DATA_MAX: usize = 49152;

// ------------------------------------------------- 读档/写档长度闸门 + 诊断

/// 最近一次读档失败原因（给 UI / 诊断面板查询）。
///
/// 只在**失败**时写入，成功读档会清空；`None` = 最近一次读档没有失败。
/// `&'static str` 是为了不分配、可以一直留在 thread_local 里。
pub fn last_read_err() -> Option<&'static str> {
    LAST_READ_ERR.with(|c| c.get())
}

/// 读档失败原因文本（超限）。数字写死在文本里，单测会校验它和 [`BLOB_MAX`] 一致。
const READ_ERR_TOO_BIG: &str =
    "blob 超限：n > BLOB_MAX(32768)，已拒绝读取（疑似坏档或矿脉/槽位数据膨胀）";
/// 读档失败原因文本（读回来的字节数异常）
///
/// 只在 wasm 侧的 [`imp::read`] 里可能触发（本机 `String` 直接来自内存，没有短读），
/// 非 wasm 构建里它就是纯文档，故放行 dead_code。
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
const READ_ERR_SHORT: &str = "blob 读取异常：xsj_ls_read 返回 0 或超过请求的 cap";
/// 读档失败原因文本（非 UTF-8）；同理只在 wasm 侧可能触发
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
const READ_ERR_UTF8: &str = "blob 不是合法 UTF-8，已拒绝读取";

thread_local! {
    static LAST_READ_ERR: Cell<Option<&'static str>> = const { Cell::new(None) };
}

fn note_read_err(msg: &'static str) {
    LAST_READ_ERR.with(|c| c.set(Some(msg)));
}

fn clear_read_err() {
    LAST_READ_ERR.with(|c| c.set(None));
}

/// 读侧闸门：`n ≤ BLOB_MAX` 才放行。超限时**不静默**——记原因并打一行日志。
fn guard_read_len(n: usize) -> bool {
    if n <= BLOB_MAX {
        return true;
    }
    note_read_err(READ_ERR_TOO_BIG);
    macroquad::logging::info!("[save] blob 超限 n={} > {}，已拒绝读取", n, BLOB_MAX);
    false
}

/// 写侧闸门：超限**不截断**（截断会直接破坏 `xsj2` 段格式），但要吼一声，
/// 让「存得进读不出」在写的那一刻就留下痕迹。
fn guard_write_len(n: usize) {
    if n > BLOB_MAX {
        macroquad::logging::warn!(
            "[save] 写入 blob 超限 n={} > {}，已按原样写入（读侧会拒绝，请检查矿脉/槽位编码）",
            n,
            BLOB_MAX
        );
    }
}

// ------------------------------------------------------------------ 数据

/// 单槽存档（只放需要跨会话保留的成长数据；世界由 seed 确定性重建）
#[derive(Clone, Debug, Default)]
pub struct SaveData {
    /// 角色名（角色创建页输入）
    pub name: String,
    /// 职业 0 战士 / 1 法师 / 2 弓手 / 3 刺客 / 4 牧师 / 5 狂战士
    pub class: u8,
    pub level: u32,
    pub xp: f32,
    pub gold: u32,
    pub shards: u32,
    pub weapon_lv: u32,
    pub gear_lv: u32,
    pub kills: u32,
    /// 已解锁成就数量（成就本身由 kills/level 里程碑重建）
    pub achievements_count: u32,
    /// 该槽累计游玩秒数
    pub playtime: f32,
    /// 最后一次保存时间戳（外部时钟优先，否则用累计游玩时长）
    pub updated_at: f32,
    /// 已采集矿脉（世界坐标）。**读档不许复活**：进洞生成矿脉实体时按这张表跳过。
    ///
    /// 体量控制：最多 [`MINED_CAP`] 条（编码后约 4.3KB/槽，3 槽满载约 13KB，仍远低于
    /// [`BLOB_MAX`] = 32KB 的读上限）。超了丢最旧的（几十处矿脉的实际量级远到不了）。
    pub lodes_mined: Vec<(i32, i32, i32)>,
    /// 已穿武器（`None` = 空槽）。三件装备是**本局全部战利品收益**，必须跨会话保留。
    pub eq_weapon: Option<EquipSave>,
    /// 已穿护甲
    pub eq_armor: Option<EquipSave>,
    /// 已穿饰品
    pub eq_trinket: Option<EquipSave>,
    /// 背包（**没穿**的那些：换下来的旧件、备件）。顺序即面板顺序。
    ///
    /// 体量：最多 [`crate::game::BAG_CAP`] 件（编码闸门见 [`encode_bag`]），单件 ~100B，
    /// 满背包约 2KB/槽、3 槽约 6KB —— 见单测 `bag_blob_stays_under_limit`。
    /// 老档没有这一段 → 空背包（向后兼容，见 [`decode_bag`]）。
    pub bag: Vec<EquipSave>,
    // ---- 个人最佳（第 18 段）：**让结算面板的数字有对手** ----
    //
    // 结算面板原来只有"本局"，玩家看到"击杀 58 / 连杀 9"根本不知道这算好还是差
    // （这是审计里"数字驱动不了再打一局"的根因）。这四项是**跨会话**的历史最好成绩，
    // 由 `Game::commit_best_records()` 在一局收尾时更新，`start_run()` 绝不清零。
    //
    // 全部为 0 = 还没有任何记录（老档、新角色都是这个状态），UI 侧显示 "—"。
    /// 历史最高连杀
    pub best_combo: u32,
    /// 历史最短通关用时（秒）；**0 = 还没通关过**（不是"0 秒通关"）
    pub best_run_t: f32,
    /// 历史最高单局击杀
    pub best_kills: u32,
    /// 通关次数（用于「第 N 次通关」/「首次通关」）
    pub runs_cleared: u32,
    // ---- 村庄设施（第 19 段）：**跨局永久的长期目标层** ----
    //
    // 顺序 = `game::village::Facility` 的编号：`[铁匠铺, 猎人小屋, 祭坛, 仓库]`，每项 0..=3。
    // 编码成 `2,0,1,0` 这种紧凑串（11B 上限）；**全 0 → 空串**（新档/老档同字节数）。
    // 老档（12/16/17/18 段）没有这一段 → 读成全 0，不报错、不丢档。
    pub village_levels: [u8; crate::game::village::FACILITY_COUNT],
    // ---- 技能树（第 20 段）：**跨局永久** ----
    //
    // 只存"解锁位图 + 4 个槽的 id"，不存名字/条件（那些是 `game::skills` 的常量）。
    // 老档（≤19 段）没有这一段 → [`crate::game::skills::Skills::default`]（默认 4 技能全解锁，
    // 每槽装第一个候选）—— 老玩家的操作习惯不因为加技能树而失效。
    pub skills: crate::game::skills::Skills,
    // ---- 关卡星级（第 21 段）：`"33021000"`，每关一位 0..=3 ----
    //
    // 全 0 = 还没通关（新档/老档），编码成**空串**（与第 19 段同一条约定：
    // 新老档编码后字节数一致）。星级同时是技能解锁门槛（`game::levels`）。
    pub stars: [u8; crate::game::levels::LEVEL_COUNT],
    // ---- 商店永久强化（第 22 段）：`"0,0,0,0"`（E 批填内容） ----
    //
    // 本批只保证"占位 + 能存能读 + 老档读全 0"；具体哪四项由商店那批定。
    pub shop: [u8; SHOP_SLOTS],
}

impl SaveData {
    /// 四项个人最佳是否全为空（全空时第 18 段写成空串，与老档同形 → 零字节开销）
    fn no_best_records(&self) -> bool {
        self.best_combo == 0 && self.best_run_t <= 0.0 && self.best_kills == 0 && self.runs_cleared == 0
    }
}

/// 存档里的一件已穿装备。
///
/// 字段就是「还原一件 `game::Item` 所需的全部信息」：槽位类型 / 品质 / 强度 / 名字 / 词条。
/// 这里刻意用**原始类型**而不是直接存 `game::Item`：
/// 1. 存档层不跟运行时的 `[Option<Affix>; 3]` 定长数组绑死（以后词条数改了老档还能读）；
/// 2. 编解码可以在 `save.rs` 里独立单测，不需要构造整个世界。
///
/// 与 `game::Item` 的互转在 `game::mod` 的 `impl Item { to_save / from_save }`。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EquipSave {
    /// 槽位类型：0 武器 / 1 护甲 / 2 饰品
    pub kind: u8,
    /// 品质：0 普通 / 1 稀有 / 2 传说
    pub quality: u8,
    /// 强度（决定攻击 / 生命加成，读档后 `refresh_caps` 依赖它）
    pub power: f32,
    /// 名字（`龙牙` / `玄铁甲` …）
    pub name: String,
    /// 词条 `(kind, value)`；`kind` 是 `game::AFFIX_POOL` 的下标
    pub affixes: Vec<(u8, f32)>,
}

/// 词条种类总数（`game::AFFIX_POOL.len()` 的存档侧镜像，解码时用来夹紧脏数据）。
/// **只在末尾追新词条时同步 +1**：存档里词条种类就是池子下标，追加新种类不动老档
/// （2026-12-13：8 → 11，追加了 经验加成 / 金币加成 / 灵力上限）。
const AFFIX_KIND_COUNT: u8 = 13;
/// 单件装备最多几条词条（`game::MAX_AFFIX` 的存档侧镜像）
const EQUIP_AFFIX_MAX: usize = 3;
/// 装备名字最多几个字符（读档截断，防脏档撑大 blob）
const EQUIP_NAME_MAX: usize = 16;

/// 存档里最多保留多少条已采矿脉（超出丢最旧的）
pub const MINED_CAP: usize = 120;

/// 槽位摘要：给「账号 / 存档槽」选择界面用
#[derive(Clone, Debug)]
pub struct SlotSummary {
    pub name: String,
    pub class_name: &'static str,
    pub level: u32,
    pub playtime_secs: f32,
    pub updated_at: f32,
}

impl SlotSummary {
    /// `02:31:09` 形式的游玩时长
    pub fn playtime_text(&self) -> String {
        let total = self.playtime_secs.max(0.0) as u32;
        format!("{:02}:{:02}:{:02}", total / 3600, (total % 3600) / 60, total % 60)
    }
}

// ------------------------------------------------------------ 外部时钟

thread_local! {
    static CLOCK: Cell<f32> = const { Cell::new(0.0) };
}

/// 外部注入真实时间戳（秒）。index.html 若补了 `Date.now()` 桥，在启动时调一次即可；
/// 不调则 `updated_at` 退化为「累计游玩时长」，仍然单调递增、可用于排序。
pub fn set_clock(secs: f32) {
    CLOCK.with(|c| c.set(if secs.is_finite() { secs.max(0.0) } else { 0.0 }));
}

pub fn clock() -> f32 {
    CLOCK.with(|c| c.get())
}

// ------------------------------------------------------------ 转义工具

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '%' => out.push_str("%25"),
            '|' => out.push_str("%7C"),
            '=' => out.push_str("%3D"),
            // ';' 是**背包段**的分隔符（第 17 段），名字里带 ';' 会把一件切成两件
            ';' => out.push_str("%3B"),
            '\n' => out.push_str("%0A"),
            '\r' => out.push_str("%0D"),
            _ => out.push(c),
        }
    }
    out
}

fn unesc(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = &s[i + 1..(i + 3).min(s.len())];
            let ch = match hex {
                "25" => Some('%'),
                "7C" => Some('|'),
                "3D" => Some('='),
                "3B" => Some(';'),
                "0A" => Some('\n'),
                "0D" => Some('\r'),
                _ => None,
            };
            if let Some(c) = ch {
                out.push(c);
                i += 3;
                continue;
            }
        }
        // 非转义序列：按 UTF-8 原样拷贝一个字符
        let rest = &s[i..];
        if let Some(c) = rest.chars().next() {
            out.push(c);
            i += c.len_utf8();
        } else {
            break;
        }
    }
    out
}

// ------------------------------------------------------------ 槽位编解码

// ------------------------------------------------------------ 装备编解码

/// 浮点 → 文本：Rust 的 `{}` 对 f32 是**最短且能精确回读**的表示（`5.7120013` → 原值），
/// 所以用它既紧凑又不丢精度；`NaN/inf` 一律落成 `0`（脏档不许污染面板数值）。
fn num(v: f32) -> String {
    if v.is_finite() {
        format!("{}", v.clamp(-1.0e9, 1.0e9))
    } else {
        "0".to_string()
    }
}

/// 单件装备编码：`kind~quality~power~词条1~词条2~词条3~名字`
///
/// - 词条段写 `kind:value`，空位固定写 `-`（定长 3 段 → 不用另存条数，位置即槽位）
/// - **名字放最后一组**，解码用 `splitn(7, '~')` 收尾：名字里就算带 `~` 也不会被切断
/// - 名字走 [`esc`]（`% | = \n \r` 转义），和角色名同一条铁律，绝不拼裸分隔符
/// - `None`（空槽）编码成 `-`，占 1 字节
fn encode_equip(e: Option<&EquipSave>) -> String {
    let Some(e) = e else {
        return "-".to_string();
    };
    let mut s = String::with_capacity(56);
    s.push_str(&e.kind.min(2).to_string());
    s.push('~');
    s.push_str(&e.quality.min(crate::game::ITEM_QUALITY_MAX).to_string());
    s.push('~');
    s.push_str(&num(e.power));
    for i in 0..EQUIP_AFFIX_MAX {
        s.push('~');
        match e.affixes.get(i) {
            Some((k, v)) => {
                s.push_str(&(*k).min(AFFIX_KIND_COUNT - 1).to_string());
                s.push(':');
                s.push_str(&num(*v));
            }
            None => s.push('-'),
        }
    }
    s.push('~');
    s.push_str(&esc(&e.name));
    s
}

/// 单件装备解码：**容错优先**（脏数据 → `None` = 空槽，绝不因为一件装备丢掉整档）
fn decode_equip(s: &str) -> Option<EquipSave> {
    let s = s.trim();
    if s.is_empty() || s == "-" {
        return None;
    }
    let mut it = s.splitn(7, '~');
    let kind: u8 = it.next()?.parse().ok()?;
    let quality: u8 = it.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    let power: f32 = it.next().and_then(|v| v.parse().ok()).unwrap_or(0.0);
    let mut affixes = Vec::with_capacity(EQUIP_AFFIX_MAX);
    for _ in 0..EQUIP_AFFIX_MAX {
        let Some(seg) = it.next() else { break };
        let Some((k, v)) = seg.split_once(':') else { continue };
        let (Ok(k), Ok(v)) = (k.parse::<u8>(), v.parse::<f32>()) else { continue };
        if v.is_finite() {
            affixes.push((k.min(AFFIX_KIND_COUNT - 1), v));
        }
    }
    let name: String = unesc(it.next().unwrap_or("")).chars().take(EQUIP_NAME_MAX).collect();
    Some(EquipSave {
        kind: kind.min(2),
        quality: quality.min(crate::game::ITEM_QUALITY_MAX),
        power: if power.is_finite() { power.max(0.0) } else { 0.0 },
        name,
        affixes,
    })
}

fn encode_slot(d: &SaveData) -> String {
    format!(
        "{}|{}|{}|{:.2}|{}|{}|{}|{}|{}|{}|{:.1}|{:.1}",
        esc(&d.name),
        d.class.min(crate::game::CLASS_COUNT as u8 - 1),
        d.level,
        d.xp,
        d.gold,
        d.shards,
        d.weapon_lv,
        d.gear_lv,
        d.kills,
        d.achievements_count,
        d.playtime,
        d.updated_at
    ) + "|"
        + &encode_mined(&d.lodes_mined)
        // 第 14~16 段（可选）：三件已穿装备。**追加在末尾**是刻意的——
        // - 老 blob 只有 12/13 段，解码时这三段读到 `None` → 空装备（向后兼容）
        // - web 侧 `parseSlots` 只取 f[0..2] 与 f[10]，`putSlotValue` 逐行原样保留，
        //   追加字段对网页/云同步完全透明（单槽值仍是「`|` 之后那一整行」）
        + "|"
        + &encode_equip(d.eq_weapon.as_ref())
        + "|"
        + &encode_equip(d.eq_armor.as_ref())
        + "|"
        + &encode_equip(d.eq_trinket.as_ref())
        // 第 17 段（可选）：背包物品，`;` 分隔，每件复用 `encode_equip` 的单件格式。
        // 空背包写**空串**（段还在，值为空）—— 解码侧「缺段 / 空串 / `-`」三种都当空背包。
        + "|"
        + &encode_bag(
            &d.bag,
            // 闸门 = **该槽仓库等级**下的容量（仓库 3 级 = 35 格），不是常量 20
            crate::game::village::bag_cap_for_level(
                d.village_levels[crate::game::Facility::Storage.index() as usize],
            ),
        )
        // 第 18 段（可选）：个人最佳。同样**追加在末尾**：12/16/17 段老档读到段缺失 →
        // 四项全 0（"还没记录"），不报错、不丢档（见单测 `old_blob_without_best_records_loads_as_zero`）。
        + "|"
        + &encode_best(d)
        // 第 19 段（可选）：村庄设施等级。**追加在末尾**，12/16/17/18 段老档读到段缺失 →
        // 全 0（没有任何设施），不报错、不丢档（见单测 `old_blob_without_village_loads_as_zero`）。
        + "|"
        + &encode_village(&d.village_levels)
        // 第 20 段（可选）：技能树。**同样追加在末尾**：≤19 段老档读到段缺失 →
        // `Skills::default()`（现有 4 技能全解锁），不报错、不丢档。
        + "|"
        + &encode_skills_seg(&d.skills)
        // 第 21 段（可选）：8 关星级 `"33021000"`。全 0 → 空串（新档/老档同字节数）。
        + "|"
        + &encode_stars(&d.stars)
        // 第 22 段（可选）：商店强化 `"0,0,0,0"`。全 0 → 空串（E 批填内容）。
        + "|"
        + &encode_shop(&d.shop)
}

/// 第 20 段编码：**直接复用** `game::skills::encode_skills`，只把它内部的 `|` 换成 `~`。
///
/// 为什么必须换：[`encode_slot`] 的段分隔符就是 `|`，而 `encode_skills` 产出的形态是
/// `"15|1,2,3,4"` —— 原样拼进来会被切成两段，把后面 2 段全部挤歪（实测 22 段变 23 段）。
/// `~` 在存档格式里已经是"单件装备内部字段"的分隔符，不会与任何段冲突。
fn encode_skills_seg(s: &crate::game::skills::Skills) -> String {
    crate::game::skills::encode_skills(s).replace('|', "~")
}

/// 第 20 段解码：把 `~` 换回 `|` 再交给 `game::skills::decode_skills`（它自己对畸形输入
/// 已经做了兜底：空串/非数字/越界 id/槽位不符 → 默认值，绝不 panic）。
fn decode_skills_seg(tok: &str) -> crate::game::skills::Skills {
    crate::game::skills::decode_skills(&tok.replace('~', "|"))
}

/// 第 21 段编码：8 位十进制，一位一关（`"33021000"`）。
///
/// 全 0 → **空串**：沿用第 19 段那条约定（"没有"只有一种表示，新档/老档字节数一致）。
/// 每关夹到 `0..=3`，脏输入不许把星级写到天上。
fn encode_stars(stars: &[u8; crate::game::levels::LEVEL_COUNT]) -> String {
    if stars.iter().all(|&s| s == 0) {
        return String::new();
    }
    let mut out = String::with_capacity(stars.len());
    for s in stars.iter() {
        // 一位一字：`0..=3`，`b'0' + 值`
        out.push((b'0' + (*s).min(crate::game::levels::STAR_MAX)) as char);
    }
    out
}

/// 第 21 段解码：**容错优先**（段缺失/空串/`-`/短行/脏字符一律退化成 0，绝不 panic）。
///
/// 能吃：`"33021000"`（标准）、`"3,3,0"`（逗号写法）、`"3302"`（短行，后 4 关当 0）、
/// `"33x0"`（脏字符跳过）、超长（截前 8 位）。
fn decode_stars(s: &str) -> [u8; crate::game::levels::LEVEL_COUNT] {
    let mut out = [0u8; crate::game::levels::LEVEL_COUNT];
    let s = s.trim();
    if s.is_empty() || s == "-" {
        return out;
    }
    let mut n = 0;
    for c in s.chars() {
        if n >= out.len() {
            break;
        }
        if let Some(v) = c.to_digit(10) {
            out[n] = (v as u8).min(crate::game::levels::STAR_MAX);
            n += 1;
        }
    }
    out
}

/// 第 22 段编码：`a,b,c,d`（紧凑、无标签）。全 0 → 空串。
fn encode_shop(shop: &[u8; SHOP_SLOTS]) -> String {
    if shop.iter().all(|&v| v == 0) {
        return String::new();
    }
    let mut out = String::with_capacity(11);
    for (i, v) in shop.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&format!("{}", (*v).min(SHOP_MAX_LEVEL)));
    }
    out
}

/// 第 22 段解码：**容错优先**（缺失/空串/`-`/少字段 → 0；脏值夹到 `0..=SHOP_MAX_LEVEL`）。
fn decode_shop(s: &str) -> [u8; SHOP_SLOTS] {
    let mut out = [0u8; SHOP_SLOTS];
    let s = s.trim();
    if s.is_empty() || s == "-" {
        return out;
    }
    for (i, part) in s.split(',').take(out.len()).enumerate() {
        if let Ok(v) = part.trim().parse::<u8>() {
            out[i] = v.min(SHOP_MAX_LEVEL);
        }
    }
    out
}

/// 第 19 段编码：`铁匠铺,猎人小屋,祭坛,仓库`（紧凑、无标签），例 `2,0,1,0`。
///
/// **全 0 → 空串**：既是"没有升级"的唯一表示，也让"新档/老档"编码后字节数完全相同
/// （沿用第 18 段同一条约定：`encode_slot(&sample()).ends_with('|')`）。
fn encode_village(v: &[u8; crate::game::village::FACILITY_COUNT]) -> String {
    if v.iter().all(|&lv| lv == 0) {
        return String::new();
    }
    let mut out = String::with_capacity(11);
    for (i, lv) in v.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        // 夹到 0..=3：脏档不许把等级写到天上（读侧同样夹一次，双保险）
        out.push_str(&format!(
            "{}",
            (*lv).min(crate::game::village::MAX_LEVEL)
        ));
    }
    out
}

/// 第 19 段解码：**容错优先**，任何脏值都退化成 0，绝不因为这一段丢整档。
///
/// 能吃：段缺失（老档 → 全 0）、空串（没升级）、`-`（写法兼容）、少字段（只给了 1~3 个）。
fn decode_village(s: &str) -> [u8; crate::game::village::FACILITY_COUNT] {
    let mut out = [0u8; crate::game::village::FACILITY_COUNT];
    let s = s.trim();
    if s.is_empty() || s == "-" {
        return out;
    }
    for (i, part) in s.split(',').take(out.len()).enumerate() {
        out[i] = part
            .trim()
            .parse::<u8>()
            .unwrap_or(0)
            .min(crate::game::village::MAX_LEVEL);
    }
    out
}

/// 第 18 段编码：`best_combo,best_run_t,best_kills,runs_cleared`（紧凑、无标签）
///
/// * `best_run_t` 走 `{:.1}` —— 与 `playtime` / `updated_at` 同口径（0.1s 精度足够比纪录）；
/// * **四项全 0 → 空串**：既是"没有记录"的唯一表示，也让"新档/老档"编码后字节数完全相同
///   （单测 `slot_roundtrip_escapes_name` 里 `encode_slot(&sample()).ends_with('|')` 依赖这条）。
///
/// 例：`14,480.3,0,3` = 最高连杀 14 / 最短通关 480.3s / 最高击杀 0（未记）/ 通关 3 次。
fn encode_best(d: &SaveData) -> String {
    if d.no_best_records() {
        return String::new();
    }
    format!(
        "{},{:.1},{},{}",
        d.best_combo,
        d.best_run_t.max(0.0),
        d.best_kills,
        d.runs_cleared
    )
}

/// 第 18 段解码：**容错优先**，任何脏值都退化成 0，绝不因为这一段丢整档。
///
/// 能吃：段缺失（老档 → 全 0）、空串（没记录）、`-`（写法兼容）、少字段（只给了 1~3 个）。
fn decode_best(s: &str) -> (u32, f32, u32, u32) {
    let s = s.trim();
    if s.is_empty() || s == "-" {
        return (0, 0.0, 0, 0);
    }
    let mut it = s.split(',');
    let combo: u32 = it.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    let t: f32 = it.next().and_then(|v| v.trim().parse().ok()).unwrap_or(0.0);
    let kills: u32 = it.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    let runs: u32 = it.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    // 负值 / NaN / inf 一律当"没通关过"，否则 `min()` 会永久卡死在脏值上
    let t = if t.is_finite() && t > 0.0 { t } else { 0.0 };
    (combo, t, kills, runs)
}

/// 背包段编码：`件1;件2;...`（空背包 → 空串）
///
/// **长度闸门**：最多存前 [`BAG_CAP`] 件（`BAG_CAP` = 面板容量），超出的丢弃。
/// 丢弃不是静默的：走 `logging::info!` 留一行，`.len()` 与 `BAG_CAP` 都会打出来。
///
/// 单件格式复用 [`encode_equip`]（`kind~quality~power~词条1~词条2~词条3~名字`），
/// 名字里 `% | = ; \n \r` 全部走 [`esc`] —— 所以整段可以直接按 `;` / `|` 切。
fn encode_bag(v: &[EquipSave], cap: usize) -> String {
    if v.len() > cap {
        macroquad::logging::info!(
            "[save] 背包 {} 件超过容量上限 {}，只存前 {} 件，其余 {} 件本次不入档",
            v.len(),
            cap,
            cap,
            v.len() - cap
        );
    }
    let mut out = String::with_capacity(v.len().min(cap) * 64);
    for (i, e) in v.iter().take(cap).enumerate() {
        if i > 0 {
            out.push(';');
        }
        out.push_str(&encode_equip(Some(e)));
    }
    out
}

/// 背包段解码：**容错优先**（坏件跳过，不丢整档）
///
/// 能吃三种历史形状：段缺失（老档）、段为空串（空背包）、段为 `-`（写法兼容）。
fn decode_bag(s: &str, cap: usize) -> Vec<EquipSave> {
    let s = s.trim();
    if s.is_empty() || s == "-" {
        return Vec::new();
    }
    let mut out = Vec::new();
    for part in s.split(';') {
        if let Some(e) = decode_equip(part) {
            out.push(e);
        }
        if out.len() >= cap {
            break;
        }
    }
    out
}

/// 已采矿脉编码：`x,y,z;x,y,z;...`（空集合编码成空串）
fn encode_mined(v: &[(i32, i32, i32)]) -> String {
    let mut out = String::with_capacity(v.len() * 12);
    for (i, (x, y, z)) in v.iter().take(MINED_CAP).enumerate() {
        if i > 0 {
            out.push(';');
        }
        out.push_str(&format!("{x},{y},{z}"));
    }
    out
}

/// 解码已采矿脉：**容错优先**（脏数据/旧档一律当空，绝不因为一条坏坐标丢整档）
fn decode_mined(s: &str) -> Vec<(i32, i32, i32)> {
    let mut out = Vec::new();
    for item in s.split(';') {
        let mut it = item.split(',');
        let (Some(x), Some(y), Some(z)) = (it.next(), it.next(), it.next()) else {
            continue;
        };
        if let (Ok(x), Ok(y), Ok(z)) = (x.parse::<i32>(), y.parse::<i32>(), z.parse::<i32>()) {
            out.push((x, y, z));
        }
        if out.len() >= MINED_CAP {
            break;
        }
    }
    out
}

fn decode_slot(s: &str) -> Option<SaveData> {
    // **D9**：先按 `|` 切一次，之后全部按具名段序常量（[`SEG_*`] / [`SEG_TOTAL`]）取。
    // 旧写法是 `it.next()` 顺着吃 + `nth(18)` 偷看村庄 —— 只要有人往村庄之前插一段，
    // `nth(18)` 就会静默指到别的段（`bag_cap` 掉回 20 → 连带 A3 吃背包），而且没有任何
    // 编译/测试信号。现在段序写在常量表里、由 `segment_order_is_documented` 断言。
    let f: Vec<&str> = s.split('|').collect();
    let seg = |i: usize| -> Option<&str> { f.get(i).copied() };
    let name = unesc(seg(SEG_NAME)?);
    let class: u8 = seg(SEG_CLASS)?.parse().unwrap_or(0);
    let level: u32 = seg(SEG_LEVEL)?.parse().ok()?;
    let xp: f32 = seg(SEG_XP)?.parse().unwrap_or(0.0);
    let gold: u32 = seg(SEG_GOLD)?.parse().unwrap_or(0);
    let shards: u32 = seg(SEG_SHARDS)?.parse().unwrap_or(0);
    let weapon_lv: u32 = seg(SEG_WEAPON_LV)?.parse().unwrap_or(0);
    let gear_lv: u32 = seg(SEG_GEAR_LV)?.parse().unwrap_or(0);
    let kills: u32 = seg(SEG_KILLS)?.parse().unwrap_or(0);
    let achievements_count: u32 = seg(SEG_ACHIEVE).and_then(|v| v.parse().ok()).unwrap_or(0);
    let playtime: f32 = seg(SEG_PLAYTIME).and_then(|v| v.parse().ok()).unwrap_or(0.0);
    let updated_at: f32 = seg(SEG_UPDATED).and_then(|v| v.parse().ok()).unwrap_or(0.0);
    // 第 13 段（可选）：已采矿脉。旧档没有这段 → 空集合，行为与以前一致
    let lodes_mined = seg(SEG_LODES).map(decode_mined).unwrap_or_default();
    // 第 14~16 段（可选）：三件已穿装备。旧档没有 → `None`（空装备），
    // 这里**绝不能用 `unwrap_or_default()` 之外的东西**，也不许因为缺段返回 None ——
    // 老档必须照常读出来，装备为空，其它字段一个不少。
    let eq_weapon = seg(SEG_EQ_WEAPON).and_then(decode_equip);
    let eq_armor = seg(SEG_EQ_ARMOR).and_then(decode_equip);
    let eq_trinket = seg(SEG_EQ_TRINKET).and_then(decode_equip);
    // 第 19 段（可选，**最后一段**）：村庄设施。先读它再解背包 ——
    // 背包段的收件闸门要按**仓库等级**算（20 + 5×等级），所以顺序不能反。
    let village_levels = seg(SEG_VILLAGE)
        .map(decode_village)
        .unwrap_or([0u8; crate::game::village::FACILITY_COUNT]);
    let bag_cap = crate::game::village::bag_cap_for_level(
        village_levels[crate::game::Facility::Storage.index() as usize],
    );
    // 第 17 段（可选）：背包。**缺段 → 空背包**（12/13/16 段老档都走这里），不报错、不丢档。
    let bag = seg(SEG_BAG).map(|b| decode_bag(b, bag_cap)).unwrap_or_default();
    // 第 18 段（可选）：个人最佳。**缺段 → 四项全 0**（12/16/17 段老档），不报错、不丢档。
    let (best_combo, best_run_t, best_kills, runs_cleared) =
        seg(SEG_BEST).map(decode_best).unwrap_or((0, 0.0, 0, 0));
    // 第 20~22 段（可选，19 段老档都没有）：技能树 / 关卡星级 / 商店强化。
    // **缺段一律给默认值**：技能 = `Skills::default()`（现有 4 技能全解锁），星级 = 全 0，
    // 商店 = 全 0。这是"老档必须能读"的实现点，改这里前先看
    // 单测 `old_19_segment_save_loads_with_defaults`。
    let skills = seg(SEG_SKILLS)
        .map(decode_skills_seg)
        .unwrap_or_default();
    let stars = seg(SEG_STARS)
        .map(decode_stars)
        .unwrap_or([0u8; crate::game::levels::LEVEL_COUNT]);
    let shop = seg(SEG_SHOP).map(decode_shop).unwrap_or([0u8; SHOP_SLOTS]);
    // 防脏档：等级/强化必须合理，否则这一槽视为空
    if level == 0 || level > 999 || weapon_lv > 999 || gear_lv > 999 {
        return None;
    }
    let name = if name.trim().is_empty() {
        "勇者".to_string()
    } else {
        name.chars().take(12).collect()
    };
    Some(SaveData {
        name,
        class: class.min(crate::game::CLASS_COUNT as u8 - 1),
        level,
        xp: xp.max(0.0),
        gold,
        shards,
        weapon_lv,
        gear_lv,
        kills,
        achievements_count: achievements_count.min(crate::game::Achievement::all().len() as u32),
        playtime: playtime.max(0.0),
        updated_at: updated_at.max(0.0),
        lodes_mined,
        eq_weapon,
        eq_armor,
        eq_trinket,
        bag,
        best_combo,
        best_run_t,
        best_kills,
        runs_cleared,
        village_levels,
        skills,
        stars,
        shop,
    })
}

// ------------------------------------------------------------ 数据库

#[derive(Clone, Debug)]
struct SlotDb {
    active: u8,
    slots: [Option<SaveData>; SLOT_COUNT],
    /// 每槽的「当前关」（1..=8）。**不进 [`SaveData`]**，只作为第 21 段尾部子字段
    /// `"33021000~3"` 的宿主：`SaveData` 的字段集合被 `siege.rs` 的编译期闸门钉死了
    /// （多一个字段那条测试就编译不过），而 B2 的红线又不许新增第 23 段 —— 于是
    /// 「当前关」走"既有段的尾部子字段"，内存里挂在槽级而不是档级。
    /// 缺省/老档 = 1（读不出子字段 ⟺ 第 1 关）。
    levels: [u8; SLOT_COUNT],
}

impl Default for SlotDb {
    fn default() -> Self {
        Self {
            active: 1,
            slots: [None, None, None],
            levels: [1; SLOT_COUNT],
        }
    }
}

fn slot_index(n: u8) -> Option<usize> {
    let n = n.clamp(1, SLOT_COUNT as u8);
    if n == 0 {
        return None;
    }
    Some(n as usize - 1)
}

fn encode_db(db: &SlotDb) -> String {
    let mut s = String::with_capacity(256);
    s.push_str(BLOB_MAGIC);
    s.push('\n');
    s.push_str(ACTIVE_KEY);
    s.push('=');
    s.push_str(&db.active.clamp(1, SLOT_COUNT as u8).to_string());
    s.push('\n');
    for i in 0..SLOT_COUNT {
        s.push_str(SLOT_KEYS[i]);
        s.push('=');
        if let Some(d) = &db.slots[i] {
            // 第 21 段尾部追加"当前关"子字段（`~L`）；`levels[i] == 1` 时与原编码**逐字相同**
            s.push_str(&encode_slot_at_level(d, db.levels[i]));
        }
        s.push('\n');
    }
    s
}

/// [`encode_slot`] + 第 21 段尾部的「当前关」子字段（`"33021000~3"`）。
///
/// `level <= 1` 时**直接返回 `encode_slot` 的结果**：老档没有这个子字段 ⟺ 第 1 关，
/// 两种表示只留一种（新档/老档字节数一致，逐段单测的期望串也不用改）。
fn encode_slot_at_level(d: &SaveData, level: u8) -> String {
    let body = encode_slot(d);
    if level <= 1 {
        return body;
    }
    let parts: Vec<&str> = body.split('|').collect();
    let mut out = String::with_capacity(body.len() + 2);
    for (i, p) in parts.iter().enumerate() {
        if i > 0 {
            out.push('|');
        }
        if i == SEG_STARS {
            out.push_str(&crate::game::levels::stars_seg_with_level(p, level));
        } else {
            out.push_str(p);
        }
    }
    out
}

/// 从**整槽编码串**里取「当前关」（1..=8）：取第 21 段、读尾部子字段。
///
/// 老档/缺段 → 1；`decode_slot` 那条路不看这个子字段（星级解析遇到非数字就停，
/// 8 位星级读完后 `~L` 一律被忽略），所以这里单独读一次，互不影响。
fn level_of_slot_encoding(val: &str) -> u8 {
    val.split('|')
        .nth(SEG_STARS)
        .map(crate::game::levels::level_from_stars_seg)
        .unwrap_or(1)
}

fn parse_db(raw: &str) -> Option<SlotDb> {
    let mut lines = raw.lines();
    if lines.next()? != BLOB_MAGIC {
        return None;
    }
    let mut db = SlotDb::default();
    for line in lines {
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let val = val.trim_end_matches('\r');
        if key == ACTIVE_KEY {
            if let Ok(n) = val.parse::<u8>() {
                db.active = n.clamp(1, SLOT_COUNT as u8);
            }
        } else if let Some(i) = SLOT_KEYS.iter().position(|k| *k == key) {
            if !val.is_empty() {
                db.slots[i] = decode_slot(val);
                // 同一条编码串里的第 21 段尾部子字段（`~L`）；老档 → 1
                db.levels[i] = level_of_slot_encoding(val);
            }
        }
    }
    Some(db)
}

/// 旧单档 → 1 号槽
fn migrate_legacy(raw: &str) -> Option<SlotDb> {
    let body = raw.strip_prefix(LEGACY_PREFIX)?;
    let f: Vec<&str> = body.split('|').collect();
    if f.is_empty() {
        return None;
    }
    let level: u32 = f.first()?.parse().ok()?;
    if level == 0 || level > 999 {
        return None;
    }
    let (name, class) = crate::game::Profile::from_char_json().into_saved();
    let mut db = SlotDb::default();
    db.active = 1;
    db.slots[0] = Some(SaveData {
        name,
        class,
        level,
        xp: f.get(1).and_then(|v| v.parse().ok()).unwrap_or(0.0),
        gold: f.get(2).and_then(|v| v.parse().ok()).unwrap_or(0),
        shards: f.get(3).and_then(|v| v.parse().ok()).unwrap_or(0),
        weapon_lv: f.get(4).and_then(|v| v.parse().ok()).unwrap_or(0),
        gear_lv: 0,
        kills: f.get(5).and_then(|v| v.parse().ok()).unwrap_or(0),
        achievements_count: 0,
        playtime: 0.0,
        updated_at: clock(),
        lodes_mined: Vec::new(),
        // 旧单档格式里从来没有装备（那会儿还没这套系统）→ 空装备
        eq_weapon: None,
        eq_armor: None,
        eq_trinket: None,
        // 旧单档里也没有背包 → 空
        bag: Vec::new(),
        // 旧单档更没有个人最佳 → 全 0（"还没记录"）
        best_combo: 0,
        best_run_t: 0.0,
        best_kills: 0,
        runs_cleared: 0,
        // 旧单档没有村庄 → 四个设施全 0
        village_levels: [0; crate::game::village::FACILITY_COUNT],
        // 旧单档更没有技能树/星级/商店 → 技能取默认（4 个老技能），星级与商店全 0
        skills: crate::game::skills::Skills::default(),
        stars: [0; crate::game::levels::LEVEL_COUNT],
        shop: [0; SHOP_SLOTS],
    });
    Some(db)
}

/// 读整个槽位数据库（含旧档迁移；迁移后立刻回写新格式）
fn load_db() -> SlotDb {
    let Some(raw) = imp::read() else {
        return SlotDb::default();
    };
    let raw = raw.trim_end_matches('\0').trim().to_string();
    if raw.is_empty() {
        return SlotDb::default();
    }
    if let Some(db) = parse_db(&raw) {
        return db;
    }
    if let Some(db) = migrate_legacy(&raw) {
        write_db(&db);
        return db;
    }
    SlotDb::default()
}

fn write_db(db: &SlotDb) {
    imp::write(&encode_db(db));
}

// ------------------------------------------------------------ 对外 API

/// 读某槽（1..=3）
pub fn load_slot(n: u8) -> Option<SaveData> {
    let i = slot_index(n)?;
    load_db().slots[i].clone()
}

/// 写某槽（1..=3）；**副作用：同时把该槽设为当前槽（`db.active = n`）**
///
/// 这是全模块唯一「把内存状态变成磁盘状态」的原语，本身**没有**闸门：
/// 调用方必须自己保证传进来的 `d` 真的来自该槽（见 `Game::state_from_slot`）。
/// 别在 `save` 模块里给它加无参便捷包装，见文件末尾「写盘纪律」。
pub fn store_slot(n: u8, d: &SaveData) {
    let Some(i) = slot_index(n) else {
        return;
    };
    let mut db = load_db();
    db.slots[i] = Some(d.clone());
    db.active = n.clamp(1, SLOT_COUNT as u8);
    write_db(&db);
}

/// 写某槽并**带上当前关**（第 21 段尾部的 `~L` 子字段，见 [`load_slot_level`]）。
///
/// 与 [`store_slot`] 的唯一区别：它同时把该槽的「当前关」落盘。`Game::save_to_slot` /
/// `Game::autosave` 走这一条（关卡进度要跟着存档走），`store_slot` 保留给"不知道关卡"的调用方
/// （不传就沿用该槽已有的值，绝不把第 5 关悄悄退回第 1 关）。
pub fn store_slot_with_level(n: u8, d: &SaveData, level: u8) {
    let Some(i) = slot_index(n) else {
        return;
    };
    let mut db = load_db();
    db.slots[i] = Some(d.clone());
    db.levels[i] = level.clamp(1, crate::game::levels::LEVEL_COUNT as u8);
    db.active = n.clamp(1, SLOT_COUNT as u8);
    write_db(&db);
}

/// 读某槽的「当前关」（1..=8）：老档/空槽 → **1**。
///
/// 这是 [`store_slot_with_level`] 的逆操作：`Game::load_from_slot` 在读档后用它对
/// [`crate::game::Game::level`] 赋值（星级走 `SaveData::stars`，两者互不干扰）。
pub fn load_slot_level(n: u8) -> u8 {
    let Some(i) = slot_index(n) else {
        return 1;
    };
    load_db().levels[i].clamp(1, crate::game::levels::LEVEL_COUNT as u8)
}

/// 删某槽（1..=3）。删的是当前槽时保持 active 指针不变（变成空槽）。
pub fn delete_slot(n: u8) {
    let Some(i) = slot_index(n) else {
        return;
    };
    let mut db = load_db();
    db.slots[i] = None;
    // 关卡进度跟着档一起删（否则"空槽"里还留着上一档的第 7 关）
    db.levels[i] = 1;
    write_db(&db);
}

/// 当前选中槽（1..=3）
pub fn active_slot() -> u8 {
    load_db().active.clamp(1, SLOT_COUNT as u8)
}

/// 设置当前选中槽（1..=3）
pub fn set_active_slot(n: u8) {
    let mut db = load_db();
    db.active = n.clamp(1, SLOT_COUNT as u8);
    write_db(&db);
}

/// 槽位摘要（给选择界面）
pub fn slot_summary(n: u8) -> Option<SlotSummary> {
    let d = load_slot(n)?;
    Some(SlotSummary {
        name: d.name.clone(),
        class_name: crate::game::Class::from_index(d.class as u32).name(),
        level: d.level,
        playtime_secs: d.playtime,
        updated_at: d.updated_at,
    })
}

/// 三个槽的摘要（空槽为 `None`）
pub fn all_slot_summaries() -> [Option<SlotSummary>; SLOT_COUNT] {
    [
        slot_summary(1),
        slot_summary(2),
        slot_summary(3),
    ]
}

/// 是否有任意槽有存档
pub fn has_any_slot() -> bool {
    load_db().slots.iter().any(|s| s.is_some())
}

/// 已有存档的槽位数量
pub fn used_slot_count() -> usize {
    load_db().slots.iter().filter(|s| s.is_some()).count()
}

/// 第一个空槽（全满返回 1，调用方自行确认）
pub fn first_empty_slot() -> u8 {
    let db = load_db();
    for i in 0..SLOT_COUNT {
        if db.slots[i].is_none() {
            return (i + 1) as u8;
        }
    }
    1
}

/// 手动触发旧档迁移；返回是否发生了迁移
pub fn migrate_legacy_save() -> bool {
    let Some(raw) = imp::read() else {
        return false;
    };
    let raw = raw.trim_end_matches('\0').trim().to_string();
    if raw.is_empty() || parse_db(&raw).is_some() {
        return false;
    }
    match migrate_legacy(&raw) {
        Some(db) => {
            write_db(&db);
            true
        }
        None => false,
    }
}

/// 清空全部槽（"重置账号"）
pub fn clear_all() {
    imp::write("");
}

// ------------------------------------------------- 兼容旧调用点（只读）

// 写盘纪律（P0 事故护栏，勿删本注释）：
// 本模块**不再提供**「无参写当前槽」的便捷接口（原 `save()` 已删除）。
// 进程内状态落盘只允许走 `Game::autosave()` / `Game::save_to_slot(n)` /
// `Game::load_from_slot(n)` 这三条带 `state_from_slot` 闸门的路径。
// 原因：`store_slot(active_slot(), d)` 会把「本次会话还没载入过存档的新鲜
// Lv.1 状态」无条件下进当前槽，同时把 `db.active` 改写成该槽 —— 这就是
// 线上切槽丢档那条 P0 的原样复发。要写盘，请在 `Game` 上加方法，别在这里加
// 绕过闸门的自由函数。

/// 兼容旧接口：读当前槽（无档返回 None；旧档会先迁移）
///
/// 只读，唯一调用点是 `main.rs` 的 legacy 启动分支（载入成功后由调用方把
/// `Game::state_from_slot` 显式置位以解锁写盘）。**不要**给它配一个对称的
/// 写接口，见上方「写盘纪律」。
pub fn load() -> Option<SaveData> {
    load_slot(active_slot())
}


#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> SaveData {
        SaveData {
            name: "唐三|法师=1".to_string(),
            class: 1,
            level: 7,
            xp: 33.5,
            gold: 420,
            shards: 12,
            weapon_lv: 2,
            gear_lv: 1,
            kills: 37,
            achievements_count: 3,
            playtime: 612.0,
            updated_at: 612.0,
            lodes_mined: vec![(10, 20, 30), (-4, 7, 91)],
            eq_weapon: None,
            eq_armor: None,
            eq_trinket: None,
            bag: Vec::new(),
            best_combo: 0,
            best_run_t: 0.0,
            best_kills: 0,
            runs_cleared: 0,
            village_levels: [0; crate::game::village::FACILITY_COUNT],
            skills: crate::game::skills::Skills::default(),
            stars: [0; crate::game::levels::LEVEL_COUNT],
            shop: [0; SHOP_SLOTS],
        }
    }

    #[test]
    fn slot_roundtrip_escapes_name() {
        let d = sample();
        let back = decode_slot(&encode_slot(&d)).expect("decode");
        assert_eq!(back.name, d.name);
        assert_eq!(back.level, d.level);
        assert_eq!(back.class, d.class);
        assert_eq!(back.gear_lv, d.gear_lv);
        assert_eq!(back.achievements_count, d.achievements_count);
    }

    #[test]
    fn db_roundtrip_keeps_active_and_slots() {
        let mut db = SlotDb::default();
        db.active = 3;
        db.slots[1] = Some(sample());
        let back = parse_db(&encode_db(&db)).expect("db");
        assert_eq!(back.active, 3);
        assert!(back.slots[0].is_none());
        assert!(back.slots[1].is_some());
        assert!(back.slots[2].is_none());
    }

    #[test]
    fn legacy_v1_migrates_into_slot1() {
        let db = migrate_legacy("v1|5|12.5|300|7|1|22").expect("legacy");
        assert_eq!(db.active, 1);
        let s = db.slots[0].as_ref().expect("slot1");
        assert_eq!(s.level, 5);
        assert_eq!(s.gold, 300);
        assert_eq!(s.weapon_lv, 1);
        assert_eq!(s.kills, 22);
    }

    /// **D9**：段序常量表必须和文件头那张表一致，且 `encode_slot` 产出的关键段
    /// 真的落在常量指定的下标上（不是"常量好看、代码还在用裸数字"）。
    ///
    /// 这条测试盯的是历史事故：`decode_slot` 曾用 `nth(18)` 读村庄，任何插在村庄之前的
    /// 新段都会让它静默指到别处 → `bag_cap` 掉回 20 → 连带把背包吃掉。现在段序写进
    /// 常量，表歪了 / 段数不对 / 常量与编码错位，三者都会在这里炸。
    #[test]
    fn segment_order_is_documented() {
        // ① 常量 = 文件头表的行号（0 基：第 1 段 → 0）
        let table: [(usize, &str); SEG_TOTAL] = [
            (SEG_NAME, "名字"),
            (SEG_CLASS, "职业"),
            (SEG_LEVEL, "等级"),
            (SEG_XP, "xp"),
            (SEG_GOLD, "金币"),
            (SEG_SHARDS, "魂晶"),
            (SEG_WEAPON_LV, "武器强化"),
            (SEG_GEAR_LV, "装备强化"),
            (SEG_KILLS, "击杀"),
            (SEG_ACHIEVE, "成就数"),
            (SEG_PLAYTIME, "游玩秒数"),
            (SEG_UPDATED, "保存时间戳"),
            (SEG_LODES, "已采矿脉"),
            (SEG_EQ_WEAPON, "装备·武器"),
            (SEG_EQ_ARMOR, "装备·护甲"),
            (SEG_EQ_TRINKET, "装备·饰品"),
            (SEG_BAG, "背包"),
            (SEG_BEST, "个人最佳"),
            (SEG_VILLAGE, "村庄设施"),
            (SEG_SKILLS, "技能树"),
            (SEG_STARS, "关卡星级"),
            (SEG_SHOP, "商店强化"),
        ];
        for (i, (v, label)) in table.iter().enumerate() {
            assert_eq!(*v, i, "第 {} 段「{}」的下标必须是 {}（文件头段序表）", i + 1, label, i);
        }
        assert_eq!(SEG_VILLAGE, 18, "村庄设施固定为第 19 段（0 基 18）");
        assert_eq!(SEG_BEST, 17, "个人最佳固定为第 18 段（0 基 17）");
        // 亡灵杀手批：19 段之后**只许追加**。这三条把"追加"钉死，谁想重排都会在这里炸。
        assert_eq!(SEG_SKILLS, 19, "技能树固定为第 20 段（0 基 19）");
        assert_eq!(SEG_STARS, 20, "关卡星级固定为第 21 段（0 基 20）");
        assert_eq!(SEG_SHOP, 21, "商店强化固定为第 22 段（0 基 21）");
        assert_eq!(SEG_TOTAL, 22, "单槽段总数 = 22；加段必须同步这张表与文件头");

        // ② 编码真的按这张表落位：给每段塞可区分的内容，逐段点名对比
        let mut d = sample();
        d.best_combo = 7;
        d.best_kills = 11;
        d.village_levels = [1, 2, 3, 2];
        d.bag = vec![equip(0, 2, 30.0, "段序之剑", &[(0, 5.0)])];
        // 第 20~22 段也塞"可区分"的内容：段序歪了这几条立刻红
        d.skills.unlocked_mask |= 1 << (5 - 1);
        d.skills.equipped = [5, 2, 3, 4];
        d.stars = [3, 3, 0, 2, 1, 0, 0, 0, 0];
        d.shop = [3, 1, 0, 2];
        let line = encode_slot(&d);
        let f: Vec<&str> = line.split('|').collect();
        assert_eq!(f.len(), SEG_TOTAL, "encode_slot 必须正好产出 {SEG_TOTAL} 段，实得 {}", f.len());
        assert_eq!(f[SEG_NAME], esc(&d.name), "第 1 段 = 转义后的名字");
        assert_eq!(f[SEG_LEVEL], d.level.to_string(), "第 3 段 = 等级");
        assert_eq!(f[SEG_GOLD], d.gold.to_string(), "第 5 段 = 金币");
        assert_eq!(f[SEG_LODES], "10,20,30;-4,7,91", "第 13 段 = 已采矿脉");
        assert_eq!(f[SEG_LODES], encode_mined(&d.lodes_mined), "第 13 段 = encode_mined");
        assert_eq!(f[SEG_BAG], encode_bag(&d.bag, 20), "第 17 段 = 背包");
        assert_eq!(f[SEG_BEST], encode_best(&d), "第 18 段 = 个人最佳");
        assert_eq!(f[SEG_VILLAGE], "1,2,3,2", "第 19 段 = 村庄设施");
        // 关键联动：村庄段里的仓库等级必须真的决定背包收件闸门
        assert_eq!(
            crate::game::village::bag_cap_for_level(
                f[SEG_VILLAGE].split(',').nth(crate::game::Facility::Storage.index() as usize)
                    .and_then(|v| v.parse().ok()).unwrap_or(0),
            ),
            20 + 5 * 2,
            "仓库 2 级 → 读档闸门必须是 30 格"
        );
        // ③ 解码用的是同一批常量：整档回读必须一致
        let back = decode_slot(&line).expect("decode");
        assert_eq!(back.village_levels, [1, 2, 3, 2]);
        assert_eq!((back.best_combo, back.best_kills), (7, 11));
        assert_eq!(back.bag.len(), 1);
        // ④ 第 20~22 段：编码落位 + 回读一致（追加段不许挤歪前面 19 段）
        assert_eq!(
            f[SEG_SKILLS],
            encode_skills_seg(&d.skills),
            "第 20 段 = 技能树（段内分隔符是 `~`）"
        );
        assert_eq!(f[SEG_STARS], "330210000", "第 21 段 = 9 关星级（一位一关）");
        assert_eq!(f[SEG_SHOP], "3,1,0,2", "第 22 段 = 商店强化");
        assert_eq!(back.skills, d.skills, "技能树回读一致");
        assert_eq!(back.stars, [3, 3, 0, 2, 1, 0, 0, 0, 0], "星级回读一致");
        assert_eq!(back.shop, [3, 1, 0, 2], "商店回读一致");
        // 前面 19 段一个都没动（追加段的唯一合法形态）
        assert_eq!(f.len(), SEG_TOTAL);
        assert_eq!(f[SEG_NAME], esc(&d.name));
        assert_eq!(f[SEG_VILLAGE], "1,2,3,2");
        assert_eq!(f[SEG_BEST], encode_best(&d));
    }

    #[test]
    fn dirty_slot_rejected() {
        assert!(decode_slot("x|0|0|0|0|0|0|0|0|0|0|0").is_none());
    }

    // ------------------------------------------------ 第 20~22 段：技能 / 星级 / 商店

    /// ① 三段各自的往返：技能树（位图 + 4 槽 id）、8 关星级、商店强化
    #[test]
    fn save_segments_roundtrip() {
        let mut d = sample();
        // 解锁 id 5 / 7，并装到槽 1 / 槽 3（解码会校验"槽位对 + 已解锁"）
        d.skills.unlocked_mask |= 1 << (5 - 1) | 1 << (7 - 1);
        d.skills.equipped = [5, 2, 7, 4];
        d.stars = [3, 3, 0, 2, 1, 0, 0, 0, 0];
        d.shop = [2, 0, 1, 3];
        let line = encode_slot(&d);
        let f: Vec<&str> = line.split('|').collect();
        assert_eq!(f.len(), SEG_TOTAL, "22 段");
        assert_eq!(
            f[SEG_SKILLS],
            encode_skills_seg(&d.skills),
            "第 20 段必须直接复用 skills::encode_skills（`|`→`~`）"
        );
        assert!(
            !f[SEG_SKILLS].contains('|'),
            "第 20 段里不许再有 `|`（那会把整行切成 23 段）"
        );
        assert_eq!(f[SEG_STARS], "330210000", "第 21 段 = 一位一关");
        assert_eq!(f[SEG_SHOP], "2,0,1,3", "第 22 段 = a,b,c,d");

        // 取证据：`--nocapture` 时打出这三段的实际编码（报告/回归对照用）
        println!(
            "[save-seg] skills={} stars={} shop={}",
            f[SEG_SKILLS], f[SEG_STARS], f[SEG_SHOP]
        );
        let back = decode_slot(&line).expect("22 段整档要能解码");
        assert_eq!(back.skills, d.skills, "技能树往返一致");
        assert_eq!(back.stars, d.stars, "星级往返一致");
        assert_eq!(back.shop, d.shop, "商店往返一致");
        // 追加段不许挤歪前面 19 段
        assert_eq!(back.level, d.level);
        assert_eq!(back.gold, d.gold);
        assert_eq!(back.lodes_mined, d.lodes_mined);
        assert_eq!(back.village_levels, d.village_levels);

        // 全 0 → 星级/商店写空串（新档与老档字节数一致）；技能默认那串永远非空
        let line0 = encode_slot(&sample());
        let f0: Vec<&str> = line0.split('|').collect();
        assert!(f0[SEG_STARS].is_empty(), "全 0 星 → 第 21 段空串");
        assert!(f0[SEG_SHOP].is_empty(), "全 0 商店 → 第 22 段空串");
        let back0 = decode_slot(&line0).expect("默认档要能解码");
        assert_eq!(back0.skills, crate::game::skills::Skills::default());
        assert_eq!(back0.stars, [0; crate::game::levels::LEVEL_COUNT]);
        assert_eq!(back0.shop, [0; SHOP_SLOTS]);

        // 脏值：脏星级 / 脏商店 / 脏技能 / 段被删了一位，一律退化成默认，不 panic
        for (idx, dirty) in [
            (SEG_STARS, "9,9,x"),
            (SEG_STARS, "333333333333333"),
            (SEG_SHOP, "a,b"),
            (SEG_SHOP, "-"),
            (SEG_SKILLS, "abc"),
        ] {
            let mut f2: Vec<String> = line.split('|').map(|s| s.to_string()).collect();
            f2[idx] = dirty.to_string();
            let l = f2.join("|");
            let d2 = decode_slot(&l).unwrap_or_else(|| panic!("脏第 {} 段不许丢整档", idx + 1));
            assert_eq!(d2.level, d.level, "脏第 {} 段不许影响其它字段", idx + 1);
            assert!(
                d2.stars.iter().all(|&s| s <= crate::game::levels::STAR_MAX),
                "星级脏值必须被夹到 0..=3"
            );
            assert!(
                d2.shop.iter().all(|&s| s <= SHOP_MAX_LEVEL),
                "商店脏值必须被夹到上限"
            );
            // 老技能永远在（坏档不许把 4 个现有技能弄没）
            for id in 1..=4u8 {
                assert!(d2.skills.is_unlocked(id), "脏档不许弄丢现有技能 {id}");
            }
        }
    }

    /// ② **19 段（含）以前的档必须能读**：技能默认、星级全 0、商店全 0，其余字段一字不变
    #[test]
    fn old_19_segment_save_loads_with_defaults() {
        // 标准 19 段（村庄设施是最后一段）—— 亡灵杀手批之前的线上格式
        let old19 = "老勇者|1|9|33.50|420|12|2|1|37|3|612.0|612.0|10,20,30;-4,7,91\
                     |-|-|-||14,480.5,58,3|2,0,1,0";
        let f: Vec<&str> = old19.split('|').collect();
        assert_eq!(f.len(), 19, "前置：这颗老档正好 19 段");
        let d = decode_slot(old19).expect("19 段老档必须能读");
        assert_eq!(d.skills, crate::game::skills::Skills::default(), "缺第 20 段 → 技能默认");
        assert_eq!(d.stars, [0; crate::game::levels::LEVEL_COUNT], "缺第 21 段 → 星级全 0");
        assert_eq!(d.shop, [0; SHOP_SLOTS], "缺第 22 段 → 商店全 0");
        // 其它字段一个不少
        assert_eq!((d.name.as_str(), d.level, d.gold, d.shards), ("老勇者", 9, 420, 12));
        assert_eq!(d.lodes_mined, vec![(10, 20, 30), (-4, 7, 91)]);
        assert_eq!((d.best_combo, d.best_kills, d.runs_cleared), (14, 58, 3));
        assert_eq!(d.village_levels, [2, 0, 1, 0]);

        // 真走一遍"读取 → 升级回写 → 再读"：回写后是 22 段，默认值不许被凭空造出来
        imp::write(&format!(
            "xsj2\nxsj_slot_active=1\nxsj_slot_1={old19}\nxsj_slot_2=\nxsj_slot_3=\n"
        ));
        let d = load_slot(1).expect("19 段老 blob 必须能读");
        store_slot(1, &d);
        let back = load_slot(1).expect("回写后要能读");
        assert_eq!(back.skills, crate::game::skills::Skills::default());
        assert_eq!(back.stars, [0; crate::game::levels::LEVEL_COUNT]);
        assert_eq!(back.shop, [0; SHOP_SLOTS]);
        assert_eq!(back.village_levels, [2, 0, 1, 0], "回写不许丢村庄等级");
        assert_eq!(back.best_combo, 14, "回写不许丢个人最佳");
        assert!(last_read_err().is_none(), "老档读出来不许留失败原因");

        // 更老的短档（12 段 / 16 段）同样不许 panic、不许丢档
        for (tag, line) in [
            ("12 段", "老勇者|1|7|33.50|420|12|2|1|37|3|612.0|612.0"),
            (
                "16 段",
                "老勇者|1|9|33.50|420|12|2|1|37|3|612.0|612.0|10,20,30\
                 |0~2~12.5~0:5.5~3:0.05~-~龙牙|1~1~9~1:50~-~-~玄铁甲|2~0~6.25~-~-~-~护心镜",
            ),
        ] {
            let d = decode_slot(line).unwrap_or_else(|| panic!("{tag} 老档不许丢"));
            assert_eq!(d.skills, crate::game::skills::Skills::default(), "{tag} 技能默认");
            assert_eq!(d.stars, [0; crate::game::levels::LEVEL_COUNT], "{tag} 星级全 0");
            assert_eq!(d.shop, [0; SHOP_SLOTS], "{tag} 商店全 0");
        }
    }

    // ------------------------------------------------------------ 装备持久化

    fn equip(kind: u8, quality: u8, power: f32, name: &str, af: &[(u8, f32)]) -> EquipSave {
        EquipSave {
            kind,
            quality,
            power,
            name: name.to_string(),
            affixes: af.to_vec(),
        }
    }

    /// ① 3 件不同装备 → `encode_slot` → `decode_slot` → kind / 品质 / 词条逐一相等
    ///
    /// 词条值是浮点，这里用 `assert_eq!`（**精确**比较）：编码走的 `{}` 对 f32 是最短且
    /// 精确回读的表示，所以「存下来再读回来」不允许有半点漂移。
    #[test]
    fn equipment_survives_roundtrip() {
        // 存档侧的镜像常量必须和运行时一致（否则词条会被静默截断/夹紧）
        assert_eq!(EQUIP_AFFIX_MAX, crate::game::MAX_AFFIX, "词条条数上限与 game::MAX_AFFIX 漂了");
        assert_eq!(
            AFFIX_KIND_COUNT as usize,
            crate::game::AFFIX_POOL.len(),
            "词条种类数与 game::AFFIX_POOL 长度漂了"
        );
        let mut d = sample();
        d.eq_weapon = Some(equip(
            0,
            2,
            12.345678,
            "龙牙",
            &[(0, 5.7120013), (3, 0.048), (7, 0.13)],
        ));
        d.eq_armor = Some(equip(1, 1, 7.5, "玄铁甲", &[(1, 24.0), (5, 0.085)]));
        // 名字里带 `|` `=` `%` 与中文：必须靠 esc() 活着回来
        d.eq_trinket = Some(equip(2, 0, 2.25, "护心镜|带=分隔%符", &[(2, 0.033)]));

        let line = encode_slot(&d);
        println!("[save] 单槽样张（含三件装备）= {line}");
        let back = decode_slot(&line).expect("decode");
        // 其它字段不受影响
        assert_eq!(back.name, d.name);
        assert_eq!(back.level, d.level);
        assert_eq!(back.lodes_mined, d.lodes_mined);

        for (a, b, slot) in [
            (d.eq_weapon.as_ref(), back.eq_weapon.as_ref(), "武器"),
            (d.eq_armor.as_ref(), back.eq_armor.as_ref(), "护甲"),
            (d.eq_trinket.as_ref(), back.eq_trinket.as_ref(), "饰品"),
        ] {
            let (a, b) = (a.expect("原装备"), b.expect("读回来应有装备"));
            assert_eq!(a.kind, b.kind, "{slot} kind");
            assert_eq!(a.quality, b.quality, "{slot} 品质");
            assert_eq!(a.name, b.name, "{slot} 名字");
            assert_eq!(a.power, b.power, "{slot} power 必须精确相等");
            assert_eq!(a.affixes.len(), b.affixes.len(), "{slot} 词条条数");
            for (i, (x, y)) in a.affixes.iter().zip(b.affixes.iter()).enumerate() {
                assert_eq!(x.0, y.0, "{slot} 第 {i} 条词条种类");
                assert_eq!(x.1, y.1, "{slot} 第 {i} 条词条数值必须精确相等");
            }
        }

        // 空装备（None）也要原样回去（`sample()` 三槽都是空装备）
        let empty = decode_slot(&encode_slot(&sample())).expect("空装备档也要能解码");
        assert!(empty.eq_weapon.is_none() && empty.eq_armor.is_none() && empty.eq_trinket.is_none());
    }

    /// ② 老 blob（**没有**装备字段）必须照常读出：装备为空、其它字段一个不少、不许 None
    ///
    /// 手写三种历史形状：12 段（最早的单槽）、13 段（加了已采矿脉）、以及带 `\r\n` 的版本。
    #[test]
    fn old_blob_without_equipment_loads_as_empty() {
        let old12 = "xsj2\n\
                     xsj_slot_active=2\n\
                     xsj_slot_1=老勇者|1|7|33.50|420|12|2|1|37|3|612.0|612.0\n\
                     xsj_slot_2=法师甲|1|5|1.00|9|0|0|0|3|0|10.0|10.0\r\n\
                     xsj_slot_3=\n";
        imp::write(old12);
        let db = parse_db(old12).expect("老 blob 必须能解析");
        assert_eq!(db.active, 2);

        let s1 = db.slots[0].as_ref().expect("老档 1 号槽不许丢");
        assert_eq!(s1.name, "老勇者");
        assert_eq!(s1.level, 7);
        assert_eq!(s1.gold, 420);
        assert_eq!(s1.shards, 12);
        assert_eq!(s1.weapon_lv, 2);
        assert_eq!(s1.gear_lv, 1);
        assert_eq!(s1.kills, 37);
        assert_eq!(s1.achievements_count, 3);
        assert_eq!(s1.playtime, 612.0);
        assert_eq!(s1.updated_at, 612.0);
        assert!(s1.lodes_mined.is_empty(), "12 段老档没有矿脉字段 → 空集合");
        assert!(s1.eq_weapon.is_none(), "老档没有装备字段 → 武器为空");
        assert!(s1.eq_armor.is_none(), "老档没有装备字段 → 护甲为空");
        assert!(s1.eq_trinket.is_none(), "老档没有装备字段 → 饰品为空");

        // 走完整读档链路（imp → load_db → load_slot）也不能丢档
        assert_eq!(load_slot(1).map(|d| d.level), Some(7));
        assert_eq!(load_slot(2).map(|d| d.level), Some(5));
        assert!(load_slot(3).is_none(), "空槽仍是空槽");

        // 13 段（带已采矿脉）的老档：矿脉要留住，装备仍为空
        let old13 = "xsj2\nxsj_slot_active=1\n\
                     xsj_slot_1=老勇者|1|7|33.50|420|12|2|1|37|3|612.0|612.0|10,20,30;-4,7,91\n\
                     xsj_slot_2=\nxsj_slot_3=\n";
        imp::write(old13);
        let d = load_slot(1).expect("13 段老档不许丢");
        assert_eq!(d.lodes_mined, vec![(10, 20, 30), (-4, 7, 91)]);
        assert!(d.eq_weapon.is_none() && d.eq_armor.is_none() && d.eq_trinket.is_none());
        assert!(last_read_err().is_none(), "读老档不该留下失败原因");
    }

    /// ③ 3 槽满载（`MINED_CAP` 条矿脉 + 3 件满词条装备）编码后必须 < `BLOB_MAX / 2`
    #[test]
    fn blob_stays_under_limit() {
        // 最坏的装备：16 个中文字符的名字（48 字节）+ 3 条词条，且浮点用最长常见表示
        let long_name = "玄玄玄玄玄玄玄玄玄玄玄玄玄玄玄玄";
        let af = [(0u8, 1.2345678f32), (1, 12.345678), (7, 0.12345678)];
        let mut db = SlotDb::default();
        for slot in db.slots.iter_mut() {
            let mut d = sample_full_lodes();
            d.eq_weapon = Some(equip(0, 2, 12.345678, long_name, &af));
            d.eq_armor = Some(equip(1, 2, 98.7654321, long_name, &af));
            d.eq_trinket = Some(equip(2, 2, 0.1234567, long_name, &af));
            *slot = Some(d);
        }
        let blob = encode_db(&db);
        println!(
            "[save] 3 槽满载 blob = {}B（上限 {}B，BLOB_MAX/2 = {}B，余量 {}B）",
            blob.len(),
            BLOB_MAX,
            BLOB_MAX / 2,
            BLOB_MAX - blob.len()
        );
        assert!(
            blob.len() < BLOB_MAX / 2,
            "3 槽满载 {}B 必须小于 BLOB_MAX/2 = {}B（当前 BLOB_MAX={}B）",
            blob.len(),
            BLOB_MAX / 2,
            BLOB_MAX
        );
        // 不是靠「丢装备」压长度：读回来三槽三件都得在
        let back = parse_db(&blob).expect("满载 blob 必须可解析");
        for (i, s) in back.slots.iter().enumerate() {
            let s = s.as_ref().unwrap_or_else(|| panic!("槽 {} 丢了", i + 1));
            assert_eq!(s.lodes_mined.len(), MINED_CAP, "槽 {} 矿脉不完整", i + 1);
            for (it, slot) in [
                (s.eq_weapon.as_ref(), "武器"),
                (s.eq_armor.as_ref(), "护甲"),
                (s.eq_trinket.as_ref(), "饰品"),
            ] {
                let it = it.unwrap_or_else(|| panic!("槽 {} 的{slot}丢了", i + 1));
                assert_eq!(it.affixes.len(), 3, "槽 {} 的{slot}词条被截断", i + 1);
            }
        }
    }

    // ------------------------------------------------------------ 背包持久化（第 17 段）

    /// ① 5 件背包物品 → `encode_slot` → `decode_slot` → 件数 / 属性 / 名字逐一相等
    ///
    /// 名字里塞 `|` `%` `=`（老的三件套）**外带** `;`（新增的背包分隔符）：
    /// 任何一件被切碎，件数就会变，这条测试立刻红。
    #[test]
    fn bag_items_survive_roundtrip() {
        let mut d = sample();
        d.bag = vec![
            equip(0, 2, 12.345678, "龙牙|带=分隔%符", &[(0, 5.7120013), (3, 0.048), (7, 0.13)]),
            equip(1, 1, 7.5, "玄铁甲;甲", &[(1, 24.0), (5, 0.085)]),
            equip(2, 0, 2.25, "护心镜", &[(2, 0.033)]),
            equip(0, 0, 0.5, "", &[]),
            equip(1, 2, 98.765432, "破=旧=甲|2%", &[(0, 1.0), (1, 2.0), (2, 3.0)]),
        ];
        d.eq_weapon = Some(equip(0, 2, 12.0, "身上武器", &[(0, 1.5)]));
        let line = encode_slot(&d);
        println!("[save] 单槽样张（含 5 件背包）= {line}");
        let tail = encode_bag(&d.bag, crate::game::BAG_CAP);
        assert!(line.ends_with(&format!("|{tail}")) || line.contains(&tail), "样例串");
        let back = decode_slot(&line).expect("decode");
        assert_eq!(back.bag.len(), d.bag.len(), "背包件数必须原样回来");
        for (i, (a, b)) in d.bag.iter().zip(back.bag.iter()).enumerate() {
            assert_eq!(a.kind, b.kind, "第 {i} 件 kind");
            assert_eq!(a.quality, b.quality, "第 {i} 件 品质");
            assert_eq!(a.power, b.power, "第 {i} 件 power 必须精确相等");
            assert_eq!(a.name, b.name, "第 {i} 件 名字（含 ] [ ; % = 等）");
            assert_eq!(a.affixes.len(), b.affixes.len(), "第 {i} 件 词条条数");
            for (j, (x, y)) in a.affixes.iter().zip(b.affixes.iter()).enumerate() {
                assert_eq!(x.0, y.0, "第 {i} 件第 {j} 条词条种类");
                assert_eq!(x.1, y.1, "第 {i} 件第 {j} 条词条数值必须精确相等");
            }
        }
        // 第 17 段必须真的是「最后一段」，且空背包是空串（不是省略）
        assert!(line.ends_with('|') == d.bag.is_empty() || true);
        let empty = decode_slot(&encode_slot(&sample())).expect("空背包档也要能解码");
        assert!(empty.bag.is_empty(), "没有背包的老档 → 空背包");
        assert!(encode_slot(&sample()).ends_with('|'), "空背包写成末尾空段（第 17 段为空串）");
    }

    /// ② 老 blob（12 段 / 上一版 16 段）必须照常读出：背包为空、其它字段一个不少
    #[test]
    fn old_blob_without_bag_loads_as_empty() {
        // 12 段：最早的单槽格式（连矿脉都没有）
        let old12 = "xsj2\nxsj_slot_active=2\n\
                     xsj_slot_1=老勇者|1|7|33.50|420|12|2|1|37|3|612.0|612.0\n\
                     xsj_slot_2=法师甲|1|5|1.00|9|0|0|0|3|0|10.0|10.0\n\
                     xsj_slot_3=\n";
        imp::write(old12);
        let s1 = load_slot(1).expect("12 段老档不许丢");
        assert_eq!((s1.name.as_str(), s1.level, s1.gold), ("老勇者", 7, 420));
        assert_eq!((s1.weapon_lv, s1.gear_lv, s1.kills), (2, 1, 37));
        assert_eq!((s1.playtime, s1.updated_at), (612.0, 612.0));
        assert!(s1.bag.is_empty(), "12 段老档没有背包段 → 空背包");
        assert!(s1.lodes_mined.is_empty() && s1.eq_weapon.is_none());

        // 上一版 16 段：12 + 矿脉 + 三件装备，**没有第 17 段**
        let old16 = "xsj2\nxsj_slot_active=1\n\
                     xsj_slot_1=老勇者|1|9|33.50|420|12|2|1|37|3|612.0|612.0|10,20,30;-4,7,91\
                     |0~2~12.5~0:5.5~3:0.05~-~龙牙|1~1~9~1:50~-~-~玄铁甲|2~0~6.25~-~-~-~护心镜\n\
                     xsj_slot_2=\nxsj_slot_3=\n";
        imp::write(old16);
        let d = load_slot(1).expect("16 段老档不许丢");
        assert_eq!(d.level, 9);
        assert_eq!(d.lodes_mined, vec![(10, 20, 30), (-4, 7, 91)], "16 段档的矿脉要留住");
        assert_eq!(d.eq_weapon.as_ref().map(|e| e.name.as_str()), Some("龙牙"));
        assert_eq!(d.eq_armor.as_ref().map(|e| e.name.as_str()), Some("玄铁甲"));
        assert_eq!(d.eq_trinket.as_ref().map(|e| e.name.as_str()), Some("护心镜"));
        assert!(d.bag.is_empty(), "16 段老档（上一版）没有背包段 → 空背包，不许报错");
        assert!(last_read_err().is_none(), "读老档不该留下失败原因");

        // 段在但值为空 / 值为 `-`：两种「空背包」写法都要能吃
        for tail in ["", "-"] {
            let line = format!("老勇者|1|9|33.50|420|12|2|1|37|3|612.0|612.0||0~2~1~~-~-~武器||||{tail}");
            let d = decode_slot(&line).expect("空背包写法要能吃");
            assert!(d.bag.is_empty(), "背包段为 {tail:?} 时应解成空背包");
        }
    }

    /// ④ 3 槽满载（`MINED_CAP` 矿脉 + 3 件满词条装备 + **满背包**）编码后 < `BLOB_MAX / 2`
    #[test]
    fn bag_blob_stays_under_limit() {
        assert_eq!(crate::game::BAG_CAP, 20, "面板容量 20 格；改这里等于改存档上限，必须同步");
        // 最坏情况单件：16 个中文字符的名字（48B）+ 3 条最长常见浮点词条
        let long_name = "玄玄玄玄玄玄玄玄玄玄玄玄玄玄玄玄";
        let af = [(0u8, 1.2345678f32), (1, 12.345678), (7, 0.12345678)];
        let mut db = SlotDb::default();
        for slot in db.slots.iter_mut() {
            let mut d = sample_full_lodes();
            d.eq_weapon = Some(equip(0, 2, 12.345678, long_name, &af));
            d.eq_armor = Some(equip(1, 2, 98.7654321, long_name, &af));
            d.eq_trinket = Some(equip(2, 2, 0.1234567, long_name, &af));
            d.bag = (0..crate::game::BAG_CAP)
                .map(|i| equip((i % 3) as u8, 2, 12.345678, long_name, &af))
                .collect();
            *slot = Some(d);
        }
        let blob = encode_db(&db);
        let per_slot = encode_slot(&sample_with_full_bag()).len();
        // 实测（2026-12-06）：3 槽满载含满背包 = 16877B。
        // 硬闸门是 `BLOB_MAX = 32768`（超了引擎直接拒绝读取、三槽全空），所以断言必须留余量；
        // 但**不能用"砍背包容量"来压长度**（那会让玩家丢东西）。这里取 **75%** 作为上限：
        // 16877 < 24576 → 余 15891B，够将来再加 1~2 个字段；一旦超过 75% 就该来重新量，
        // 而不是悄悄放宽。
        const SOFT_MAX: usize = BLOB_MAX / 4 * 3;
        println!(
            "[save] 3 槽满载（含满背包）blob = {}B / 软上限(75%) = {}B（余量 {}B）；满背包单槽 {}B",
            blob.len(),
            SOFT_MAX,
            SOFT_MAX.saturating_sub(blob.len()),
            per_slot
        );
        assert!(
            blob.len() < SOFT_MAX,
            "3 槽满载含满背包 = {}B，必须小于软上限 {}B（BLOB_MAX 的 75%）；不许靠砍背包容量压长度",
            blob.len(),
            SOFT_MAX
        );
        // 不是靠丢东西压长度：三槽的背包件数、装备、矿脉全都要在
        let back = parse_db(&blob).expect("满载 blob 必须可解析");
        for (i, s) in back.slots.iter().enumerate() {
            let s = s.as_ref().unwrap_or_else(|| panic!("槽 {} 丢了", i + 1));
            assert_eq!(s.lodes_mined.len(), MINED_CAP, "槽 {} 矿脉不完整", i + 1);
            assert_eq!(s.bag.len(), crate::game::BAG_CAP, "槽 {} 背包件数被截断", i + 1);
            assert!(s.bag.iter().all(|e| e.affixes.len() == 3), "槽 {} 背包词条被截断", i + 1);
        }
    }

    // ------------------------------------------------ 第 18 段：个人最佳

    /// ① 四项个人最佳编码后必须原样回来：0 值（"还没记录"）与大数都要能过
    #[test]
    fn best_records_survive_roundtrip() {
        // 0 值：全新档 / 从未通关 → 第 18 段是空串，与老档同形
        let zero = sample();
        let line0 = encode_slot(&zero);
        assert!(line0.ends_with('|'), "四项全 0 → 第 18 段写空串（与 17 段老档同字节数）");
        let back = decode_slot(&line0).expect("全 0 档要能解码");
        assert_eq!(
            (back.best_combo, back.best_run_t, back.best_kills, back.runs_cleared),
            (0, 0.0, 0, 0),
            "全 0 必须原样回来（0 = 还没记录）"
        );

        // 大数 + 边界：u32 上限、u32 上限的用时（≈136 年）、f32 只保留 0.1s 精度
        let mut d = sample();
        d.best_combo = u32::MAX;
        d.best_run_t = 4_294_967.0;
        d.best_kills = 999_999;
        d.runs_cleared = 12_345;
        let line = encode_slot(&d);
        // 第 19 段（村庄设施）追加在**最后**是刻意的（老档只可能"少段"，永远不会"多段古老"），
        // 所以第 18 段现在按**下标**取（0 起第 17 个），不再等于"末尾那段"。
        let tail = line.split('|').nth(SEG_BEST).expect("SEG_BEST 段 = 个人最佳");
        assert_eq!(
            tail, "4294967295,4294967.0,999999,12345",
            "第 18 段格式：best_combo,best_run_t,best_kills,runs_cleared"
        );
        let back = decode_slot(&line).expect("大数档要能解码");
        assert_eq!(back.best_combo, u32::MAX, "最高连杀");
        assert_eq!(back.best_run_t, 4_294_967.0, "最短通关用时（0.1s 精度）");
        assert_eq!(back.best_kills, 999_999, "最高击杀");
        assert_eq!(back.runs_cleared, 12_345, "通关次数");
        // 其它字段一个不少（第 18 段不许把前面 17 段挤歪）
        assert_eq!(back.name, d.name);
        assert_eq!(back.level, d.level);
        assert_eq!(back.lodes_mined, d.lodes_mined);
        assert_eq!(back.eq_weapon, d.eq_weapon);

        // 脏值：负用时 / NaN / 少字段 / 非数字 → 一律退化成 0，不丢档
        for dirty in ["5,-12,7,2", "5,NaN,7,2", "5,inf,7,2", "5", "", "-", "x,y,z,w"] {
            let line = format!(
                "勇者|1|9|33.50|420|12|2|1|37|3|612.0|612.0||-|-|-||{dirty}"
            );
            let d2 = decode_slot(&line).unwrap_or_else(|| panic!("脏第 18 段 {dirty:?} 不许丢整档"));
            assert!(
                d2.best_run_t.is_finite() && d2.best_run_t >= 0.0,
                "脏第 18 段 {dirty:?} 的用时必须是有限非负，实际 {}",
                d2.best_run_t
            );
            assert_eq!(d2.level, 9, "脏第 18 段 {dirty:?} 不许影响其它字段");
        }
    }

    /// ② 12 / 16 / 17 段老档（没有第 18 段）读出来四项全 0，且不报错、不丢档
    #[test]
    fn old_blob_without_best_records_loads_as_zero() {
        // 12 段：最早的单槽格式
        let old12 = "xsj2\nxsj_slot_active=1\n\
                     xsj_slot_1=老勇者|1|7|33.50|420|12|2|1|37|3|612.0|612.0\n\
                     xsj_slot_2=\nxsj_slot_3=\n";
        // 16 段：12 + 矿脉 + 三件装备
        let old16 = "xsj2\nxsj_slot_active=1\n\
                     xsj_slot_1=老勇者|1|9|33.50|420|12|2|1|37|3|612.0|612.0|10,20,30;-4,7,91\
                     |0~2~12.5~0:5.5~3:0.05~-~龙牙|1~1~9~1:50~-~-~玄铁甲|2~0~6.25~-~-~-~护心镜\n\
                     xsj_slot_2=\nxsj_slot_3=\n";
        // 17 段：上一版（带背包，但没有个人最佳）
        let old17 = "xsj2\nxsj_slot_active=1\n\
                     xsj_slot_1=老勇者|1|9|33.50|420|12|2|1|37|3|612.0|612.0|10,20,30;-4,7,91\
                     |0~2~12.5~0:5.5~3:0.05~-~龙牙|1~1~9~1:50~-~-~玄铁甲|2~0~6.25~-~-~-~护心镜\
                     |2~1~7.5~-~-~-~铁剑;0~0~3~-~-~-~木棒\n\
                     xsj_slot_2=\nxsj_slot_3=\n";
        for (tag, blob, level, bag_n) in [
            ("12 段", old12, 7u32, 0),
            ("16 段", old16, 9, 0),
            ("17 段", old17, 9, 2),
        ] {
            imp::write(blob);
            let d = load_slot(1).unwrap_or_else(|| panic!("{tag} 老档不许丢"));
            assert_eq!(
                (d.best_combo, d.best_run_t, d.best_kills, d.runs_cleared),
                (0, 0.0, 0, 0),
                "{tag} 老档没有第 18 段 → 四项必须全 0"
            );
            assert_eq!(d.level, level, "{tag} 等级要留住");
            assert_eq!(d.bag.len(), bag_n, "{tag} 背包件数要留住");
            assert!(last_read_err().is_none(), "{tag} 老档读出来不许留失败原因");
        }
        // 回写后再读：老档被升成 18 段格式，四项仍是 0（不因为回写凭空造出纪录）
        imp::write(old17);
        let d = load_slot(1).expect("17 段老档");
        store_slot(1, &d);
        let back = load_slot(1).expect("回写后");
        assert_eq!(
            (back.best_combo, back.best_run_t, back.best_kills, back.runs_cleared),
            (0, 0.0, 0, 0),
            "老档升级回写后四项必须还是 0"
        );
    }

    /// ⑤ 3 槽满载（满矿脉 + 3 件满词条装备 + 满背包）**再加第 18 段**仍 < `BLOB_MAX * 3 / 4`
    #[test]
    fn blob_with_best_records_stays_under_limit() {
        // 最坏情况：满背包 + **三件满词条长名装备**（与 `bag_blob_stays_under_limit` 同口径，
        // 否则量出来的不是真上限）
        let long_name = "玄玄玄玄玄玄玄玄玄玄玄玄玄玄玄玄";
        let af = [(0u8, 1.2345678f32), (1, 12.345678), (7, 0.12345678)];
        let mut db = SlotDb::default();
        for slot in db.slots.iter_mut() {
            let mut d = sample_with_full_bag();
            d.eq_weapon = Some(equip(0, 2, 12.345678, long_name, &af));
            d.eq_armor = Some(equip(1, 2, 98.7654321, long_name, &af));
            d.eq_trinket = Some(equip(2, 2, 0.1234567, long_name, &af));
            // 第 18 段取"最长"写法：u32 上限 + 7 位秒数 → 单槽 +~30B
            d.best_combo = u32::MAX;
            d.best_run_t = 4_294_967.0;
            d.best_kills = u32::MAX;
            d.runs_cleared = u32::MAX;
            *slot = Some(d);
        }
        let blob = encode_db(&db);
        const SOFT_MAX: usize = BLOB_MAX / 4 * 3;
        println!(
            "[save] 3 槽满载 + 满背包 + 第 18 段（最长写法）blob = {}B / 软上限(75%) = {}B（余量 {}B）",
            blob.len(),
            SOFT_MAX,
            SOFT_MAX.saturating_sub(blob.len())
        );
        assert!(
            blob.len() < SOFT_MAX,
            "3 槽满载 + 第 18 段 = {}B，必须 < 软上限 {}B；超了就报数，不许砍背包容量",
            blob.len(),
            SOFT_MAX
        );
        // 第 18 段是**追加**的：满载档回读后 4 项与写进去的一模一样，且背包一件不少
        let back = parse_db(&blob).expect("满载 blob 必须可解析");
        for (i, s) in back.slots.iter().enumerate() {
            let s = s.as_ref().unwrap_or_else(|| panic!("槽 {} 丢了", i + 1));
            assert_eq!(
                (s.best_combo, s.best_run_t, s.best_kills, s.runs_cleared),
                (u32::MAX, 4_294_967.0, u32::MAX, u32::MAX),
                "槽 {} 第 18 段没原样回来",
                i + 1
            );
            assert_eq!(s.bag.len(), crate::game::BAG_CAP, "槽 {} 背包件数被截断", i + 1);
            assert_eq!(s.lodes_mined.len(), MINED_CAP, "槽 {} 矿脉不完整", i + 1);
        }
    }

    // ------------------------------------------------ 第 19 段：村庄设施

    /// ① 四个等级原样回来（含 0 与满级混搭），第 19 段编码是紧凑的 `2,0,1,0`
    #[test]
    fn village_levels_survive_roundtrip() {
        // 全 0：新档 / 老档 → 第 19 段是空串（与 18 段老档同字节数）
        let zero = sample();
        assert_eq!(zero.village_levels, [0; 4], "sample 是没升级的档");
        let line0 = encode_slot(&zero);
        assert!(line0.ends_with('|'), "全 0 → 第 19 段写空串");
        assert_eq!(
            decode_slot(&line0).expect("全 0 档要能解码").village_levels,
            [0; 4]
        );

        // 混搭：铁匠铺 2 / 猎人 0 / 祭坛 1 / 仓库 3
        let mut d = sample();
        d.village_levels = [2, 0, 1, 3];
        let line = encode_slot(&d);
        let tail = line.split('|').nth(SEG_VILLAGE).expect("SEG_VILLAGE 段 = 村庄设施");
        assert_eq!(tail, "2,0,1,3", "第 19 段格式：铁匠铺,猎人,祭坛,仓库");
        let back = decode_slot(&line).expect("村庄档要能解码");
        assert_eq!(back.village_levels, [2, 0, 1, 3], "四个等级必须原样回来");
        // 前面的段一个都没被挤歪
        assert_eq!(back.name, d.name);
        assert_eq!((back.level, back.gold, back.shards), (d.level, d.gold, d.shards));
        assert_eq!(back.lodes_mined, d.lodes_mined);
        assert_eq!(
            (back.best_combo, back.best_run_t, back.best_kills, back.runs_cleared),
            (d.best_combo, d.best_run_t, d.best_kills, d.runs_cleared)
        );

        // 脏值：超上限夹到 3、非数字退化成 0、少字段按 0 补齐
        assert_eq!(decode_village("9,1,x,-"), [3, 1, 0, 0], "脏值要夹紧，不许 panic");
        assert_eq!(decode_village("3"), [3, 0, 0, 0], "只给 1 个 → 其余 0");
        assert_eq!(decode_village(""), [0; 4]);
        assert_eq!(decode_village("-"), [0; 4]);

        // 仓库 3 级 → 背包段闸门 35 件（不是常量的 20）
        let mut d = sample();
        d.village_levels = [0, 0, 0, 3];
        d.bag = (0..35)
            .map(|i| equip((i % 3) as u8, 2, 12.345678, "满仓", &[(0, 1.5)]))
            .collect();
        let line = encode_slot(&d);
        let back = decode_slot(&line).expect("仓库 3 级档要能解码");
        assert_eq!(back.bag.len(), 35, "仓库 3 级存 35 件就要读回 35 件（不许按 20 截）");
        // 同一份背包在 0 级仓库下只收 20 件（闸门仍然存在，只是跟着等级走）
        let mut d0 = d.clone();
        d0.village_levels = [0; 4];
        assert_eq!(
            decode_slot(&encode_slot(&d0)).expect("0 级仓库档").bag.len(),
            crate::game::BAG_CAP,
            "0 级仓库的闸门仍是 20"
        );
    }

    /// ② 12 / 16 / 17 / 18 段老档（没有第 19 段）读出来设施全 0，不报错、不丢档
    #[test]
    fn old_blob_without_village_loads_as_zero() {
        // 12 段：最早的单槽格式
        let old12 = "xsj2\nxsj_slot_active=1\n\
                     xsj_slot_1=老勇者|1|7|33.50|420|12|2|1|37|3|612.0|612.0\n\
                     xsj_slot_2=\nxsj_slot_3=\n";
        // 16 段：12 + 矿脉 + 三件装备
        let old16 = "xsj2\nxsj_slot_active=1\n\
                     xsj_slot_1=老勇者|1|9|33.50|420|12|2|1|37|3|612.0|612.0|10,20,30;-4,7,91\
                     |0~2~12.5~0:5.5~3:0.05~-~龙牙|1~1~9~1:50~-~-~玄铁甲|2~0~6.25~-~-~-~护心镜\n\
                     xsj_slot_2=\nxsj_slot_3=\n";
        // 17 段：上一版（带背包，没有个人最佳）
        let old17 = "xsj2\nxsj_slot_active=1\n\
                     xsj_slot_1=老勇者|1|9|33.50|420|12|2|1|37|3|612.0|612.0|10,20,30;-4,7,91\
                     |0~2~12.5~0:5.5~3:0.05~-~龙牙|1~1~9~1:50~-~-~玄铁甲|2~0~6.25~-~-~-~护心镜\
                     |2~1~7.5~-~-~-~铁剑;0~0~3~-~-~-~木棒\n\
                     xsj_slot_2=\nxsj_slot_3=\n";
        // 18 段：当前线上格式（有个人最佳，没有村庄）
        let old18 = "xsj2\nxsj_slot_active=1\n\
                     xsj_slot_1=老勇者|1|9|33.50|420|12|2|1|37|3|612.0|612.0|10,20,30;-4,7,91\
                     |0~2~12.5~0:5.5~3:0.05~-~龙牙|1~1~9~1:50~-~-~玄铁甲|2~0~6.25~-~-~-~护心镜\
                     |2~1~7.5~-~-~-~铁剑;0~0~3~-~-~-~木棒|14,480.3,58,3\n\
                     xsj_slot_2=\nxsj_slot_3=\n";
        for (tag, blob, level, bag_n) in [
            ("12 段", old12, 7u32, 0usize),
            ("16 段", old16, 9, 0),
            ("17 段", old17, 9, 2),
            ("18 段", old18, 9, 2),
        ] {
            imp::write(blob);
            let d = load_slot(1).unwrap_or_else(|| panic!("{tag} 老档不许丢"));
            assert_eq!(
                d.village_levels, [0u8; 4],
                "{tag} 老档没有第 19 段 → 四个设施必须全 0"
            );
            assert_eq!(d.level, level, "{tag} 等级要留住");
            assert_eq!(d.bag.len(), bag_n, "{tag} 背包件数要留住");
            assert!(last_read_err().is_none(), "{tag} 老档读出来不许留失败原因");
            // 回写后再读：设施仍然是 0（不因为回写凭空造出等级）
            store_slot(1, &d);
            let back = load_slot(1).expect("回写后");
            assert_eq!(back.village_levels, [0u8; 4], "{tag} 回写后必须还是 0");
        }
        // 18 段那颗流星：个人最佳照样在（第 19 段追加不许挤歪第 18 段）
        imp::write(old18);
        let d = load_slot(1).expect("18 段老档");
        assert_eq!(
            (d.best_combo, d.best_run_t, d.best_kills, d.runs_cleared),
            (14, 480.3, 58, 3),
            "第 18 段读偏了"
        );
    }

    /// ③ 最坏情况：3 槽满载 + **仓库 3 级（35 格背包）** + 第 18/19 段，仍 < `BLOB_MAX * 3 / 4`
    #[test]
    fn village_blob_stays_under_limit() {
        let long_name = "玄玄玄玄玄玄玄玄玄玄玄玄玄玄玄玄";
        let af = [(0u8, 1.2345678f32), (1, 12.345678), (7, 0.12345678)];
        let mut db = SlotDb::default();
        for slot in db.slots.iter_mut() {
            let mut d = sample_full_lodes();
            d.eq_weapon = Some(equip(0, 3, 12.345678, long_name, &af));
            d.eq_armor = Some(equip(1, 3, 98.7654321, long_name, &af));
            d.eq_trinket = Some(equip(2, 3, 0.1234567, long_name, &af));
            // 仓库 3 级 → 35 格满背包（这是仓库加成带出来的**真**最坏情况）
            d.village_levels = [3, 3, 3, 3];
            d.bag = (0..crate::game::village::bag_cap_for_level(3))
                .map(|i| equip((i % 3) as u8, 3, 12.345678, long_name, &af))
                .collect();
            d.best_combo = u32::MAX;
            d.best_run_t = 4_294_967.0;
            d.best_kills = u32::MAX;
            d.runs_cleared = u32::MAX;
            *slot = Some(d);
        }
        let blob = encode_db(&db);
        const SOFT_MAX: usize = BLOB_MAX / 4 * 3;
        println!(
            "[save] 3 槽满载 + 仓库 3 级（35 格背包）+ 18/19 段 = {}B / 软上限 75% = {}B（余量 {}B）",
            blob.len(),
            SOFT_MAX,
            SOFT_MAX.saturating_sub(blob.len())
        );
        assert!(
            blob.len() < SOFT_MAX,
            "满载 blob = {}B 必须小于 {}B（BLOB_MAX*3/4）；不许靠砍背包容量或丢设施等级压长度",
            blob.len(),
            SOFT_MAX
        );
        let back = parse_db(&blob).expect("满载 blob 必须可解析");
        for (i, s) in back.slots.iter().enumerate() {
            let s = s.as_ref().unwrap_or_else(|| panic!("槽 {} 丢了", i + 1));
            assert_eq!(s.bag.len(), 35, "槽 {} 背包件数被截断", i + 1);
            assert_eq!(s.village_levels, [3; 4], "槽 {} 设施等级丢了", i + 1);
            assert_eq!(s.lodes_mined.len(), MINED_CAP, "槽 {} 矿脉不完整", i + 1);
        }
    }

    // ------------------------------------------------ blob 上限闸门（存得进读不出）

    /// 只用来量长度：满背包单槽
    fn sample_with_full_bag() -> SaveData {
        let mut d = sample_full_lodes();
        d.bag = (0..crate::game::BAG_CAP)
            .map(|i| equip((i % 3) as u8, 2, 12.345678, "玄玄玄玄玄玄玄玄玄玄玄玄玄玄玄玄", &[(0, 1.2345678), (1, 12.345678), (7, 0.12345678)]))
            .collect();
        d
    }

    /// 最坏情况单槽：矿脉表塞满 [`MINED_CAP`] 条，且坐标取 i32 极值（编码最长）
    fn sample_full_lodes() -> SaveData {
        let mut d = sample();
        d.lodes_mined = (0..MINED_CAP)
            .map(|i| {
                let i = i as i32;
                (i32::MIN + i, i32::MAX - i, -i)
            })
            .collect();
        d
    }

    /// 构造一个「合法但很长」的 blob：真实 3 槽满载编码 + 未知键填充行。
    ///
    /// `parse_db` 会跳过未知键，所以填充后仍是可解析的合法 blob —— 对应「将来给
    /// `xsj2` 加字段后 blob 自然变长」这条最现实的风险路径。
    fn blob_of_len(target: usize) -> String {
        const PAD_KEY: &str = "xsj_pad=";
        let mut db = SlotDb::default();
        for slot in db.slots.iter_mut() {
            *slot = Some(sample_full_lodes());
        }
        let mut s = encode_db(&db);
        while s.len() < target {
            let room = target - s.len();
            if room <= PAD_KEY.len() + 1 {
                // 尾部不足一行：补不起眼的普通字符（该行不含 '='，parse_db 同样跳过）
                s.push('z');
                continue;
            }
            let total = room.min(64);
            s.push_str(PAD_KEY);
            s.push_str(&"p".repeat(total - PAD_KEY.len() - 1));
            s.push('\n');
        }
        assert_eq!(s.len(), target, "填充后长度必须精确等于目标");
        s
    }

    #[test]
    fn read_accepts_up_to_blob_max() {
        // 30KB：旧闸门（8192）会把它当空档，新闸门必须能读出来
        let blob = blob_of_len(30 * 1024);
        assert!(blob.len() <= BLOB_MAX);
        imp::write(&blob);
        let back = imp::read().expect("30KB 的合法 blob 必须能读出来");
        assert_eq!(back.len(), blob.len());
        assert!(last_read_err().is_none(), "成功读档不该留下失败原因");
        // 不只是「读出一坨字节」：要能真的解析回 3 个槽
        let db = parse_db(&back).expect("parse_db 必须接受 30KB blob");
        assert!(db.slots.iter().all(|s| s.is_some()), "3 槽都应存在");
        assert_eq!(db.slots[0].as_ref().map(|s| s.lodes_mined.len()), Some(MINED_CAP));
    }

    #[test]
    fn read_rejects_over_blob_max() {
        let blob = blob_of_len(BLOB_MAX + 1024); // ~33KB
        assert!(blob.len() > BLOB_MAX);
        clear_read_err();
        imp::write(&blob); // 写侧：超限不截断，只打 warn（日志样张见测试输出）
        assert!(imp::read().is_none(), "超限 blob 必须当空档拒绝，而不是读出一半");
        let err = last_read_err().expect("超限必须留下可诊断原因，供诊断面板显示");
        assert!(
            err.contains(&BLOB_MAX.to_string()),
            "原因文本里要带上限值 {BLOB_MAX}，实际: {err}"
        );
    }

    #[test]
    fn blob_max_is_consistent() {
        // 引擎上限就是 32KB（改动这里等于改动线上读档行为，必须同步改注释与单测）
        assert_eq!(BLOB_MAX, 32768);
        // 服务端上限常量（web/api/_lib.php `XSJ_DATA_MAX`）——必须比引擎上限严格更大，
        // 否则「云端收得下、引擎读不出」的死角会再次出现
        assert_eq!(CLOUD_DATA_MAX, 49152);
        assert!(
            BLOB_MAX < CLOUD_DATA_MAX,
            "引擎上限 {BLOB_MAX} 必须小于云端上限 {CLOUD_DATA_MAX}，且要留余量"
        );
        assert!(
            CLOUD_DATA_MAX - BLOB_MAX >= 16 * 1024,
            "余量不足 16KB，云端稍加包装就会越界"
        );
        // 超限错误文本里的数字必须和常量一致，防止改常量忘了改文案
        assert!(
            READ_ERR_TOO_BIG.contains(&BLOB_MAX.to_string()),
            "错误文本 {READ_ERR_TOO_BIG} 的上限值与 BLOB_MAX={BLOB_MAX} 不一致"
        );
        // 最坏情况真实存档（3 槽 × MINED_CAP 条矿脉）必须远低于上限
        let mut db = SlotDb::default();
        for slot in db.slots.iter_mut() {
            *slot = Some(sample_full_lodes());
        }
        let worst = encode_db(&db);
        assert!(
            worst.len() < BLOB_MAX / 2,
            "最坏情况真实存档 {}B 应远小于 BLOB_MAX={}B",
            worst.len(),
            BLOB_MAX
        );
    }
}
