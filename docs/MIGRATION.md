# 迁移交接书 · 小雨世界（xsj）

> 用途：把本会话的全部上下文压缩进这一个文件。**新会话先读这里，再读 `HANDOFF.md` 第 0 节与 `TODO.md`。**
> 生成时间：2026-12-09（迁移会话）｜**最近更新：2026-12-11 22:51（+ 手机端七颗按钮点不动已修复：DOM 坐标桥，见 §3.3）**

---

## 0. 三十秒速览

- **项目**：`/root/workspace/xsj` — Rust + macroquad 0.4.16 → wasm32 的 2D 俯视像素 ARPG《小雨世界》，从 3D 体素世界渲染而来。
- **线上**：https://iqiv.cn/sj/ · 部署在 `ascv.cn` 的 `/www/wwwroot/ascv.cn/sj`。
- **当前线上 build**：`1214-210440-6b12a71`（wasm 3139704B，md5 acfe0fed18f0，**本地=线上=留痕，FRESH**）。
- **测试**：`cargo test --release` → **366 passed**；真 warning **0**（基线）；native/wasm32 双 0 error；`verify-page.sh` 99/99；`stress.sh` **PASS**。
- **规模**：41 个 `.rs` 文件 / 约 5.5 万行；git **44 提交**（2026-12-07 首次建仓）。
- **最近一批（12-11）**：①洞内装饰**逐格化**（钟乳石/水洼/碎石/苔藓画在暗腔上，`decor_mark` 纯函数 + `[holes] deco=N`）②**关卡节奏修正**（par 原本数学不可达：可持续击杀率 1.05~2.73/s vs 要求 3.0~4.83/s → 波次 6.0→2.2s 改 2.4→1.1s、波量 4~8 改 6~10、杀数表 ÷1.5）。
- **更早（12-10）**：洞内渲染**两批已完结** —— ①坑内从「两块纯色矩形」变成 `pit_bands()` 产出的深度层次 ②洞腔足迹（5/7/9 见方）用 `chamber_tiles()/chamber_cell()` 投影成**半透明暗腔**（用户点头的视觉决策）。新增像素尺子 `scripts/pit-ab.sh`。
- **唯一阻塞**：所有数值（魂晶收入、技能价格、关卡 par、塔价/波数/村血、任务奖励）都是**拍的**，需要用户打一关给三个数。

---

## 1. 环境与命令（照抄即可）

```bash
cd /root/workspace/xsj
export PATH=$HOME/.cargo/bin:$PATH          # 非交互 shell 必须！cargo 在 /root/.cargo/bin

cargo test --release                        # 315 passed
cargo build --release                       # native
cargo build --release --target wasm32-unknown-unknown
bash scripts/verify-page.sh                 # 99/99，改 web/ 必跑
bash scripts/deploy.sh                      # 内含单测门禁 + verify-page，失败即拒绝部署
bash scripts/check-deploy-freshness.sh      # FRESH / STALE_SOURCE / STALE_LOCAL
bash scripts/stress.sh                      # 长跑门禁，VERDICT 必须 PASS
```

- **native 截图/探针**：`XSJ_SIZE=414x896 XSJ_QUALITY=2 XSJ_AUTOSHOT=60 XSJ_SHOT=/root/preview/x.png timeout 150 xvfb-run -a target/release/xsj`
- **按钮点击注入**：`XSJ_CLICK_AT="x,y" XSJ_CLICK_FRAME=30`（**注意**：探针按"第 n 次调用"计数，不是第 n 帧；同一坐标换帧号会落到不同控件 → 不可靠，见 §6）
- **指令探针**：`XSJ_CMD_LOG=1` 把每条真正到达 main 的 `UiCmd` 打一行（**排查"按钮点了没反应"的第一步**）
- **部署凭据**：一律走环境变量 `XSJ_DEPLOY_PASS` / `XSJ_DEPLOY_HOST`（**仓库内不保存任何凭据、不写死 IP**）。**不在服务器上编译**。
- **本机时钟与调度器时钟不同步**（容器 `date -u` 12:00 时调度器报 11:44Z）→ 改 rrule 后**先看返回的 `scheduledAt` 是不是几分钟后**。

---

## 2. 这个游戏现在长什么样（全部可玩）

**七颗按钮 / 四条成长线 / 一条剧情线**

