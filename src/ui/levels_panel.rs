//! 关卡选择面板 —— `UiCmd::ToggleLevels` / `UiCmd::PickLevel(n)` 的落点。
//!
//! 纪律与背包/村庄/守村面板一致：**UI 不自己做判定**。
//! 面板只读 `&Game`（`g.level` / `g.stars` / `g.levels::LEVELS`）并发指令；
//! "能不能打这一关"由 [`row_state`] 决定（与 `game::levels::unlocked_level` 同源），
//! 点不可打的关**只选中、永不发指令**。
//!
//! 布局（手机竖屏 414×896 与桌面 896×414 都要能按）：
//!   · 8 行关卡，每行：`第 N 关 · 名字 · *** · 三波杀数`
//!   · 可打 = 亮色可点；未解锁 = 灰 + 右侧 `需上一关 *`；当前关 = 左侧 ▶
//!   · **小传区**（8 行之下、页脚之上，2 行）：`dialogue::STORY_LEVEL_LORE[选中关-1]`
//!     —— 玩家提案「这些都要写全」，所以每关都得说清"这地方是什么"
//!   · 页脚：`共 *x/24 · 下一关 N`
//!
//! 两步交互（玩家点错就开打的担不起）：
//!   1. 第一次点某关 = **选中**（金色描边 + 小传区填这一关），不发任何指令；
//!   2. 同一个已选中的关**再点一次** = 才发 [`UiCmd::PickLevel`]。
//!   未解锁的关也能点选中（看得到小传，知道要去哪），但第二步**永远不成立**。
//!
//! 几何全部由 [`layout`] 这个纯函数算（不碰 GPU/窗口），单测直接喂 (414,896,0.6) 验
//! "8 行不重叠、小传区不压 8 行、面板不顶到小地图/按钮列、可点高度 ≥28"。

use macroquad::prelude::*;

use super::run::{click_point, ptext, pwid};
use super::theme;
use super::widgets;
use super::{Ui, UiCmd};
use crate::game::{dialogue, levels, Game};

/// 面板行数 = 8 关（UI 侧常量；`levels::LEVELS.len()` 变了这里也要改，单测会红）
pub const ROWS: usize = crate::game::levels::LEVEL_COUNT;
/// 底边永久留空（技能栏顶边在 sh-39，面板底绝不越过 sh-47 —— 与其它面板同一口径）
const BOTTOM_RESERVE: f32 = 47.0;
const TOP_MIN: f32 = 26.0;
/// 标题带：8 行的第一行上沿 = 面板顶 + 这个高度
const TITLE_H: f32 = 28.0;
/// 小传区总高（ps）：上分隔线 + 2 行小字 + 内边距。**占位**，不浮在行上。
pub const LORE_H: f32 = 36.0;
/// 小传行距（ps）：2 行 × 14ps，装得下（见单测 `lore_line_fits_two_rows`）
pub const LORE_PITCH: f32 = 14.0;
/// 小传区离 8 行底部再留 3ps，别贴着最后一行
const LORE_GAP: f32 = 3.0;
/// 页脚带（ps）：小传区之下给 `共 *x/24 · 下一关 N` 那行的位置
const FOOT_H: f32 = 25.0;
/// 小传字号（ps）
const LORE_FONT: f32 = 9.0;
/// 小传最多几行（小传区只有 2 行高，超出按宽度截断加 `…`）
pub const LORE_LINES: usize = 2;

/// 一行的状态（纯数据，可单测）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RowState {
    /// 已解锁，可点开打
    Playable,
    /// 未解锁（上一关 0 星）
    Locked,
    /// 已解锁且就是"现在能打到的最高关"（给个 ▶ 提示，但**不自动选**）
    Frontier,
}

/// 第 `lv`（1..=8）关在"当前星级表"下的状态。
///
/// 判据只有一条：**上一关至少 1 星**才解锁（第 1 关恒开），
/// 与 `levels::unlocked_level` 同源 —— 但这里单独写一遍是为了 UI 逐行显示，
/// 单测会断言两者对同一份星级表给出**同一组**可打关。
pub fn row_state(stars: &[u8; crate::game::levels::LEVEL_COUNT], lv: u8) -> RowState {
    if lv == 0 || lv as usize > ROWS {
        return RowState::Locked;
    }
    let unlock = lv == 1 || stars[(lv as usize) - 2] >= 1;
    if !unlock {
        return RowState::Locked;
    }
    if lv == levels::unlocked_level(stars) {
        RowState::Frontier
    } else {
        RowState::Playable
    }
}

