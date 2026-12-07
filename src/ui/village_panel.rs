//! 村庄面板 —— `UiCmd::ToggleVillage` / `UiCmd::UpgradeFacility(k)` 真正的落点。
//!
//! 只读 `&Game`：面板**一件设施都不自己升**，点「升级」只发 [`UiCmd::UpgradeFacility`]，
//! 由 `main::apply_cmd` 调 `Game::upgrade_facility`；失败原因（`"MAX"` / `"NO_GOLD"` /
//! `"NO_SHARDS"`）原样回给 UI 做 toast —— 与背包面板同一条纪律：
//! 「UI 不做第二套判定」。
//!
//! 内容三层（自上而下）：
//!   · 顶部：玩家当前 `金币 / 魂晶`（每帧从 `g.player` 现读，升级后下一帧就是新数字）；
//!   · 中间：4 行设施（`Facility::ALL` 顺序），每行 = 名称+Lv.N/3 / 当前效果 /
//!     `→ 下一级：效果` / 花费 + 右侧升级按钮；
//!   · 页脚：一句话说清怎么关。
//!
//! 几何全部由 [`layout`] 这个**纯函数**算出来（不碰 GPU、不碰窗口），所以单测可以直接喂
//! `(414, 896, 0.6)` / `(896, 414, 0.6)` 验证"4 行都完整在面板里""面板不压摇杆/技能键"
//! "面板内的点被吃掉，不顺带走路"。行距是唯一的压缩手段：字号钉在 9~11px（像素字体必须整数
//! 尺寸），一屏放不下就**压行距**，绝不把任何一行挤到面板外。

use macroquad::prelude::*;

use super::run::{click_point, fit_text, ptext, pwid};
use super::theme;
use super::widgets;
use super::{Ui, UiCmd};
use crate::game::{FacilityView, Game};

/// 面板里固定 4 行（= `game::village::FACILITY_COUNT`；UI 不引用常量，改这里就得改测试）
pub const ROWS: usize = 4;

/// 面板底边永久留空：技能栏顶边在 `sh - 39`，再留余量 ⇒ 底边绝不越过 `sh - 47`
/// （与背包面板同一口径，这条是"不遮挡技能键/摇杆"的硬约束）
const BOTTOM_RESERVE: f32 = 47.0;
/// 面板顶边最小空隙
const TOP_MIN: f32 = 26.0;

/// toast 存活秒数（失败原因要看得清，又不能赖着不走）
const TOAST_LIFE: f32 = 1.8;

/// 失败码 → 人话。**唯一**一处把引擎的稳定字符串码翻译成中文（main 只转发）。
pub fn reason_text(code: &str) -> &'static str {
    match code {
        "MAX" => "已满级",
        "NO_GOLD" => "金币不足",
        "NO_SHARDS" => "魂晶不足",
        _ => "升级失败",
    }
}

/// 面板几何（`ps = s.max(0.95)`，与背包/结算/属性面板同一口径）
#[derive(Clone, Copy, Debug)]
pub struct VillageLayout {
    /// 面板矩形 (x, y, w, h)
    pub rect: (f32, f32, f32, f32),
    /// 面板内尺寸/字号缩放
    pub ps: f32,
    /// 资源行基线（面板内相对偏移）
    pub res_y: f32,
    /// 第一行顶端（相对）/ 行高
    pub rows_y: f32,
    pub row_h: f32,
    /// 页脚基线（相对）
    pub foot_y: f32,
    /// 升级按钮宽（高 = row_h - 2*btn_pad）
    pub btn_w: f32,
    /// 按钮上下内缩
    pub btn_pad: f32,
}

impl VillageLayout {
    /// 第 i 行的行底矩形 (x, y, w, h)（绝对坐标）—— 绘制与单测共用
    pub fn row_rect(&self, i: usize) -> (f32, f32, f32, f32) {
        let (x, y, pw, _ph) = self.rect;
        (
            x + 7.0 * self.ps,
            y + self.rows_y + self.row_h * i as f32,
            pw - 14.0 * self.ps,
            self.row_h - 1.0 * self.ps,
        )
    }

