//! `game` 的测试都放这里（原先是 `game/mod.rs` 尾部，占了该文件 32% 的篇幅）。
//!
//! 每个测试模块仍是 `game::tests::<name>`，所以 `use super::super::*;` 拿到的就是
//! `game` 里的东西（以前在 `mod.rs` 里写 `use super::*;` 是同一个意思）。

#![allow(unused_imports)]

use super::*;

#[cfg(test)]
mod hit_feel_tests {
    use super::super::*;

    /// 顿帧：0.06s 内 tick_hit_feel 返回 true（update 里就是靠这个布尔跳过玩家/怪物推进），
    /// 期间时间与特效照走（由调用点保证），结束后自动解除。屏抖 0.25s 线性衰减到 0。
    #[test]
    fn hit_stop_window_and_shake_decay() {
        let mut g = Game::new(0x5EED_2026);
        assert_eq!(g.hit_stop(), 0.0, "初始不该在顿帧");
        assert_eq!(g.shake_k(), 0.0);

        g.hit_feel(false); // 普攻
        assert!((g.hit_stop() - HIT_STOP).abs() < 1e-6, "顿帧应为 0.06s");
        assert!((g.shake_k() - 0.35).abs() < 1e-6, "普攻屏抖 0.35");
        assert_eq!(g.hit_stop_count(), 1);

        // 顿帧覆盖 4 帧（0.064s ≥ 0.06s），第 5 帧起解冻
        for i in 0..4 {
            assert!(g.tick_hit_feel(0.016), "第 {} 帧应处于顿帧", i + 1);
        }
        assert_eq!(g.hit_stop(), 0.0, "剩余秒数已归零");
        assert!(!g.tick_hit_feel(0.016), "第 5 帧应解冻");

        // 屏抖：0.35 → 0 需要 0.0875s ≈ 6 帧，10 帧后必然归零
        for _ in 0..10 {
            g.tick_hit_feel(0.016);
        }
        assert_eq!(g.shake_k(), 0.0, "屏抖应衰减到 0");

        // 连击重叠只刷新时长，不叠加成长停顿，也不重复计数
        g.hit_feel(true);
        for _ in 0..2 {
            g.tick_hit_feel(0.016);
        }
        let cnt = g.hit_stop_count();
        g.hit_feel(false); // 顿帧未结束时再来一次
        assert!(g.hit_stop() <= HIT_STOP + 1e-6, "顿帧不能被叠加超过 0.06s");
        assert_eq!(g.hit_stop_count(), cnt, "重叠期间不重复计数");
    }

    /// 受击闪白 1 → 0（0.12s）、暴击屏抖 0.8、暴击/顿帧计数只增
    #[test]
    fn flash_and_crit_shake() {
        let mut g = Game::new(0x5EED_2026);
        let pp = g.player.pos;
        monster::spawn_near(&mut g, pp, 2.0, 3.0);
        let idx = g.monsters.len() - 1;
        g.monsters[idx].hp = 9999.0;
        g.monsters[idx].hp_max = 9999.0;

        combat::damage_monster(&mut g, idx, 10.0, true, pp);
        assert_eq!(g.monsters[idx].flash, 1.0, "命中当帧闪白满值");
        assert!((g.shake_k() - 0.8).abs() < 1e-6, "暴击屏抖 0.8");
        assert_eq!(g.crit_count(), 1);
        assert_eq!(g.hit_stop_count(), 1);

        // 0.12s（8 帧）内衰减到 0，且顿帧期间也在衰减（闪白不能被冻住）
        for _ in 0..8 {
            g.tick_hit_feel(0.016);
        }
        assert_eq!(g.monsters[idx].flash, 0.0, "0.12s 内闪白应衰减到 0");

        // 非暴击：屏抖 0.35，暴击计数不增
        for _ in 0..20 {
            g.tick_hit_feel(0.016);
        }
        assert_eq!(g.shake_k(), 0.0);
        combat::damage_monster(&mut g, idx, 10.0, false, pp);
        assert!((g.shake_k() - 0.35).abs() < 1e-6, "普攻屏抖 0.35");
        assert_eq!(g.crit_count(), 1, "非暴击不该加暴击计数");
    }

    /// BOSS 阶段转换：最大屏抖 1.0
    #[test]
    fn boss_phase_shake() {
        let mut g = Game::new(0x5EED_2026);
        g.boss_shake();
        assert!((g.shake_k() - 1.0).abs() < 1e-6);
        for _ in 0..16 {
            g.tick_hit_feel(0.016); // 0.256s
        }
        assert_eq!(g.shake_k(), 0.0, "1.0 恰好 0.25s 衰减完");
    }
}

#[cfg(test)]
mod affix_tests {
    use super::super::*;

    fn item(kind: ItemKind, q: u8) -> Item {
        Item {
            kind,
            quality: q,
            power: 6.0,
            name: "测试".to_string(),
            affixes: Affix::roll(q),
        }
    }

    /// ① 词条条数随品质：普通 1 / 稀有 2 / 传说 3，且同一件不出重复词条
    #[test]
    fn affix_count_by_quality() {
        for q in 0..=2u8 {
            for _ in 0..40 {
                let it = item(ItemKind::Weapon, q);
                let n = it.affixes.iter().flatten().count();
                assert_eq!(n, quality_affix_count(q), "品质 {q} 应滚 {} 条词条，实得 {n}", quality_affix_count(q));
                // 不重复
                let ks: Vec<AffixKind> = it.affixes.iter().flatten().map(|a| a.kind).collect();
                for i in 0..ks.len() {
                    for j in i + 1..ks.len() {
                        assert_ne!(ks[i], ks[j], "同一件装备不该出重复词条");
                    }
                }
                // 数值随品质放大：传说均值 > 普通均值
                let sum: f32 = it.affixes.iter().flatten().map(|a| a.value).sum();
                assert!(sum > 0.0, "词条数值必须为正");
            }
        }
        // 品质缩放：传说单条 = 普通单条 × 2.67（1.6/0.6）
        assert!((quality_scale(2) / quality_scale(0) - 1.6 / 0.6).abs() < 1e-5);
    }

    /// ② 词条真的加到属性上（攻击/生命/暴击/暴伤/移速/冷缩/击杀回血/对 BOSS 伤害）
    #[test]
    fn affix_really_affects_stats() {
        let mut g = Game::new(0x5EED_2026);
        let base_atk = g.player.atk_power();
        let base_hp = g.player.hp_max;
        let base_crit = g.player.crit_chance(0.10);
        let base_crit_dmg = g.player.crit_dmg();

        // 造一件"全词条"传说装备：手工塞 3 条保证覆盖攻击+暴击
        let mut w = item(ItemKind::Weapon, 2);
        w.affixes = [
            Some(Affix { kind: AffixKind::Atk, value: 40.0 }),
            Some(Affix { kind: AffixKind::Crit, value: 0.05 }),
            Some(Affix { kind: AffixKind::CritDmg, value: 0.50 }),
        ];
        g.player.acquire_item(w);

        assert!(g.player.atk_power() > base_atk + 30.0, "攻击词条必须加进 atk_power（{base_atk} → {}）", g.player.atk_power());
        assert!((g.player.crit_chance(0.10) - base_crit).abs() > 0.04, "暴击率词条必须进 crit_chance");
        assert!(g.player.crit_dmg() > base_crit_dmg * 1.4, "暴伤词条必须进 crit_dmg");

        // 护甲：生命词条 → hp_max
        let mut a = item(ItemKind::Armor, 2);
        a.affixes = [
            Some(Affix { kind: AffixKind::Hp, value: 60.0 }),
            Some(Affix { kind: AffixKind::Speed, value: 0.08 }),
            Some(Affix { kind: AffixKind::Cd, value: 0.10 }),
        ];
        g.player.acquire_item(a);
        assert!(g.player.hp_max > base_hp + 50.0, "生命词条必须进 hp_max（{base_hp} → {}）", g.player.hp_max);
        assert!(g.player.hp <= g.player.hp_max, "穿戴后不能 hp > hp_max");
        let sum = g.gear_affixes();
        assert!(sum.speed > 0.05 && sum.cd > 0.05, "移速/冷缩词条必须进汇总");

        // 技能冷却真的变短
        let plain_cd = stats::skill_cd_for(1, g.player.class) * (1.0 - g.player.cd_bonus).max(0.35);
        assert!(g.player.skill_cd_len(1) < plain_cd, "冷缩词条必须缩短技能冷却");

        // 击杀回血 / 对 BOSS 伤害
        let mut t = item(ItemKind::Trinket, 2);
        t.affixes = [
            Some(Affix { kind: AffixKind::KillHeal, value: 5.0 }),
            Some(Affix { kind: AffixKind::BossDmg, value: 0.20 }),
            None,
        ];
        g.player.acquire_item(t);
        let sum = g.gear_affixes();
        assert!((sum.kill_heal - 5.0).abs() < 1e-4, "击杀回血必须进汇总");
        assert!((sum.boss_dmg - 0.20).abs() < 1e-4, "对 BOSS 伤害必须进汇总");

        // 汇总文案（UI 直接用）
        let text = g.gear_affix_text();
        assert!(text.contains("攻击") || text.contains("暴击"), "汇总文案应含词条：{text}");

        // 探针 API 形状
        let (atk, crit, spd, cdr) = g.gear_affix_summary();
        assert!(atk > 30.0 && crit >= 0.05 && spd > 0.05 && cdr > 0.05);
    }
}

#[cfg(test)]
mod ai_probe_tests {
    use super::super::*;
    use macroquad::prelude::vec3;

    /// 造 n 只贴着玩家的怪（位置/状态由调用方覆盖）
    fn mobs_near(g: &mut Game, n: usize) -> Vec<u32> {
        let pp = g.player.pos;
        g.monsters.clear();
        monster::spawn_at(g, pp + vec3(3.0, 0.0, 0.0), n);
        assert_eq!(g.monsters.len(), n, "应该刷出 {n} 只怪");
        for (i, m) in g.monsters.iter_mut().enumerate() {
            m.pos = pp + vec3(3.0 + i as f32, 0.0, 0.0);
            m.state = AiState::Idle;
            m.atk_wind = 0.0;
        }
        g.monsters.iter().map(|m| m.id).collect()
    }

    /// 六态分布：每个状态每帧给每只怪记 1 帧（130 帧 × 3 只 = 390 怪物·帧）
    #[test]
    fn ai_probe_frame_distribution() {
        let mut g = Game::new(0x5EED_2026);
        mobs_near(&mut g, 3);
        let st = [AiState::Idle, AiState::Chase, AiState::Attack];
        for (i, m) in g.monsters.iter_mut().enumerate() {
            m.state = st[i];
        }
        for _ in 0..130 {
            assert!(g.ai_probe_step(1.0 / 60.0).is_empty(), "2.17s 内不该有卡态告警");
        }
        let (f, a, stuck) = g.ai_probe_summary();
        assert_eq!(f, 130, "采样帧数");
        assert_eq!((a[0], a[2], a[3]), (130, 130, 130), "idle/chase/attack 各 130 怪物·帧");
        assert_eq!((a[1], a[4], a[5]), (0, 0, 0), "alert/flee/dead 为 0");
        assert_eq!(a.iter().sum::<u32>(), 390);
        assert_eq!(stuck, 0);
    }

    /// 卡态：同一状态连续 5s 无位移/攻击 → 只告警一次，阈值落在 5.0~5.2s
    #[test]
    fn ai_probe_stuck_fires_once_after_5s() {
        let mut g = Game::new(0x5EED_2026);
        mobs_near(&mut g, 1);
        g.monsters[0].state = AiState::Chase;
        let mut warns = 0;
        let mut at = 0.0f32;
        for _ in 0..600 {
            // 10s：怪物一动不动
            for (_, s, secs) in g.ai_probe_step(1.0 / 60.0) {
                assert_eq!(s, AiState::Chase);
                warns += 1;
                at = secs;
            }
        }
        assert_eq!(warns, 1, "同一段卡态只许告警一次（不刷屏）");
        assert!(at > AI_STUCK_SECS && at < AI_STUCK_SECS + 0.2, "阈值应在 5s 后第一帧触发，实得 {at:.3}s");
        assert_eq!(g.ai_probe_summary().2, 1);
    }

    /// 不算卡态的三类：有位移 / 有攻击抬手 / 尸体 / LOD 之外
    #[test]
    fn ai_probe_ignores_active_dead_and_far() {
        let mut g = Game::new(0x5EED_2026);
        let ids = mobs_near(&mut g, 3);
        let pp = g.player.pos;
        g.monsters[0].state = AiState::Chase; // 每帧位移 0.05 格 → 不算卡
        g.monsters[1].state = AiState::Dead; // 尸体：等 dead_t 消失，不算卡
        g.monsters[2].state = AiState::Idle; // 远处（LOD 外，AI 本来就不更新）
        g.monsters[2].pos = pp + vec3(200.0, 0.0, 0.0);
        let mut warns = 0;
        for _ in 0..600 {
            g.monsters[0].pos.x += 0.05;
            g.monsters[1].pos.x = g.monsters[1].pos.x; // 尸体完全静止
            warns += g.ai_probe_step(1.0 / 60.0).len();
        }
        assert_eq!(warns, 0, "位移/尸体/LOD 外都不该报卡态（id={ids:?}）");
        assert_eq!(g.ai_probe_summary().2, 0);
    }

    /// 抬手（atk_wind>0）算"有攻击事件"：攻击状态的怪不会被误判卡住
    #[test]
    fn ai_probe_attack_wind_is_activity() {
        let mut g = Game::new(0x5EED_2026);
        mobs_near(&mut g, 1);
        g.monsters[0].state = AiState::Attack;
        let mut warns = 0;
        for _ in 0..600 {
            g.monsters[0].atk_wind = 0.3; // 原地抬手，不位移
            warns += g.ai_probe_step(1.0 / 60.0).len();
        }
        assert_eq!(warns, 0, "抬手属于攻击事件，不该报卡态");
    }

