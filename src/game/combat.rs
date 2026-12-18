//! 战斗结算：伤害、暴击、击退、掉落拾取、死亡奖励。


use super::*;

/// 玩家打怪
pub fn damage_monster(g: &mut Game, idx: usize, dmg: f32, crit: bool, from: Vec3) {
    if idx >= g.monsters.len() {
        return;
    }
    // 词条：对 BOSS 伤害 +%（只对 BOSS 生效，真接进结算）
    let boss_k = g.monsters[idx].kind == MonsterKind::Boss;
    // 连杀加成：每 10 连 +5%，100 连封顶 +50%（唯一作用点在结算，别处不再乘）
    let combo_k = 1.0 + g.combo_bonus();
    let dmg = if boss_k {
        dmg * combo_k * (1.0 + g.player.gear_affixes().boss_dmg)
    } else {
        dmg * combo_k
    };
    let (pos, kind, color, hp_after) = {
        let m = &mut g.monsters[idx];
        if m.state == AiState::Dead {
            return;
        }
        m.hp -= dmg;
        m.hurt = 0.18;
        m.flash = 1.0; // 受击闪白（渲染层只读；这里只管状态）
        m.state_t = 0.0;
        // 击退
        let dir = flat(m.pos - from).normalize_or_zero();
        m.vel += dir * if crit { 7.0 } else { 4.0 };
        if m.state == AiState::Idle {
            m.state = AiState::Chase;
        }
        (m.pos, m.kind, m.kind.color(), m.hp)
    };

    // 本帧命中汇总（gfx/UI 读；big = 暴击 / 击杀 / 单次 >60% 目标血量）
    let hp_before = hp_after + dmg;
    let killed_now = hp_after <= 0.0;
    g.hit_fx.n += 1;
    g.hit_fx.crit |= crit;
    g.hit_fx.killed += killed_now as u32;
    g.hit_fx.big |= crit || killed_now || (hp_before > 0.0 && dmg >= hp_before * 0.6);
    g.hit_total += 1;

    let txt = if crit {
        format!("{:.0}!", dmg)
    } else {
        format!("{:.0}", dmg)
    };
    let color_text = if crit {
        Color::from_rgba(255, 214, 96, 255)
    } else {
        Color::from_rgba(255, 246, 230, 255)
    };
    g.push_text(vec3(pos.x, pos.y + kind.size() + 1.1, pos.z), txt, color_text);
    fx::burst(g, vec3(pos.x, pos.y + kind.size() * 0.8, pos.z), color, if crit { 10 } else { 5 }, 4.0);
    // 打击感：0.06s 顿帧 + 屏抖（暴击更强）
    if crit {
        g.crit_count += 1;
    }
    g.hit_feel(crit);
    // 命中光爆：走 lights 通道（0.18s，2→9 格扩张），暴击叠一层强度 1.6 的白光。
    // 颜色按玩家职业，所以战士命中是暖红、法师是蓝紫、牧师是金白。
    let flash_color = g.player.class.color();
    g.flash_hit(
        vec3(pos.x, pos.y + kind.size() * 0.6, pos.z),
        Color::new(
            0.55 + flash_color.r * 0.85,
            0.42 + flash_color.g * 0.80,
            0.30 + flash_color.b * 0.95,
            0.95,
        ),
        crit,
    );

    if hp_after <= 0.0 {
        kill_monster(g, idx);
    }
}

/// 掉落品质（**纯函数**，单测可喂）：普通怪 0/1/2 按 8% / 25% 分布；
/// **精英怪下限是 1（稀有）**，且传说概率提到 20% —— 打精英就该比打杂兵值。
pub fn roll_drop_quality(elite: bool, r1: f32, r2: f32) -> u8 {
    if elite {
        if r1 < 0.20 {
            2
        } else {
            1
        }
    } else if r1 < 0.08 {
        2
    } else if r2 < 0.25 {
        1
    } else {
        0
    }
}