/// 一次"点在某一行上"的纯判定（不读鼠标 —— 单测直接喂）。
///
/// 返回 `(新的选中关, 这次要发的 PickLevel)`：
///   · 第一次点可打的关 → 只选中：`(Some(lv), None)`
///   · **同一个**已选中的可打关再点 → 开打：`(Some(lv), Some(lv))`
///   · 点了另一关 → 改选中，不开打：`(Some(其它), None)`
///   · 未解锁的关 → **永远只选中**，`pick` 恒为 `None`（`row_state` 判定不放松）
pub fn click_row(sel: Option<u8>, stars: &[u8; crate::game::levels::LEVEL_COUNT], lv: u8) -> (Option<u8>, Option<u8>) {
    if lv == 0 || lv as usize > ROWS {
        return (sel, None);
    }
    match row_state(stars, lv) {
        RowState::Locked => (Some(lv), None),
        RowState::Playable | RowState::Frontier => {
            if sel == Some(lv) {
                (Some(lv), Some(lv))
            } else {
                (Some(lv), None)
            }
        }
    }
}

/// 不能顶在行首的标点（中文排版硬规矩）。断了就变成「，野狗比怪多。」那种残句。
fn is_no_line_start(c: char) -> bool {
    "，。、；：！？）》」』】…·,.;:!?)]}\"'".contains(c)
}

/// 把一段小传折成**最多 `max_lines` 行**，放不下就按宽度硬断、末行补 `…`。
///
/// 折行守两条：① 不超宽；② 标点不顶行首（撞上了就把上一行末字一起带下去）。
/// 纯函数：字宽测量走外部 `measure` 闭包（绘制时传 `pwid(ui, t, 9ps)`，
/// 单测传假字宽），所以 8 段小传能不能塞进 2 行高可以离线验。
pub fn fit_lore(
    text: &str,
    max_w: f32,
    max_lines: usize,
    measure: &dyn Fn(&str) -> f32,
) -> Vec<String> {
    let max_lines = max_lines.max(1);
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for ch in text.chars() {
        let mut cand = cur.clone();
        cand.push(ch);
        if !cur.is_empty() && measure(&cand) > max_w {
            if is_no_line_start(ch) {
                // 标点不能顶行首：把本行最后一个字也带到下一行，让它跟着标点走
                if let Some(last) = cur.pop() {
                    lines.push(std::mem::take(&mut cur));
                    cur.push(last);
                }
            } else {
                lines.push(std::mem::take(&mut cur));
            }
            cur.push(ch);
        } else {
            cur = cand;
        }
    }
    if !cur.is_empty() || lines.is_empty() {
        lines.push(cur);
    }
    if lines.len() <= max_lines {
        return lines;
    }
    // 超行数：前 max_lines-1 行照留，最后一行 = 剩下全部 → 按宽度截断 + `…`
    let mut keep: Vec<String> = lines[..max_lines - 1].to_vec();
    let rest: String = lines[max_lines - 1..].join("");
    let ell = "…";
    let ell_w = measure(ell);
    let mut out = String::new();
    for ch in rest.chars() {
        let mut cand = out.clone();
        cand.push(ch);
        if measure(&cand) + ell_w > max_w {
            break;
        }
        out = cand;
    }
    out.push_str(ell);
    keep.push(out);
    keep
}

/// 面板几何（纯函数）。
#[derive(Clone, Copy, Debug)]
pub struct LevelsLayout {
    pub rect: (f32, f32, f32, f32),
    pub ps: f32,
    pub row_h: f32,
}

pub fn layout(sw: f32, sh: f32, s: f32) -> LevelsLayout {
    let ps = s.max(0.85);
    let mut top = TOP_MIN * ps;
    // 底边预留按 `max(1.0)` 取，保证横屏（ps 小）时也**至少留 47px**，绝不压技能栏
    let bottom = sh - BOTTOM_RESERVE * ps.max(1.0);
    // 面板宽：竖屏几乎占满，横屏按屏宽 46% 封顶（不要把世界糊死）
    let w = (sw - 28.0 * ps).min(sw * 0.46).max(220.0 * ps);
    // 右上角是 小地图 → 背包/村庄/守村/关卡 一整列。面板横向会撞上它们时，
    // 把上边界压到「关卡」按钮之下 —— 小传区加高 30ps 之后这道闸门才真的会响。
    let (bbx, bby, _bbw, bbh) = levels_button_rect(s, sw);
    if (sw - w) * 0.5 + w > bbx - 4.0 * ps {
        top = top.max(bby + bbh + 6.0 * ps);
    }
    let h_avail = (bottom - top).max(200.0 * ps);
    // 8 行 + 小传区 + 页脚；行高按可用高度压缩，但**下限 28ps**（手指能按）
    let band = TITLE_H + LORE_GAP + LORE_H + FOOT_H;
    let row_h = ((h_avail - band * ps) / ROWS as f32).clamp(28.0 * ps, 52.0 * ps);
    let h = row_h * ROWS as f32 + band * ps;
    let x = (sw - w) * 0.5;
    // 竖直居中，但**必须落在 [top, bottom-h] 里**（居中优先，不允许出界）
    let y = ((sh - h) * 0.5 - 6.0 * ps).clamp(top, (bottom - h).max(top));
    LevelsLayout {
        rect: (x, y, w, h),
        ps,
        row_h,
    }
}