| 按钮 | 内容 |
|---|---|
| **关卡 L** | 8 关（三波杀数 `70..185 ×1.15^id`、par 90~148s、关底倍率 1.0~4.2）· 星级（通关 / 血量≥70% / 用时≤par）· 上一关 ≥1 星解锁 · **点一次选中看小传、再点开打；锁着的关也能看小传** |
| **技能 K** | 12 技能（id 1..4 是老的震波/旋风/冲锋/治疗，永久解锁）· 4 槽 × 3 候选换装 · 未解锁条件摊开写（星+魂晶+等级三条同时满足） |
| **商店 O** | 三个页签：**强化**（力量+6%攻 / 坚韧+8%血 / 锐目+2%暴击 / 灵泉+10%灵力，各 5 级，**加成真生效**）/ **装备铺**（3 货位，魂晶买指定品质装备）/ **补给**（战意+25%攻 / 坚韧+30%血且买完补满 / 急行-25%冷却，**本局金币买，一局一清**）· 每行带一句人话简介 · 可滚动 |
| **守村 G** | 塔防 5 波 · 开局 900 金 · 4 塔位（450 金 / 射程 5 / 3 级）· 村血 100 · 怪绕墙冲村 · `phase=won` 可达 |
| **村庄 V** | 4 设施 × 3 级（祭坛=复活次数 / 猎人小屋=金币 / 铁匠铺 / 药圃） |
| **背包 B** | **15 格网格**（5×3，空背包也画格）+ 顶部三装备槽 + 选中详情（名字/品质/词条/简介）+ 翻页 · 点一次选中、再点穿上 |
| **角色** | 等级 / 属性 / 职业（战士·射手·法师，含狂暴掉血加攻、连击回怒） |

**剧情线（`docs/STORY-剧情与对话.md`，文案唯一源在 `src/game/dialogue.rs`）**

- 世界观：七夜灰 / 镇魂灯 / 主角**傲绝**是上一任守灯人
- **每关进门旁白**（`STORY_OPENINGS` 8 句，接在横幅第二行）
- **每关出门旁白**（`STORY_CLEARS` 8 句，第 8 关走结局 `STORY_WIN`）
- **关卡小传** 8 段（`STORY_LEVEL_LORE`，选关面板里选中那关时显示）
- **4 位 NPC 各 12 句轮换**（老闫 180Hz / 无名 150 / 阿岚 320 / 阿婆 260）+ **打字机 + 哔哔啵啵**
- **三个引导触发点**：首次死亡（`first_death_seen`）/ 首杀 BOSS（`first_boss_seen`）/ 首次守村（`first_siege_seen`），文案取 `GUIDE_LINES`
- **任务链**：`game/quest.rs` 8 步主线 + 右上角常驻卡（进度/标题/提示句/8 个进度点，点开可滚动）+ **奖励 1550 金 / 41 魂晶**（`claim_quest_rewards` 幂等，`Claimed` **不进存档**）

**哔哔啵啵语音**：`web/index.html` 的 `__xsjSfx` 里 `case 20..=23` = 锯齿波 180/150/320/260Hz → ×0.85，45ms，gain .10。**纯程序化，零素材零联网**。用户给的参考站点 `hakihakii.github.io/bibibobo` 只是"这种声音"，**不要接它的服务**。

---

## 3. 架构要点（改东西前必读）

### 3.1 渲染
- 只画每列**最高块**；地面块判定唯一真源 **`render2d::ground_tile_of(w,tx,tz) -> (Block,bool)`**（勿再复制第二份，有文本扫描测试拦）。
- `FS_COMPOSITE` GLSL ES 1.00 + `u_glow`（x=强度,y=阈值,z=半径px）：**bloom 是 composite 里的 8-tap bright-pass**，没有额外 RT。`u_glow` 必须在 `make_comp_mat()` 的 uniforms 里（曾漏过 → set_uniform 静默无效）。
- 相机：`CAM_DEAD_SCREEN=0.06` / `CAM_FOLLOW_RATE=5.25` / `cam.zoom = fit_zoom()`（竖屏 18 / 横屏 24 格）—— **已封板，用户说"相机先这样"，不许动**。
- **洞穴渲染通道 = 已通（12-10 两批）**：坑**内部**有深度层次（`pit_bands`，归一化几何可单测）；**洞腔足迹**用 `chamber_tiles`/`chamber_cell` 投影成半透明暗腔（外圈 alpha 0.18 → 每环 +0.11 封顶 0.62，外沿 0.12，纹理透得出来）。**注意**：真洞口处 `block()` **读不到洞腔**（特征只活在 `Chunk.pad`），所以暗腔只认 `CaveInfo.chamber`。