    /// 第 i 行升级按钮 (x, y, w, h)（绝对坐标）
    pub fn btn_rect(&self, i: usize) -> (f32, f32, f32, f32) {
        let (rx, ry, rw, rh) = self.row_rect(i);
        let pad = self.btn_pad;
        (
            rx + rw - 6.0 * self.ps - self.btn_w,
            ry + pad,
            self.btn_w,
            (rh - pad * 2.0).max(12.0),
        )
    }

    /// 行内四行文字的基线（相对该行顶端）—— 单测拿它验证"没溢出到下一行/面板外"
    pub fn line_y(&self, i: usize, line: usize) -> f32 {
        let ry = self.rect.1 + self.rows_y + self.row_h * i as f32;
        ry + [14.0, 27.0, 39.0, 52.0][line.min(3)] * self.ps
    }
}

/// 面板几何（纯函数：只依赖屏幕尺寸与 UI 缩放）。
///
/// 竖屏 414×896 / 横屏 896×414 都放得下 4 行（行距 62ps）；行距是唯一的压缩手段，
/// 字号不动（像素字体必须整数尺寸，缩字号等于把字糊成块）。
pub fn layout(sw: f32, sh: f32, s: f32) -> VillageLayout {
    let ps = s.max(0.95);
    let pw = (352.0 * ps).min((sw - 24.0).max(200.0));
    let res_y = 45.0 * ps;
    let rows_y = 55.0 * ps;
    let row_h = 62.0 * ps;
    let foot_y = rows_y + row_h * ROWS as f32 + 18.0 * ps;
    let avail_h = (sh - TOP_MIN - BOTTOM_RESERVE).max(160.0);
    let ph = (foot_y + 8.0 * ps).min(avail_h);
    let ymax = (sh - BOTTOM_RESERVE - ph).max(TOP_MIN);
    let y = ((sh - ph) * 0.5).clamp(TOP_MIN, ymax);
    let x = (sw - pw) * 0.5;
    VillageLayout {
        rect: (x, y, pw, ph),
        ps,
        res_y,
        rows_y,
        row_h,
        foot_y,
        btn_w: 62.0 * ps,
        btn_pad: 6.0 * ps,
    }
}

/// 面板状态：开合 / 本帧矩形（`covers` 与绘制共用同一份）/ 失败 toast
pub struct VillageHud {
    open: bool,
    rect: Option<(f32, f32, f32, f32)>,
    /// 六个按钮命中矩形（`ROWS` 个，多出来的保持 0 尺寸）
    btn_rects: [(f32, f32, f32, f32); ROWS],
    /// 失败提示：(文本, 剩余秒)
    toast: Option<(String, f32)>,
}

impl Default for VillageHud {
    fn default() -> Self {
        Self {
            open: false,
            rect: None,
            btn_rects: [(0.0, 0.0, 0.0, 0.0); ROWS],
            toast: None,
        }
    }
}