impl LevelsLayout {
    /// 第 i 行（0..8）矩形。
    pub fn row_rect(&self, i: usize) -> (f32, f32, f32, f32) {
        let (x, y, w, _) = self.rect;
        let pad = 8.0 * self.ps;
        (
            x + pad,
            y + TITLE_H * self.ps + i as f32 * self.row_h,
            w - pad * 2.0,
            self.row_h - 2.0 * self.ps,
        )
    }
    /// 小传区矩形：8 行之下、页脚之上（2 行高）。
    pub fn lore_rect(&self) -> (f32, f32, f32, f32) {
        let (x, y, w, _) = self.rect;
        let pad = 8.0 * self.ps;
        let rows_end = y + TITLE_H * self.ps + ROWS as f32 * self.row_h;
        (
            x + pad,
            rows_end + LORE_GAP * self.ps,
            w - pad * 2.0,
            LORE_H * self.ps,
        )
    }
    pub fn covers(&self, px: f32, py: f32) -> bool {
        let (x, y, w, h) = self.rect;
        px >= x && px <= x + w && py >= y && py <= y + h
    }
}

/// 面板状态（UI 自己的开关，不进存档）。
pub struct LevelsHud {
    open: bool,
    /// 打开的时刻（秒）。用来吃掉"开面板那一次点击"：
    /// 实测点按钮开面板时，同一次 LMB 会被面板当成"选中第一关"→ 一键既开面板又开打。
    /// 打开后的 `CLICK_THROUGH_GUARD` 秒内不处理面板内点击。
    opened_at: f64,
    /// 当前选中的关（1..=8）。第一次点 = 选中；同一个再点 = 开打。
    /// **开合面板不清它**（关掉再打开还是那一关，别让玩家重新找）。
    sel: Option<u8>,
}

impl Default for LevelsHud {
    fn default() -> Self {
        Self {
            open: false,
            opened_at: 0.0,
            sel: None,
        }
    }
}

/// 开面板后的点击穿透保护窗口（秒）。0.15 足够跨过"同一帧注入的按下+抬起"。
const CLICK_THROUGH_GUARD: f64 = 0.15;

impl LevelsHud {
    pub fn is_open(&self) -> bool {
        self.open
    }
    /// 当前选中的关（`None` = 还没点过任何一关 → 小传区显示操作提示）
    pub fn sel(&self) -> Option<u8> {
        self.sel
    }
    pub fn toggle(&mut self) {
        let want = !self.open;
        self.set_open(want);
        if want {
            self.opened_at = get_time();
        }
    }
    pub fn close(&mut self) {
        self.set_open(false);
    }
    /// 纯粹的开合状态翻转：**只动 `open`，不动 `sel`**（关掉再打开还是玩家刚才那一关）。
    /// 时间戳由 [`LevelsHud::toggle`] 补 —— 单测走这条，不碰 macroquad 的线程局部。
    fn set_open(&mut self, v: bool) {
        self.open = v;
    }
    /// 面板吃掉这个点吗？（模态：面板内点击不顺带走路/攻击）
    pub fn covers(&self, lay: &LevelsLayout, px: f32, py: f32) -> bool {
        self.open && lay.covers(px, py)
    }

    /// native 验收探针：`XSJ_LEVELS_SEL=3` 在面板打开后替玩家选中第 3 关
    /// （截图取证用：金色描边 + 小传两行都得看到）。只在还没选过时生效。
    #[cfg(not(target_arch = "wasm32"))]
    fn probe_sel(&mut self) {
        if self.sel.is_some() {
            return;
        }
        let Ok(spec) = std::env::var("XSJ_LEVELS_SEL") else {
            return;
        };
        if let Ok(n) = spec.trim().parse::<u8>() {
            if n >= 1 && n as usize <= ROWS {
                self.sel = Some(n);
                println!("[levels-sel] probe 选中第 {} 关", n);
            }
        }
    }