### 3.2 存档（`src/save.rs`）
- **22 段**：前 19 段是老的（装备/背包/纪录/村庄/…）；`SEG_SKILLS=19`（技能位图+槽位，内部 `|`→`~` 转义）/ `SEG_STARS=20`（"33021000" + `|L` 存当前关）/ `SEG_SHOP=21`（`a,b,c,d`）。
- 老档（≤19 段）读出：技能=默认 4 / 星=0 / shop=0，其余一字不变（有单测）。
- **不许再加段**：`SEG_TOTAL` 改动要写迁移；多个新系统刻意做成"会话内状态"（`Claimed` / `run_buffs` / `story_end_shown` / `first_*_seen`）。

### 3.3 UI 纪律
- 指令走 `UiCmd` → `ui_cmd_action`（纯）→ `CmdAction` → `main::apply_cmd`，**三处 match 全部穷尽，不许 `_`**；`UNWIRED_UI_CMDS` 必须为空。
- 面板几何**全用纯函数**（`layout`/`row_rect`），单测可喂 `(414,896,0.6)`/`(896,414,0.6)`。
- **底边必须 `47.0 * ps.max(1.0)`**（横屏也不压技能栏）。
- **点击穿透保护**：`opened_at + CLICK_THROUGH_GUARD=0.15s` + 调用方 `was_open` 判据（点按钮开面板时，同一次点击会被面板当成"选中第一行"）。
- **面板必须实现 `zone_blocked`**（DOM 摇杆热区 `y ≥ sh*0.54`，不挡住的话手机上点不到下半部分）。
- **按钮列几何真源**：`ui::siege_hud::{bag_rect,village_rect,button_rect}` → `levels_panel::levels_button_rect` → `skill_panel::skills_button_rect` → `shop_panel::shop_button_rect`（**7 颗**）。新面板/卡片定位要按"最下面那颗"算，否则会被后画的按钮盖住。
- `Ui::toast()` 已有绘制点（`tick_toasts` + `draw_toasts`），4.5s 淡出、同屏最多 3 条。

### 3.4 游戏侧
- 一局：3 段 + 关底 BOSS（HP 按 DPS 反推，TTK 钉 ~25s），`RunPhase{Idle,Seg(n),Boss,Cleared}`。
- 技能分发**按 id 且穷尽 match**（漏实现就编译失败）；`skill_cd_base(id)` / `skill_cost_for_id(id,slot,cls)` 按 id 不按槽。
- 商店加成：`atk_power()` 乘 `1+total_atk_pct`；`crit_chance()` 加 `total_crit_pct` 后 clamp 0.85；**上限用派生 `hp_max_eff()/mp_max_eff()`**，买完**只裁不加**；`Player.shop` 是镜像，**唯一写入口 `sync_shop_bonus()`**（绕过就不同步）。
- AI 四层追击兜底（对角→侧滑→±20 格 BFS→脱困瞬移，落点需 L 形走廊；≤2 次/怪、≤1 次/帧）；`[ai]` 探针有 `stuck/max_stuck_s/hug/detour`。

---

## 4. 门禁与探针（10 类，都验证过"真会红"）

1. **单测门禁**：`scripts/deploy.sh` 里 `cargo test --release` 失败即 `die`
2. **STALE_SOURCE / STALE_LOCAL**：`check-deploy-freshness.sh`（**只把"比 wasm 新 且 与 HEAD 不同"的源码算未部署** —— mtime 假阳性修过一次）
3. **探针台账棘轮**：`src/probe_gate.rs`（`WHITELIST` 空、`KNOWN_LEAKS` ~31、只许缩）
4. **`UiCmd` 穷尽 match**：`every_ui_cmd_has_a_handler`
5. **空气墙**：`src/world/air_wall_tests.rs`（11 条，含 `air_surface_is_never_drawn_as_nothing`）
6. **存档往返 / 老档兼容**：19/22 段都测
7. **切槽不串号**
8. **TTK 区间**、**塔/村血区间**
9. **渲染不变量 5 条**（含 `ground_tile_matches_pre_refactor_inline_oracle`）
10. **面板几何**（含摇杆热区、按钮列不重叠、横屏不出界）