impl VillageHud {
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// 开/关（`UiCmd::ToggleVillage` 的唯一效果）
    pub fn toggle(&mut self) {
        self.open = !self.open;
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    /// 引擎拒绝升级时挂一条 toast（`main::apply_cmd` 转发失败码文本）
    pub fn set_toast(&mut self, msg: &str) {
        self.toast = Some((msg.to_string(), TOAST_LIFE));
    }

    /// toast 计时（每帧调；面板关着也走，免得残留一条僵尸提示）
    pub fn tick(&mut self, dt: f32) {
        if let Some((_, life)) = &mut self.toast {
            *life -= dt;
            if *life <= 0.0 {
                self.toast = None;
            }
        }
    }

    /// 面板是否吃掉这个屏幕点。
    ///
    /// 判据与 `RunHud::covers` / `BagHud::covers` 同源（同一个 `open` + 同一份面板矩形）：
    /// `Ui::update_stick` 用它把"面板内的按下"从摇杆起手里排除掉 ——
    /// 这就是"点面板不顺带走路"。
    pub fn covers(&self, x: f32, y: f32) -> bool {
        match self.rect {
            Some((rx, ry, rw, rh)) => {
                self.open && x >= rx && x <= rx + rw && y >= ry && y <= ry + rh
            }
            None => false,
        }
    }

    /// DOM 摇杆热区该不该注销（竖屏面板会压到左下 46%×46% 的 `#stick-zone`）
    pub fn zone_blocked(&self, x: f32, y: f32, w: f32, h: f32) -> bool {
        if !self.open {
            return false;
        }
        match self.rect {
            Some((rx, ry, rw2, rh2)) => {
                !(x + w <= rx || x >= rx + rw2 || y + h <= ry || y >= ry + rh2)
            }
            // open 刚生效、几何还没算出来：保守挡住
            None => true,
        }
    }

    /// 算出本帧几何 + 按钮命中矩形（纯计算，不画；输入与绘制共用）
    fn frames(&mut self, lay: &VillageLayout) {
        self.rect = Some(lay.rect);
        for i in 0..ROWS {
            self.btn_rects[i] = lay.btn_rect(i);
        }
    }

    /// 每帧输入：Esc 关 / 点按钮升 / 点面板外关。
    ///
    /// 灰显（资源不够）与满级**照样发命令**：判定只在引擎里做一处
    /// （`upgrade_facility` 返回 `NO_GOLD` / `NO_SHARDS` / `MAX`），UI 收到失败码再 toast ——
    /// 这样"灰了但点了会发生什么"也只有一条路径可查，不会出现 UI 与引擎说法不一致。
    pub(super) fn input(&mut self, lay: &VillageLayout, cmd: &mut UiCmd) {
        self.frames(lay);
        if !self.open {
            return;
        }
        if is_key_pressed(KeyCode::Escape) {
            self.close();
            return;
        }
        let Some(p) = click_point() else { return };
        for (i, r) in self.btn_rects.iter().enumerate() {
            if inside(*r, p) {
                *cmd = UiCmd::UpgradeFacility(i as u8);
                return;
            }
        }
        // 点面板外面 → 关（顺手把这一下还给摇杆/攻击，不吞输入）
        if !self.covers(p.x, p.y) {
            self.close();
        }
    }
}

#[inline]
fn inside(r: (f32, f32, f32, f32), p: Vec2) -> bool {
    p.x >= r.0 && p.x <= r.0 + r.2 && p.y >= r.1 && p.y <= r.1 + r.3
}

/// 摇杆起手判据：背包/结算面板的判据 + "村庄面板也没开在这块点上"。
/// 抽成纯函数是为了让单测在没有窗口的情况下验证"面板打开 → 面板内的点不生成摇杆"。
pub fn stick_start_allowed(
    p: Vec2,
    sw: f32,
    sh: f32,
    run: &super::run::RunHud,
    bag: &super::bag::BagHud,
    village: &VillageHud,
) -> bool {
    super::bag::stick_start_allowed(p, sw, sh, run, bag) && !village.covers(p.x, p.y)
}

// ─────────────────────────── 绘制 ───────────────────────────

/// 一行文本的"当前值 → 下一级"摘要（单测直接测这个纯函数）
pub fn next_line(v: &FacilityView) -> String {
    if v.level >= v.max_level {
        "已满级".to_string()
    } else {
        format!("→ 下一级：{}", v.next_effect_text)
    }
}

/// 花费行：满级空串；不够时**仍然写清花费**，后面括号补"差多少"
pub fn cost_line(v: &FacilityView, gold: u32, shards: u32) -> String {
    if v.level >= v.max_level {
        return String::new();
    }
    let mut s = format!("{} 金 · {} 魂晶", v.cost_gold, v.cost_shards);
    let dg = v.cost_gold.saturating_sub(gold);
    let ds = v.cost_shards.saturating_sub(shards);
    if dg > 0 || ds > 0 {
        let mut lack = String::new();
        if dg > 0 {
            lack.push_str(&format!("差 {} 金", dg));
        }
        if ds > 0 {
            if !lack.is_empty() {
                lack.push(' ');
            }
            lack.push_str(&format!("差 {} 魂晶", ds));
        }
        s.push('（');
        s.push_str(&lack);
        s.push('）');
    }
    s
}

pub fn draw(ui: &mut Ui, hud: &VillageHud, view: &[FacilityView], g: &Game, lay: &VillageLayout) {
    let ps = lay.ps;
    let s = ui.s();
    let (x, y, pw, ph) = lay.rect;

    // 半透明遮罩 + 面板底（模态：底下的血条/日志不该抢注意力）
    draw_rectangle(
        0.0,
        0.0,
        screen_width(),
        screen_height(),
        Color::new(0.03, 0.02, 0.05, 0.62),
    );
    widgets::pixel_frame(x, y, pw, ph, theme::night_solid(), theme::ink(), 2.0 * s);
    widgets::corner_marks(x, y, pw, ph, theme::gold(), 12.0 * ps);

    // ── 第一趟：所有底块（白色图元，合批）──
    for i in 0..ROWS.min(view.len()) {
        let (rx, ry, rw, rh) = lay.row_rect(i);
        let v = &view[i];
        // 隔行深浅：`theme::night()` 与面板底色几乎同色，末行会"看起来不在面板里"，
        // 所以奇数行用一个比面板底更暗的条（0.055/0.048/0.078），一眼能分辨 4 行边界。
        draw_rectangle(
            rx,
            ry,
            rw,
            rh,
            if i % 2 == 0 {
                theme::night_soft()
            } else {
                Color::from_rgba(14, 12, 20, 255)
            },
        );
        // 左侧竖条：满级 = 金色（一眼看出哪项已经顶了），否则暗金
        draw_rectangle(
            rx,
            ry,
            3.0 * ps,
            rh,
            if v.level >= v.max_level { theme::gold() } else { theme::gold_dark() },
        );
        let (bx, by, bw, bh) = lay.btn_rect(i);
        let maxed = v.level >= v.max_level;
        let (fill, edge) = if maxed {
            (theme::night(), theme::gold_dark())
        } else if v.can_afford {
            (theme::gold_dark(), theme::gold())
        } else {
            // 灰显：底与描边一起压暗，但**花费那行照写**（玩家要知道差多少）
            (theme::night(), theme::night_soft())
        };
        widgets::pixel_frame(bx, by, bw, bh, fill, edge, 1.5 * ps);
    }

    // ── 第二趟：所有文字（同一字体纹理，一次批）──
    let title = "村庄 · 设施升级";
    let tw = pwid(ui, title, 15.0 * ps);
    ptext(ui, title, x + (pw - tw) * 0.5, y + 20.0 * ps, 15.0 * ps, theme::gold());
    draw_line(
        x + 12.0 * ps,
        y + 28.0 * ps,
        x + pw - 12.0 * ps,
        y + 28.0 * ps,
        1.5 * ps,
        theme::gold_dark(),
    );

    // 资源行：左边金币、右边魂晶（每帧现读，升级成功后下一帧就是新数字）
    ptext(
        ui,
        &format!("金币 {}", g.player.gold),
        x + 12.0 * ps,
        y + lay.res_y,
        11.0 * ps,
        theme::gold(),
    );
    let sh_t = format!("魂晶 {}", g.player.shards);
    let shw = pwid(ui, &sh_t, 11.0 * ps);
    ptext(ui, &sh_t, x + pw - 12.0 * ps - shw, y + lay.res_y, 11.0 * ps, theme::mint());

    for i in 0..ROWS.min(view.len()) {
        let v = &view[i];
        let (rx, _ry, _rw, _rh) = lay.row_rect(i);
        let (bx, _by, _bw, _bh) = lay.btn_rect(i);
        let tx = rx + 8.0 * ps;
        let max_w = ((bx - 6.0 * ps) - tx).max(60.0);
        let maxed = v.level >= v.max_level;

        // ① 名称 + Lv.N/3
        let name = fit_text(ui, v.name, 11.0 * ps, max_w * 0.55);
        ptext(ui, &name, tx, lay.line_y(i, 0), 11.0 * ps, theme::paper());
        let lv = format!("Lv.{}/{}", v.level, v.max_level);
        let lvw = pwid(ui, &lv, 10.0 * ps);
        ptext(
            ui,
            &lv,
            tx + max_w - lvw,
            lay.line_y(i, 0),
            10.0 * ps,
            if maxed { theme::gold() } else { theme::paper_dim() },
        );

        // ② 当前效果（0 级也有文案，面板不许出现空格子）
        let eff = fit_text(ui, &v.effect_text, 9.0 * ps, max_w);
        ptext(ui, &eff, tx, lay.line_y(i, 1), 9.0 * ps, theme::paper_dim());

        // ③ → 下一级：<效果> ／ 满级写「已满级」
        let nx = fit_text(ui, &next_line(v), 9.0 * ps, max_w);
        ptext(
            ui,
            &nx,
            tx,
            lay.line_y(i, 2),
            9.0 * ps,
            if maxed { theme::gold() } else { theme::mint() },
        );

        // ④ 花费（满级不画）+ 按钮字
        let cost = cost_line(v, g.player.gold, g.player.shards);
        if !cost.is_empty() {
            let c = fit_text(ui, &cost, 10.0 * ps, max_w);
            ptext(
                ui,
                &c,
                tx,
                lay.line_y(i, 3),
                10.0 * ps,
                if v.can_afford { theme::gold() } else { theme::blood() },
            );
        }
        let label = if maxed { "满级" } else { "升级" };
        let lw = pwid(ui, label, 10.0 * ps);
        let (bx2, by2, bw2, bh2) = lay.btn_rect(i);
        ptext(
            ui,
            label,
            bx2 + (bw2 - lw) * 0.5,
            by2 + bh2 * 0.5 + 4.0 * ps,
            10.0 * ps,
            if maxed {
                theme::gold_dark()
            } else if v.can_afford {
                theme::paper()
            } else {
                theme::paper_dim()
            },
        );
    }

    // 页脚：先一条分隔线，让页脚从最后一行里"分出来"
    draw_line(
        x + 12.0 * ps,
        y + lay.foot_y - 11.0 * ps,
        x + pw - 12.0 * ps,
        y + lay.foot_y - 11.0 * ps,
        1.0 * ps,
        theme::night_soft(),
    );
    let tip = "点「升级」扣金币+魂晶 · Esc / 村庄按钮 / 点面板外 关闭";
    let tw2 = pwid(ui, tip, 9.0 * ps);
    let tip = if tw2 > pw - 16.0 * ps {
        fit_text(ui, "Esc / 村庄按钮 / 点面板外 关闭", 9.0 * ps, pw - 16.0 * ps)
    } else {
        tip.to_string()
    };
    let tw3 = pwid(ui, &tip, 9.0 * ps);
    ptext(
        ui,
        &tip,
        x + (pw - tw3) * 0.5,
        y + lay.foot_y,
        9.0 * ps,
        theme::gold_dark(),
    );

    // toast：失败原因（面板下方一条，不压任何行）
    if let Some((msg, life)) = &hud.toast {
        let a = (life / 0.45).clamp(0.0, 1.0);
        let tsz = 11.0 * ps;
        let tw4 = pwid(ui, msg, tsz);
        let (tx, ty) = (x + (pw - tw4) * 0.5, y + ph + 16.0 * ps);
        draw_rectangle(
            tx - 8.0 * ps,
            ty - 12.0 * ps,
            tw4 + 16.0 * ps,
            18.0 * ps,
            Color::new(0.02, 0.02, 0.04, 0.82 * a),
        );
        ptext(
            ui,
            msg,
            tx,
            ty,
            tsz,
            Color::new(theme::blood().r, theme::blood().g, theme::blood().b, a),
        );
    }
}

// ─────────────────────────── 单测 ───────────────────────────

#[cfg(test)]
mod tests {
    use super::super::bag::BagHud;
    use super::super::run::RunHud;
    use super::*;

