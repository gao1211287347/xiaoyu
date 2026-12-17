//! 技能树**数据层**（纯逻辑：无渲染、无 `Game` 依赖、零分配）。
//!
//! 设计约束（照 `docs/PLAN-亡灵杀手.md` 的「2. 技能树」）：
//! * **4 个槽**，每槽 **3 个候选** = 12 个技能；槽位定位见 [`SkillSlot`]。
//! * **id 1..=4 永久留给现有 4 个技能**（震波 / 旋风斩 / 冲锋 / 治疗），它们的
//!   `unlock` 全 0（默认已解锁）—— 老玩家的操作习惯和存档不能因为加技能树而失效。
//! * id 5..=12 是新增候选，解锁条件用 (星数, 魂晶, 等级) 三条组合。
//! * 存档只存 **位图 + 4 个槽的 id**，不存名字/条件 —— 那些是本文件的常量，
//!   以后改名/调条件不需要动存档格式。
//!
//! **为什么解锁是三条同时满足**：星数代表"技术门槛"、魂晶代表"时间门槛"、等级代表
//! "养成门槛"。任一可替代另外两个，就会出现"要么只肝、要么只氪"的单一最优解。

/// 技能槽（对应按键 1~4，与 `UiCmd::Skill(1..=4)` 一一对应）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SkillSlot {
    One,
    Two,
    Three,
    Four,
}

impl SkillSlot {
    /// 槽序号 0..=3（数组下标用）。
    pub fn index(self) -> usize {
        match self {
            SkillSlot::One => 0,
            SkillSlot::Two => 1,
            SkillSlot::Three => 2,
            SkillSlot::Four => 3,
        }
    }
    /// 从 0..=3 造槽（越界给 `None`，不许 panic）。
    pub fn from_index(i: usize) -> Option<SkillSlot> {
        Some(match i {
            0 => SkillSlot::One,
            1 => SkillSlot::Two,
            2 => SkillSlot::Three,
            3 => SkillSlot::Four,
            _ => return None,
        })
    }
    /// 中文标签（给 UI 用；纯数据层也给，免得 UI 再写一遍 match）。
    pub fn label(self) -> &'static str {
        match self {
            SkillSlot::One => "起手",
            SkillSlot::Two => "清场",
            SkillSlot::Three => "爆发",
            SkillSlot::Four => "生存",
        }
    }
}

/// 解锁条件：**三条全部满足**才可解锁（任一为 0 表示该条不设门槛）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct UnlockRule {
    pub stars: u8,
    pub shards: u32,
    pub level: u8,
}

impl UnlockRule {
    const fn new(stars: u8, shards: u32, level: u8) -> Self {
        Self {
            stars,
            shards,
            level,
        }
    }
    /// 三条全满足？
    pub fn satisfied(self, stars: u8, shards: u32, level: u8) -> bool {
        stars >= self.stars && shards >= self.shards && level >= self.level
    }
}

/// 一个技能的定义（纯数据）。
#[derive(Clone, Copy, Debug)]
pub struct SkillDef {
    pub id: u8,
    pub slot: SkillSlot,
    pub name: &'static str,
    /// 一句话说明这个技能干什么（面板底部显示；2026-12-17 补的文案）
    pub desc: &'static str,
    pub unlock: UnlockRule,
}

const FREE: UnlockRule = UnlockRule::new(0, 0, 0);