**常用探针**：`[level] [skills] [shop] [quest] [ai] [siege] [cave] [holes] [props] [gfx] [fx] [ui] [cmd] [path]`
开关一律 `cfg(not(target_arch="wasm32"))`（`probe_gate` 会红）。
`XSJ_CMD_LOG=1`（指令）、`XSJ_BAG_DBG=1`（背包按钮矩形）、`XSJ_FX_DEMO=1`（循环放 4 个技能，拍特效）、`XSJ_SHOP_TAB/GEAR/TALK/LEVELS_SEL`（UI 取证）。

---

## 5. 未完成 / 阻塞（按优先级）

1. ~~洞内渲染通道~~ **已完成（12-10 两批，build 1210-211240）**
   - ✅ 数据层：`gen.rs` 洞内装饰（钟乳石 48 格 / 地饰 210 格，跨 5 seed，坐标哈希确定，`walkable` 逐格全等，air_wall 11 条全绿）
   - ✅ 第一批（build 1210-073049）：`draw_holes` 内联两块纯色矩形 → 纯函数 `pit_bands()`；坑内光口分层 + 台阶边 + 受光内壁 + 近侧背光 + 腔体水/晶体点；**坑的可见足迹零外扩**（单测逐条断言）
   - ✅ 第二批（build 1210-211240，用户点头的视觉决策）：`chamber_tiles()` + `chamber_cell()` 把 5/7/9 见方足迹投影成半透明暗腔；实测足迹区平均亮度 99.9 → 84.3、`[holes] cav=25`
   - **取证工具**：`bash scripts/pit-ab.sh cmp A.png B.png`（判据 `>0 且 ≥40/255`）。机位 `XSJ_CAM_PIN="-176,-2736"` → `[holes] cols=4 deep=4 marks=1 cav=25`（**实测**）
   - **三条实测阻塞（留档，别再走）**：①`XSJ_CAVE_TP` **不存在**（grep=0）②真洞口处 `block()` 读不到洞腔（只在 `Chunk.pad`）③洞腔足迹 5/7/9 见方 vs 井口 2×2
   - 若要继续：装饰（钟乳石/水洼/碎石）目前只用作坑内"水·微光"两处提示，**逐格画出装饰**是下一层的活（需要暗腔上再叠逐格标记，属新视觉决策）
2. **用户三个数（阻塞所有数值调优）**：一关赚多少魂晶 / 打完想不想立刻下一关 / 有没有卡手
3. **真机 FPS**：需用户解锁手机；`?diag=1` 读 `window.__xsjFps`；本机 llvmpipe 报过 18~121，**不可当指标**
4. 全图寻路：倒推 BFS 版已写好并被撤（`[path]` 尺子证明两版一致 → 留简单版）；要再做需先造更强的确定性指标
5. HD 素材 32 版（要用户审美）、合成趟 Standard 档优化（要用户看画面）、洞穴群系微结构

---

## 6. 方法论（用血换的，别丢）

1. **"文件写好了" ≠ "功能生效"**：必须看 ①有没有 `mod` 接线 ②`cargo test` 绿 ③**探针数字真的变了**。曾出现 11.7KB 的 `shop.rs` 从没参与编译。
2. **子代理的 `failed` ≠ 零产出**：先看 `git status` 与测试，再看状态字符串。
3. **小样本均值型指标不能做 A/B**：守村 `avg_speed` 900 帧同代码实测 1.0 与 2.84。要么用确定性量（帧数/计数），要么 ≥4 次取中位数。
4. **报警先 `git diff` 再判断**：`STALE_SOURCE` 曾被误当 mtime 噪声，实际抓到"面板盖住摇杆热区"的真机 bug。
5. **部署前再看一次 `git status`**：agent 报"完成"之后仍可能继续改文件（一晚 3 次）。
6. **新系统首版自己写、成型后交出去扩展**：新系统首版成功率约 1/4，照现有骨架改约 3/4。
7. **不要把自己没验证的探针/阈值写进 brief**：`A≤20 帧`、判据 `<1.5`、`XSJ_CAVE_TP` 三次都变成下游的死路。
8. **断言不要把两个无关量绑死**（`主线步数 == 台词表长度`、硬编码 `-300 金`）。
9. **奖励可视性 > 剧情**：首杀 BOSS 的横幅必须写奖励（`boss_award_matches_banner` 就钉这个），剧情走 log。
10. **"编译绿 + 单测绿 + 看着像有变化" 也可以是假生效**：只在近黑（7/255）上乘系数，同机位像素 A/B 的 max delta 只有 **14/255**，肉眼等于没改。**把"看得见"写成阈值断言**（12-10：受光带 ≥40/255、台阶边 ≥20/255），否则整批白做。
11. **整屏像素 A/B 在本项目永远不可用**：HUD/云影/精灵动画让"同代码连拍两次"整屏差 **163190 像素**。有效口径 = **同区域 + 与噪声掩膜求差**（12-10：噪声 678 px / 改动 842 px / 交集 0）。
12. **注释里的"量级"必须先算一遍再用**：本项目已三次"注释与代码真值差一个数量级"
    （一关魂晶 39~101 vs 注释 100；par 可达性；一关金币 1700~4300 vs 注释 150~250）。