    const SW: f32 = 414.0;
    const SH: f32 = 896.0;
    const S: f32 = 0.5; // = theme::ui_scale(414, 896) 实算（0.575 → clamp 0.60 → 取整 0.50）

    fn view(level: u8, gold_ok: bool) -> FacilityView {
        FacilityView {
            kind: 0,
            name: "铁匠铺",
            level,
            max_level: 3,
            effect_text: "段奖励装备：无加成".to_string(),
            next_effect_text: if level >= 3 {
                String::new()
            } else {
                "段奖励装备品质下限：稀有；强度 +10%".to_string()
            },
            cost_gold: if level >= 3 { 0 } else { 1200 },
            cost_shards: if level >= 3 { 0 } else { 12 },
            can_afford: gold_ok && level < 3,
        }
    }

    /// 面板矩形不许压到摇杆底座 / 技能栏 / 攻击键（坐标口径与 `draw_stick`、
    /// `skillbar_geom`、`atk_geom` 一致）
    fn assert_clear_of_bottom_ui(rect: (f32, f32, f32, f32), sw: f32, sh: f32, s: f32) {
        let (x, y, w, h) = rect;
        let (ccx, ccy, cr) = (112.0 * s, sh - 112.0 * s, 58.0 * s);
        let nx = ccx.clamp(x, x + w);
        let ny = ccy.clamp(y, y + h);
        let d = ((nx - ccx).powi(2) + (ny - ccy).powi(2)).sqrt();
        assert!(d > cr + 2.0, "面板压到摇杆底座：最近点 {:.1}px（rect={:?}）", d, rect);
        let cell = 56.0 * s;
        let gap = 8.0 * s;
        let total = cell * 5.0 + gap * 4.0;
        let (bx, by) = ((sw - total) * 0.5, sh - cell - 22.0 * s);
        assert!(
            y + h <= by || y >= by + cell || x + w <= bx || x >= bx + total,
            "面板压到技能栏（panel bottom {:.1} vs 技能栏 top {:.1}）",
            y + h,
            by
        );
        let (ar, acx, acy) = (46.0 * s, sw - 46.0 * s - 26.0 * s, sh - 46.0 * s - 34.0 * s);
        let ax = acx.clamp(x, x + w);
        let ay = acy.clamp(y, y + h);
        let ad = ((ax - acx).powi(2) + (ay - acy).powi(2)).sqrt();
        assert!(ad > ar + 2.0, "面板压到攻击键（最近点 {:.1}px）", ad);
    }

