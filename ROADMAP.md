# ROADMAP — 小雨世界（xsj）

Rust + macroquad 0.4 → wasm32，3D 体素开放世界打怪。线上：https://iqiv.cn/sj/

## 阶段
- [x] P0 技术验证：cargo + wasm32 构建链路（骨架 396KB / 23s）
- [x] P0 选型：macroquad（3D Camera3D + Mesh）替代 bevy（体积/编译时间不可接受）
- [x] P0 成熟方案复用：block-mesh 0.2（greedy quad meshing）、noise（fBm 地形）、pathfinding（A*）
- [x] P1 世界：体素地形 + chunk 流式 + 顶点色烘焙光照 + 树/村庄/遗迹（gen.rs 934 行 + lead 补 mod.rs）
- [x] P1 玩法：移动/贴地/相机跟随、怪物 5 种 + AI 状态机、近战+技能+掉落成长（lead 补齐 6 子模块）
- [x] P1 UI：像素 HUD（血蓝条/技能栏/小地图/飘字/虚拟摇杆/中文字体）
- [x] P1 部署：mq_js_bundle 加载器 + /sj + deploy.sh 校验（含 assets 同步）
- [x] P2 像素化渲染：1/3 分辨率 RT 最近邻放大
- [x] P2 移动端：DOM 原生触控层（绕过 macroquad touches）+ 摇杆/攻击/技能/NPC 按钮 + 帧率自适应
- [x] P2 存档：等级/经验/金币/魂晶/武器等级 localStorage 持久化（miniquad 插件桥，10s 自动存）
- [x] P3 内容：技能 5 格 / 昼夜 / NPC 强化 / Boss 横幅 / 新手任务线 / 装备掉落
- [ ] P3 性能：chunk 剔除、面数上限、怪物 LOD、纹理图集合并
- [ ] P3 真机验收：Shizuku 手机实测 FPS 与手感

## 技术决策记录
- **为什么 macroquad 不用 bevy**：bevy wasm 首次编译 >10 分钟、产物 >10MB、本机磁盘仅剩 18G、服务器仅 6.8G。macroquad 编译 20-60s、产物 <1MB。
- **为什么 3D**：用户明确要求 3D；用体素方块（像素质感）+ billboard 像素精灵角色，兼顾"像素风"与"3D 开放世界"。
- **像素化管线**：3D 渲染到 screen/3 的 RenderTarget（Nearest 放大），HUD 全分辨率，保证 UI 清晰、世界颗粒感。
- **不引 wasm-bindgen**：macroquad 的 mq_js_bundle.js 原生加载器足够，少一层构建依赖。
- **光照**：顶点色烘焙（顶亮/侧暗/AO），不用自定义 shader，WebGL1 兼容且省 GPU。

## 进度日志
- 08:27 骨架 wasm 构建通过（396KB）
- 08:33 契约 v2（3D 方向）落定，团队 4 人并行
- 08:36 接入 block-mesh 0.2 / ndshape 0.3 依赖
- 08:40 线上 /sj 仍 404（等待 ops-deploy 打通）

- 10:24 全模块编译通过（wasm 503KB），线上 200；实体全部合批（整帧 1~3 draw call）；中文字体 zpix 子集 207KB
- 10:24 待办阻塞：沙箱 Chromium 无 WebGL（gl1/gl2 均 false），画面必须真机验收；手机锁屏待用户解锁

- 13:00 修「画面/操作倒转」：相机 yaw 未同步给 player（致命）、right 向量反、小地图不随视角旋转
- 13:30 战斗链路 sim 自动化验证（kills/xp/gold/hp/mp/log 全对）；地面小花细节
- 14:15 装备掉落（6% + BOSS 必掉）+ 拾取加成 + HUD 武/甲等级；sim 验证 gear=3
- 16:30 触控改为 DOM pointer 事件 + miniquad 插件桥（根治移动端 touches 收不到事件）