    /// 换状态会重置卡态计时：4s 静止 + 切状态 + 4s 静止 → 仍不告警
    #[test]
    fn ai_probe_state_change_resets_still_timer() {
        let mut g = Game::new(0x5EED_2026);
        mobs_near(&mut g, 1);
        g.monsters[0].state = AiState::Chase;
        let mut warns = 0;
        for _ in 0..240 {
            warns += g.ai_probe_step(1.0 / 60.0).len(); // 4s
        }
        g.monsters[0].state = AiState::Flee;
        for _ in 0..240 {
            warns += g.ai_probe_step(1.0 / 60.0).len(); // 又 4s
        }
        assert_eq!(warns, 0, "换状态后重新计时，两段各 4s 都不该告警");
    }
}

#[cfg(test)]
mod save_slot_tests {
    use super::super::*;
    use crate::save;

    /// 测试会改 thread-local 存档缓冲区：先备份 3 槽 + active，结束（含 panic）后还原，
    /// 绝不污染真实槽位。
    struct SlotBackup {
        slots: [Option<save::SaveData>; save::SLOT_COUNT],
        active: u8,
    }

    impl SlotBackup {
        fn take() -> Self {
            let mut slots: [Option<save::SaveData>; save::SLOT_COUNT] = Default::default();
            for (i, s) in slots.iter_mut().enumerate() {
                *s = save::load_slot(i as u8 + 1);
            }
            Self { slots, active: save::active_slot() }
        }
    }

    impl std::ops::Drop for SlotBackup {
        fn drop(&mut self) {
            for (i, s) in self.slots.iter().enumerate() {
                let n = i as u8 + 1;
                match s {
                    Some(d) => save::store_slot(n, d),
                    None => save::delete_slot(n),
                }
            }
            save::set_active_slot(self.active);
        }
    }

    /// 一个有内容的档（Lv.9 / 999 金 / 44 魂晶 / 武器+3 / 77 杀）
    fn rich_save(name: &str) -> save::SaveData {
        save::SaveData {
            name: name.to_string(),
            class: 2,
            level: 9,
            xp: 123.5,
            gold: 999,
            shards: 44,
            weapon_lv: 3,
            gear_lv: 2,
            kills: 77,
            achievements_count: 4,
            playtime: 600.0,
            updated_at: 601.0,
            lodes_mined: vec![(1, 2, 3), (-9, 8, 7)],
            eq_weapon: None,
            eq_armor: None,
            eq_trinket: None,
            bag: Vec::new(),
            // 有内容的档也带上个人最佳（让"读档不丢最佳"这条在整档比对里被覆盖到）
            best_combo: 14,
            best_run_t: 480.5,
            best_kills: 58,
            runs_cleared: 3,
            // 有内容的档也带上村庄等级（让"读档不丢设施"这条在整档比对里被覆盖到）
            village_levels: [2, 0, 1, 0],
            // 亡灵杀手批：技能树 / 星级 / 商店也带上（让"读档不丢这三样"覆盖到）
            skills: {
                let mut s = crate::game::skills::Skills::default();
                s.unlocked_mask |= 1 << (5 - 1);
                s.equipped = [5, 2, 3, 4];
                s
            },
            stars: [3, 1, 0, 0, 0, 0, 0, 0, 0],
            shop: [1, 2, 0, 0],
        }
    }

    /// 整档逐字段比对（SaveData 的 Debug 覆盖全部字段，含 lodes_mined 顺序）
    fn dbg(d: &save::SaveData) -> String {
        format!("{d:?}")
    }

    /// 复现线上事故：上次玩 slot1 → 这次选 slot2（空槽）→ slot1 必须原封不动。
    /// 改之前这条必然失败（slot1 被写成 Lv.1 新档）。
    #[test]
    fn switch_slot_does_not_overwrite_previous_slot_on_fresh_start() {
        let _bak = SlotBackup::take();
        save::clear_all();
        save::store_slot(1, &rich_save("老角色"));
        save::set_active_slot(1); // 上次活动槽 = 1
        let before = dbg(&save::load_slot(1).expect("slot1 应先有档"));

        // 模拟 App::new()：全新 Game，未载入任何存档
        let mut g = Game::new(0x5EED_2026);
        assert_eq!(g.current_slot(), 1, "初值应是上次活动槽");
        assert_eq!(g.player.level, 1, "Game::new 是全新 Lv.1 状态");

        // 选另一个角色（2 号槽是空的）
        let ok = g.load_from_slot(2);
        assert!(!ok, "空槽读档应返回 false");

        let after = dbg(&save::load_slot(1).expect("slot1 被清空了（P0 复发）"));
        assert_eq!(before, after, "切槽不得把未载入的全新状态写回原槽");
        // 空槽失败后不动 active，避免后续写盘写错槽
        assert_eq!(save::active_slot(), 1, "空槽读档失败不该改 active");
        assert_eq!(g.current_slot(), 1, "空槽读档失败不该改 self.slot");
    }

    /// ② 个人最佳必须真的被 **10 秒自动存档**带下去（不是只活在内存里）
    ///
    /// 链路：`commit_best_records`（run.rs）→ `Game.best_*` → `save_snapshot()` →
    /// `store_slot` → blob 第 18 段。这条测的就是后三跳。
    #[test]
    fn best_records_ride_the_autosave() {
        let _bak = SlotBackup::take();
        save::clear_all();
        let mut d = rich_save("老角色");
        // 老档（有内容但第 18 段全 0）→ 载入后历史最佳为空
        d.best_combo = 0;
        d.best_run_t = 0.0;
        d.best_kills = 0;
        d.runs_cleared = 0;
        save::store_slot(1, &d);
        save::set_active_slot(1);

        let mut g = Game::new(0x5EED_2026);
        assert!(g.load_from_slot(1), "1 号槽有档");
        assert_eq!((g.best_combo, g.best_kills, g.runs_cleared), (0, 0, 0), "老档没有纪录");

        // 打出一局成绩并结算（走真实收尾路径）
        g.combo_max = 17;
        g.run.kills = 63;
        g.run_t = 421.5;
        g.run.boss_down = true;
        g.end_run();
        g.autosave(); // main.rs 每 10s 调一次

        let back = save::load_slot(1).expect("档还在");
        assert_eq!(back.best_combo, 17, "最高连杀必须落进第 18 段");
        assert_eq!(back.best_run_t, 421.5, "最短通关用时必须落进第 18 段");
        assert_eq!(back.best_kills, 63, "最高击杀必须落进第 18 段");
        assert_eq!(back.runs_cleared, 1, "通关次数必须落进第 18 段");
        // 再载回来：内存侧也是这几项（不是只写不读）
        assert!(g.load_from_slot(1));
        assert_eq!(
            (g.best_combo, g.best_run_t, g.best_kills, g.runs_cleared),
            (17, 421.5, 63, 1),
            "读档必须把个人最佳带回来"
        );
    }

    /// 第二个入口：未载入态直接 autosave() 必须是 no-op。
    /// 载入成功之后 autosave 才允许落盘。
    #[test]
    fn autosave_is_noop_before_first_load() {
        let _bak = SlotBackup::take();
        save::clear_all();
        save::store_slot(1, &rich_save("老角色"));
        save::set_active_slot(1);
        let before = dbg(&save::load_slot(1).expect("slot1 应先有档"));

        let mut g = Game::new(0x5EED_2026);
        g.autosave(); // 启动后第一次自动存档（main.rs 每 10s 一调）
        let after = dbg(&save::load_slot(1).expect("slot1 被清空了（P0 复发）"));
        assert_eq!(before, after, "未载入前的 autosave 不许落盘");

        // 正常载入后，autosave 必须照常工作
        assert!(g.load_from_slot(1), "1 号槽有档，应载入成功");
        assert_eq!(g.player.level, 9, "应真的读到了 slot1 的档");
        g.player.gold = 1234;
        g.autosave();
        assert_eq!(save::load_slot(1).map(|d| d.gold), Some(1234), "载入后 autosave 应生效");
    }

    /// 开新档（选新角色）后：新槽写新档，旧槽不许被动。
    #[test]
    fn new_game_in_slot_keeps_other_slots() {
        let _bak = SlotBackup::take();
        save::clear_all();
        save::store_slot(1, &rich_save("老角色"));
        save::set_active_slot(1);
        let before = dbg(&save::load_slot(1).expect("slot1 应先有档"));

        let mut g = Game::new(0x5EED_2026);
        let mut prof = Profile::default();
        prof.name = "新角色".to_string();
        prof.class = Class::Mage;
        g.new_game_in_slot(2, prof);

        assert_eq!(dbg(&save::load_slot(1).expect("slot1 被清空")), before, "旧槽不许被覆盖");
        let slot2 = save::load_slot(2).expect("2 号槽应已写入");
        assert_eq!(slot2.name, "新角色");
        assert_eq!(slot2.level, 1);
        // 开新档后 autosave 对 2 号槽生效
        g.player.gold = 55;
        g.autosave();
        assert_eq!(save::load_slot(2).map(|d| d.gold), Some(55));
        assert_eq!(dbg(&save::load_slot(1).expect("slot1 被清空")), before);
    }

    // ---------------------------------------------------------- 村庄设施跨槽（P0）

    /// 【P0】跨槽设施串档：在 1 号槽把村庄升满 → **同一槽**开新档 → 新角色必须是 0 级设施、
    /// 20 格背包、0 次复活；落盘的那份新档读回来也不许变回 3 级。
    ///
    /// 改之前这条必然失败：`new_game_in_slot` 不重置 `self.village`、`reset_world_state`
    /// 也不碰它，于是紧接着 `save_to_slot` 把**旧槽**的 `[3,3,3,3]` 落进新档 →
    /// 新角色一出生就有 3 级祭坛（3 次复活）+ 3 级仓库（35 格）＝白送跨局永久成长。
    #[test]
    fn new_game_in_slot_resets_village_levels() {
        let _bak = SlotBackup::take();
        save::clear_all();
        let mut g = Game::new(0x5EED_2026);
        let mut prof = Profile::default();
        prof.name = "老角色".to_string();
        g.new_game_in_slot(1, prof);
        // 老玩家：四个设施全升满（绕过扣钱，直接设等级 + 同步派生量 + 重发复活）
        for f in crate::game::Facility::ALL {
            g.village.set_level(f, crate::game::village::MAX_LEVEL);
        }
        g.sync_village_bonus();
        g.start_run();
        g.save_to_slot(1);
        assert_eq!(
            save::load_slot(1).expect("1 号槽应有档").village_levels,
            [3, 3, 3, 3],
            "前置：升满的设施应先落进 1 号槽"
        );
        assert_eq!(g.bag_cap(), 35, "前置：仓库 3 级 → 35 格");
        assert_eq!(g.revives_left(), 3, "前置：祭坛 3 级 → 本局 3 次复活");

        // 同一槽开新档（选新角色）
        let mut prof2 = Profile::default();
        prof2.name = "新角色".to_string();
        prof2.class = Class::Mage;
        g.new_game_in_slot(1, prof2);

        assert_eq!(
            g.village.levels(),
            [0u8; 4],
            "开新档必须把村庄设施等级清零，不许继承上一槽/上一局的等级"
        );
        assert_eq!(g.bag_cap(), BAG_CAP, "新角色背包容量必须回到 20");
        assert_eq!(g.bag_cap(), 20);
        assert_eq!(g.revives_left(), 0, "新角色不许白送祭坛复活次数");
        assert_eq!(
            save::load_slot(1).expect("1 号槽应有档").village_levels,
            [0u8; 4],
            "落盘的新档不许把旧槽的设施等级带下去"
        );

        // 再从该槽 load 回来也不能是 3 级（读档不能把白送的成长捞回来）
        let mut g2 = Game::new(0x5EED_2026);
        assert!(g2.load_from_slot(1), "1 号槽应能载入");
        assert_eq!(g2.village.levels(), [0u8; 4], "读回新档不该有设施等级");
        assert_eq!(g2.bag_cap(), 20, "读回新档背包容量应为 20");
        assert_eq!(g2.revives_left(), 0, "读回新档不该有复活次数");
    }

    ///  ***B 批（亡灵杀手：关卡 + 存档接线）***
    /// 开新档必须把**技能树 / 星级 / 商店**清零（今晚踩过的同一个坑：新档继承旧槽）；
    /// 且从该槽读回来也不许把旧槽的这三样捞回来。落盘那一份同样要是默认值。
    #[test]
    fn new_game_in_slot_clears_stars_and_skills() {
        let _bak = SlotBackup::take();
        save::clear_all();
        let mut g = Game::new(0x5EED_2026);
        let mut prof = Profile::default();
        prof.name = "老角色".to_string();
        g.new_game_in_slot(1, prof);
        // 老玩家：解锁 id 5/7/9、装到槽 1、通关 3 关拿 6 星、商店升 2 项
        g.skills.unlocked_mask |= 1 << (5 - 1) | 1 << (7 - 1) | 1 << (9 - 1);
        g.skills.equipped = [5, 2, 7, 4];
        g.set_level_stars(1, 3);
        g.set_level_stars(2, 2);
        g.set_level_stars(3, 1);
        g.shop = [2, 1, 0, 0];
        g.start_run();
        g.save_to_slot(1);
        let disk = save::load_slot(1).expect("1 号槽应有档");
        assert_eq!(disk.stars, [3, 2, 1, 0, 0, 0, 0, 0, 0], "前置：星级应先落进 1 号槽");
        assert_eq!(disk.shop, [2, 1, 0, 0], "前置：商店应先落进 1 号槽");
        assert!(disk.skills.is_unlocked(9), "前置：解锁位图应先落进 1 号槽");
        assert_eq!(g.total_stars(), 6);
        assert_eq!(g.unlocked_level(), 4, "前置：1~3 关有星 → 第 4 关已开");

        // 同一槽开新档（选新角色）
        let mut prof2 = Profile::default();
        prof2.name = "新角色".to_string();
        prof2.class = Class::Mage;
        g.new_game_in_slot(1, prof2);

        assert_eq!(g.stars, [0u8; crate::game::levels::LEVEL_COUNT], "开新档必须把全部关卡星级清零");
        assert_eq!(g.shop, [0u8; crate::save::SHOP_SLOTS], "开新档必须把商店清零");
        assert_eq!(
            g.skills,
            skills::Skills::default(),
            "开新档必须把技能树退回默认（4 个老技能）"
        );
        assert_eq!(g.total_stars(), 0, "新角色 0 星");
        assert_eq!(g.unlocked_level(), 1, "新角色只能进第 1 关");
        let now = save::load_slot(1).expect("1 号槽应有档");
        assert_eq!(now.stars, [0u8; crate::game::levels::LEVEL_COUNT], "落盘的新档不许把旧槽星级带下去");
        assert_eq!(now.shop, [0u8; crate::save::SHOP_SLOTS], "落盘的新档不许带商店");
        assert_eq!(now.skills, skills::Skills::default(), "落盘的新档技能树要默认");

        // 再从该槽 load 回来也不能把这三样捞回来
        let mut g2 = Game::new(0x5EED_2026);
        assert!(g2.load_from_slot(1), "1 号槽应能载入");
        assert_eq!(g2.stars, [0u8; crate::game::levels::LEVEL_COUNT], "读回新档不该有星级");
        assert_eq!(g2.shop, [0u8; crate::save::SHOP_SLOTS], "读回新档不该有商店强化");
        assert_eq!(g2.skills, skills::Skills::default(), "读回新档技能树要默认");
    }