    /// ① 点面板不吃成走路（与背包面板同一判据链）
    #[test]
    fn village_panel_blocks_walk_click() {
        let mut village = VillageHud::default();
        let run = RunHud::default();
        let bag = BagHud::default();
        let lay = layout(SW, SH, S);
        village.frames(&lay);

        // 关着：什么都不吃
        let (x, y, w, h) = lay.rect;
        let center = vec2(x + w * 0.5, y + h * 0.5);
        assert!(!village.covers(center.x, center.y), "面板没开不该吃点击");
        assert!(stick_start_allowed(vec2(120.0, 800.0), SW, SH, &run, &bag, &village));

        village.toggle();
        assert!(village.is_open());
        village.frames(&lay);

        // 面板中心：被吃掉 → 不生成摇杆（否则点面板顺带走路）
        assert!(village.covers(center.x, center.y), "面板内的点必须被吃掉");
        assert!(
            !stick_start_allowed(center, SW, SH, &run, &bag, &village),
            "面板内的点不许生成摇杆"
        );
        // 面板外的左下摇杆位：仍然可以走路
        let stick = vec2(112.0 * S, SH - 112.0 * S);
        assert!(!village.covers(stick.x, stick.y), "面板不许盖住摇杆底座");
        assert!(stick_start_allowed(stick, SW, SH, &run, &bag, &village), "面板外照常走路");
        // 面板右下角外侧 2px 也放行
        assert!(!village.covers(x + w + 2.0, y + h + 2.0));

        // 关掉立刻恢复
        village.close();
        assert!(!village.covers(center.x, center.y));
        assert!(stick_start_allowed(vec2(120.0, 800.0), SW, SH, &run, &bag, &village));

        // 面板打开时 DOM 摇杆热区必须注销（竖屏面板压着左下 46%×46%）
        village.toggle();
        assert!(village.zone_blocked(0.0, SH * 0.54, SW * 0.46, SH * 0.46));
        village.close();
        assert!(!village.zone_blocked(0.0, SH * 0.54, SW * 0.46, SH * 0.46));
    }