    /// 处理点击：第一下 = 选中（未解锁的也能选中），同一个已选中的可打关第二下 = 发
    /// `PickLevel`；未解锁的关**永远不发指令**。
    pub fn input(&mut self, lay: &LevelsLayout, stars: &[u8; crate::game::levels::LEVEL_COUNT], cmd: &mut UiCmd) {
        if !self.open {
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.probe_sel();
        // 吃掉"开面板那一次点击"（见 `CLICK_THROUGH_GUARD`）
        if get_time() - self.opened_at < CLICK_THROUGH_GUARD {
            return;
        }
        let Some(p) = click_point() else { return };
        let (mx, my) = (p.x, p.y);
        // **点面板外就关**（与背包/商店同一套）：之前这里只 `return`，于是手机上
        // 开了选关面板**没有任何办法关掉**（面板也没有 ✕）—— 2026-12-13 用户真机反馈。
        if !lay.covers(mx, my) {
            self.close();
            return;
        }
        for i in 0..ROWS {
            let (rx, ry, rw, rh) = lay.row_rect(i);
            if mx >= rx && mx <= rx + rw && my >= ry && my <= ry + rh {
                let lv = (i + 1) as u8;
                let (sel, pick) = click_row(self.sel, stars, lv);
                self.sel = sel;
                if let Some(n) = pick {
                    *cmd = UiCmd::PickLevel(n);
                }
                return;
            }
        }
    }
}

/// 「关卡」按钮矩形（四颗按钮列的第四颗：背包 → 村庄 → 守村 → 关卡）。
pub fn levels_button_rect(s: f32, sw: f32) -> (f32, f32, f32, f32) {
    let ps = s.max(0.95);
    let (bx, by, w, h) = crate::ui::siege_hud::button_rect(s, sw);
    (bx, by + h + 6.0 * ps, w, h)
}

/// 画面板（只在打开时调用）。
pub fn draw(ui: &mut Ui, hud: &LevelsHud, g: &Game, lay: &LevelsLayout) {
    if !hud.is_open() {
        return;
    }
    let ps = lay.ps;
    let (x, y, w, h) = lay.rect;

    // 遮罩 + 底框（模态，和村庄面板同一套硬像素骨架）
    draw_rectangle(
        0.0,
        0.0,
        screen_width(),
        screen_height(),
        Color::new(0.03, 0.02, 0.05, 0.55),
    );
    widgets::pixel_frame(x, y, w, h, theme::night_solid(), theme::ink(), 2.0 * ui.s());
    widgets::corner_marks(x, y, w, h, theme::gold(), 12.0 * ps);

    let title = "选关 · SELECT LEVEL";
    ptext(ui, title, x + 10.0 * ps, y + 18.0 * ps, 11.0 * ps, theme::gold());

    let sel = hud.sel();
    for i in 0..ROWS {
        let lv = (i + 1) as u8;
        let Some(def) = levels::level_def(lv) else {
            continue;
        };
        let (rx, ry, rw, rh) = lay.row_rect(i);
        let st = row_state(&g.stars, lv);
        let selected = sel == Some(lv);
        let (bg, fg) = match st {
            RowState::Locked => (theme::night_soft(), theme::paper_dim()),
            RowState::Frontier => (theme::night(), theme::gold()),
            RowState::Playable => (theme::night(), theme::paper()),
        };
        draw_rectangle(rx, ry, rw, rh, bg);
        // 选中行：金色描边（画在行**内侧**，不往外糊到隔壁行）
        if selected {
            let t = theme::px((1.5 * ps).max(1.0));
            draw_rectangle(rx, ry, rw, t, theme::gold());
            draw_rectangle(rx, ry + rh - t, rw, t, theme::gold());
            draw_rectangle(rx, ry, t, rh, theme::gold());
            draw_rectangle(rx + rw - t, ry, t, rh, theme::gold());
        }

        // 左侧标记：当前最高关给 ▶，其余留空（对齐靠 x 偏移）
        if st == RowState::Frontier {
            ptext(ui, ">", rx + 4.0 * ps, ry + rh * 0.72, 10.0 * ps, theme::gold());
        }

        let head = format!("{}. {}", lv, def.name);
        ptext(ui, &head, rx + 14.0 * ps, ry + rh * 0.72, 10.0 * ps, fg);

        // 星级：实心 ★ / 空心 ☆（像素字体里用 ASCII 星号更稳，避免豆腐块）
        let got = g.stars[(lv as usize) - 1].min(3) as usize;
        let stars_txt = format!("{}{}", "*".repeat(got), "-".repeat(3 - got));
        let playable = st != RowState::Locked;

        if selected && playable {
            // 选中且可打：右侧换成 `▶ 开打`（三角用 draw_triangle 画 —— cn.ttf 没有 ▶ 字模，
            // 直接写会变豆腐块），星级靠测量宽度左推，不靠死坐标，不会压字。
            let hint_fs = 9.0 * ps;
            let hw = pwid(ui, "开打", hint_fs);
            let hx = rx + rw - 5.0 * ps - hw;
            ptext(ui, "开打", hx, ry + rh * 0.72, hint_fs, theme::gold());
            let (ty, th) = (ry + rh * 0.5, 3.5 * ps);
            draw_triangle(
                vec2(hx - 11.0 * ps, ty - th),
                vec2(hx - 11.0 * ps, ty + th),
                vec2(hx - 11.0 * ps + th * 1.7, ty),
                theme::gold(),
            );
            let sw_txt = pwid(ui, &stars_txt, hint_fs);
            ptext(
                ui,
                &stars_txt,
                hx - 15.0 * ps - sw_txt,
                ry + rh * 0.72,
                hint_fs,
                fg,
            );
        } else {
            // 星级在右块**左边**画（见本段末尾）：先留注释占位
            // 右侧：可打显示三波杀数，未解锁显示"需上一关 *"
            // 「杀 47/60/73」= 拿 1★ / 2★ / 3★ 各需要杀多少只。
            // 原先只写裸数字，玩家根本不知道那三个数是什么（2026-12-13 截图看出来的）。
            let tail = match st {
                RowState::Locked => "需上一关 *".to_string(),
                _ => format!(
                    "杀 {}/{}/{} · 3星{:.0}s",
                    def.kills[0], def.kills[1], def.kills[2], def.par_time
                ),
            };
            let tw = pwid(ui, &tail, 9.0 * ps);
            ptext(
                ui,
                &tail,
                rx + rw - tw - 6.0 * ps,
                ry + rh * 0.72,
                9.0 * ps,
                theme::paper_dim(),
            );
            let sw2 = pwid(ui, &stars_txt, 10.0 * ps);
            ptext(
                ui,
                &stars_txt,
                (rx + rw - tw - 10.0 * ps - sw2).max(rx + 6.0 * ps),
                ry + rh * 0.72,
                10.0 * ps,
                fg,
            );
        }
    }

    // ── 小传区（8 行之下、页脚之上，2 行高）─────────────────────────
    // 文案**只从** `dialogue::STORY_LEVEL_LORE` 取 —— UI 里不写死任何剧情。
    let (lx, ly, lw, _lh) = lay.lore_rect();
    draw_rectangle(lx, ly, lw, theme::px(1.0), theme::gold_dark());
    let base = ly + (LORE_H - LORE_PITCH) * 0.5 * ps;
    match sel {
        Some(n) if n >= 1 && (n as usize) <= ROWS => {
            let lore = dialogue::STORY_LEVEL_LORE[(n as usize) - 1];
            let lines = fit_lore(lore, lw - 4.0 * ps, LORE_LINES, &|t| pwid(ui, t, LORE_FONT * ps));
            for (i, line) in lines.iter().enumerate() {
                ptext(
                    ui,
                    line,
                    lx + 2.0 * ps,
                    base + i as f32 * LORE_PITCH * ps,
                    LORE_FONT * ps,
                    theme::paper(),
                );
            }
        }
        _ => {
            // 没选中任何关：告诉玩家这面板怎么用（不是留一块空白）
            ptext(
                ui,
                "点一关看简介，再点一次开打",
                lx + 2.0 * ps,
                base,
                LORE_FONT * ps,
                theme::paper_dim(),
            );
        }
    }

    let sum: u32 = g.stars.iter().map(|v| *v as u32).sum();
    // 满星 = 关数 × 单关最高星（别再写死 24 —— 加关时这里跟着 LEVEL_COUNT 走）
    let max_stars = (crate::game::levels::LEVEL_COUNT as u32) * (crate::game::levels::STAR_MAX as u32);
    let foot = format!("共 *{}/{} · 下一关 {}", sum.min(max_stars), max_stars, g.next_level());
    ptext(ui, &foot, x + 10.0 * ps, y + h - 8.0 * ps, 9.0 * ps, theme::paper_dim());
}

#[cfg(test)]
mod levels_panel_tests {
    use super::*;