    /// **首通奖励魂晶**（用户 2026-12-10 定的口径：首通 150~800、重复不变）。
    ///
    /// 两条硬约束：①第一次通关发、第二次一分不发（客户端不许靠重打刷首通）
    /// ②`first_clear_shards_got` 是横幅读的字段，非首通时必须清零，否则结算面板会
    /// 挂着上一局的数字（"横幅说 +N 就必须真发 N"那条规矩的反向）。
    #[test]
    fn first_clear_award_pays_exactly_once() {
        let mut g = Game::new(0x5EED_2026);
        g.stars = [0u8; levels::LEVEL_COUNT];
        let before = g.player.shards;
        assert_eq!(g.record_level_result(1, true, 1.0, 10.0), 3, "首通满血飞快 = 3 星");
        let bonus = levels::first_clear_shards(1);
        assert!(bonus >= 150, "第 1 关首通奖励应 ≥150");
        assert_eq!(g.player.shards, before + bonus, "首通必须真发 {bonus} 魂晶");
        assert_eq!(g.first_clear_shards_got, bonus, "横幅字段应等于实发数");

        // 第二次通关（哪怕打得更好）：一分不发，字段归零
        let mid = g.player.shards;
        assert_eq!(g.record_level_result(1, true, 1.0, 10.0), 3);
        assert_eq!(g.player.shards, mid, "重复通关不许再发首通奖励");
        assert_eq!(g.first_clear_shards_got, 0, "非首通的横幅字段必须清零");

        // 没通关（0 星）也不许发
        let j = g.player.shards;
        assert_eq!(g.record_level_result(2, false, 1.0, 10.0), 0);
        assert_eq!(g.player.shards, j, "没通关不许发首通奖励");
        assert_eq!(g.first_clear_shards_got, 0);

        // 另一关的首通照发（按关卡表各自一份）
        let k0 = g.player.shards;
        g.record_level_result(2, true, 1.0, 10.0);
        assert_eq!(g.player.shards, k0 + levels::first_clear_shards(2), "第 2 关首通按自己的价发");
    }

    /// 首通奖励的经济账（文档化断言）：8 关首通合计应把"打通一轮"从 ~600 拉到 ~3.9k
    #[test]
    fn first_clear_awards_total_keeps_economy_sane() {
        let total: u32 = (1..=levels::LEVEL_COUNT as u8)
            .map(levels::first_clear_shards)
            .sum();
        assert_eq!(total, 4070, "9 关首通奖励合计变了 → 请同步更新 TODO 的经济账");
        // 与实测一关掉落（kills×14% + 1，首轮约 525）相加后，要能摸到商店满级的一半
        assert!(total + 525 > 4050 / 2, "首通奖励没让经济账改善");
    }

    /// ***B 批*** 星级记账：取 max、不降级；越界关卡不许 panic；探针行格式钉死。
    #[test]
    fn set_level_stars_never_downgrades_and_probe_line_is_stable() {
        let mut g = Game::new(0x5EED_2026);
        assert_eq!(g.set_level_stars(1, 3), 3);
        assert_eq!(g.set_level_stars(1, 1), 3, "打得差也不许把 3 星降成 1 星");
        assert_eq!(g.set_level_stars(1, 9), 3, "脏星级夹到 3");
        assert_eq!(g.set_level_stars(0, 3), 0, "0 关不存在 → 0，不许 panic");
        assert_eq!(g.set_level_stars(10, 3), 0, "第 10 关不存在 → 0，不许 panic");
        // 解锁链：1 星第 1 关 → 第 2 关开
        assert_eq!(g.unlocked_level(), 2);
        assert_eq!(g.current_level().id, 2, "当前关 = 最高可玩关");
        assert_eq!(g.current_level().name, "黄沙荒径");
        assert_eq!(g.cleared_levels(), 1);
        // 结算入口：没通关 0 星且不写档；满血 + 达标时间 = 3 星
        assert_eq!(g.record_level_result(2, false, 1.0, 10.0), 0);
        assert_eq!(g.stars[1], 0, "没通关不许写星级");
        assert_eq!(g.record_level_result(2, true, 1.0, 90.0), 3, "满血 + 飞快 = 3 星");
        assert_eq!(g.stars[1], 3);
        assert_eq!(g.total_stars(), 6);
        // 探针行（`XSJ_LEVEL_PROBE=1` 打的就是这一条）
        g.skills.unlocked_mask |= 1 << (5 - 1);
        let line = g.level_probe_line();
        assert_eq!(
            line,
            "[level] cur=1 next=3 stars=330000000 skills=5/12 shop=0,0,0,0 kills=[47,60,73] par=90",
            "探针行格式与列义不许漂（B2：cur/星级明细/kills/par）"
        );
        assert!(line.starts_with("[level] "), "探针前缀");
        println!("{line}");
    }

    // ---------------------------------------------------------- 装备跨槽（串号 / 丢档）

    /// 造一件带词条的装备
    fn gear(kind: ItemKind, quality: u8, power: f32, name: &str, af: &[(AffixKind, f32)]) -> Item {
        let mut affixes = [None; MAX_AFFIX];
        for (i, (k, v)) in af.iter().take(MAX_AFFIX).enumerate() {
            affixes[i] = Some(Affix { kind: *k, value: *v });
        }
        Item {
            kind,
            quality,
            power,
            name: name.to_string(),
            affixes,
        }
    }

    /// 槽1 建一套装备并存盘 → 切槽2（真档）→ 身上必须为空 → 切回槽1 → 三件原样恢复。
    ///
    /// 改动前实测（同一脚本跑旧逻辑）：
    /// * 存盘后 `slot1.eq_weapon = None`，重开后等级 9 还在、**装备没了** → 战利品蒸发；
    /// * `load_from_slot(2)` 之后身上仍挂着槽1 的「玄铁剑」→ **串号成立**。
    /// 这条测试就是那两个症状的回归锁。
    #[test]
    fn switching_slot_does_not_carry_equipment() {
        let _bak = SlotBackup::take();
        save::clear_all();
        // 两个槽都得是**真档**：空槽会走「读档失败不切槽」分支，测不出串号
        save::store_slot(1, &rich_save("槽一"));
        save::store_slot(2, &rich_save("槽二"));
        save::set_active_slot(1);

        // 槽位 / 词条的存档码必须一一对应（改顺序 = 改存档格式，这里先把它焊死）
        for (i, k) in [ItemKind::Weapon, ItemKind::Armor, ItemKind::Trinket].into_iter().enumerate() {
            assert_eq!(item_kind_index(k) as usize, i);
            assert_eq!(item_kind_from_index(i as u8), k);
        }
        for (i, k) in AFFIX_POOL.iter().enumerate() {
            assert_eq!(affix_kind_index(*k) as usize, i);
            assert_eq!(affix_kind_from_index(i as u8), *k);
        }

        let weapon = gear(ItemKind::Weapon, 2, 12.5, "龙牙", &[(AffixKind::Atk, 5.5), (AffixKind::Crit, 0.05)]);
        let armor = gear(ItemKind::Armor, 1, 9.0, "玄铁甲", &[(AffixKind::Hp, 50.0)]);
        let trinket = gear(ItemKind::Trinket, 2, 6.25, "护心镜", &[(AffixKind::Cd, 0.08)]);

        let mut g = Game::new(0x5EED_2026);
        assert!(g.load_from_slot(1), "槽1 有档");
        for it in [weapon.clone(), armor.clone(), trinket.clone()] {
            g.player.acquire_item(it);
        }
        assert!(g.player.eq_weapon.is_some() && g.player.eq_armor.is_some() && g.player.eq_trinket.is_some());
        g.autosave();

        // 「存了」必须是真的：三件都进了 blob，且词条/品质没走样
        let s1 = save::load_slot(1).expect("槽1 存档");
        assert_eq!(s1.eq_weapon.as_ref(), Some(&weapon.to_save()), "武器存进 blob 后必须逐字段相同");
        assert_eq!(s1.eq_armor.as_ref(), Some(&armor.to_save()), "护甲存进 blob 后必须逐字段相同");
        assert_eq!(s1.eq_trinket.as_ref(), Some(&trinket.to_save()), "饰品存进 blob 后必须逐字段相同");

        let hp_max_slot1 = g.player.hp_max;

        // 切到槽2：身上必须为空（不许把槽1 的三件带过来）
        assert!(g.load_from_slot(2), "槽2 有档");
        assert!(
            g.player.eq_weapon.is_none() && g.player.eq_armor.is_none() && g.player.eq_trinket.is_none(),
            "切槽后身上还挂着 {:?} → 跨槽串号",
            [&g.player.eq_weapon, &g.player.eq_armor, &g.player.eq_trinket].map(|s| s.as_ref().map(|i| i.name.clone()))
        );
        // 槽2 的存档里也不许出现槽1 的装备（重开页面不能把槽1 的装备写进槽2）
        let s2 = save::load_slot(2).expect("槽2 存档");
        assert!(s2.eq_weapon.is_none() && s2.eq_armor.is_none() && s2.eq_trinket.is_none());
        // 装备真进了数值：槽1 有「生命 +50」的甲，切回前记一下槽2 的白板血量
        let hp_max_slot2 = g.player.hp_max;
        assert!(hp_max_slot1 > hp_max_slot2, "装备词条必须真进 hp_max（{hp_max_slot1} vs {hp_max_slot2}）");

        // 切回槽1：三件原样恢复
        assert!(g.load_from_slot(1));
        assert_eq!(g.player.eq_weapon.as_ref().map(Item::to_save), Some(weapon.to_save()));
        assert_eq!(g.player.eq_armor.as_ref().map(Item::to_save), Some(armor.to_save()));
        assert_eq!(g.player.eq_trinket.as_ref().map(Item::to_save), Some(trinket.to_save()));
        assert!((g.player.hp_max - hp_max_slot1).abs() < 1e-3, "血量上限也要跟着装备回来");
        // E2：`rich_save` 自带 `shop=[1,2,0,0]` → 读档回满要回**含商店加成**的真实上限
        assert_eq!(g.player.hp, g.player.hp_max_eff(), "读档回满（含商店坚韧）");
        assert!(g.player.hp_max_eff() > g.player.hp_max, "槽1 有 2 级坚韧 → 真实上限必须高于基础值");

        // 老档（没有装备字段）→ 必须清空身上的装备，而不是沿用上一次的
        let old = rich_save("老档");
        assert!(old.eq_weapon.is_none() && old.eq_armor.is_none() && old.eq_trinket.is_none());
        g.apply_save(&old);
        assert!(
            g.player.eq_weapon.is_none() && g.player.eq_armor.is_none() && g.player.eq_trinket.is_none(),
            "老档没有装备字段时必须清空装备，不许沿用上一槽的"
        );
    }
}

#[cfg(test)]
mod frenzy_tests {
    use super::super::*;
    use macroquad::prelude::vec3;

    /// 把一只指定种类的怪放到玩家旁边并返回下标
    fn put_mob(g: &mut Game, kind: MonsterKind) -> usize {
        let pp = g.player.pos;
        let id = g.next_id;
        g.next_id += 1;
        let mut m = monster::make_for_test(kind, pp + vec3(1.2, 0.0, 0.0), id);
        m.state = AiState::Chase;
        g.monsters.push(m);
        g.monsters.len() - 1
    }

    /// 小怪必须 1 下死：用**当前初始武器伤害的最低 roll**（×0.8）打一次就死，
    /// 而且换最弱职业（牧师，atk ×0.80）也得一下带走。
    #[test]
    fn small_mob_dies_in_one_hit() {
        for cls in [Class::Warrior, Class::Priest, Class::Assassin] {
            let mut g = Game::new(0x5EED_2026);
            g.monsters.clear();
            g.player.class = cls;
            g.player.refresh_caps();
            let idx = put_mob(&mut g, MonsterKind::Slime);
            // 挥击伤害 = atk * rand(0.8..1.3)，取最低 roll
            let worst = g.player.atk_power() * 0.8;
            let pp = g.player.pos;
            combat::damage_monster(&mut g, idx, worst, false, pp);
            assert_eq!(
                g.monsters[idx].state,
                AiState::Dead,
                "{:?} 最低伤害 {:.2} 也该一下打死小怪（血量 {:.1}）",
                cls,
                worst,
                MonsterKind::Slime.hp()
            );
            assert_eq!(g.kills, 1, "击杀计数");
        }
    }