    /// ② 竖屏 / 横屏都放得下 4 行，且不越底部保留区、不压底部 UI
    #[test]
    fn village_layout_fits_four_rows_both_orientations() {
        for (sw, sh) in [(SW, SH), (896.0, 414.0), (1024.0, 600.0)] {
            let s = ((sw.min(sh) / 720.0).clamp(0.60, 2.2) * 4.0).round() / 4.0;
            let lay = layout(sw, sh, s);
            let (x, y, w, h) = lay.rect;
            assert!(y >= TOP_MIN - 0.01, "{}x{}: 面板顶 {:.1} 越过上限", sw, sh, y);
            assert!(
                y + h <= sh - BOTTOM_RESERVE + 0.01,
                "{}x{}: 面板底 {:.1} 越过保留区 {:.1}",
                sw,
                sh,
                y + h,
                sh - BOTTOM_RESERVE
            );
            assert!(x >= 0.0 && x + w <= sw + 0.01, "{}x{}: 面板越出屏幕宽", sw, sh);
            assert!(w >= 200.0, "{}x{}: 面板太窄（{:.1}）", sw, sh, w);
            assert_clear_of_bottom_ui(lay.rect, sw, sh, s);

            // 4 行全部在面板内：最后一行行底 + 花费行基线 + 页脚都在面板里
            let (_, lry, _, lrh) = lay.row_rect(ROWS - 1);
            assert!(lry + lrh <= y + lay.foot_y - 2.0 * lay.ps, "最后一行压到页脚");
            assert!(lay.line_y(ROWS - 1, 3) <= lry + lrh + 0.01, "花费行掉出最后一行");
            assert!(
                lay.line_y(ROWS - 1, 3) + 3.0 * lay.ps <= y + h,
                "最后一行文字越出面板底"
            );
            // 每行四行文字都在自己行内（不串到下一行）
            for i in 0..ROWS {
                let (_, ry, _, rh) = lay.row_rect(i);
                for line in 0..4 {
                    let ty = lay.line_y(i, line);
                    assert!(ty >= ry, "第 {} 行第 {} 段跑到行顶上方", i, line);
                    assert!(
                        ty <= ry + rh + 0.01,
                        "第 {} 行第 {} 段（{:.1}）掉出该行（底 {:.1}）",
                        i,
                        line,
                        ty,
                        ry + rh
                    );
                }
            }
            // 按钮必须整块落在本行内（否则点不到/压下一行）
            for i in 0..ROWS {
                let (bx, by, bw, bh) = lay.btn_rect(i);
                let (_, ry, _, rh) = lay.row_rect(i);
                assert!(by >= ry - 0.01 && by + bh <= ry + rh + 0.01, "第 {} 行按钮越界", i);
                assert!(bx + bw <= x + w - 4.0 * lay.ps, "第 {} 行按钮顶出面板右缘", i);
            }
        }
    }