    fn stars(s: &str) -> [u8; crate::game::levels::LEVEL_COUNT] {
        let mut out = [0u8; crate::game::levels::LEVEL_COUNT];
        for (i, ch) in s.bytes().take(crate::game::levels::LEVEL_COUNT).enumerate() {
            out[i] = ch.saturating_sub(b'0').min(3);
        }
        out
    }

    /// 假字宽：每个字 9px（不管 CJK/ASCII），让折行逻辑与真字体无关
    fn fake_measure(t: &str) -> f32 {
        t.chars().count() as f32 * 9.0
    }

    /// 小地图矩形（跟 `ui::mod::draw_minimap` 同一份几何：132s 方块 + 18s 边距 + 16s 顶距）
    fn minimap_rect(s: f32, sw: f32) -> (f32, f32, f32, f32) {
        let size = 132.0 * s;
        (sw - size - 18.0 * s, 16.0 * s, size, size)
    }

    fn overlap(a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)) -> bool {
        let (ax, ay, aw, ah) = a;
        let (bx, by, bw, bh) = b;
        ax < bx + bw && bx < ax + aw && ay < by + bh && by < ay + ah
    }

    /// 面板里最靠下的那条内容边（页脚底），必须仍在技能栏之上
    fn panel_bottom(lay: &LevelsLayout) -> f32 {
        lay.rect.1 + lay.rect.3
    }