## 18:00 方向调整（用户要求）
从「3D 体素（Minecraft 风）」改为「俯视角 2D 像素 ARPG」（类似星露谷/元气骑士）：
- `src/art.rs`：程序化像素贴图（草地/沙/水/石/雪/路 tile、树、房子三色屋顶、角色 4 向 2 帧、5 种怪）
- `src/render2d.rs`：Cam2D、可见格剔除、高度断崖阴影、按 z 排序遮挡、世界空间飘字
- main 改为 2D 相机跟随；UI/DOM 触控/存档/任务/NPC/技能全部沿用

## 11:10 团队并行产出（阶段二启动）
- world-sim：6 群系（Beach/Forest/Snow/Plains/Swamp/Badlands 实测 24/26/18/15/10/6%）+ 3 种稀大地标（石阵/废弃塔基/枯树林，1024² 内 4 处、最近间距 223 格）+ sample_block 单列缓存（3.8→0.96µs）
- combat-ai：职业系统（战士/法师/游侠，倍率唯一真源 stats.rs，HP/MP/攻/速/暴击/CD/蓝耗/技能伤害全接入）
- pixel-ui：怪物精灵细化进行中（史莱姆已可见眼睛与轮廓）
- ops-deploy：stress(VERDICT PASS 无泄漏) / healthcheck(加 md5 双跑 verify) / report.sh / deploy 退避重试与严格校验
- Lead：角色创建→存档→外观渲染链路、客户端画质自适应（tier 0/1/2 → q 0.55/1.0/1.4）、大地图降采样优化

## 16:20 高清像素画质升级（已完成，全部线上）
- [x] 三趟 GPU 渲染：scene RT → 光照图 RT（加法混合多光源 ≤48，含玩家/火把/BOSS/投射物/传送门/宝箱/窗户/怪物眼）→ 合成（曝光/对比/饱和/暗角/夜色）
- [x] 屏幕空间天气：三层视差雨丝 + 两档软雪 + 双层噪声雾 + 闪电；阴天环境光衰减（雨 −30%/雪 −20%/雾 −16%）+ 光照联动
- [x] 水面动效：每格正弦高光条 + 岸边细浪；夜间自动压暗到 10%
- [x] HD 资产：64×64 地表图集（26 变体）/ 玩家 8 帧 64×88 / 7 种怪 64~96 / 三种树 2 变体（按 zoom 自动回退 32 版）
- [x] 画质档 + 能力闸门：跑分 × 硬能力（WebGL2/maxTex/renderbuffer）取 min；scene RT 0.60/0.75/1.00 缩放（Nearest 放大）；?diag=1 显示 GPU/fps/tier
- [x] 帧率：FPS 自适应降档同步下调 scene_scale；window.__xsjFps 真机可读
- [x] BOSS 三阶段：狂暴(<50%) → 狂乱(<20%，移速×1.2/攻速−25%/每 8s 全屏冲击波带 0.8s 预警圈)
- [x] 1500 帧压测 PASS（实体无泄漏、RSS 平稳、最低 fps 42）
- [ ] 待做：HD 房屋（墙/屋顶/窗/门）、合成趟按档位裁剪（Standard 关雨雪雾噪声）、真机 FPS 长测

## 2026-12-05 帧率事件（33.4 → 68~119 fps）
真机 Adreno 840 / dpr 4 / 后备缓冲 1440×3168 = 4.56M px。升级画质后从 121fps 掉到 **33.4fps**，当晚定位并修复：

| 病根 | 证据 | 修法 |
|---|---|---|
| **每隔一两帧重建两张渲染目标** | 分辨率被两套机制互抢：`adapt_resolution` 调 `dyn_scale`，`snap_cam` 每帧量化回离散档 → `set_scene_scale` 立刻 resize | 单一离散档位状态机 + **RT 池预分配**（切档只换句柄）；`total=` 首次进档后再不增长 |
| **HUD 每帧 260 次几何提交** | `tex_switches 51` | 同纹理合批 + 环带边框 → 提交 **74（−72%）**、纹理切换 **25（−51%）** |
| **自适应降档是净亏** | 真机 idx=5 时 43.1fps vs idx=4 时 49.3fps（噪声级） | 默认 `dyn=0` **钉最高档**（用户："要一直清晰的"）；保留"无收益降档自动回退" |
| 关东西反而更慢 | 默认 60-80 > comp=0.5 的 50-70 > fx=3 的 55-63 | 真机 GPU 上"关特效/降合成"是净负 → 不加任何降级到默认路径 |