    /// ③ 「灰显但花费可见」「满级」两态的文案纯逻辑
    #[test]
    fn cost_and_max_text_cover_three_states() {
        let v = view(0, true);
        assert_eq!(cost_line(&v, 5000, 40), "1200 金 · 12 魂晶", "买得起：只写花费");
        assert_eq!(
            cost_line(&v, 800, 5),
            "1200 金 · 12 魂晶（差 400 金 差 7 魂晶）",
            "买不起：花费照写 + 补差多少"
        );
        assert_eq!(
            cost_line(&v, 800, 40),
            "1200 金 · 12 魂晶（差 400 金）",
            "只差金币时别写魂晶"
        );
        assert_eq!(
            next_line(&v),
            "→ 下一级：段奖励装备品质下限：稀有；强度 +10%"
        );
        let maxed = view(3, false);
        assert_eq!(next_line(&maxed), "已满级");
        assert_eq!(cost_line(&maxed, 0, 0), "", "满级不给花费（面板写「已满级」）");
        assert_eq!(reason_text("MAX"), "已满级");
        assert_eq!(reason_text("NO_GOLD"), "金币不足");
        assert_eq!(reason_text("NO_SHARDS"), "魂晶不足");
    }

    /// ④ toast 会自己消失（不能挂着一条僵尸提示）
    #[test]
    fn toast_expires() {
        let mut hud = VillageHud::default();
        hud.set_toast(reason_text("NO_GOLD"));
        assert!(hud.toast.is_some());
        hud.tick(TOAST_LIFE - 0.01);
        assert!(hud.toast.is_some(), "还差 0.01 秒不该消失");
        hud.tick(0.02);
        assert!(hud.toast.is_none(), "超时后必须清空");
    }

    /// ⑤ 点升级按钮 → 发 `UiCmd::UpgradeFacility(行号)`；灰显/满级也发（判定只在引擎里）
    #[test]
    fn upgrade_button_emits_row_index() {
        let lay = layout(SW, SH, S);
        for i in 0..ROWS {
            let (bx, by, bw, bh) = lay.btn_rect(i);
            let mut hud = VillageHud::default();
            hud.open = true;
            hud.frames(&lay);
            // 直接走 hit 判定（不依赖窗口/点击注入）：按钮中心必须命中本行
            let center = vec2(bx + bw * 0.5, by + bh * 0.5);
            let hit = hud
                .btn_rects
                .iter()
                .position(|r| inside(*r, center));
            assert_eq!(hit, Some(i), "第 {} 行按钮中心必须命中自己", i);
        }
    }
}