/// 12 个技能。**id 顺序永不重排**（存档里存 id）。
pub const SKILLS: [SkillDef; 12] = [
    // ---- 槽 1「起手 / 清场起手」----
    SkillDef {
        id: 1,
        slot: SkillSlot::One,
        name: "震波",
        desc: "周身 6 格冲击，1.9 倍伤害，越远越弱",
        unlock: FREE, // 现有技能，默认解锁
    },
    SkillDef {
        id: 5,
        slot: SkillSlot::One,
        name: "骨刺阵",
        desc: "3 波地刺，5 格范围，合共 1.35 倍",
        unlock: UnlockRule::new(2, 60, 3),
    },
    SkillDef {
        id: 9,
        slot: SkillSlot::One,
        name: "亡者喷涌",
        desc: "6.5 格大范围喷发，1.7 倍伤害",
        unlock: UnlockRule::new(6, 240, 8),
    },
    // ---- 槽 2「范围清场」----
    SkillDef {
        id: 2,
        slot: SkillSlot::Two,
        name: "旋风斩",
        desc: "周身 4 格旋风，1.15 倍伤害",
        unlock: FREE, // 现有技能
    },
    SkillDef {
        id: 6,
        slot: SkillSlot::Two,
        name: "回旋影袭",
        desc: "两段回旋：外圈 4.2 格 + 近身收尾",
        unlock: UnlockRule::new(3, 90, 4),
    },
    SkillDef {
        id: 10,
        slot: SkillSlot::Two,
        name: "血刃风暴",
        desc: "3.6 格血刃风暴，1.5 秒 6 跳共 2.1 倍",
        unlock: UnlockRule::new(8, 360, 10),
    },
    // ---- 槽 3「位移 / 爆发」----
    SkillDef {
        id: 3,
        slot: SkillSlot::Three,
        name: "冲锋",
        desc: "向前冲刺，附带 0.3 秒无敌帧",
        unlock: FREE, // 现有技能
    },
    SkillDef {
        id: 7,
        slot: SkillSlot::Three,
        name: "瞬影闪",
        desc: "瞬移 5.2 格，路径上的怪吃 0.9 倍",
        unlock: UnlockRule::new(4, 120, 5),
    },
    SkillDef {
        id: 11,
        slot: SkillSlot::Three,
        name: "处决突刺",
        desc: "处决 3 格内血最少的一只，血量低于 30% 直接斩杀",
        unlock: UnlockRule::new(10, 480, 12),
    },
    // ---- 槽 4「生存 / 召唤」----
    SkillDef {
        id: 4,
        slot: SkillSlot::Four,
        name: "治疗",
        desc: "回复 40% 最大生命",
        unlock: FREE, // 现有技能
    },
    SkillDef {
        id: 8,
        slot: SkillSlot::Four,
        name: "吸血领域",
        desc: "4 格内持续 3 秒，伤害的 35% 转生命",
        unlock: UnlockRule::new(5, 150, 6),
    },
    SkillDef {
        id: 12,
        slot: SkillSlot::Four,
        name: "亡骨仆从",
        desc: "召来 8 秒骨仆，自动攻击 6 格内敌人",
        unlock: UnlockRule::new(12, 600, 14),
    },
];

/// 按 id 取定义（1..=12；越界 `None`）。
pub fn def(id: u8) -> Option<&'static SkillDef> {
    if id == 0 {
        return None;
    }
    SKILLS.iter().find(|s| s.id == id)
}

/// 该槽的全部候选（恒定 3 个，顺序 = `SKILLS` 里的顺序）。
pub fn candidates(slot: SkillSlot) -> impl Iterator<Item = &'static SkillDef> {
    SKILLS.iter().filter(move |s| s.slot == slot)
}

/// 该槽的默认技能 id（= 该槽第一个候选）：槽1=1 槽2=2 槽3=3 槽4=4。
pub fn default_for(slot: SkillSlot) -> u8 {
    candidates(slot).next().map(|s| s.id).unwrap_or(1)
}

/// 玩家的技能状态（进存档：只存位图 + 4 个槽的 id）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Skills {
    /// bit i = id (i+1) 已解锁。
    pub unlocked_mask: u16,
    /// 4 个槽当前装备的技能 id。
    pub equipped: [u8; 4],
}

impl Default for Skills {
    /// 默认：**只解锁现有 4 个**（id 1..=4），槽位装备它们。
    fn default() -> Self {
        Self {
            unlocked_mask: 0b1111,
            equipped: [
                default_for(SkillSlot::One),
                default_for(SkillSlot::Two),
                default_for(SkillSlot::Three),
                default_for(SkillSlot::Four),
            ],
        }
    }
}

impl Skills {
    /// 该 id 是否已解锁（越界一律 `false`）。
    pub fn is_unlocked(&self, id: u8) -> bool {
        if id == 0 || id as usize > SKILLS.len() {
            return false;
        }
        self.unlocked_mask & (1u16 << (id - 1)) != 0
    }

    /// 该槽当前装备的 id（结构上永远合法：`equipped` 只在 `equip` 里被校验后写入）。
    pub fn equipped_id(&self, slot: SkillSlot) -> u8 {
        self.equipped[slot.index()]
    }