13. **压测/巡检别测错对象**：`stress.sh` 曾全程停在**菜单**（世界时停）测 fps（26~38），
    真关卡 llvmpipe 只有 7~13 → fps **只报数不判线**；真机走 `device-fps.sh` / `?diag=1`。
14. **`curl` 的 `ttfb` 是从发起算起的绝对值**：判"服务端慢不慢"看 **ttfb 与 conn/tls 的差**（或 `dns=`）。
15. **`re.sub(..., flags=re.S)` 清注释会吃掉整段代码**（吃了子代理 670 行测试）：
    清注释用精确字符串 + 先 `git diff --stat` 看行数。
16. **"数值手感"里有能先算死的部分**：`par` 能不能达到，用"可持续击杀率 = 波均只数 ÷ 波间隔"就能证伪 —— 旧值一算 8 关全是 2.6~3.9 倍缺口（第 3 星是不可能成就）。**先证伪再调参**，别等真机手感反馈。
17. **核心文件有门禁就可以改**（`render2d.rs` 有 5 条不变量 + `ground_tile_of` 唯一真源），没门禁的地方才要怕。

---

## 7. 关键文件地图

```
src/main.rs            入口 + apply_cmd（三处穷尽 match 的最后一处）
src/game/mod.rs         Game 主状态（5.5k 行）：属性/结算/技能分发/商店/任务/剧情旁白
src/game/run.rs         一局：段推进/结算写星级/开场+过关旁白
src/game/skills.rs      12 技能表 + 解锁三条件 + 编解码
src/game/levels.rs      8 关表 + 星级 + 解锁链
src/game/quest.rs       8 步主线 + 奖励表
src/game/board.rs       ★ 成绩榜（排序/裁剪/汇总/一行/编解码，纯逻辑 10 单测）；`Game.board` 会话内
src/game/shop.rs        三类商店数据（强化/装备铺/补给 5 条）+ 定价公式（2026-12-12 实测重定价）
src/game/shop.rs        魂晶强化 / 装备铺 / 局内补给（三处价格表）
src/game/dialogue.rs    ★ 所有文案唯一源（旁白/结局/小传/NPC 台词/GUIDE_LINES）
src/game/siege.rs       塔防
src/game/monster.rs     AI（四层兜底）+ 寻路基准 `[path]`
src/game/fx.rs          特效积木（trail/shockwave/ring2/ring/burst_g）
src/game/npc.rs         交互：先对话后交易
src/render2d.rs         ★ 渲染（ground_tile_of 唯一真源 / draw_holes / props）
src/gfx/mod.rs          ★ FS_COMPOSITE + bloom + u_glow
src/ui/mod.rs           ★ HUD 总装（三处穷尽 match 的 UiCmd 侧 / 13+ 个面板挂载）
src/ui/*.rs             各面板（bag/levels_panel/skill_panel/shop_panel/quest/village_panel/siege_*）
src/ui/lobby.rs         ★ 主页面/大厅（开局默认开、世界时停、五键）+ 排行榜面板（board_layout/draw_board）
src/input.rs            触控桥：9 个固定热区 + **DOM 坐标桥**（`tap_point`，帧内粘性）
src/world/gen.rs        世界生成 + 洞穴（含洞内装饰数据层）
web/index.html          ★ 加载流程 + __xsjSfx（音效/哔哔啵啵）+ 摇杆热区
                        + `#tap-layer` DOM 坐标层（手机点 canvas 按钮靠它）+ `?diag=1` 含 `tap seq=`