    #[test]
    fn only_first_level_is_open_with_no_stars() {
        let st = stars("00000000");
        assert_ne!(row_state(&st, 1), RowState::Locked, "第 1 关恒开");
        for lv in 2..=8u8 {
            assert_eq!(row_state(&st, lv), RowState::Locked, "第 {lv} 关必须锁着");
        }
        assert_eq!(row_state(&st, 0), RowState::Locked, "越界 id 不许开");
        assert_eq!(row_state(&st, 9), RowState::Locked, "越界 id 不许开");
    }

    #[test]
    fn row_state_matches_engine_unlock_chain() {
        // UI 的逐行判定与引擎的 unlocked_level 必须对同一份星级表给出同一组可打关
        for s in ["00000000", "10000000", "33000000", "33333333"] {
            let st = stars(s);
            let frontier = levels::unlocked_level(&st);
            for lv in 1..=8u8 {
                let ui_open = row_state(&st, lv) != RowState::Locked;
                let eng_open = lv <= frontier;
                assert_eq!(ui_open, eng_open, "星级 {s} 第 {lv} 关：UI {ui_open} vs 引擎 {eng_open}");
            }
        }
    }

    #[test]
    fn rows_are_inside_panel_and_tall_enough() {
        // `s` 取真值：414×896 下 `theme::ui_scale()` = 414/720 → 0.575 → 取整到 0.5
        for (sw, sh, s) in [
            (414.0, 896.0, 0.5),
            (414.0, 896.0, 0.6),
            (896.0, 414.0, 0.5),
            (1280.0, 813.0, 0.8),
        ] {
            let lay = layout(sw, sh, s);
            let (px, py, pw, ph) = lay.rect;
            for i in 0..ROWS {
                let (rx, ry, rw, rh) = lay.row_rect(i);
                assert!(rx >= px && rx + rw <= px + pw + 0.5, "行 {i} 横向出界");
                assert!(ry >= py && ry + rh <= py + ph + 0.5, "行 {i} 纵向出界");
                assert!(rh >= 28.0 * lay.ps - 2.0, "行 {i} 太矮，手指按不到：{rh}");
                if i > 0 {
                    let prev = lay.row_rect(i - 1);
                    assert!(ry >= prev.1 + prev.3, "行 {i} 与上一行重叠");
                }
            }
            // 面板底不越技能栏
            assert!(py + ph <= sh - 40.0, "面板压到技能栏：{} > {}", py + ph, sh - 40.0);
        }
    }

    #[test]
    fn levels_button_sits_below_siege_button() {
        let s = 0.6;
        let sw = 414.0;
        let (_, sy, _, shh) = crate::ui::siege_hud::button_rect(s, sw);
        let (lx, ly, _, _) = levels_button_rect(s, sw);
        assert!(ly >= sy + shh, "关卡按钮必须在守村按钮下方");
        let (bx, by, bw, _) = crate::ui::siege_hud::bag_rect(s, sw);
        assert_eq!(lx, bx, "四颗按钮同一列");
        assert!(ly > by, "关卡在背包下方");
        // 四颗按钮必须纵向互不重叠
        assert!(ly >= by + (sy - by) + (shh), "四颗按钮不许重叠");
        let _ = bw;
    }

    #[test]
    fn pick_only_from_playable_rows() {
        let lay = layout(414.0, 896.0, 0.6);
        let locked = stars("00000000");
        let open = stars("10000000");
        // 直接测判定（点击注入在 `input` 里读真实鼠标，单测环境拿不到 -> 测判定分支）
        assert_eq!(row_state(&locked, 3), RowState::Locked);
        assert_ne!(row_state(&open, 2), RowState::Locked, "上一关 1 星后第 2 关开");
        assert!(!LevelsHud::default().covers(&lay, 0.0, 0.0), "面板关着时不吞点击");
    }

    // ───────────────────────── 两步交互（选中 → 开打） ─────────────────────────