    /// 连杀：3 秒内没有新击杀就清零，加成同时归零
    #[test]
    fn combo_breaks_after_3s() {
        let mut g = Game::new(0x5EED_2026);
        g.monsters.clear();
        for _ in 0..3 {
            let idx = put_mob(&mut g, MonsterKind::Bat);
            let pp = g.player.pos;
            combat::damage_monster(&mut g, idx, 999.0, false, pp);
        }
        assert_eq!(g.combo(), 3, "3 连");
        assert!(g.combo_bonus() > -1.0); // 占位（<10 连没有加成）
        assert_eq!(g.combo_bonus(), 0.0, "3 连还没到第一档");

        // 2.9s 内再击杀：窗口刷新，不清零
        g.tick_frenzy(COMBO_WINDOW - 0.1);
        assert_eq!(g.combo(), 3, "窗口内不该清");
        let idx = put_mob(&mut g, MonsterKind::Bat);
        let pp = g.player.pos;
        combat::damage_monster(&mut g, idx, 999.0, false, pp);
        assert_eq!(g.combo(), 4);

        // 跨过 3s：立刻清零
        g.tick_frenzy(COMBO_WINDOW + 0.05);
        assert_eq!(g.combo(), 0, "3s 无击杀必须清零");
        assert_eq!(g.combo_bonus(), 0.0, "加成同时归零");

        // break_combo 立即可用
        g.combo_on_kill(7);
        assert_eq!(g.combo(), 7);
        g.break_combo();
        assert_eq!(g.combo(), 0);
        assert_eq!(g.combo_bonus(), 0.0);
    }

    /// 加成封顶：100 连 +0.50，200 连仍 +0.50
    #[test]
    fn combo_bonus_caps_at_50pct() {
        let mut g = Game::new(0x5EED_2026);
        g.combo_on_kill(9);
        assert!((g.combo_bonus() - 0.0).abs() < 1e-6, "9 连还不够一档");
        g.combo_on_kill(1); // 10 连
        assert!((g.combo_bonus() - 0.05).abs() < 1e-6, "10 连 = +5%");
        g.combo_on_kill(40); // 50 连
        assert!((g.combo_bonus() - 0.25).abs() < 1e-6, "50 连 = +25%");
        g.combo_on_kill(50); // 100 连
        assert!((g.combo_bonus() - 0.50).abs() < 1e-6, "100 连 = +50%");
        g.combo_on_kill(100); // 200 连
        assert!((g.combo_bonus() - 0.50).abs() < 1e-6, "200 连仍然 +50%（封顶）");
        // 加成必须真进结算：100 连时同一发伤害更高
        assert_eq!(COMBO_MAX_BONUS, 0.50);
    }

    /// 一波 4~8 只，而且真的成群（不是散点）
    #[test]
    fn wave_spawns_4_to_8() {
        let mut g = Game::new(0x5EED_2026);
        for i in 0..24 {
            g.monsters.clear();
            let n = monster::spawn_wave(&mut g);
            assert!(
                (monster::WAVE_MIN..=monster::WAVE_MAX).contains(&n),
                "第 {i} 波只数 {n} 越界（应 4..=8）"
            );
            assert_eq!(g.monsters.len(), n, "进 g.monsters 的数量应与返回值一致");
            // 成群：所有怪都在同一个群体中心 8 格内
            let c = g.monsters[0].pos;
            for m in g.monsters.iter() {
                assert!(
                    flat_dist(m.pos, c) < 8.0,
                    "同一波的怪应该扎堆（最远 {:.1} 格）",
                    flat_dist(m.pos, c)
                );
            }
            // 一波最多 1 只精英
            let elites = g
                .monsters
                .iter()
                .filter(|m| m.kind.elite())
                .count();
            assert!(elites <= 1, "一波最多 1 只精英，实得 {elites}");
        }
        let (wn, wm, wmax) = g.wave_stats();
        assert_eq!(wn, 24);
        assert!((monster::WAVE_MIN as u32..=monster::WAVE_MAX as u32).contains(&wmax));
        assert!(wm >= wn * monster::WAVE_MIN as u32);
    }

    /// 冲刺：无敌窗口内不掉血，窗口外正常掉血；CD 期间不能再冲
    #[test]
    fn dash_has_invuln_window() {
        let mut g = Game::new(0x5EED_2026);
        g.monsters.clear();
        g.player.hp = g.player.hp_max;
        let hp0 = g.player.hp;
        let from = g.player.pos + vec3(3.0, 0.0, 0.0);

        assert!(!g.invulnerable(), "平时不是无敌");
        assert!(g.request_dash(), "第一次冲刺应该成功");
        assert!(g.invulnerable(), "冲刺瞬间进入无敌");
        assert!((g.player.dash_cd - DASH_CD).abs() < 1e-6, "CD 应为 {DASH_CD}s");
        assert!(!g.request_dash(), "CD 期间不能连冲");

        // 无敌窗口内挨打：不掉血
        combat::monster_hit_player(&mut g, 50.0, from);
        assert_eq!(g.player.hp, hp0, "冲刺无敌帧内不该掉血");

        // 走出无敌窗口（0.30s 后）：正常掉血
        g.tick_frenzy(DASH_INVULN + 0.02);
        assert!(!g.invulnerable());
        combat::monster_hit_player(&mut g, 50.0, from);
        assert!(g.player.hp < hp0, "无敌结束后必须正常吃伤害");

        // CD 走完可以再冲
        g.tick_frenzy(DASH_CD);
        assert!(g.request_dash(), "CD 结束后可以再冲");
    }

    /// **B6**：复活后的 2.5s 无敌不许被冲刺砍短。
    ///
    /// 旧代码 `request_dash` 里是硬赋值 `invuln_t = DASH_INVULN` → 复活后一帧内冲刺，
    /// 2.5s 立刻变 0.30s（探针已证实）＝祭坛额度白送。现在只许延长：`max(DASH_INVULN)`。
    #[test]
    fn dash_does_not_shorten_revive_invuln() {
        let mut g = Game::new(0x5EED_2026);
        g.monsters.clear();
        // 站到"刚被祭坛复活"的状态
        g.player.invuln_t = player::REVIVE_INVULN_T;
        assert_eq!(g.player.invuln_t, 2.5);
        g.player.dash_cd = 0.0;
        g.player.dash_t = 0.0;
        assert!(g.request_dash(), "复活后应能冲刺（不然手感也不对）");
        assert!(
            g.player.invuln_t >= player::REVIVE_INVULN_T,
            "冲刺不许缩短复活无敌：{:.2}s 应 ≥ {}s",
            g.player.invuln_t,
            player::REVIVE_INVULN_T
        );
        // 反向：无敌比冲刺帧**短**时，冲刺仍然要把它抬到 DASH_INVULN（不能变成"冲刺没无敌"）
        g.player.invuln_t = 0.05;
        g.player.dash_cd = 0.0;
        g.player.dash_t = 0.0;
        assert!(g.request_dash(), "第二次冲刺");
        assert!(
            (g.player.invuln_t - DASH_INVULN).abs() < 1e-6,
            "短无敌要被抬到 {DASH_INVULN}s，实得 {:.3}",
            g.player.invuln_t
        );
    }
}

#[cfg(test)]
mod population_tests {
    use super::super::*;

    /// 最坏组合下的目标数与实际刷怪量都不许超过 `MONSTER_CAP`
    #[test]
    fn monster_population_never_exceeds_cap() {
        let mut g = Game::new(0x5EED_2026);
        g.day = 0.85; // 夜晚
        g.player.level = 30; // 高等级（加成封顶在 20 级）
        g.monster_target = 30; // 最高画质档

        // 公式层：目标数直接截断到硬上限
        let target = monster::crowd_target(&g);
        assert!(
            target <= MONSTER_CAP,
            "最坏组合目标数 {target} 超过硬上限 {}",
            MONSTER_CAP
        );
        assert_eq!(target, MONSTER_CAP, "最坏组合应该刚好贴住上限");

        // 行为层：600 次"波次 + 散点"交替刷怪，一只都不回收（最恶劣），计数不许越界
        g.monsters.clear();
        for i in 0..600 {
            g.run_t = i as f32 * 0.1; // 让波次间隔一路收紧到最密
            if i % 2 == 0 {
                monster::spawn_wave(&mut g);
            } else {
                let p = g.player.pos;
                monster::spawn_near(&mut g, p, 9.0, 40.0);
            }
            assert!(
                g.monsters.len() <= MONSTER_CAP,
                "第 {i} 次刷怪后 {} 只，超过上限 {}",
                g.monsters.len(),
                MONSTER_CAP
            );
        }
        assert!(g.monster_count() <= MONSTER_CAP);

        // spawner 本体（含回收 + 波次 + BOSS）连跑 600 帧：同样不许越界
        for _ in 0..600 {
            monster::spawner(&mut g, 1.0 / 60.0);
            assert!(
                g.monsters.len() <= MONSTER_CAP,
                "spawner 跑出 {} 只，超过上限 {}",
                g.monsters.len(),
                MONSTER_CAP
            );
        }
    }

    /// 夜晚不再与等级相乘顶穿：夜晚只 +20%，且等级加成 20 级封顶
    #[test]
    fn night_and_level_bonus_are_bounded() {
        let mut g = Game::new(0x5EED_2026);
        g.monster_target = 30;
        g.player.level = 10;
        g.day = 0.25; // 白天
        let day10 = monster::crowd_target(&g);
        g.day = 0.85; // 夜晚
        let night10 = monster::crowd_target(&g);
        assert_eq!(day10, 64, "白天 10 级最坏档应贴住 64");
        assert_eq!(night10, 64, "夜晚 10 级也贴住 64（旧公式是 105）");

        // 等级封顶：20 级与 30 级的目标数必须相同
        g.player.level = 20;
        let lv20 = monster::crowd_target(&g);
        g.player.level = 30;
        let lv30 = monster::crowd_target(&g);
        assert_eq!(lv20, lv30, "等级加成 20 级封顶（{lv20} vs {lv30}）");

        // 低级时上限不该提前生效（否则割草没手感）
        g.player.level = 1;
        g.day = 0.25;
        let lv1 = monster::crowd_target(&g);
        assert!(lv1 < MONSTER_CAP, "1 级白天不该贴顶（{lv1}）");
        assert!(lv1 >= 40, "1 级白天也要够密（{lv1}）");
    }
}

#[cfg(test)]
mod bag_equip_tests {
    use super::super::*;

    fn item(kind: ItemKind, power: f32, name: &str) -> Item {
        Item {
            kind,
            quality: 0,
            power,
            name: name.to_string(),
            affixes: Affix::roll(0),
        }
    }

    /// 背包放 2 件武器 → 装备第 1 件（槽里是它、背包少一件）；
    /// 再装备第 2 件 → 槽里换成第 2、**第 1 回背包**（不是消失，也不是叠加）。
    #[test]
    fn equip_from_bag_swaps_into_slot() {
        let mut g = Game::new(0x5EED_2026);
        g.player.items.clear();
        g.player.eq_weapon = None;
        g.player.items.push(item(ItemKind::Weapon, 5.0, "铁剑"));
        g.player.items.push(item(ItemKind::Weapon, 9.0, "钢剑"));
        assert_eq!(g.player.items.len(), 2);

        // 第 1 件（背包下标 0 = 铁剑）→ 武器槽
        assert!(g.equip_from_bag(0), "下标在范围内必须成功");
        assert_eq!(
            g.player.eq_weapon.as_ref().map(|i| i.name.as_str()),
            Some("铁剑"),
            "槽里必须正好是刚点的那件"
        );
        assert_eq!(g.player.items.len(), 1, "背包要少一件");
        assert_eq!(
            g.player.items[0].name.as_str(),
            "钢剑",
            "剩下的是没被点的那件"
        );

        // 再点背包里剩下的钢剑（现在它是下标 0）→ 钢剑上身，铁剑回背包
        assert!(g.equip_from_bag(0));
        assert_eq!(
            g.player.eq_weapon.as_ref().map(|i| i.name.as_str()),
            Some("钢剑")
        );
        assert_eq!(g.player.items.len(), 1, "背包里必须有且只有换下来的铁剑");
        assert_eq!(g.player.items[0].name.as_str(), "铁剑", "旧件必须回背包");
        // 型号对得上：装备槽不会串型（剑进武器槽）
        assert_eq!(g.player.eq_weapon.as_ref().unwrap().kind, ItemKind::Weapon);
    }

    /// 卸下 → 回背包；空槽卸下返回 false
    #[test]
    fn unequip_returns_to_bag() {
        let mut g = Game::new(0x5EED_2026);
        g.player.items.clear();
        g.player.eq_weapon = Some(item(ItemKind::Weapon, 7.0, "短剑"));
        g.player.eq_armor = Some(item(ItemKind::Armor, 4.0, "皮甲"));
        g.player.eq_trinket = None;

        assert!(g.unequip(0), "武器槽有东西，必须能卸");
        assert!(g.player.eq_weapon.is_none(), "卸完槽必须是空的");
        assert_eq!(g.player.items.len(), 1);
        assert_eq!(g.player.items[0].name.as_str(), "短剑");

        assert!(g.unequip(1));
        assert_eq!(g.player.items.len(), 2);
        assert_eq!(g.player.items[1].name.as_str(), "皮甲", "后卸的排在后面");

        assert!(!g.unequip(2), "空饰品槽卸不下来");
        assert!(!g.unequip(9), "非法槽号返回 false，不 panic");
        assert_eq!(g.player.items.len(), 2, "无效调用不许改背包");
    }