scripts/deploy.sh       ★ 部署（含单测门禁）
scripts/pit-ab.sh        ★ 洞口渲染像素尺子（固定机位 + 噪声地板 + cmp 判据）
scripts/check-deploy-freshness.sh / stress.sh / verify-page.sh
docs/STORY-剧情与对话.md  剧情设定 + NPC 台词表 + 实现口径
docs/PLAN-亡灵杀手.md    亡灵杀手路线大纲（十批）
HANDOFF.md 第 0 节       ★ 现状（自动读 docs/last-deploy.json）
TODO.md                 ★ 待办（含洞内渲染整批的 A/B 口径）
STATUS.md               全程留痕（append-only，392KB，grep 用）
ROADMAP.md / CONTRACT.md 路线图 / 硬约定
```

---

## 8. 新会话开工清单（2026-12-12 更新）

1. `cd /root/workspace/xsj && export PATH=$HOME/.cargo/bin:$PATH && cargo test --release | tail -2` → 应 **366 passed**
2. `bash scripts/check-deploy-freshness.sh` → 应 **FRESH**
3. 读 `TODO.md` 的「★ 2026-12-12 夜·内容批总结」（今晚九件交付 / 三处指标误判 / 一次事故）与「★ 待用户回答（攒批，每条带我的建议）」
4. 要动代码：先 `git log --oneline | head`；**工作树可能有 20 项未提交**（等用户点头）—— 别 `git checkout` 别人的文件，要撤销只做**精确反向编辑**
5. 部署一律 `bash scripts/deploy.sh`（内含单测门禁 + verify-page），**不要手搓 rsync**
6. 巡检测延迟：`curl --resolve iqiv.cn:443:<SERVER_HOST> …`（**绕开本机 DNS**）；DNS 单独用 `getent hosts iqiv.cn` 看（`dsh-app` 会把 `/etc/resolv.conf` 改回"路由器优先"，>1s 就重写成 223.5.5.5 那条）
7. 测 HUD 按钮/任何"关卡内"画面：**必须带 `XSJ_NO_LOBBY=1`** —— 开局默认停在**大厅**，大厅会先把点击吃掉
8. 手机点不动类问题：先看 `?diag=1` 里的 `tap seq=` 是否随点击 +1（不动 = DOM 侧；会动但没反应 = Rust 命中/遮挡）
9. 部署后/巡检时跑 **`bash scripts/live-smoke.sh`**（7 条）：线上 HTML 里 `#glcanvas` / **`#tap-layer`** / `xsj_tap_seq` / `#touch` / miniquad 插件 / `tap seq=` 是否都在，外加线上 wasm 与本地 md5 一致。**它抓的是"门禁全绿但线上少了个关键前端标识"那类事故**（2026-12-12 手机按钮修复就是这么坏的）。
10. 长跑压测 `bash scripts/stress.sh`：**fps 只报数不判线**（llvmpipe 无意义），真机 fps 走 `device-fps.sh` / `?diag=1`
11. 改洞口渲染：先 `bash scripts/pit-ab.sh afloor` 量噪声地板，改完 `cmp 改前.png 改后.png`（判据 `>0 且 ≥40/255`）；**别拿整屏 diff 当证据**（§6.11）
12. **改了 UI/触控就泡 `node scripts/e2e-touch.mjs`**（真浏览器 + 软件 WebGL，自动点大厅「背包/排行榜」并断言状态）：
   ```bash
   python3 -m http.server -d web 8099 &
   node scripts/e2e-touch.mjs          # 或 --url=https://iqiv.cn/sj/
   ```
   它断言的是引擎推出来的 `lobby=/bag=/board=/paused=` 状态串，不依赖像素（headless 截不到 WebGL 画面）。
13. **改了 `web/index.html` 必跑 `bash scripts/js-check.sh`**（`deploy.sh` 已内置）：内联脚本语法 + 4 个桥标识 + **`io.env.*` 必须在 `miniquad_add_plugin` 之后**。2026-12-13 我把 `io.env.xsj_screen` 写进 `io` 还不存在的作用域 → 整个 IIFE 抛异常、**触摸桥静默失效**，而 cargo test / verify-page / stress / node --check 全绿。
14. 改注释/文档里的数字：**整行精确匹配替换**，别用 `re.sub` 跨行（今晚两次被正则咬：吃掉 670 行测试、吃掉 HANDOFF 首行）