**结论性认知（写进文档，避免重犯）**
- 本机 llvmpipe 的绝对帧时间与"省市比例"**不能外推到 Adreno**：软件光栅每一像素都靠 CPU，硬件上简单 shader 近乎免费。
- `high_dpi:true` 下 `screen_width()` 返回**逻辑**尺寸（360×792），而屏幕真实是 1440×3168 → 所有 RT 曾按逻辑口径建，等于**每个 RT 像素被放大 4 倍**：既白烧抖动，又让降分辨率毫无 fps 收益。`?phys=1`（`dpi_scale` 乘进 RT）是唯一解，默认关。
- **浏览器标签页把 rAF 限到 60Hz，装到桌面（standalone）才释放 120/144Hz** —— 用户 `hz` 在 60/120 间跳是安卓自适应刷新，不是测错。

## 2026-12-05 晚：开场流程 + 账号系统上线
build `1205-210704` / wasm 2888731B / md5 `a6fdf952aaf7`（本地=线上），HTML 111517B，verify-page 99/99，`freshness=FRESH`。

**开场六段**（`web/index.html`，单 IIFE 状态机 `STAGE_NAME`）
```
① logo「傲绝」黑底白字（1.5s 自动 / 点击跳过）
② 反盗版声明（必须点「我已知悉，继续」）
③ 加载页（引擎字节预加载 + XHR 真进度；**不实例化**）
④ 登录 / 注册（接账号 API；连不上 → 离线模式，绝不挡进游戏）
⑤ 选角色（3 槽；服务器 slot 0..2 ↔ 游戏槽 1..3）
⑥ 进游戏（先落盘 xsj_choice=load:N/new:N，再 load() wasm）
```
**关键工程约束**：Rust 只在 wasm setup 读一次 `xsj_choice`（`src/main.rs:492`），所以 ③ 只预下载、实例化放 ⑤ 之后；若把 `load()` 挪回 ③，选角会被忽略且 autosave 串槽。

**账号系统**（`web/api/*.php` + SQLite）
- DB `/www/wwwroot/xsj_private/xsj.db`（docroot 之外，0600 www:www）；表 `accounts/tokens/saves/chars`
- 密码 bcrypt、token 随机 32hex/30 天、全 prepared statement、64KB 体限、48KB 存档限、按 IP 限速
- **宝塔 `open_basedir` 的坑**：站点根 `.user.ini` 只允许 `/www/wwwroot/ascv.cn/` 与 `/tmp/` → 站外 DB 不可写。解法 = **`web/api/.user.ini` 追加第三路径**（子目录 .user.ini 优先级更高，不影响同机其它站点）；它受 `user_ini.cache_ttl`（300s）缓存
- 实测：换 token 能读到同一存档 = **换浏览器继承存档成立**；`/xsj_private/xsj.db`→404、`api/.user.ini`→404、`api/_lib.php` 直连无输出（源码不泄漏）、其余接口 GET→405

## 2026-12-05 深夜：定调「爽快割草 + 10 分钟一局」
用户拍板两条：**① 难度要爽快（不是硬核生存，死了不心疼）② 一局 10 分钟**。

### 一局节奏（目标）
```
0:00 进洞，前 30 秒 3~4 只弱怪热手
0:30 怪成波（每波 4~8 只）
2:30 第一段结算：给一件装备/词条（"我变强了"）
5:00 第二段结算：再给一件；出现精英
7:30 关底 BOSS（三阶段压缩到 ~1.5 分钟）
9:00 撤离 → 结算面板（战利品/连杀/用时）
10:00 回村
```
**关键：每 2.5 分钟必须有一次正反馈**，否则 10 分钟撑不住。