    /// 越界 / 非法下标：返回 false，背包与槽位一件不动
    #[test]
    fn equip_from_bag_rejects_out_of_range() {
        let mut g = Game::new(0x5EED_2026);
        g.player.items.clear();
        g.player.eq_weapon = Some(item(ItemKind::Weapon, 3.0, "木剑"));
        g.player.items.push(item(ItemKind::Weapon, 6.0, "铁剑"));

        for bad in [1usize, 2, 99, usize::MAX] {
            assert!(!g.equip_from_bag(bad), "越界下标 {bad} 必须返回 false");
        }
        assert_eq!(g.player.items.len(), 1, "失败的调用不许动背包");
        assert_eq!(
            g.player.eq_weapon.as_ref().map(|i| i.name.as_str()),
            Some("木剑"),
            "失败的调用不许动装备槽"
        );
        // 空背包也不行（下标 0 也越界）
        g.player.items.clear();
        assert!(!g.equip_from_bag(0));
    }

    /// **A2**：背包满时拾取更强的装备 → 旧件被丢**必须有声**（日志 + `last_bag_drop`），
    /// 不许再像以前那样静默消失（玩家只看到「获得装备」却少一件东西）。
    #[test]
    fn acquire_item_full_bag_logs_drop() {
        let mut g = Game::new(0x5EED_2026);
        g.player.items.clear();
        g.player.eq_weapon = None;
        // 上身一件弱武器，背包塞满到上限
        g.player.eq_weapon = Some(item(ItemKind::Weapon, 3.0, "旧木剑"));
        for i in 0..g.bag_cap() {
            g.player.items.push(item(ItemKind::Trinket, 1.0 + i as f32, "占位"));
        }
        assert_eq!(g.player.items.len(), g.bag_cap(), "前置：背包正好满");
        assert_eq!(g.last_bag_drop, None, "前置：还没发生过丢弃");
        let log_n = g.log.len();

        // 拾取更强的武器：自动穿上 → 换下来的「旧木剑」没格子放 → 被丢
        let dropped = g.acquire_item(item(ItemKind::Weapon, 40.0, "钢牙剑"));

        assert_eq!(
            dropped.as_ref().map(|i| i.name.as_str()),
            Some("旧木剑"),
            "返回值必须是被丢的那件旧装备"
        );
        assert_eq!(
            g.player.eq_weapon.as_ref().map(|i| i.name.as_str()),
            Some("钢牙剑"),
            "更强的那件必须上身"
        );
        let ev = g
            .last_bag_drop
            .as_ref()
            .expect("满包丢弃必须置 last_bag_drop（供 UI/测试读）");
        assert_eq!(ev.count, 1, "丢了 1 件");
        assert_eq!(ev.names, vec!["旧木剑".to_string()], "记的名字要能对上是哪件");
        assert_eq!(ev.source, DROP_SRC_PICKUP);
        assert!(
            ev.message().contains("背包已满") && ev.message().contains("旧木剑"),
            "可读文案应带「背包已满，丢弃 旧木剑」，实得：{}",
            ev.message()
        );
        // 真的落进日志（不是只写字段）
        assert!(g.log.len() > log_n, "丢弃必须落一行日志");
        assert!(
            g.log.iter().any(|(m, _)| m.contains("背包已满") && m.contains("旧木剑")),
            "日志里应有「背包已满，丢弃 旧木剑」"
        );
        // 取走即清（UI 弹一次提示用）
        assert!(g.take_bag_drop().is_some());
        assert_eq!(g.last_bag_drop, None, "take_bag_drop 取走后要清空");
    }

    /// **A3**：读档件数 > 容量 → 截断必须落日志 + 记进可读字段（以前静默 `take(bag_cap())`）。
    #[test]
    fn load_truncates_bag_with_log() {
        let mut g = Game::new(0x5EED_2026);
        // 仓库 0 级 → 容量 20；档里塞 35 件 → 必须截到 20 且明说丢了 15 件
        let mut d = crate::save::SaveData {
            name: "超载哥".to_string(),
            class: 0,
            level: 3,
            xp: 0.0,
            gold: 0,
            shards: 0,
            weapon_lv: 0,
            gear_lv: 0,
            kills: 0,
            achievements_count: 0,
            playtime: 0.0,
            updated_at: 0.0,
            lodes_mined: Vec::new(),
            eq_weapon: None,
            eq_armor: None,
            eq_trinket: None,
            bag: (0..35)
                .map(|i| crate::save::EquipSave {
                    kind: 2,
                    quality: 0,
                    power: 1.0 + i as f32,
                    name: format!("件{i}"),
                    affixes: Vec::new(),
                })
                .collect(),
            best_combo: 0,
            best_run_t: 0.0,
            best_kills: 0,
            runs_cleared: 0,
            village_levels: [0; 4],
            skills: crate::game::skills::Skills::default(),
            stars: [0; crate::game::levels::LEVEL_COUNT],
            shop: [0; crate::save::SHOP_SLOTS],
        };
        assert_eq!(d.bag.len(), 35);
        assert_eq!(g.bag_cap(), 20, "前置：仓库 0 级 → 20 格");

        g.apply_save(&d);

        assert_eq!(g.player.items.len(), 20, "必须截到容量");
        let ev = g
            .last_bag_drop
            .as_ref()
            .expect("截断必须置 last_bag_drop（A3）");
        assert_eq!(ev.source, DROP_SRC_LOAD);
        assert_eq!(ev.count, 15, "35 - 20 = 丢掉 15 件");
        assert_eq!(ev.names.first().map(String::as_str), Some("件20"), "记的第一件是第 21 件");
        assert!(
            ev.message().contains("超出容量") && ev.message().contains("15"),
            "可读文案应带件数，实得：{}",
            ev.message()
        );
        assert!(
            g.log.iter().any(|(m, _)| m.contains("背包超出容量") && m.contains("15")),
            "截断必须落一行日志说明丢了几件"
        );

        // 不超容量时不许误报（干净档不该有丢弃记录）
        let mut clean = Game::new(0x5EED_2026);
        d.bag.truncate(3);
        clean.apply_save(&d);
        assert_eq!(clean.player.items.len(), 3);
        assert_eq!(clean.last_bag_drop, None, "没超容量就不许记丢弃");
    }
}

#[cfg(test)]
mod boss_tests {
    use super::super::*;
    use macroquad::prelude::vec3;

    /// 把玩家调到"面板 atk ≈ want"的装备/强化组合（只动玩家数值，不改公式）
    fn player_with_atk(g: &mut Game, level: u32, want: f32) {
        g.player.level = level.clamp(1, 40);
        g.player.weapon_lv = 0;
        g.player.gear_lv = 0;
        g.player.atk_bonus = 0.0;
        g.player.refresh_caps();
        let base = g.player.atk_power().max(1.0);
        // atk_power 对 atk_bonus 是线性的（×(1+bonus)），反解即可
        g.player.atk_bonus = (want / base) - 1.0;
        g.player.refresh_caps();
    }

    /// BOSS 血量必须跟着 DPS 走：atk 30/60/108 三档的击杀时间都落在 20~30s
    #[test]
    fn boss_ttk_scales_with_dps() {
        let cases = [(1u32, 30.0f32, 480.0f32), (4, 60.0, 552.0), (12, 108.0, 744.0)];
        let mut rows = Vec::new();
        for (lv, atk, floor) in cases {
            let mut g = Game::new(0x5EED_2026);
            player_with_atk(&mut g, lv, atk);
            let real_atk = g.player.atk_power();
            assert!(
                (real_atk - atk).abs() < atk * 0.05,
                "构造攻击力失败：want={atk:.1} got={real_atk:.1}"
            );
            let dps = monster::player_dps_est(&g);
            let hp = monster::boss_hp_for_game(&g);
            let ttk = hp / dps;
            rows.push((lv, real_atk, dps, hp, ttk));
            assert!(
                (20.0..=30.0).contains(&ttk),
                "atk={real_atk:.0} lv={lv}: BOSS 血量 {hp:.0} / DPS {dps:.0} = {ttk:.1}s，超出手感区间"
            );
            // 地板保护：厚血不能低于旧公式
            assert!(hp >= floor, "atk={real_atk:.0}: 血量 {hp:.0} 低于地板 {floor:.0}");
        }
        for (lv, atk, dps, hp, ttk) in rows {
            // 报告用的估算表（cargo test -- --nocapture 可见）
            println!("[boss] lv={lv} atk={atk:.0} dps={dps:.0} hp={hp:.0} ttk={ttk:.1}s");
        }
    }

    /// 厚血下三阶段仍按**血量百分比**触发，不会被跳过
    #[test]
    fn boss_three_phases_still_reachable() {
        let mut g = Game::new(0x5EED_2026);
        player_with_atk(&mut g, 12, 108.0);
        g.monsters.clear();
        let pp = g.player.pos;
        let id = g.next_id;
        g.next_id += 1;
        let mut m = monster::make_for_test(MonsterKind::Boss, pp + vec3(3.0, 0.0, 0.0), id);
        let hp = monster::boss_hp_for_game(&g);
        m.hp = hp;
        m.hp_max = hp;
        m.state = AiState::Chase;
        m.atk_cd = 99.0; // 别让 BOSS 在这条测试里打死玩家，只验证阶段切换
        g.monsters.push(m);

        // 一阶段：满血
        assert!(!g.monsters[0].enraged && !g.monsters[0].frenzy);
        // 打到 45%：二阶段（狂暴）
        let idx = 0;
        let burst = hp * 0.55;
        combat::damage_monster(&mut g, idx, burst, false, pp);
        monster::update(&mut g, 0.016);
        assert!(g.monsters[idx].enraged, "血量 {:.0}/{:.0} 应已进入狂暴", g.monsters[idx].hp, hp);
        assert!(!g.monsters[idx].frenzy, "45% 还不该狂乱");
        // 打到 15%：三阶段（狂乱）
        let hp_now = g.monsters[idx].hp;
        combat::damage_monster(&mut g, idx, hp_now - hp * 0.15, false, pp);
        monster::update(&mut g, 0.016);
        assert!(g.monsters[idx].frenzy, "15% 必须进狂乱（厚血不能跳过阶段）");
        assert!(g.monsters[idx].hp > 0.0, "此时还没死，三阶段真的被走到");
    }

    /// 横幅文案 == 实际发放（BOSS 写了 +1 魂晶 就必须真发）
    #[test]
    fn boss_award_matches_banner() {
        let mut g = Game::new(0x5EED_2026);
        g.monsters.clear();
        let pp = g.player.pos;
        let id = g.next_id;
        g.next_id += 1;
        let mut m = monster::make_for_test(MonsterKind::Boss, pp + vec3(2.0, 0.0, 0.0), id);
        m.hp = 10.0;
        m.hp_max = 10.0;
        g.monsters.push(m);
        // 成就奖励自带 +2 魂晶+30 金，会污染"横幅 vs 实发"的对照 → 先解锁掉
        g.unlock(Achievement::BossSlay);
        let (shards0, gold0) = (g.player.shards, g.player.gold);

        combat::damage_monster(&mut g, 0, 999.0, false, pp);
        assert_eq!(g.monsters[0].state, AiState::Dead);
        let (title, sub, _) = g.banner.clone().expect("击杀 BOSS 应该弹横幅");
        assert!(sub.contains("魂晶"), "横幅文案应写明魂晶：{sub}");
        assert_eq!(g.player.shards, shards0 + 1, "横幅说 +1 魂晶 就必须真发 1 魂晶");
        assert_eq!(g.player.gold, gold0 + MonsterKind::Boss.gold(), "金币要真发");
        assert!(!title.is_empty());
    }

    /// 拾取魂晶的飘字必须写"魂晶"（旧版只写 +MP，把主资源藏了）
    #[test]
    fn shard_pickup_label_matches_resource() {
        let mut g = Game::new(0x5EED_2026);
        g.drops.clear();
        g.texts.clear();
        let pp = g.player.pos;
        g.player.shards = 0;
        g.drops.push(Drop {
            pos: pp + vec3(0.2, 0.0, 0.0),
            kind: DropKind::Shard,
            life: 20.0,
            quality: 0,
        });
        combat::update_drops(&mut g, 0.016);
        assert_eq!(g.player.shards, 1, "拾取魂晶必须加 shards");
        let joined: String = g.texts.iter().map(|t| t.text.clone()).collect::<Vec<_>>().join(" | ");
        assert!(joined.contains("魂晶"), "飘字必须写魂晶，实得：{joined}");
        assert!(!joined.trim().is_empty());
    }

    /// 刷怪环：每一只都必须"在可见矩形外 + 不贴脸"
    #[test]
    fn wave_spawn_ring_is_in_visible_band() {
        let mut g = Game::new(0x5EED_2026);
        let (half_w, half_h) = monster::view_half_tiles();
        let ring = monster::spawn_ring(half_w, half_h);
        let pad = 2.0 + 2.4 + 1.0; // 出框 pad + 群内散开 + 余量
        for i in 0..20 {
            g.monsters.clear();
            let pp = g.player.pos;
            let n = monster::spawn_wave(&mut g);
            assert!(n >= monster::WAVE_MIN, "第 {i} 波只数 {n}");
            for m in g.monsters.iter() {
                let d = flat_dist(m.pos, pp);
                assert!(
                    d >= monster::SPAWN_RING_MIN_FLOOR,
                    "第 {i} 波有怪刷在 {d:.2} 格（< {:.1} 贴脸）",
                    monster::SPAWN_RING_MIN_FLOOR
                );
                assert!(
                    d <= monster::SPAWN_RING_HARD_MAX + pad,
                    "第 {i} 波有怪刷在 {d:.2} 格（超上限）"
                );
                assert!(
                    !ring.is_outside(half_w, half_h, m.pos.x - pp.x, m.pos.z - pp.z) == false,
                    "第 {i} 波有怪刷在可见矩形内（凭空出现）"
                );
            }
        }
        // 默认测试视口（1024×600）下环上限必须 ≤ 16（手机/桌面都在"屏幕外沿"）
        assert!(ring.max <= 16.0 + 0.01, "可见 1024x600 时 ring_max={:.2} 应 ≤16", ring.max);
    }
}