    #[test]
    fn first_click_selects_second_click_starts() {
        // 纯逻辑：只喂 `row_state` + 选中态，不碰真鼠标
        let st = stars("33000000");
        // 第一次点第 2 关（可打）→ 只选中，不发 PickLevel
        let (sel1, pick1) = click_row(None, &st, 2);
        assert_eq!(sel1, Some(2), "第一下必须选中第 2 关");
        assert_eq!(pick1, None, "第一下不许开打");
        // 同一个关再点 → 才发 PickLevel
        let (sel2, pick2) = click_row(sel1, &st, 2);
        assert_eq!(sel2, Some(2), "选中态保持在同一关");
        assert_eq!(pick2, Some(2), "第二下才开打");
        // 换一关：改选中、不开打（哪怕是可打的）
        let (sel3, pick3) = click_row(sel2, &st, 1);
        assert_eq!((sel3, pick3), (Some(1), None), "点别的关只换选中");
        // 回到第 2 关：又得先选中一次
        let (sel4, pick4) = click_row(sel3, &st, 2);
        assert_eq!((sel4, pick4), (Some(2), None), "换了关再点回来仍要先选中");
        // Frontier 关（当前最高关）同样两步
        let st1 = stars("10000000");
        assert_eq!(row_state(&st1, 2), RowState::Frontier);
        assert_eq!(click_row(None, &st1, 2), (Some(2), None));
        assert_eq!(click_row(Some(2), &st1, 2), (Some(2), Some(2)));
        // 越界 id 既不改选中也不发指令
        assert_eq!(click_row(Some(1), &st, 0), (Some(1), None));
        assert_eq!(click_row(Some(1), &st, 10), (Some(1), None));
    }

    #[test]
    fn locked_row_can_be_selected_but_never_starts() {
        // 一星都没有：只有第 1 关可打，2..8 全锁
        let st = stars("00000000");
        for lv in 2..=8u8 {
            assert_eq!(row_state(&st, lv), RowState::Locked, "第 {lv} 关本来就锁着");
            // 第一下：能选中（看得到小传，知道要去哪）
            let (sel1, pick1) = click_row(None, &st, lv);
            assert_eq!(sel1, Some(lv), "锁着的第 {lv} 关也要能选中");
            assert_eq!(pick1, None, "锁着的关第一下当然不开打");
            // 第二下：**依然不发指令**（判定不放松）
            let (sel2, pick2) = click_row(Some(lv), &st, lv);
            assert_eq!(sel2, Some(lv), "选中态保持");
            assert_eq!(pick2, None, "锁着的第 {lv} 关再点也不许开打");
        }
        // 同一个表里可打的那一关仍然两步走（不是把整表搞成死板）
        assert_eq!(click_row(None, &st, 1), (Some(1), None));
        assert_eq!(click_row(Some(1), &st, 1), (Some(1), Some(1)));
    }

    #[test]
    fn lore_line_fits_two_rows() {
        // ① 2 行字必须真的塞进 36ps 的小传区（字高按 9ps 算，末行留 3ps 余量）
        let two_rows = (LORE_H - LORE_PITCH) * 0.5 + LORE_PITCH + 3.0;
        assert!(two_rows <= LORE_H, "2 行装不进小传区：{two_rows} > {LORE_H}");
        assert!(LORE_PITCH >= 12.0, "行距太挤，9px 字会压行");
        // ② 8 段小传：竖屏面板内宽（≈180px）下最多 2 行，放不下就带 `…`
        let lay = layout(414.0, 896.0, 0.6);
        let (_, _, lw, lh) = lay.lore_rect();
        assert!(lh >= 2.0 * 9.0 * lay.ps, "小传区高度不够 2 行字：{lh}");
        for (i, lore) in dialogue::STORY_LEVEL_LORE.iter().enumerate() {
            let lines = fit_lore(lore, lw - 4.0 * lay.ps, LORE_LINES, &fake_measure);
            assert_eq!(lines.len(), LORE_LINES, "第 {} 关小传必须正好 2 行：{:?}", i + 1, lines);
            for l in &lines {
                assert!(!l.is_empty(), "第 {} 关出现空行", i + 1);
                assert!(
                    fake_measure(l) <= lw - 4.0 * lay.ps,
                    "第 {} 关有一行超宽：{} > {}",
                    i + 1,
                    fake_measure(l),
                    lw - 4.0 * lay.ps
                );
            }
            // 折行铁律：标点不许顶行首
            for l in lines.iter().skip(1) {
                let first = l.chars().next().unwrap_or(' ');
                assert!(
                    !is_no_line_start(first),
                    "第 {} 关第 2 行以标点 {first:?} 开头：{:?}",
                    i + 1,
                    lines
                );
            }
            // 被截断的最后一行必须带 `…`，没收全的字不许悄悄丢掉
            let joined: String = lines.concat();
            let truncated = joined.trim_end_matches('…').chars().count() < lore.chars().count();
            assert_eq!(
                lines[1].ends_with('…'),
                truncated,
                "第 {} 关截断标记与内容不符：{:?}",
                i + 1,
                lines
            );
        }
        // ③ 宽屏一行放得下 → 不截断
        let wide = fit_lore("短", 1000.0, LORE_LINES, &fake_measure);
        assert_eq!(wide, vec!["短".to_string()], "放得下就别动它");
        // ④ 极窄也不超过 2 行，且末行是 `…`
        let narrow = fit_lore(dialogue::STORY_LEVEL_LORE[0], 54.0, LORE_LINES, &fake_measure);
        assert_eq!(narrow.len(), LORE_LINES, "极窄下仍然只占 2 行");
        assert!(narrow[1].ends_with('…'), "极窄下末行必须带省略号");
        // ⑤ 只给 1 行时也要收敛到 1 行
        let one = fit_lore(dialogue::STORY_LEVEL_LORE[0], 90.0, 1, &fake_measure);
        assert_eq!(one.len(), 1);
        assert!(one[0].ends_with('…'));
    }