fn kill_monster(g: &mut Game, idx: usize) {
    let (kind, pos, color, id, elite, treasure) = {
        let m = &mut g.monsters[idx];
        m.state = AiState::Dead;
        m.dead_t = 0.9;
        m.hp = 0.0;
        (m.kind, m.pos, m.kind.color(), m.id, m.elite, m.treasure)
    };
    g.kills += 1;
    g.combo_on_kill(1);
    // 词条：击杀回血 +N（真回血，不是显示）
    let heal = g.player.gear_affixes().kill_heal;
    if heal > 0.01 {
        let p = &mut g.player;
        // E2：商店「坚韧」抬的是 `hp_max_eff()`，按基础上限夹会把回血吃掉
        p.hp = (p.hp + heal).min(p.hp_max_eff());
    }
    crate::input::sfx(3);
    crate::input::vibrate(18);
    // 死亡爆散：碎块 + 一圈扩散环（2D 俯视下的"炸开"感）
    fx::burst(g, pos + vec3(0.0, kind.size() * 0.6, 0.0), color, 26, 7.5);
    fx::burst(g, pos + vec3(0.0, kind.size() * 0.3, 0.0), Color::new(1.0, 0.96, 0.86, 0.9), 8, 4.5);
    g.push_ring(pos, 0.15, 1.9 + kind.size() * 0.6, 0.32, Color::new(color.r, color.g, color.b, 0.9), 3.0);

    // 宝箱怪：必掉装备（稀有+）+ 2 魂晶 + 25 金币（走既有入账口，不另开路径）
    if treasure {
        g.player.shards = g.player.shards.saturating_add(2);
        g.add_gold(25);
        if g.drops.len() < 100 {
            g.drops.push(Drop {
                pos: pos + vec3(0.0, 0.4, 0.0),
                kind: DropKind::Gear,
                life: 30.0,
                quality: 2,
            });
        }
        g.push_text(
            pos + vec3(0.0, kind.size() + 1.6, 0.0),
            "宝箱怪掉落！".to_string(),
            Color::from_rgba(255, 235, 140, 255),
        );
    }

    // 精英被击破：给一条金光飘字（有反馈才知道"这只有额外奖励"）
    if elite {
        g.push_text(
            pos + vec3(0.0, kind.size() + 1.6, 0.0),
            "精英击破".to_string(),
            Color::from_rgba(255, 220, 120, 255),
        );
    }

    // 经验 / 金币（金币唯一入账口 `add_gold`：猎人小屋 +15%/级，**只乘金币**）
    // 精英怪：经验 ×2、金币 ×3（`ELITE_GOLD_MUL`），所以在入账前乘好
    g.add_xp(kind.xp() * if elite { 2.0 } else { 1.0 });
    g.add_gold(kind.gold() * if elite { crate::game::monster::ELITE_GOLD_MUL } else { 1 });

    // 掉落
    let roll = fastrand::f32();
    // BOSS 必掉装备；精英怪 35% 掉装备；普通怪 6%（三个条件合并，别写重复分支）
    let drop_kind = if kind == MonsterKind::Boss || (elite && roll < 0.35) || roll < 0.06 {
        Some(DropKind::Gear)
    } else if roll < 0.16 {
        Some(DropKind::Potion)
    } else if roll < 0.30 {
        Some(DropKind::Shard)
    } else if roll < 0.85 {
        Some(DropKind::Gold)
    } else {
        None
    };
    if let Some(k) = drop_kind {
        if g.drops.len() < 100 {
            g.drops.push(Drop {
                pos: pos + vec3(0.0, 0.4, 0.0),
                kind: k,
                life: 22.0,
                quality: roll_drop_quality(elite, fastrand::f32(), fastrand::f32()),
            });
        }
    }

    g.log(format!("击杀 {}（+{:.0} 经验）", kind.name(), kind.xp()));
    if kind == MonsterKind::Boss {
        // 横幅写"+1 魂晶"就必须真发（原来只有文案没有发放代码 = 假数字）
        g.player.shards += 1;
        g.unlock(crate::game::Achievement::BossSlay);
        g.log("击败深渊领主！");
        // 横幅**永远写奖励**（`boss_award_matches_banner` 这条单测就是钉这个的：
        // 曾经出现过"+1 魂晶"只是文案、没有发放代码的假数字）。
        // 首杀额外补一句指引 —— 走日志，不抢横幅，免得把奖励顶掉。
        g.show_banner("击败 深渊领主", "奖励 +90 金币 +1 魂晶 +220 经验");
        if !g.first_boss_seen {
            g.first_boss_seen = true;
            g.log(format!("阿婆说过：{}", super::dialogue::GUIDE_LINES[5]));
        }
    }
    // 「一局」的进度钩子放最后：段推进 / 关底 BOSS 收尾（横幅要盖过上面那条）
    g.run_on_kill(id);
}