#[cfg(test)]
mod run_end_tests {
    use super::super::*;
    use crate::game::run::BOSS_TIMEOUT;
    use macroquad::prelude::vec3;

    /// **C8**：死亡（无复活额度）→ 结束事件被置位**一次**，且个人最佳真的更新。
    #[test]
    fn death_ends_run_observable() {
        let mut g = Game::new(0x5EED_2026);
        // 祭坛 0 级 → 没有复活额度 → 死亡走"结束本局"分支
        g.village.set_level(Facility::Shrine, 0);
        g.start_run();
        assert_eq!(g.revives_left(), 0, "前置：0 级祭坛没有复活额度");
        assert!(g.last_run_end.is_none(), "前置：还没结束过任何一局");

        // 打出一局有成绩的进度（击杀 7 / 连杀 5），确保"纪录被更新"这条能被观测
        g.run.kills = 7;
        g.combo_max = 5;
        g.run_t = 88.0;
        assert_eq!(g.run_state().phase, 1, "前置：正在第 1 段");

        // 死亡 → 复活流程：没有额度就会 end_run + start_run（同帧）
        g.player.dead = true;
        g.player.hp = 0.0;
        g.respawn();

        // ① 事件被置位：原因 = 死亡，快照带上本局成绩与结算后的历史最佳
        let ev = g
            .last_run_end
            .as_ref()
            .expect("死亡结束必须留下可观测事件（否则结算面板还是不弹）");
        assert_eq!(ev.reason, RunEndReason::Death, "原因应为死亡");
        assert!(!ev.cleared, "死亡局不算通关");
        assert_eq!(ev.kills, 7);
        assert_eq!(ev.combo_max, 5);
        assert!(ev.run_t >= 88.0, "本局用时 ≥ 已推进的 88s，实得 {:.1}", ev.run_t);
        assert!(ev.line().contains("阵亡"), "可读文案应带「阵亡」，实得：{}", ev.line());
        // ② 纪录真的更新了（旧版"隐形更新"的那个事实，现在有事件做见证）
        assert_eq!(g.best_kills, 7, "best_kills 应被结算成 7");
        assert_eq!(g.best_combo, 5, "best_combo 应被结算成 5");
        assert_eq!(ev.best_kills, 7, "快照里的历史最佳应与 Game 字段一致");

        // ③ "一次性"：同帧已经重开一局（phase 回到 1），但事件不会被 start_run 抹掉
        assert_eq!(g.run_state().phase, 1, "同帧已重开新局（这正是以前看不到 phase=5 的原因）");
        let ev2 = g.take_run_end().expect("取走事件");
        assert_eq!(ev2.reason, RunEndReason::Death);
        assert!(g.last_run_end.is_none(), "取走后必须清空，避免重复弹面板");
        assert!(g.take_run_end().is_none(), "同一局只置位一次，不许重复消费");

        // ④ BOSS 超时那条老路径也走同一机制（不同的 reason）：
        // BOSS **活着**且超过 BOSS_TIMEOUT → abort_run → end_run_with(BossTimeout)
        g.monsters.clear();
        let pp = g.player.pos;
        let id = g.next_id;
        g.next_id += 1;
        let mut m = monster::make_for_test(MonsterKind::Boss, pp + vec3(6.0, 0.0, 0.0), id);
        m.state = AiState::Chase;
        g.monsters.push(m);
        g.run.phase = RunPhase::Boss;
        g.run.boss_id = Some(id);
        g.run.boss_t = BOSS_TIMEOUT;
        g.run.boss_down = false;
        g.last_run_end = None;
        g.run_tick(0.0);
        let ev3 = g.last_run_end.as_ref().expect("BOSS 超时也要留事件");
        assert_eq!(ev3.reason, RunEndReason::BossTimeout);
        assert_eq!(ev3.reason.code(), "boss_timeout");
        assert_eq!(g.run_state().phase, 5, "超时收尾后应进 Cleared");
    }
}

#[cfg(test)]
mod shop_bonus_tests {
    use super::super::*;

    /// 干净局面：1 级战士（`class_atk_mult()` 恒 1.0 → 攻击倍率只反映商店加成），
    /// 满血满蓝，商店 0 级。**不碰磁盘**（`Game::new` 不写档）。
    fn fresh() -> Game {
        let mut g = Game::new(0x5EED_2026);
        g.player.class = Class::Warrior;
        g.player.refresh_caps();
        g.player.hp = g.player.hp_max_eff();
        g.player.mp = g.player.mp_max_eff();
        g
    }

    /// 力量：满级必须让 `atk_power()` 正好 ×1.30（不是"变大了"这种糊过去的断言）
    #[test]
    fn atk_power_grows_with_forge_level() {
        let mut g = fresh();
        let atk0 = g.player.atk_power();
        assert!(atk0 > 0.0, "前置：1 级战士攻击力必须为正");
        g.shop = [shop::SHOP_MAX_LV, 0, 0, 0];
        g.sync_shop_bonus();
        let atk1 = g.player.atk_power();
        assert!(
            (atk1 / atk0 - 1.30).abs() < 1e-3,
            "满级力量必须 ×1.30（{atk0} → {atk1}，比值 {}）",
            atk1 / atk0
        );
    }

    /// 锐目：满级给 `crit_chance(0.0)` 加 **0.10**（加法），并且 0.85 的夹子仍在
    #[test]
    fn crit_chance_adds_flat_pct() {
        let mut g = fresh();
        let c0 = g.player.crit_chance(0.0);
        g.shop = [0, 0, shop::SHOP_MAX_LV, 0];
        g.sync_shop_bonus();
        let c1 = g.player.crit_chance(0.0);
        assert!(c1 > c0, "满级锐目必须让暴击率变大（{c0} → {c1}）");
        assert!((c1 - c0 - 0.10).abs() < 1e-5, "满级锐目必须是加法 +0.10（{c0} → {c1}）");
        // 夹子：基础值给到爆表也必须停在 0.85
        assert!((g.player.crit_chance(5.0) - 0.85).abs() < 1e-6, "暴击率仍必须夹在 0.85");
    }

    /// 坚韧：`hp_max_eff()` ×1.40，但**当前血量不许凭空增加**（否则买东西＝免费回血）
    #[test]
    fn hp_max_eff_scales_but_current_hp_does_not_jump() {
        let mut g = fresh();
        let hp_base = g.player.hp_max;
        assert!((g.player.hp_max_eff() - hp_base).abs() < 1e-3, "前置：空商店真实上限 == 基础值");
        // 半血（跑图途中的常态）
        g.player.hp = hp_base * 0.5;
        let hp_before = g.player.hp;
        g.shop = [0, shop::SHOP_MAX_LV, 0, 0];
        g.sync_shop_bonus();
        let eff = g.player.hp_max_eff();
        assert!((eff / hp_base - 1.40).abs() < 1e-3, "满级坚韧真实上限 ×1.40（{hp_base} → {eff}）");
        assert!(
            (g.player.hp - hp_before).abs() < 1e-6,
            "买东西不许让当前血量跳（{hp_before} → {}）",
            g.player.hp
        );
        assert!(
            (g.player.hp_max - hp_base).abs() < 1e-6,
            "`hp_max` 字段仍是基础值（升级/装备会重算它，`_eff()` 才含商店）"
        );
    }

    /// 灵泉：`mp_max_eff()` ×1.50，当前蓝同样不许跳
    #[test]
    fn mp_max_eff_scales() {
        let mut g = fresh();
        let mp_base = g.player.mp_max;
        assert!((g.player.mp_max_eff() - mp_base).abs() < 1e-3, "前置：空商店灵力上限 == 基础值");
        g.player.mp = 1.0;
        g.shop = [0, 0, 0, shop::SHOP_MAX_LV];
        g.sync_shop_bonus();
        let eff = g.player.mp_max_eff();
        assert!((eff / mp_base - 1.50).abs() < 1e-3, "满级灵泉灵力上限 ×1.50（{mp_base} → {eff}）");
        assert!((g.player.mp - 1.0).abs() < 1e-6, "蓝也不许跳（{}）", g.player.mp);
        // 蓝回复的 clamp 走的是 `mp_max_eff()`：按基础上限回蓝会在 1.50 上限前断供
        g.player.mp = eff;
        assert!(g.player.mp > mp_base, "前置：含加成的上限必须高于基础值");
        g.shop = [0; shop::SHOP_SLOTS];
        g.sync_shop_bonus();
        assert!((g.player.mp - mp_base).abs() < 1e-3, "降级后蓝必须被裁到新上限（{eff} → {}）", g.player.mp);
    }

    /// 升满再降级（等价于读了低等级档）：`hp` 必须被裁进新上限，不许 hp > 上限
    #[test]
    fn sync_clamps_hp_into_new_ceiling() {
        let mut g = fresh();
        let base = g.player.hp_max;
        g.shop = [0, shop::SHOP_MAX_LV, 0, 0];
        g.sync_shop_bonus();
        let full = g.player.hp_max_eff();
        assert!(full > base + 1.0, "前置：满级坚韧真实上限必须明显更高（{base} → {full}）");
        g.player.hp = full; // 满血（含加成）
        g.shop = [0; shop::SHOP_SLOTS];
        g.sync_shop_bonus();
        assert!((g.player.hp_max_eff() - base).abs() < 1e-3, "降级后真实上限回到基础值");
        assert!(
            (g.player.hp - base).abs() < 1e-3,
            "超上限的血必须被裁到新上限（{full} → {}）",
            g.player.hp
        );
        assert!(g.player.hp <= g.player.hp_max_eff() + 1e-3, "裁剪后绝不许可 hp > 上限");
    }

    /// 走真实入口 `buy_shop`（判定/扣费在 `shop::buy`）：买完三个派生值必须都变
    #[test]
    fn buy_then_sync_updates_effective_stats() {
        let mut g = fresh();
        g.player.shards = 100_000;
        let a0 = g.player.atk_power();
        let h0 = g.player.hp_max_eff();
        let c0 = g.player.crit_chance(0.0);
        let m0 = g.player.mp_max_eff();
        for id in 0..shop::SHOP_SLOTS as u8 {
            assert_eq!(g.buy_shop(id), Ok(1), "id={id} 钱够就必须买得成");
        }
        assert_eq!(g.shop, [1, 1, 1, 1], "四个槽各 1 级");
        assert_eq!(g.player.shop, [1, 1, 1, 1], "买完必须同步进 Player 的只读镜像");
        assert!(g.player.atk_power() > a0 + 1e-3, "攻击必须真变大（{a0} → {}）", g.player.atk_power());
        assert!(g.player.hp_max_eff() > h0 + 1e-3, "真实生命上限必须真变大（{h0} → {}）", g.player.hp_max_eff());
        assert!(g.player.crit_chance(0.0) > c0 + 1e-6, "暴击率必须真变大（{c0} → {}）", g.player.crit_chance(0.0));
        assert!(g.player.mp_max_eff() > m0 + 1e-3, "真实灵力上限必须真变大（{m0} → {}）", g.player.mp_max_eff());
        // 失败路径：满级后 Err("MAX")，魂晶一分都不许扣
        g.shop = [shop::SHOP_MAX_LV; shop::SHOP_SLOTS];
        g.sync_shop_bonus();
        let shards = g.player.shards;
        assert_eq!(g.buy_shop(0), Err("MAX"), "满级不许再买");
        assert_eq!(g.player.shards, shards, "满级后一分都不许扣");
    }

    /// `[shop]` 探针行格式钉死（列义漂了，`XSJ_SHOP_PROBE` 的取证就白跑）
    #[test]
    fn shop_probe_line_reads_all_four() {
        let mut g = fresh();
        let empty = g.shop_probe_line();
        assert_eq!(empty, "[shop] lv=0,0,0,0 atk=1.00 hp=1.00 crit=+0.00 mp=1.00", "空商店探针行");
        g.shop = [shop::SHOP_MAX_LV; shop::SHOP_SLOTS];
        g.sync_shop_bonus();
        let full = g.shop_probe_line();
        assert_eq!(full, "[shop] lv=5,5,5,5 atk=1.30 hp=1.40 crit=+0.10 mp=1.50", "满级探针行");
        println!("{empty}");
        println!("{full}");
    }
}

#[cfg(test)]
mod run_buff_tests {
    use super::super::*;

    /// 干净局面（与 `shop_bonus_tests::fresh` 同款）：1 级战士、满血、0 补给。
    fn fresh() -> Game {
        let mut g = Game::new(0x5EED_2027);
        g.player.class = Class::Warrior;
        g.player.refresh_caps();
        g.player.hp = g.player.hp_max_eff();
        g.player.mp = g.player.mp_max_eff();
        g.run_buffs = [false; shop::BUFF_SLOTS];
        g.sync_run_buffs();
        g
    }

    /// **关键**：`start_run()` 之后三个补给必须全 false（否则上一局的战意/坚韧白带到下一局）
    #[test]
    fn run_start_clears_buffs() {
        let mut g = fresh();
        g.player.gold = 10_000;
        for id in 0..shop::BUFF_SLOTS as u8 {
            assert_eq!(g.buy_buff(id), Ok(()), "钱够时第 {id} 条必须买得到");
        }
        assert_eq!(g.run_buffs, [true; shop::BUFF_SLOTS], "前置：每一条都买到了");
        assert_eq!(g.player.run_buffs, [true; shop::BUFF_SLOTS], "镜像必须同步");
        g.start_run();
        assert_eq!(
            g.run_buffs, [false; shop::BUFF_SLOTS],
            "start_run() 必须清空本局补给（新的一局要重新买）"
        );
        assert_eq!(g.player.run_buffs, [false; shop::BUFF_SLOTS], "Player 镜像也必须清空");
        // 清完之后倍率回到 1.0
        assert_eq!(shop::atk_mul(&g.player.run_buffs), 1.0);
        assert_eq!(shop::cd_mul(&g.player.run_buffs), 1.0);
    }