### 三根支柱
1. **打击反馈**（最便宜最大）：命中顿帧 40~60ms（改游戏时间不改帧率，每秒累计 ≤80ms）、受击白闪 80ms、击退 0.15~0.3 格、屏抖三档分级
2. **数量感**：小怪 1~2 下死、每波 4~8 只、连杀 combo（3 秒内累加，每 10 连 +5% 伤害，上限 +50%，断连清零）
3. **密度**：技能 CD 砍 30~40%、冲刺 CD 3 秒带 0.25s 无敌帧

### 批次
- **批 1（进行中）**：A 手感三件套（gfx-rtpool：main/render2d/gfx）、B 爽快数值（combat-ai：game/**）
- **批 2（待）**：一局结构（3 段 + BOSS + 撤离 + 结算面板）—— 要同时动 game 与 ui，等批 1 落定再派

### 接口契约（Lead 定，两侧必须一致）
```rust
pub struct HitFx { pub n: u32, pub crit: bool, pub big: bool, pub killed: u32 }
Game::take_hit_fx() / combo() / combo_bonus() / break_combo()
Monster::hurt_t   // 受击置 0.08，render2d 读它做白闪
```

## 批 2（进行中）：一局的壳（3 段 + BOSS + 结算）
批 1（手感 + 数值）已上线并确认"打击感有了"。批 2 补**"一局"这个壳** —— 没有它玩家只是在沙盒里乱走。

驱动方式：**击杀数驱动段进度**（打得快就推得快，符合爽快），计时只作兜底（4 分钟强制进段，防卡住）。

| 段 | 需求 | 预计耗时 |
|---|---|---|
| 第 1 关 | 12 杀 | ~2.5 min |
| 第 2 关 | 16 杀 | ~2.5 min |
| 第 3 关 | 20 杀 | ~2.5 min |
| 关底 BOSS | 复用 `boss_hp_for(level)` | ~1.5 min |
| 结算 | 用时/击杀/最高连杀/战利品 | 一局 ≤12 min（硬上限） |

`Cleared` 后**不锁操作**：可以继续逛，界面只提示"本局已完成"。

接口契约（Lead 定，`game` 提供 / `ui` 只读）：
```rust
pub struct RunState { phase, seg, seg_kill, seg_need, run_t, kills, combo_max, loot_names }
impl Game { pub fn run_state(&self) -> RunState; pub fn start_run(&mut self); }
```

文件边界：`src/game/**` 归 cf28e8df（状态机/奖励/统计）、`src/ui/**` 归 601bcccf（进度条/横幅/结算面板）—— **两者零重叠**。

## 批 3（开始）：村庄升级 / NPC 长期目标
用户 2026-12-06 明确选择"村庄升级 / NPC 长期目标"作为下一步（而不是调平衡 / 第二层矿脉 / 词条池）。

设计（Lead 定）：**4 设施 × 3 级**，用金币 + 魂晶升级，给**跨局永久**小幅加成：
| 设施 | 每级效果 |
|---|---|
| Forge 铁匠铺 | 段奖励装备品质下限 +1（L1/L2/L3 → ≥1/2/3） |
| Hunters 猎人小屋 | 击杀金币 +15%/级 |
| Shrine 祭坛 | 每局复活次数 +1 |
| Storage 仓库 | 背包容量 +5/级 |

花费曲线目标：**总成本 ≈ 10~20 局**的金币/魂晶收入（不能一局买满）。
契约：`FacilityView { kind,name,level,max_level,effect_text,next_effect_text,cost_gold,cost_shards,can_afford }` + `Game::village_view()/upgrade_facility()/revives_left()/consume_revive()`；存档第 19 段 `village_levels`，老档读全 0。
先做核心（game+save，含 8 条单测），UI 面板第二批。

## 批 4：守村模式（塔防）+ 光影拉满
用户 2026-12-06 深夜提出：**「想做个塔防型光影拉满的那种」**，确认**做成《小雨世界》里的"守村模式"**（复用现有怪物潮、村庄、金币/魂晶、装备、存档）。

### 目标
村子成为要守的目标：怪物成波从四周涌向村中心，玩家用金币/魂晶在固定塔位上建/升防御塔（可复用村庄设施等级做加成），撑过 N 波即胜；村子血量归零即败。
**视觉主打"光影拉满"**：多光源（暖色火把 + 青色魂晶 + 血红 BOSS）、轻量 bloom、爆炸瞬时强光顶高 bloom 阈值。

### 分两批
- **批 4a（进行中）光影能力**：`MAX_LIGHTS 48→96` + 按画质档预算（30/60/96）；彩色光；composite 后轻量 bloom（1/4 下采样 + 可分离高斯，`glow_boost` 给爆炸）；全部可一键关（`?glow=0`）。
- **批 4b 塔防骨架**：波次涌向村中心、村血量、塔位与建塔/升级、胜负结算、与一局结构/存档衔接。

### 红线（不因新玩法改变）
`cam.zoom = fit_zoom()` 与 18/24 格比例不动；不许改存档字段顺序（只许追加）；新增穿道具/渲染必须同图集、`calls` 不涨；新增 `XSJ_*` 开关必须 native-only（探针台账会红）。

### 相机手感（2026-12-07 封板）
用户 2026-12-06 深夜提「移动抖动 + 别把相机锁死人物」，当晚实现并上线（build 1206-234801）：
`CAM_DEAD_SCREEN = 0.06`（死区 = 屏高 6%，竖屏约 19.9 世界像素 ≈ 0.6 格）+ `CAM_FOLLOW_RATE = 5.25`（≈190ms，旧 9.0/111ms）。
实测：`dead=19.9`，`gap` 稳定贴边界 19.9~20.9（不是黏在后方），`step=0` 帧占比最高 0.80，`judder` 0.000~0.009。
**用户随后说「相机先这样」→ 参数冻结，不再调。** 若日后反馈：先问是"抖 / 黏 / 一顿一顿"，前两者调 `CAM_FOLLOW_RATE` 与 `CAM_DEAD_SCREEN`，第三者去查 `render2d::w2s` 的像素吸附，不要混。

### 批 4 收尾（2026-12-07 凌晨）
- **守村模式可玩**：`G` 开合 → 开局 600 金（`SIEGE_START_GOLD`，刚好两座塔）→ 4 塔位建/升（300 金，3 级）→ 5 波怪从村外涌向村中心 → `phase=won` 实测可达。
- **AI 可观测**：`[ai]` 每 60 帧一行（各 `AiState` 数量、`stuck`、`max_stuck_s`、`avg_speed`），卡住时另打 `stuck_where`（含 `block_x/block_z` 的方块种类）。
- **卡死修复**：L 形栅栏凹角曾让怪永久冻住（8.5~13.4s）。四层兜底：①对角整步 ②侧滑（记住同侧=墙跟随）③±8→**±20 格 BFS 绕行**（节点上限、重算节流、终止条件="朝目标 `clear_ahead` 通畅"）④脱困瞬移（仅 `stuck≥3s`，单怪≤2 次/每帧≤1 次，落点必须存在 **L 形可走走廊** → 结构上不能穿墙进村）。实测 `stuck=0`、`max_stuck_s≤0.5`、`avg_speed` 1.4~1.9（改前 0.6~1.3）。
- **难度现状（待用户定方向）**：autopilot 建满 4 塔 → `won / hp=100`（村血一点没掉）；拆掉塔则 `hp 100→96`、`mobs_near_village 1→4`（证明寻路真的通）。→ **偏松**，三条路：怪更硬 / 塔更弱 / 村血更低。
- **门禁新增两条**：`deploy.sh` 加**单测门禁**（`cargo test` 红着拒绝部署，已实战拦住一次）；`check-deploy-freshness.sh` 加 **STALE_SOURCE**（源码比本地 wasm 新就降级，已实战拦住一次）。