/// 怪打玩家
pub fn monster_hit_player(g: &mut Game, dmg: f32, from: Vec3) {
    if g.player.dead {
        return;
    }
    // 冲刺无敌帧：整段不吃伤害（伤害也不打断冲刺）
    if g.player.invuln_t > 0.0 {
        g.push_text(
            g.player.pos + vec3(0.0, 2.3, 0.0),
            "闪避".to_string(),
            Color::from_rgba(160, 220, 255, 255),
        );
        return;
    }
    let iv = fastrand::f32() * 0.35 + 0.85;
    // 战士格挡：受击 -15%；再乘**词条减伤**（DmgTaken，封顶 45%，见 `gear_affixes`）
    let dr = g.player.gear_affixes().dmg_taken.clamp(0.0, 0.45);
    let dmg = dmg * iv * damage_taken_for(g.player.class) * (1.0 - dr);
    g.player.hp -= dmg;
    g.player.hurt = 0.22;
    crate::input::sfx(6);
    crate::input::vibrate(35);
    let dir = flat(g.player.pos - from).normalize_or_zero();
    g.player.vel += dir * 3.2;
    g.push_text(
        g.player.pos + vec3(0.0, 2.3, 0.0),
        format!("-{:.0}", dmg),
        Color::from_rgba(255, 110, 100, 255),
    );
    fx::burst(g, g.player.pos + vec3(0.0, 1.0, 0.0), Color::from_rgba(200, 60, 50, 255), 4, 3.0);
    if g.player.hp <= 0.0 {
        g.player.hp = 0.0;
        g.player.dead = true;
        // 死了就别再自动走（否则复活后继续闷头往目标冲，等于送人头）
        g.cancel_auto_walk();
        g.player.respawn_t = 2.6;
        g.break_combo(); // 死了就断连
        g.log("你倒下了…… 2 秒后复活");
        // 首次死亡给一句指引（`GUIDE_LINES[3]` = "死了不算结束 —— 你每死一次，灯就亮一分。"）
        // 只播一次：死了很多次还反复教，反而像嘲讽。
        if !g.first_death_seen {
            g.first_death_seen = true;
            g.show_banner("你倒下了", super::dialogue::GUIDE_LINES[3]);
        }
    }
}

/// 投射物更新：敌方飞行法术 → 命中玩家；玩家箭矢 / 法术弹 → 命中怪物（可穿透）
pub fn update_projectiles(g: &mut Game, dt: f32) {
    let ppos = g.player.pos + vec3(0.0, 0.9, 0.0);
    let mut enemy_hit: Option<(f32, Vec3)> = None;
    let mut friendly_hits: Vec<(usize, f32, bool, Vec3)> = Vec::new();

    for p in g.projectiles.iter_mut() {
        if p.life <= 0.0 {
            continue;
        }
        p.life -= dt;

        // 法师法术弹：轻微追踪最近的怪（"有追踪感"但依然可能打空）
        if p.friendly && p.homing > 0.0 {
            let mut best: Option<(f32, Vec3)> = None;
            for m in g.monsters.iter() {
                if m.state == AiState::Dead {
                    continue;
                }
                let d = flat_dist(m.pos, p.pos);
                if d < 9.0 && best.map(|(bd, _)| d < bd).unwrap_or(true) {
                    best = Some((d, m.pos));
                }
            }
            if let Some((_, tp)) = best {
                let want = flat(tp - p.pos).normalize_or_zero();
                let speed = p.vel.length().max(1.0);
                let cur = p.vel.normalize_or_zero();
                let steer = cur + want * (p.homing * dt * 0.6);
                if steer.length() > 0.001 {
                    p.vel = steer.normalize() * speed;
                }
            }
        }

        p.pos += p.vel * dt;

        // 撞地形：只对敌方法术生效。玩家箭矢/法术弹在俯视 2D 里穿过树丛是常态，
        // 否则森林地图里弓手会"箭全部凭空消失"。
        if !p.friendly
            && g
                .world
                .block(p.pos.x as i32, p.pos.y as i32, p.pos.z as i32)
                .solid()
        {
            p.life = 0.0;
            continue;
        }

        if p.friendly {
            let mut best: Option<(usize, f32)> = None;
            for (i, m) in g.monsters.iter().enumerate() {
                if m.state == AiState::Dead || m.id == p.last_hit {
                    continue;
                }
                let d = flat_dist(m.pos, p.pos);
                if d < p.radius + m.size * 0.5 && best.map(|(_, bd)| d < bd).unwrap_or(true) {
                    best = Some((i, d));
                }
            }
            if let Some((i, _)) = best {
                friendly_hits.push((i, p.dmg, p.crit, p.pos));
                p.last_hit = g.monsters[i].id;
                if p.pierce == 0 {
                    p.life = 0.0;
                } else {
                    p.pierce -= 1;
                }
            }
        } else if flat_dist(p.pos, ppos) < 1.1 && !g.player.dead {
            enemy_hit = Some((p.dmg, p.pos));
            p.life = 0.0;
        }
    }

    g.projectiles.retain(|p| p.life > 0.0);

    if !friendly_hits.is_empty() {
        crate::input::sfx(2);
        crate::input::vibrate(6);
        let n = friendly_hits.len() as u32;
        g.player.combo += n;
        g.player.combo_t = 2.6;
    }
    for (i, dmg, crit, pos) in friendly_hits {
        damage_monster(g, i, dmg, crit, pos);
        fx::burst(g, pos, Color::from_rgba(235, 240, 255, 255), 4, 2.4);
    }
    if let Some((dmg, from)) = enemy_hit {
        monster_hit_player(g, dmg, from);
        fx::burst(g, from, Color::from_rgba(210, 130, 90, 255), 8, 4.0);
    }
}