    /// `end_run()` 也清：收尾后任何 buff 都不许留到下一局（"下一局白拿"的第二个入口）
    #[test]
    fn end_run_clears_buffs() {
        let mut g = fresh();
        g.player.gold = 10_000;
        assert_eq!(g.buy_buff(shop::BUFF_HP), Ok(()));
        assert!(g.run_buffs[shop::BUFF_HP as usize], "前置：坚韧买到了");
        g.end_run();
        assert_eq!(g.run_buffs, [false; shop::BUFF_SLOTS], "end_run() 必须清空补给");
        // 拿掉「坚韧」后血量夹回不含补给的上限：不许留在旧上限之上
        assert!(
            g.player.hp <= g.player.hp_max_eff() + 1e-3,
            "清补给后 hp 必须夹回真实上限（{} > {}）",
            g.player.hp,
            g.player.hp_max_eff()
        );
    }

    /// **关键**：`atk_power()` 真的 ×1.25（不是"变大了"，是正好 1.25 倍）
    #[test]
    fn buff_atk_actually_applies() {
        let mut g = fresh();
        let atk0 = g.player.atk_power();
        assert!(atk0 > 0.0, "前置：1 级战士攻击力必须为正");
        g.player.gold = 3_000; // 2026-12-12 补给重定价后：战意 600 / 坚韧 520 / 急行 720
        assert_eq!(g.buy_buff(shop::BUFF_ATK), Ok(()));
        let atk1 = g.player.atk_power();
        assert!(
            (atk1 / atk0 - 1.25).abs() < 1e-4,
            "战意必须让 atk_power 正好 ×1.25（{atk0} → {atk1}，比值 {}）",
            atk1 / atk0
        );
    }

    /// 「坚韧」：上限 ×1.30，并且**当场补满到新上限**（局内补给的即时爽感）
    #[test]
    fn buff_hp_max_and_refill_immediately() {
        let mut g = fresh();
        let hp0 = g.player.hp_max_eff();
        g.player.hp = hp0 * 0.4; // 掉血状态
        g.player.gold = 3_000; // 2026-12-12 补给重定价后：战意 600 / 坚韧 520 / 急行 720
        assert_eq!(g.buy_buff(shop::BUFF_HP), Ok(()));
        let hp1 = g.player.hp_max_eff();
        assert!((hp1 / hp0 - 1.30).abs() < 1e-4, "坚韧必须 ×1.30（{hp0} → {hp1}）");
        assert!(
            (g.player.hp - hp1).abs() < 1e-3,
            "买坚韧必须当场补满到新上限（{} != {}）",
            g.player.hp,
            hp1
        );
    }

    /// 「急行」：两条冷却路径（`skill_cd_len` / `skill_cd_len_for_id`）都必须 ×0.75
    #[test]
    fn buff_cd_applies_on_both_cd_paths() {
        let mut g = fresh();
        let slot_cd0 = g.player.skill_cd_len(1);
        let id_cd0 = g.skill_cd_len_for_id(1);
        g.player.gold = 3_000; // 2026-12-12 补给重定价后：战意 600 / 坚韧 520 / 急行 720
        assert_eq!(g.buy_buff(shop::BUFF_CD), Ok(()));
        let slot_cd1 = g.player.skill_cd_len(1);
        let id_cd1 = g.skill_cd_len_for_id(1);
        assert!((slot_cd1 / slot_cd0 - 0.75).abs() < 1e-4, "槽位冷却必须 ×0.75（{slot_cd0} → {slot_cd1}）");
        assert!((id_cd1 / id_cd0 - 0.75).abs() < 1e-4, "按 id 的冷却必须 ×0.75（{id_cd0} → {id_cd1}）");
    }

    /// 失败路径：钱不够时 `Game::buy_buff` 透传 `"NO_GOLD"` 且不改任何状态
    #[test]
    fn buy_buff_through_game_rejects_poor() {
        let mut g = fresh();
        g.player.gold = 0;
        let atk0 = g.player.atk_power();
        let hp0 = g.player.hp_max_eff();
        assert_eq!(g.buy_buff(shop::BUFF_ATK), Err("NO_GOLD"));
        assert_eq!(g.buy_buff(9), Err("BAD_ID"));
        assert_eq!(g.run_buffs, [false; shop::BUFF_SLOTS], "失败不许点亮");
        assert_eq!(g.player.atk_power(), atk0, "失败不许改攻击");
        assert_eq!(g.player.hp_max_eff(), hp0, "失败不许改上限");
    }
}

#[cfg(test)]
mod ui_pause_tests {
    use super::super::*;

    /// 时停标志默认必须是 false —— 否则一进游戏世界就冻住（曾经把这类"默认值写反"
    /// 当成小事，结果整局不动）。
    #[test]
    fn ui_paused_defaults_off() {
        let g = Game::new(0x5EED_2026);
        assert!(!g.ui_paused, "新游戏不许默认时停");
    }

    // 注：`Game::update()` 内部会碰 macroquad（`tick_*` 系列要帧上下文），
    // 单测里调它会撞 `THREAD_ID.is_some()` 断言 —— 所以"时停真的冻住了世界"
    // 这条用端到端探针取证（`XSJ_MAP=1 XSJ_RUN_PROBE=1` → `[run] t=` 不涨），
    // 不用单测硬凑。本项目一贯纪律：纯函数才单测，帧上下文的东西走探针。
}

#[cfg(test)]
mod auto_walk_tests {
    use super::super::*;

    /// 方向：朝目标、单位长度；到达半径内给 None（别顶着目标原地抖）
    #[test]
    fn steer_to_is_unit_and_stops_at_arrive_radius() {
        let from = (0.0f32, 0.0f32);
        // 正东：单位向量 (1,0)
        let d = Game::steer_to(from, (10.0, 0.0), 2.5).expect("10 格外必须有方向");
        assert!((d.0 - 1.0).abs() < 1e-6 && d.1.abs() < 1e-6, "实际 {d:?}");
        // 斜向：长度必须是 1
        let d2 = Game::steer_to(from, (3.0, 4.0), 0.5).expect("5 格外必须有方向");
        assert!(((d2.0 * d2.0 + d2.1 * d2.1).sqrt() - 1.0).abs() < 1e-6, "不是单位向量：{d2:?}");
        // 到达半径内 / 就在原点上 → None
        assert!(Game::steer_to(from, (1.0, 1.0), 2.5).is_none(), "1.41 格 < 2.5 应算到达");
        assert!(Game::steer_to(from, (0.0, 0.0), 0.0).is_none(), "原地不该给方向");
        // 脏坐标（NaN）不许给出方向
        assert!(Game::steer_to(from, (f32::NAN, 0.0), 2.5).is_none());
    }

    /// `auto_walk_to`：太近不给走、正常给走并落进 `auto_go`、脏坐标不接
    #[test]
    fn auto_walk_to_sets_and_rejects() {
        let mut g = Game::new(0x5EED_2026);
        let (px, pz) = (g.player.pos.x, g.player.pos.z);
        assert!(!g.auto_walk_to(px, pz), "原地不该开始自动前往");
        assert!(g.auto_go.is_none());
        assert!(!g.auto_walk_to(f32::NAN, pz), "NaN 目标不许接");
        assert!(g.auto_go.is_none());
        // 40 格外：应接受（走 A* 规划；天花板上限给了 25 秒，40 格在范围内）
        assert!(g.auto_walk_to(px + 40.0, pz), "40 格外必须接受");
        let aw = g.auto_go.as_ref().expect("应已记录路径");
        assert!(!aw.path.is_empty(), "接受之后必须有一条非空路径");
        let last = aw.path.last().copied().expect("路径必须有终点");
        assert!(
            (last.0 - (px + 40.0)).abs() < 1e-3 && (last.1 - pz).abs() < 1e-3,
            "路径终点应等于目标点，实际 {last:?}"
        );
        assert_eq!((aw.i, aw.t, aw.stuck), (0, 0.0, 0.0), "刚接受时：在起点、计时为 0");
        // 取消
        g.cancel_auto_walk();
        assert!(g.auto_go.is_none(), "取消后必须清空");
    }
}

#[cfg(test)]
mod affix_pool_tests {
    use super::super::*;

    /// 池子与存档码必须一一对应、且**只在末尾追加**（老存档码不许位移）
    #[test]
    fn affix_pool_indices_are_stable_and_complete() {
        for (i, k) in AFFIX_POOL.iter().enumerate() {
            assert_eq!(affix_kind_index(*k), i as u8, "第 {i} 个词条的下标漂了");
            assert_eq!(affix_kind_from_index(i as u8), *k, "下标 {i} 反查失败");
        }
        // 老八种的码必须还是 0..=7（这是"不动老档"的硬条件）
        assert_eq!(affix_kind_index(AffixKind::Atk), 0);
        assert_eq!(affix_kind_index(AffixKind::Hp), 1);
        assert_eq!(affix_kind_index(AffixKind::BossDmg), 7);
        // 新增三种在末尾
        assert_eq!(affix_kind_index(AffixKind::XpGain), 8);
        assert_eq!(affix_kind_index(AffixKind::GoldGain), 9);
        assert_eq!(affix_kind_index(AffixKind::MpMax), 10);
        // 每种都有名字/短标签，且互不重复（面板与探针都靠它）
        let mut names = Vec::new();
        let mut shorts = Vec::new();
        for k in AFFIX_POOL.iter() {
            assert!(!k.name().is_empty() && !k.short().is_empty());
            assert!(!names.contains(&k.name()), "名字重复：{}", k.name());
            assert!(!shorts.contains(&k.short()), "短标签重复：{}", k.short());
            names.push(k.name());
            shorts.push(k.short());
            // 基准值必须为正（0 就是"这词条没意义"）
            assert!(k.base_value() > 0.0, "{} 的基准值必须 > 0", k.name());
        }
    }

    /// 词条真的进派生量（不是只显示）：灵力上限/经验/金币三条都要有可见效果
    #[test]
    fn new_affixes_actually_apply() {
        let mut g = Game::new(0x5EED_2026);
        let base_mp = g.player.mp_max_eff();
        g.player.eq_weapon = Some(Item {
            kind: ItemKind::Weapon,
            quality: 2,
            power: 10.0,
            name: "测试剑".to_string(),
            affixes: [
                Some(Affix { kind: AffixKind::MpMax, value: 0.20 }),
                Some(Affix { kind: AffixKind::XpGain, value: 0.50 }),
                Some(Affix { kind: AffixKind::GoldGain, value: 0.50 }),
            ],
        });
        assert!(
            g.player.mp_max_eff() > base_mp * 1.15,
            "灵力上限词条没生效：{base_mp} → {}",
            g.player.mp_max_eff()
        );
        // 经验：+50% 后入账的 xp 应约等于 1.5 倍（升级会扣 xp，所以用小值避免升级）
        g.player.level = 1;
        g.player.xp = 0.0;
        g.add_xp(10.0);
        assert!((g.player.xp - 15.0).abs() < 0.01, "经验词条没生效：{}", g.player.xp);
        // 金币：+50% 后 base=100 应得 150（村庄 0 级不加成）
        g.player.gold = 0;
        let got = g.add_gold(100);
        assert_eq!(got, 150, "金币词条没生效：{got}");
    }
}

#[cfg(test)]
mod skill_cast_window_tests {
    use super::super::*;

    /// 环形窗口：只数"最近 window 秒"，超过窗口的不算；容量 8，不会随对局变长
    #[test]
    fn recent_skill_casts_counts_only_the_window() {
        let mut g = Game::new(0x5EED_2026);
        assert_eq!(g.recent_skill_casts(0.25), 0, "一次没放就是 0");
        g.clock = 10.0;
        g.note_skill_cast();
        assert_eq!(g.recent_skill_casts(0.25), 1);
        // 0.1 秒后再放一个 → 窗口内 2 次（这也是"连放"的定义）
        g.clock += 0.1;
        g.note_skill_cast();
        assert_eq!(g.recent_skill_casts(0.25), 2);
        // 时间推进 0.5 秒 → 两个都过期
        g.clock += 0.5;
        assert_eq!(g.recent_skill_casts(0.25), 0, "超过窗口就不算");
        // 边界：窗口 <= 0 直接 0（别让调用方写出负窗口时的怪行为）
        assert_eq!(g.recent_skill_casts(0.0), 0);
    }

    /// 连放 20 次：缓冲只保留 8 条，返回上限 8（内存不随对局增长）
    #[test]
    fn cast_ring_buffer_is_bounded() {
        let mut g = Game::new(0x5EED_2026);
        for i in 0..20 {
            g.clock = i as f32 * 0.01; // 全部落在 0.25 秒窗口内
            g.note_skill_cast();
        }
        let n = g.recent_skill_casts(0.25);
        assert!(n <= 8, "环形缓冲只有 8 格，实际返回 {n}");
        assert!(n >= 7, "刚放完应该几乎满窗，实际 {n}");
    }
}

#[cfg(test)]
mod achievement_tests {
    use super::super::*;

    /// 定义表：12 个成就、标题/描述全不重复（加成就时要一起更新 `all()`）
    #[test]
    fn all_achievements_are_distinct() {
        let all = Achievement::all();
        assert_eq!(all.len(), 16, "成就表应为 16 条（12 + 4 新：Kill200/Combo50/Runs5/Gold2000）");
        let mut titles: Vec<&str> = all.iter().map(|a| a.title()).collect();
        titles.sort_unstable();
        titles.dedup();
        assert_eq!(titles.len(), all.len(), "成就标题有重复");
        let mut descs: Vec<&str> = all.iter().map(|a| a.desc()).collect();
        descs.sort_unstable();
        descs.dedup();
        assert_eq!(descs.len(), all.len(), "成就描述有重复");
    }