    /// 装到槽：要求"该技能存在 + 属于这个槽 + 已解锁"。成功返回 `true`。
    pub fn equip(&mut self, slot: SkillSlot, id: u8) -> bool {
        let Some(d) = def(id) else { return false };
        if d.slot != slot || !self.is_unlocked(id) {
            return false;
        }
        self.equipped[slot.index()] = id;
        true
    }

    /// 满足条件则解锁。错误码给 UI 直接翻人话用：
    /// `"BAD_ID"` / `"ALREADY"` / `"NO_STARS"` / `"NO_SHARDS"` / `"NO_LEVEL"`。
    pub fn unlock_if(
        &mut self,
        id: u8,
        stars: u8,
        shards: u32,
        level: u8,
    ) -> Result<(), &'static str> {
        let Some(d) = def(id) else {
            return Err("BAD_ID");
        };
        if self.is_unlocked(id) {
            return Err("ALREADY");
        }
        let r = d.unlock;
        if stars < r.stars {
            return Err("NO_STARS");
        }
        if shards < r.shards {
            return Err("NO_SHARDS");
        }
        if level < r.level {
            return Err("NO_LEVEL");
        }
        self.unlocked_mask |= 1u16 << (id - 1);
        Ok(())
    }

    /// 已解锁数量（探针/UI 用）。
    pub fn unlocked_count(&self) -> u32 {
        self.unlocked_mask.count_ones()
    }
}

// ---------------------------------------------------------------- 存档编解码
//
// 编码：`"<mask十进制>|<id,id,id,id>"`，例 `"15|1,2,3,4"`。
// **解码必须对畸形输入健壮**：空串 / 非数字 / 超长 / 越界 id / 槽位不符，一律
// 回落到 `Skills::default()` 的对应部分，绝不 panic、绝不 `unwrap`。

/// 编码成存档片段（单段字符串）。
pub fn encode_skills(s: &Skills) -> String {
    let e = s.equipped;
    format!(
        "{}|{},{},{},{}",
        s.unlocked_mask, e[0], e[1], e[2], e[3]
    )
}

/// 从存档片段解码；任何畸形都给默认值。
pub fn decode_skills(tok: &str) -> Skills {
    let mut out = Skills::default();
    let tok = tok.trim();
    if tok.is_empty() {
        return out;
    }
    let mut it = tok.split('|');
    let mask_s = it.next().unwrap_or("");
    let eq_s = it.next().unwrap_or("");
    if let Ok(m) = mask_s.trim().parse::<u16>() {
        // 只保留合法位（id 1..=12），防止旧/坏档把高位垃圾带进来
        out.unlocked_mask = m & 0x0FFF;
    }
    // 默认解锁永远成立（现有 4 技能不能被坏档弄没）
    out.unlocked_mask |= 0b1111;

    let mut slots = [0u8; 4];
    let mut n = 0;
    for part in eq_s.split(',') {
        if n >= 4 {
            break;
        }
        if let Ok(id) = part.trim().parse::<u8>() {
            slots[n] = id;
        }
        n += 1;
    }
    // 逐槽校验：存在 + 槽位对 + 已解锁，否则退回该槽默认
    for i in 0..4 {
        let slot = SkillSlot::from_index(i).unwrap_or(SkillSlot::One);
        let id = slots[i];
        let ok = def(id).map(|d| d.slot == slot).unwrap_or(false) && out.is_unlocked(id);
        out.equipped[i] = if ok { id } else { default_for(slot) };
    }
    out
}

#[cfg(test)]
mod skills_tests {
    use super::*;

    #[test]
    fn skill_ids_are_unique_and_1_to_12() {
        let mut ids: Vec<u8> = SKILLS.iter().map(|s| s.id).collect();
        ids.sort_unstable();
        assert_eq!(ids, (1..=12).collect::<Vec<u8>>(), "12 个技能 id 必须恰好是 1..=12");
    }

    #[test]
    fn each_slot_has_three_candidates() {
        for slot in [
            SkillSlot::One,
            SkillSlot::Two,
            SkillSlot::Three,
            SkillSlot::Four,
        ] {
            assert_eq!(candidates(slot).count(), 3, "{:?} 必须恰好 3 个候选", slot);
        }
    }