/// 骷髅法师喷出火球
pub fn spawn_bolt(g: &mut Game, from: Vec3, target: Vec3, dmg: f32) {
    if g.projectiles.len() >= 60 {
        return;
    }
    let dir = (target - from).normalize_or_zero();
    g.projectiles.push(Projectile {
        pos: from,
        vel: dir * 15.0,
        dmg,
        life: 2.4,
        friendly: false,
        kind: 0,
        pierce: 0,
        crit: false,
        radius: 1.1,
        homing: 0.0,
        last_hit: 0,
    });
    fx::burst(g, from, Color::from_rgba(230, 160, 90, 255), 4, 2.0);
}

/// 这件装备的**强度区间**（纯函数）：`base × (1+0.9q)` 到它的 1.6 倍。
///
/// 与 `roll_gear_item` 同一套公式（那边就是 `lo × (1+rand×0.6)`），
/// 所以商店预览里写的「强度 24~38」就是买下来真会落到的范围。
pub fn gear_power_range(kind: crate::game::ItemKind, q: u8) -> (f32, f32) {
    use crate::game::ItemKind;
    let base = match kind {
        ItemKind::Weapon => 3.0,
        ItemKind::Armor => 2.0,
        _ => 1.5,
    };
    let lo = base * (1.0 + q as f32 * 0.9);
    (lo, lo * 1.6)
}

/// 掉落物：吸附 + 拾取 + 过期
/// 滚一件装备：**掉落拾取与「每段奖励」共用这一处数值**（品质 → 力量 → 词条条数）。
///
/// `min_power` 是力量下限：段奖励传"身上这件 ×1.25"，保证发下来立刻比身上的强、能自动穿上。
pub fn roll_gear_item(kind: crate::game::ItemKind, q: u8, min_power: f32) -> crate::game::Item {
    use crate::game::ItemKind;
    let (lo, _hi) = gear_power_range(kind, q);
    let mut power = lo * (1.0 + fastrand::f32() * 0.6);
    if power < min_power {
        power = min_power;
    }
    let names = match kind {
        ItemKind::Weapon => ["铁剑", "钢刃", "龙牙"],
        ItemKind::Armor => ["皮甲", "锁子甲", "玄铁甲"],
        _ => ["木戒", "灵坠", "魂玉"],
    };
    let qi = (q as usize).min(2);
    crate::game::Item {
        kind,
        quality: q,
        power,
        name: names[qi].to_string(),
        affixes: crate::game::Affix::roll(q), // 普通 1 / 稀有 2 / 传说 3 条词条
    }
}