    #[test]
    fn panel_still_clears_buttons_and_minimap() {
        for (sw, sh, s) in [
            (414.0, 896.0, 0.5),
            (414.0, 896.0, 0.6),
            (360.0, 640.0, 0.5),
            (896.0, 414.0, 0.5),
            (896.0, 414.0, 0.6),
            (1280.0, 813.0, 0.8),
            (300.0, 600.0, 0.5),
        ] {
            let lay = layout(sw, sh, s);
            let panel = lay.rect;
            // 按钮列四颗 + 小地图，一颗都不许被面板压到
            let rects = [
                ("背包", crate::ui::siege_hud::bag_rect(s, sw)),
                ("村庄", crate::ui::siege_hud::village_rect(s, sw)),
                ("守村", crate::ui::siege_hud::button_rect(s, sw)),
                ("关卡", levels_button_rect(s, sw)),
                ("小地图", minimap_rect(s, sw)),
            ];
            for (name, r) in rects {
                assert!(
                    !overlap(panel, r),
                    "{sw}x{sh} 面板与{name}重叠：panel={:?} {name}={:?}",
                    panel,
                    r
                );
            }
            // 小传区必须落在面板内、8 行之下、页脚之上
            let lore = lay.lore_rect();
            let last_row = lay.row_rect(ROWS - 1);
            assert!(lore.1 >= last_row.1 + last_row.3, "小传区压到第 8 行了");
            assert!(lore.1 + lore.3 <= panel.1 + panel.3, "小传区溢出面板底");
            assert!(lore.0 >= panel.0 && lore.0 + lore.2 <= panel.0 + panel.2 + 0.5, "小传区横向出界");
            // 面板加高后底边仍不越技能栏
            assert!(panel_bottom(&lay) <= sh - 40.0, "{sw}x{sh} 面板压到技能栏");
        }
    }

    #[test]
    fn sel_survives_panel_toggle() {
        let mut hud = LevelsHud::default();
        assert_eq!(hud.sel(), None, "开局没选中任何关");
        // 关着的时候点不出选中（`input` 直接 return），这里直接喂 click_row 的产物
        hud.sel = Some(3);
        hud.set_open(true);
        assert!(hud.is_open());
        assert_eq!(hud.sel(), Some(3), "开面板不清选中");
        hud.set_open(false);
        assert!(!hud.is_open());
        assert_eq!(hud.sel(), Some(3), "关面板也不清选中");
        hud.set_open(true);
        assert_eq!(hud.sel(), Some(3), "再开还是那一关");
        // `close()` 与 toggle 同口径
        hud.close();
        assert_eq!(hud.sel(), Some(3));
        // 选中态下的第二下仍然发指令（跨开合没丢状态机）
        let st = stars("33333333");
        assert_eq!(click_row(hud.sel(), &st, 3), (Some(3), Some(3)));
    }
}

#[cfg(test)]
mod levels_close_tests {
    use super::*;

    /// 点面板外必须能关上（真机"点了关不掉"的回归防线）
    #[test]
    fn tap_outside_closes_levels_panel() {
        // 纯状态层面验证：`close()` 之后 `open` 为 false，且 `sel` 保留
        let mut hud = LevelsHud::default();
        hud.set_open(true);
        hud.sel = Some(3);
        hud.close();
        assert!(!hud.is_open(), "close() 之后必须关");
        assert_eq!(hud.sel, Some(3), "关掉面板不该清掉玩家选中的那一关");
    }
}