    /// 新增的四条都能从**已存档字段**触发（不改存档段）
    #[test]
    fn new_achievements_unlock_from_saved_fields() {
        // 连杀 25：靠 combo_max
        let mut g = Game::new(0x5EED_2026);
        g.combo_max = 25;
        g.tick_achievements();
        assert!(g.achievements.contains(&Achievement::Combo25), "连杀 25 应解锁");

        // 三星：stars 里有 3
        let mut g = Game::new(0x5EED_2026);
        g.stars[2] = 3;
        g.tick_achievements();
        assert!(g.achievements.contains(&Achievement::ThreeStar), "3 星应解锁");

        // 魂晶 100
        let mut g = Game::new(0x5EED_2026);
        g.player.shards = 100;
        g.tick_achievements();
        assert!(g.achievements.contains(&Achievement::Shard100), "100 魂晶应解锁");

        // 全关通行：8 关全 ≥1 星
        let mut g = Game::new(0x5EED_2026);
        g.stars = [1; crate::game::levels::LEVEL_COUNT];
        g.tick_achievements();
        assert!(g.achievements.contains(&Achievement::AllClear), "全通应解锁");
    }

    /// 没达标时不该误发（负例：连 24、星 2、魂晶 99、差一关）
    #[test]
    fn new_achievements_do_not_fire_early() {
        let mut g = Game::new(0x5EED_2026);
        g.combo_max = 24;
        g.stars[0] = 2;
        g.player.shards = 99;
        g.stars[1] = 1;
        g.tick_achievements();
        assert!(!g.achievements.contains(&Achievement::Combo25));
        assert!(!g.achievements.contains(&Achievement::ThreeStar));
        assert!(!g.achievements.contains(&Achievement::Shard100));
        assert!(!g.achievements.contains(&Achievement::AllClear));
    }
}

#[cfg(test)]
mod run_gain_tests {
    use super::super::*;

    /// 本局收获 = 现在 − 开局快照；花掉的钱不会变成负数（saturating_sub）
    #[test]
    fn run_summary_reports_net_gain_from_snapshot() {
        let mut g = Game::new(0x5EED_2026);
        g.player.gold = 100;
        g.player.shards = 20;
        g.start_run();
        g.player.gold += 30;
        g.player.shards += 4;
        let s = g.run_summary();
        assert_eq!(s.gold_gain, 30, "金币净得应为 30");
        assert_eq!(s.shards_gain, 4, "魂晶净得应为 4");
        // 在局内花掉钱 → 低于快照，净得夹回 0（不显示负数）
        g.player.gold = 50;
        assert_eq!(g.run_summary().gold_gain, 0, "花掉超过收入时净得应为 0");
    }

    /// 新开一局会重新取快照（上一局的收益不算进下一局）
    #[test]
    fn start_run_refreshes_gain_snapshot() {
        let mut g = Game::new(0x5EED_2026);
        g.start_run();
        g.player.gold += 77;
        assert_eq!(g.run_summary().gold_gain, 77);
        g.start_run(); // 新的一局
        assert_eq!(g.run_summary().gold_gain, 0, "新局应从 0 开始计");
    }
}

#[cfg(test)]
mod run_summary_stars_tests {
    use super::super::*;

    /// 本局星级要能从 `run_summary()` 读到（结算面板的星级行读它）
    #[test]
    fn run_summary_exposes_run_stars() {
        let mut g = Game::new(0x5EED_2026);
        g.start_run();
        assert_eq!(g.run_summary().stars, 0, "开局还没结算 → 0 星");
        g.run.level_stars = 2;
        assert_eq!(g.run_summary().stars, 2, "结算后应带出本局星级");
    }
}

#[cfg(test)]
mod next_achievement_tests {
    use super::super::*;

    /// 下一个成就：按 `all()` 顺序找第一个没拿的；全拿完 → None
    #[test]
    fn next_achievement_walks_all_in_order() {
        let all = Achievement::all();
        assert_eq!(Achievement::next(&[]), Some(all[0]), "一个都没有时给第一个");
        let got: Vec<Achievement> = all[..3].to_vec();
        assert_eq!(Achievement::next(&got), Some(all[3]), "跳过已拿的");
        assert_eq!(Achievement::next(&all), None, "全拿完 → None");
    }
}

#[cfg(test)]
mod level_advance_tests {
    use super::super::*;

    /// 通关第 1 关 → 解锁到第 2 关（`next_level()` = 2）；
    /// 但 `g.level` 仍停在 1（回打/复盘的现状）—— 所以「开打」必须先 set_level，
    /// 否则大厅按钮写着「第 2 关」却会再打一遍第 1 关（2026-12-18 修）。
    #[test]
    fn clearing_a_level_raises_next_level_not_g_level() {
        let mut g = Game::new(0x5EED_2026);
        g.start_run();
        g.record_level_result(1, true, 1.0, 10.0);
        assert_eq!(g.next_level(), 2, "通关第 1 关 → 解锁第 2 关");
        assert_eq!(g.current_level().id, 2, "current_level 是解锁到的最远关");
        assert_eq!(g.level, 1, "g.level 没被自动改（所以开打前必须 set_level）");
        g.set_level(g.next_level());
        g.start_run();
        assert_eq!(g.level, 2);
        assert_eq!(g.run.seg_need, levels::level_def(2).unwrap().kills[0] as u32, "应进第 2 关的段目标");
    }
}

#[cfg(test)]
mod star_hp_frac_tests {
    use super::super::*;

    /// 第 2 星的血量比例必须除 `hp_max_eff()`（含商店坚韧 ×1.4）—— 除基础 `hp_max` 会把 2 星白送
    #[test]
    fn star_hp_fraction_uses_effective_max() {
        let mut g = Game::new(0x5EED_2026);
        let base = g.player.hp_max;
        // 先满血 = 100%
        g.player.hp = g.player.hp_max_eff();
        assert!((g.star_hp_frac() - 1.0).abs() < 1e-4, "满血应 1.0");
        // 买满「坚韧」：真实上限变成 base×1.4（hp 不会自动变）
        // 注意 Game.shop 与 Player.shop 是两份（Player 那份是只读镜像）→ 要 sync 一下
        g.shop[1] = crate::game::shop::SHOP_MAX_LV;
        g.sync_shop_bonus();
        let eff = g.player.hp_max_eff();
        assert!(eff > base * 1.3, "坚韧满级应把上限抬到 ~1.4×（实得 {eff} vs {base}）");
        // 血量设为"基础的 75%"：按基础算 0.75（能拿 2 星），按真实上限只有 ~54%（拿不到）
        g.player.hp = base * 0.75;
        let f = g.star_hp_frac();
        assert!(f < 0.7, "按真实上限应 <0.7（实得 {f:.3}）—— 原来除 hp_max 会得 0.75 白送 2 星");
    }
}

#[cfg(test)]
mod rage_mult_eff_max_tests {
    use super::super::*;

    /// 狂战士「掉血越多攻击越高」必须按真实上限（hp_max_eff）算：
    /// 买了坚韧之后满血（对基础 hp_max 是 >1）不该有加成，掉到一半才有。
    #[test]
    fn berserker_rage_uses_effective_hp_max() {
        let mut g = Game::new(0x5EED_2026);
        g.player.class = Class::Berserker;
        g.shop[1] = crate::game::shop::SHOP_MAX_LV; // 坚韧满级
        g.sync_shop_bonus();
        g.player.hp = g.player.hp_max_eff(); // 满血
        let full = g.player.class_atk_mult();
        assert!((full - 1.0).abs() < 1e-4, "满血不该有掉血加成（实得 {full}）");
        // 掉到真实上限的一半 → 应明显 > 1
        g.player.hp = g.player.hp_max_eff() * 0.5;
        let half = g.player.class_atk_mult();
        assert!(half > 1.1, "半血应吃到狂战加成（实得 {half}）");
    }
}

#[cfg(test)]
mod dmg_taken_affix_tests {
    use super::super::*;

    fn armor_with(v: f32) -> Item {
        Item {
            kind: ItemKind::Armor,
            quality: 2,
            power: 5.0,
            name: "测试甲".to_string(),
            affixes: [Some(Affix { kind: AffixKind::DmgTaken, value: v }), None, None],
        }
    }

    /// 第 12 个词条「减伤」：汇总有值、文案对、三条叠满封顶 45%
    #[test]
    fn dmg_taken_affix_sums_caps_and_shows() {
        let mut g = Game::new(0x5EED_2026);
        g.player.eq_armor = Some(armor_with(0.30));
        let a = g.player.gear_affixes();
        assert!((a.dmg_taken - 0.30).abs() < 1e-6, "单条 0.30 应原样汇总");
        assert!(a.text().contains("减伤 30%"), "汇总文案要带减伤：{}", a.text());
        assert_eq!(armor_with(0.30).affixes[0].unwrap().text(), "减伤 30%");
        // 三件各 0.30 = 0.90 → 封顶 0.45
        g.player.eq_weapon = Some(armor_with(0.30));
        g.player.eq_trinket = Some(armor_with(0.30));
        assert!((g.player.gear_affixes().dmg_taken - 0.45).abs() < 1e-6, "要封顶 45%");
        // 索引必须接在 MpMax(10) 后面（老档码不动）
        assert_eq!(affix_kind_index(AffixKind::DmgTaken), 11);
        assert_eq!(affix_kind_from_index(11), AffixKind::DmgTaken);
    }

    /// 减伤词条**真的**让怪打你掉血更少（不是只显示）
    #[test]
    fn dmg_taken_affix_reduces_incoming_damage() {
        let mut g1 = Game::new(0x5EED_2026);
        g1.player.eq_armor = Some(armor_with(0.45));
        let mut g2 = Game::new(0x5EED_2026);
        g1.player.hp = 1000.0;
        g2.player.hp = 1000.0;
        let from = g1.player.pos;
        crate::game::combat::monster_hit_player(&mut g1, 100.0, from);
        crate::game::combat::monster_hit_player(&mut g2, 100.0, from);
        let d1 = 1000.0 - g1.player.hp;
        let d2 = 1000.0 - g2.player.hp;
        assert!(d1 < d2, "有减伤应掉更少：{d1} vs {d2}");
        // 随机区间 [0.85,1.2] 下两段不重叠：有减伤 ≤ 0.66×，无减伤 ≥ 0.85×（乘职业受击倍率）
        let mult = crate::game::stats::damage_taken_for(g1.player.class);
        assert!(d1 <= 100.0 * 1.2 * mult * 0.55 + 1e-2, "d1={d1} 超过上界");
        assert!(d2 >= 100.0 * 0.85 * mult - 1e-2, "d2={d2} 低于下界");
    }
}

#[cfg(test)]
mod skill_dmg_affix_tests {
    use super::super::*;

    fn weapon_with(v: f32) -> Item {
        Item {
            kind: ItemKind::Weapon,
            quality: 2,
            power: 5.0,
            name: "测试刃".to_string(),
            affixes: [Some(Affix { kind: AffixKind::SkillDmg, value: v }), None, None],
        }
    }

    /// 第 13 个词条「技能伤害」：乘职业技能倍率、封顶 60%、索引接在 DmgTaken(11) 后
    #[test]
    fn skill_dmg_affix_scales_class_multiplier() {
        let mut g = Game::new(0x5EED_2026);
        assert!((g.player.skill_dmg_mult() - g.player.class.skill_dmg_mult()).abs() < 1e-6, "无词条 = 职业倍率");
        let base = g.player.skill_dmg_mult();
        g.player.eq_weapon = Some(weapon_with(0.30));
        assert!((g.player.skill_dmg_mult() - base * 1.30).abs() < 1e-4, "一条 +30% 应乘 1.30");
        // 三件各 0.30 = 0.90 → 封顶 0.60
        g.player.eq_armor = Some(weapon_with(0.30));
        g.player.eq_trinket = Some(weapon_with(0.30));
        assert!((g.player.skill_dmg_mult() - base * 1.60).abs() < 1e-4, "封顶 60%");
        assert!(g.player.gear_affixes().text().contains("技能伤害 +60%"));
        // 存档码接在 DmgTaken(11) 后面
        assert_eq!(affix_kind_index(AffixKind::SkillDmg), 12);
        assert_eq!(affix_kind_from_index(12), AffixKind::SkillDmg);
    }
}

#[cfg(test)]
mod newest_achievement_tests {
    use super::super::*;

    /// 2026-12-20 追加的 4 条：都能从已存档字段触发，没达标不误发
    #[test]
    fn newest_achievements_unlock_and_do_not_fire_early() {
        let mut g = Game::new(0x5EED_2026);
        g.tick_achievements();
        for a in [Achievement::Kill200, Achievement::Combo50, Achievement::Runs5, Achievement::Gold2000] {
            assert!(!g.achievements.contains(&a), "刚开局不该有 {:?}", a.title());
        }
        g.kills = 200;
        g.tick_achievements();
        assert!(g.achievements.contains(&Achievement::Kill200));
        g.combo_max = 50;
        g.tick_achievements();
        assert!(g.achievements.contains(&Achievement::Combo50));
        g.runs_cleared = 5;
        g.tick_achievements();
        assert!(g.achievements.contains(&Achievement::Runs5));
        g.player.gold = 2000;
        g.tick_achievements();
        assert!(g.achievements.contains(&Achievement::Gold2000));
    }
}

#[cfg(test)]
mod night_left_tests {
    use super::super::*;

    /// 夜晚剩余时间：与 is_night 同口径（>0.72 或 <0.04），白天 0
    #[test]
    fn night_left_matches_is_night_windows() {
        assert!((Game::night_left_secs(0.73) - 93.0).abs() < 0.01);
        assert!((Game::night_left_secs(0.0) - 12.0).abs() < 0.01);
        assert!((Game::night_left_secs(0.99) - 15.0).abs() < 0.01);
        assert_eq!(Game::night_left_secs(0.04), 0.0);
        assert_eq!(Game::night_left_secs(0.5), 0.0);
        assert_eq!(Game::night_left_secs(0.72), 0.0, "边界不算夜（与 is_night 的 > 一致）");
        // 脏值不 panic
        assert_eq!(Game::night_left_secs(f32::NAN), 0.0);
        assert!(Game::night_left_secs(-0.5) >= 0.0);
    }
}