pub fn update_drops(g: &mut Game, dt: f32) {
    let ppos = g.player.pos;
    let alive = !g.player.dead;
    let mut gold = 0u32;
    let mut potion = 0;
    let mut shard = 0;
    let mut gear_qualities: Vec<u8> = Vec::new();
    let mut done: Vec<usize> = Vec::new();

    for (i, d) in g.drops.iter_mut().enumerate() {
        d.life -= dt;
        if d.life <= 0.0 {
            done.push(i);
            continue;
        }
        let target = ppos + vec3(0.0, 0.6, 0.0);
        let dist = flat_dist(d.pos, target);
        if alive && dist < 6.0 {
            let dir = flat(target - d.pos).normalize_or_zero();
            d.pos += dir * (10.0 - dist) * dt * 1.4;
        }
        if alive && dist < 1.3 {
            match d.kind {
                DropKind::Gold => gold += 5 + fastrand::u32(0..7),
                DropKind::Potion => potion += 1,
                DropKind::Shard => shard += 1,
                DropKind::Gear => gear_qualities.push(d.quality),
            }
            done.push(i);
        }
    }

    for i in done.into_iter().rev() {
        if i < g.drops.len() {
            g.drops.remove(i);
        }
    }

    // 装备入包（这里已脱离 drops 的借用）
    for q in gear_qualities {
        let kind = match fastrand::u8(0..3) {
            0 => crate::game::ItemKind::Weapon,
            1 => crate::game::ItemKind::Armor,
            _ => crate::game::ItemKind::Trinket,
        };
        let item = roll_gear_item(kind, q, 0.0);
        let col = item.color();
        let label = format!("{} {}", item.name, kind.label());
        // 走 Game 侧入口：包满丢旧件会落日志 + `last_bag_drop`（A2）
        g.acquire_item(item);
        crate::input::sfx(5);
        g.push_text(ppos + vec3(0.0, 2.9, 0.0), label.clone(), col);
        g.log(format!("获得装备：{}（自动比较穿戴）", label));
    }

    if gold > 0 {
        crate::input::sfx(4);
        let gold = g.add_gold(gold);
        g.push_text(ppos + vec3(0.0, 2.4, 0.0), format!("+{} 金", gold), Color::from_rgba(240, 200, 70, 255));
    }
    if potion > 0 {
        // 牧师/治疗强化职业吃 heal_mult
        let heal = 26.0 * potion as f32 * heal_mult_for(g.player.class);
        g.player.hp = (g.player.hp + heal).min(g.player.hp_max_eff());
        g.push_text(ppos + vec3(0.0, 2.6, 0.0), format!("+{:.0} HP", heal), Color::from_rgba(120, 220, 140, 255));
    }
    if shard > 0 {
        // 魂晶 = 强化货币（shards），拾取时**同时**回蓝 18/个。
        // 旧标签只写 "+MP"，把主资源藏了 → 两样都写清。
        let mp = 18.0 * shard as f32;
        g.player.shards += shard as u32;
        g.player.mp = (g.player.mp + mp).min(g.player.mp_max_eff());
        g.push_text(
            ppos + vec3(0.0, 2.8, 0.0),
            format!("魂晶 +{} · MP +{:.0}", shard, mp),
            Color::from_rgba(110, 180, 240, 255),
        );
    }
}

#[cfg(test)]
mod drop_quality_tests {
    use super::roll_drop_quality;

    /// 精英：下限稀有（绝不掉普通），传说 20%
    #[test]
    fn elite_drops_are_never_common() {
        for r1 in [0.0f32, 0.05, 0.19, 0.20, 0.5, 0.99] {
            for r2 in [0.0f32, 0.3, 0.9] {
                let q = roll_drop_quality(true, r1, r2);
                assert!(q >= 1, "精英不该掉普通品质（r1={r1} r2={r2} → {q}）");
                assert!(q <= 2, "品质档最多到传说");
            }
        }
        assert_eq!(roll_drop_quality(true, 0.19, 0.9), 2, "20% 以内算传说");
        assert_eq!(roll_drop_quality(true, 0.21, 0.0), 1, "超过 20% 落稀有");
    }

    /// 普通怪：原来的分布不许被改动（8% 传说 / 25% 稀有 / 其余普通）
    #[test]
    fn normal_drops_keep_old_distribution() {
        assert_eq!(roll_drop_quality(false, 0.07, 0.99), 2, "8% 以内是传说");
        assert_eq!(roll_drop_quality(false, 0.09, 0.24), 1, "8%~25% 是稀有");
        assert_eq!(roll_drop_quality(false, 0.09, 0.26), 0, "超过 25% 是普通");
        assert_eq!(roll_drop_quality(false, 0.5, 0.9), 0);
    }
}