    #[test]
    fn legacy_four_are_unlocked_by_default() {
        let s = Skills::default();
        for id in 1..=4u8 {
            assert!(s.is_unlocked(id), "现有技能 id={id} 必须默认解锁");
        }
        assert!(!s.is_unlocked(5), "新技能默认不解锁");
        assert_eq!(s.equipped, [1, 2, 3, 4], "默认装备 = 每槽第一个候选");
        assert_eq!(s.unlocked_count(), 4);
    }

    #[test]
    fn unlock_requires_all_three_conditions() {
        let mut s = Skills::default();
        // id=5 需要 (stars 2, shards 60, level 3)
        assert_eq!(s.unlock_if(5, 1, 60, 3), Err("NO_STARS"));
        assert_eq!(s.unlock_if(5, 2, 59, 3), Err("NO_SHARDS"));
        assert_eq!(s.unlock_if(5, 2, 60, 2), Err("NO_LEVEL"));
        assert_eq!(s.unlock_if(5, 2, 60, 3), Ok(()));
        assert!(s.is_unlocked(5));
        assert_eq!(s.unlock_if(5, 99, 9999, 99), Err("ALREADY"));
        assert_eq!(s.unlock_if(0, 99, 9999, 99), Err("BAD_ID"));
        assert_eq!(s.unlock_if(13, 99, 9999, 99), Err("BAD_ID"));
    }

    #[test]
    fn equip_rejects_locked_and_wrong_slot() {
        let mut s = Skills::default();
        assert!(!s.equip(SkillSlot::One, 5), "未解锁不能装");
        assert!(!s.equip(SkillSlot::Two, 1), "槽位不符不能装（1 是槽 1 的）");
        assert!(s.equip(SkillSlot::One, 1), "合法装备");
        s.unlocked_mask |= 1 << (5 - 1);
        assert!(s.equip(SkillSlot::One, 5), "解锁后可装");
        assert_eq!(s.equipped_id(SkillSlot::One), 5);
    }

    #[test]
    fn skills_segment_roundtrip_and_malformed_is_default() {
        let mut s = Skills::default();
        // 装到槽里的技能必须**同时**已解锁，否则解码会正确地退回默认（这条断言就是防漏）
        s.unlocked_mask |= 1 << (5 - 1) | 1 << (7 - 1) | 1 << (9 - 1);
        s.equipped = [5, 2, 7, 4];
        let enc = encode_skills(&s);
        assert_eq!(decode_skills(&enc), s, "编码→解码必须等价");

        // 畸形一律给默认，不许 panic
        for bad in [
            "",
            "   ",
            "abc",
            "15",
            "15|",
            "15|1,2",
            "15|9,9,9,9",          // 未解锁 + 槽位不符
            "65535|1,2,3,4",       // 高位垃圾要被裁掉
            "15|1,2,3,4,5,6,7,8",  // 超长
            "-1|-1,-2,-3,-4",      // 负号
        ] {
            let d = decode_skills(bad);
            // 现有 4 技能永远在，槽位永远是合法 id
            for id in 1..=4u8 {
                assert!(d.is_unlocked(id), "坏档 {:?} 不许弄丢老技能", bad);
            }
            for i in 0..4 {
                let slot = SkillSlot::from_index(i).unwrap();
                let id = d.equipped_id(slot);
                let def = def(id).expect("装备的 id 必须存在");
                assert_eq!(def.slot, slot, "坏档 {:?} 的槽 {} 装错了技能", bad, i);
            }
        }
    }
}

#[cfg(test)]
mod skill_desc_tests {
    use super::*;

    /// 12 个技能都必须有一句人话说明，且互不重复（2026-12-17 文案补全）
    #[test]
    fn every_skill_has_a_distinct_description() {
        let mut seen: Vec<&str> = Vec::new();
        for def in SKILLS.iter() {
            assert!(!def.desc.is_empty(), "技能 {}「{}」没有说明", def.id, def.name);
            assert!(def.desc.chars().count() >= 8, "技能 {} 的说明太短：{}", def.id, def.desc);
            assert!(!seen.contains(&def.desc), "技能 {} 的说明与别人重复：{}", def.id, def.desc);
            seen.push(def.desc);
        }
    }
}
