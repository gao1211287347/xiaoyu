线上 https://iqiv.cn/sj/ 跑的是 `build 1219-075529-074f3fa`（wasm 3166325B，md5 15a225eca010，本地=线上=留痕，`freshness FRESH`）。
`cargo test` **406 passed** · 真 warning **0** · native/wasm32 双 0 error · `verify-page` 99/99 · `stress.sh` **PASS** · e2e-touch **PASS** · git 113 提交。

**界面 / 成长线**
- **大厅**：6 个按钮（开始 / 背包 / 武器强化 / 排行榜 / 技能 / 逛逛）· 左栏攻击/生命/灵力/暴击/金币/魂晶 + **成就 x/12、技能 x/12** · 进度行（已通 x/8 · 总星 · 下一关）
- **关卡 L**：8 关（三波杀数 ×1.15^id、par 90~148s、关底倍率 1.0~4.2）· 星级（通关 / 血量≥70% / 用时≤par）· 行尾显示 `杀 47/60/73 · 3星90s`
- **技能 K**：12 技能 · 4 槽换装 · **每技能一句说明**（点行看）
- **商店 O**：强化（4×5 级）/ 装备铺（3 货位，**预览给「强度 lo~hi（现 X）」**）/ 局内补给（3 项）
- **守村 G**：塔防 5 波 · **村庄 V**：4 设施 × 3 级 · **背包**：15 格 + 选中详情 + **整理** · **角色**：属性/词条/成就一览/任务
- **成就** 12 个（含 连杀如潮 / 三星通 / 魂晶满仓 / 全关通行）· 角色面板显示「下一个成就」+ 12 条一览

**12-13 → 12-19 这一周新增**
- 目标提示环（最近的活怪脚下金/灰环）· 精英怪（6~13%、血1.8×、伤1.35×、金×3、稀有+掉落、金三角+「精英」）· 宝箱怪（4%、见人就跑、必掉传说装备）
- 连杀里程碑 10/25/50/100 + HUD 左下「连杀 N」· **限时悬赏**（35%，杀满给魂晶，不刷怪 → 不影响 par）+ **追赏**（45% 续单，最多 2 单）
- 自动寻路改**网格 A\***（`game/pathfind.rs`，8 邻接 + 拐角检查，6 单测）· 结算面板：4 行成绩（含**星级 + 拿星条件**）/ **本局收获** / **下一关按钮** · 跑条与选关显示 3 星目标
- 修 bug：大厅「开始」点回上一关（改 `PickLevel(next_level)`）· HUD 关卡号/par 用 `g.level` · 2★ 血量判定 / 狂战士掉血加成 / 角色面板气血 改用 `hp_max_eff()` · e2e 写死坐标（6 按钮后点错）
- 体检 `docs/AUDIT.md`：warning 0、非测试代码 0 unwrap/panic、clippy 148→117

**仍在等用户回答**：数值（魂晶收入 / par 节奏 / 有没有卡手）—— 见 `TODO.md` 的「★ 待用户回答」。

**已知限制**：`Ui` 面板几何是 `ui/mod.rs` 常数的镜像，动 HUD 要同步 · 本机 llvmpipe fps 不可当产品指标（报过 18~121）· 一处洞内渲染 decided by user 12-10。

---

## 1. 项目基本信息

| 项 | 值 |
|---|---|
| 项目名 | 小雨世界 / xsj（Rust + macroquad 0.4 → wasm32，2D 俯视像素 ARPG） |
| 本地目录 | `/root/workspace/xsj` |
| 线上 | https://iqiv.cn/sj/ （服务器 `<deploy-host>:<port>`，远端目录 `/www/wwwroot/ascv.cn/sj`，密码走环境变量 `XSJ_DEPLOY_PASS`，用 sshpass） |
| 关键文件 | `src/main.rs`（装配/相机/探针）、`src/render2d.rs`（绘制）、`src/gfx/mod.rs`（三趟 GPU 渲染）、`src/art.rs`（全部程序化像素素材）、`src/world/`（地形/洞穴/群系）、`src/game/`（玩法/AI/战斗/存档）、`src/ui/mod.rs`（HUD/面板）、`web/index.html`（加载页/触控层/诊断面板） |
| 记录文件 | `STATUS.md`（逐条时间线，最权威）、`TODO.md`（待办）、`ROADMAP.md`（阶段）、`CONTRACT.md`、`docs/last-deploy.json`（线上留痕）、`docs/perf-guard.json`（性能基线） |
| 定时任务 | `schedule-aa15cf60-3a49-4398-9d1a-a438a30b7325`「推进小雨世界内容批」，每 40 分钟；**当前可能处于 paused**（用户随时可停/恢复） |

---

## 2. 用户的硬性要求（红线，不可违反）

1. **画面比例不许改**：用户喜欢历史比例（竖屏 `zoom=3.0` 曾被称为"以前的比例"）。我犯过两次错（`clamp(2.0,8.0)` 把画面放大八成；`zoom = k/scale` 反算改比例）。**现在 `snap_cam` 一律不改 `cam.zoom`**，清晰度靠"整数纹素对齐 + scene_scale 适配"解决。
2. **画质不许偷偷降**：要降只能按顺序——先降渲染分辨率 → 再关云影/水面高光 → 再关特效 → **最后**才动光照采样。降任何一级都要先给用户看对比。
3. **手机要稳 120fps**（用户 120Hz 屏，Adreno 840，早期实测 121fps 满帧）。
4. 工作方式：**活派团队/子代理，Lead 只做集成、部署、验收、记录**；不写大块实现代码；同一文件只能有一个负责人。

---

## 3. 已完成并上线（都有证据）

### 渲染 / 画质
- 三趟 GPU 渲染：`scene RT` → `光照图 RT`（48 光源加法混合）→ 合成（曝光/对比/饱和/暗角/夜色/雨雪雾）
- 天气系统：三层视差雨丝、两档软雪、双层 noise 雾、闪电；阴天环境光衰减
- 水面动效：每格正弦高光条 + 岸边细浪（曾试 GPU 材质失败，见"踩坑记录"）
- **HD 素材全覆盖**：地表 10 类（Grass6/Sand6/Water6/Mud4/GrassDark3/Path3/Dirt3 等，主图集 512×256 + 溢出图集 512×128）、玩家 8 帧 64×88、7 种怪 64~96、树 3 种×3 变体、房屋（墙/屋顶三色/窗/门）、宝箱、传送门、武器 6 种、挥击弧 3 种、弹体 4 种、装饰件（酒桶/水缸/货箱/晾衣绳/草垛/路灯）
- **整数纹素对齐**：`zoom×scene_scale` 量化到 {4,2,1,2/3,1/2}，1 纹素 = 整数个渲染像素；**抖动（texture shimmer）受控残差 0.022，逐像素一致**
- **变体"打散但等亮度"**：同类变体 mean_lum 差 <1.2%，但 8×8 结构相对差 >12%（消除"复印网格"且不出现"补丁感"）
- 画质档 + GPU 能力闸门 + 旗舰分级（Adreno 7xx/8xx、Apple GPU、Xclipse、Mali-G7x+ → `score=max(score,5)`，不因 DPR 封顶）+ `tier_reason` 诊断

### 玩法
- AI 感知修复（怪真的会追人：`chse` 0→4~6）、`Alert` 0.25s 察觉延迟（单测锁死 0.24s/0.256s 边界）
- **修掉 flee↔chase 每帧抖动**（12s 内重复进逃 917 次 → 加 `flee_cd` 3s + `d <= flee_break_d` → 1~4 次）
- BOSS 三阶段（<50% 狂暴 / <20% 狂乱：移速×1.2、攻速−25%、每 8s 全屏冲击波带 0.8s 预警圈）
- 洞穴：5 处实证（矿脉 19 / 宝箱 60% / 巢穴 6），修两个真 bug（坡上门洞不可走、腔体顶盖堵竖井）
- 洞穴内容接线 `src/game/caves.rs`：进洞刷宝箱 + 巢穴怪，落点校验失败不标记已刷
- 群系微结构 425 处（倒木堆/蘑菇圈/泥坑/芦苇/碎石堆/风蚀蘑菇石）
- 装备词条：8 种词条池、普通1/稀有2/传说3 条、真接 7 处属性计算、`gear_affix_text()` 显示在属性面板

### 工程
- 预加载门闩：素材生成 56ms 全在加载页（`xsj_stage`/`xsj_ready` 桥），进游戏不再有首帧生成
- 部署闸门：`deploy.sh` 内置 `verify-page.sh`（**99 项**：DOM/JS 绑定/miniquad 插件桥两侧实现）+ wasm md5 校验 + 快照留痕；区分 `NETWORK_FLAKY` / `CONTENT_MISMATCH`
- `perf-guard.sh`：5 例矩阵（含 `phone_portrait_q2 414×896` 竖屏用例），墙钟 ms 判据，基线 JSON 记 build+wasm+spread
- `healthcheck.sh`（帧率探针 `XSJ_FPS_WARN` 默认 25、线上 BUILD vs last-deploy 戳比对）、`acceptance.sh`（暖缓存连刷）、`stress.sh`（长跑 RSS/实体判定）、`device-fps.sh`（真机截图 OCR）
- 诊断面板：点击即隐藏 + localStorage 记忆；显示 `GPU/gl2/maxTex/tier/tier_reason/quality/fps`
- `?diag=1` 面板 + `window.__xsjFps` + `xsj_push_fps` / `xsj_push_quality` 桥

### 性能已拿到
- `begin_frame` 全屏 alpha 矩形改 `glClear`（含 8bit 量化）+ 合成 blending 改 `(One,Zero)` → **1242×2688 Ultra 154.94→125.07ms（−19.3%）**，Ultra 逐像素 `max=0`
- 移动惩罚：414×896 静止 12.72ms / 移动 13.73ms（差 1ms）
- 无实体/内存泄漏：stress 400/1500 帧 PASS，RSS 平稳

---

## 4. 当前未解决 / 进行中

### ★ P0：真机只有 ~30fps（用户实测，120Hz 屏）
**诊断（高度确信）**：`scene_scale` 被两套机制抢：
1. `Gfx::adapt_resolution(fps,dt)` 想按 fps 调 `dyn_scale`（0.55~1.0），阈值仍是 60Hz 的 `<48 降 / >57 升` → 120Hz 屏上等于没救
2. `main::snap_cam` + `Gfx::set_scene_scale` 每帧用 `k = quantize(zoom*scene_scale)` 反算 `scene_scale = k/zoom`，而 `k` 只允许 {4,2,1,2/3,1/2} → **每帧把 scale 吸回离散高档，抹掉降档**

**已派子代理（正在做）的方案**：
- 统一成"离散档位 index"（删掉独立 `dyn_scale` 乘子），`k ∈ {4,2,1,2/3,1/2,1/3}`，`adapt_resolution` 只负责升降 index + 滞回（<目标×0.90 持续 1.2s 降档；>×0.97 持续 3s 升档）
- 目标 fps 按刷新率：Hz≥100→**110**、90→85、其它/探测失败→58（`window.__xsjHz` + `xsj_push_hz` 桥）
- **绝对像素预算兜底**：scene RT ≤ `XSJ_RT_BUDGET`（默认 1.6M px），超了自动再降一档
- 降到最低仍不达标 → 按序关效果（`XSJ_FX_LEVEL` 1=云影+水面高光 / 2=特效 / 3=光照采样改最近邻）
- 验收注入：`XSJ_FAKE_HZ=120` + 1242×2688（软件渲染天然 ~10fps，必须看到档位一路降到底）与 480×270（保持最高档、不跳档）

### 其它待办（`TODO.md` 有全量）
- **chunk 网格两趟绘制**：会在 chunk 边界画出横向深/蓝细线 → 已**默认关闭**（`XSJ_MESHCACHE=1` 才开），需修好再默认开（能省填充）
- **群系河流**：实现会在整片地表切出大量平行横条 → 已用 `river_enabled()` **默认关闭**（`XSJ_RIVER=1` 才开），需修频率/宽度后视觉验收
- pixel-ui 剩余 HD 装饰件（`climb`/`sack`/`crate_small`）、combat-ai 矿脉采集：已派但无报告
- 合成趟仍最大单项（~45ms/36% @1242×2688），后续可考虑降分辨率/光照采样（需用户点头）

---

## 5. 验收纪律（务必继承）

1. **部署前四道闸**：`cargo build --release --target wasm32-unknown-unknown` 0 error；`cargo build --release` warning **必须 8 条**（历史基线，多于它要定位到文件行）；`bash scripts/verify-page.sh` 99 项 PASS；**自己跑 autoshot 确认 `gfx_en=true`**（shader 写坏是静默失效：游戏照跑但画面变平）。
2. **画面必须自己看**：本次抓到两次"能编译但视觉坏"（网格边界横线、河流横条），都是靠截图 + `rowdiff` 指标发现的。横线指标：相邻行平均差，干净 ~23/9，坏了 ~77/12。
3. **性能数字必须同机可复现**：同二进制、交错 A/B、best-of-N；**绝不跨轮比绝对值**（容器噪声大，同码 portrait 三次可 1.66/3.16/6.83s）；跨进程截图不能直接比（fastrand 状态不同 → 怪物位置/光照图不同），要比就用"锁相机 + 关实体/HUD/光源 + 固定步长"的确定性帧。
4. **线上一致性**：拉远端 wasm **落盘后比 md5**（下载常被截断，字节数会骗人），空文件报 `NETWORK_FLAKY` 不当"线上坏了"。
5. **同一文件只能有一个负责人**；派活前先看文件 mtime 判断有没有人在改。

---

## 6. 踩坑记录（别再犯）

| 坑 | 现象 | 结论 |
|---|---|---|
| GPU 材质水面波纹 | 每格一块死色（紫色条纹） | macroquad sprite 批处理延迟提交，逐格 uniform 不生效、`v_uv/v_world` 非逐像素世界坐标 → 改用基本图元画水面动效 |
| 整数纹素 clamp(2,8) | 画面被放大近八成 | 只允许整数档，且**不许改 zoom** |
| `zoom = k/scale` 反算 | 比例被改 | 同上，`zoom` 一律不动，改 `scene_scale` |
| 变体差异过大 | 地面"补丁感"（整屏 std 55→62 变差） | 变体只错相位/方向，**平均亮度差 <3%**，加大块元素要用"暗核+等面积亮核" |
| 变体"复印感" | 每格纹路相同 | 需要变体 + 相位错开（结构差 >12%），两者同时满足才自然 |
| WebGL 上下文泄漏 | 真机点海报弹 `Unable to get OES_vertex_array_object` → JS 卡死 | 我的设备探测每次 new canvas 且不释放，诊断面板每秒又新建 → 撞浏览器上限；改成 `__xsjProbeGL()` 一次性 + `WEBGL_lose_context` 释放 + 缓存 |
| deploy.sh `c=$(curl -w ... || echo 000)` | 出现 `000000` 被误判内容错误 | curl 失败时 `-w` 已打印 000，再拼 000 → 三处已改 |
| `LOCAL_WASM_MD5` 未定义 | `set -u` 下 unbound 失败 | 已补定义；脚本改动必须 `bash -n` + 真跑一次 |

---

## 7. 常用命令速查

```bash
cd /root/workspace/xsj && export PATH=$HOME/.cargo/bin:$PATH

# 编译
cargo build --release                              # native（截图/探针用）
cargo build --release --target wasm32-unknown-unknown
cargo test --release                               # 21 passed

# 截图 + 探针（关键参数）
XSJ_AUTOSHOT=100 XSJ_SHOT=/root/preview/x.png XSJ_SIZE=896x414 XSJ_QUALITY=2 \
  xvfb-run -a target/release/xsj              # 静止
XSJ_SIM=w XSJ_FIGHT=1 ...                      # 自动行走 + 自动战斗
# 手机尺寸对照：XSJ_SIZE=414x896（竖屏）/ 1242x2688（DPR3 画布）

# 部署（含 99 项自检 + md5 校验 + 留痕）
bash scripts/deploy.sh            # 会自己 build
bash scripts/deploy.sh --skip-build
curl -s --max-time 150 -o /tmp/a.wasm https://iqiv.cn/sj/xsj.wasm && md5sum /tmp/a.wasm

# 回归
bash scripts/verify-page.sh                       # 99 项
XSJ_STRESS_FRAMES=400,1500 bash scripts/stress.sh # 必须 PASS（首次 WARN 要复跑）
bash scripts/acceptance.sh --runs 3               # 暖缓存连刷
bash scripts/perf-guard.sh                        # ⚠ 跑之前确认机器空闲
bash scripts/healthcheck.sh
```

### 环境开关（调试/验收）
`XSJ_AUTOSHOT`(帧号) `XSJ_SHOT`(png) `XSJ_SIZE` `XSJ_QUALITY=0/1/2` `XSJ_SCENE_SCALE` `XSJ_RT_BUDGET` `XSJ_FX_LEVEL`
`XSJ_NO_HD` `XSJ_USE_EXTRA`/`XSJ_NO_EXTRA`(全变体两趟，默认开) `XSJ_MESHCACHE`(网格路径，默认关) `XSJ_RIVER`(河流，默认关)
`XSJ_NO_SNAP` `XSJ_CAM_OFF`(亚像素相位扫描) `XSJ_NO_FX`(关云影/水面/粒子) `XSJ_NO_LIGHT` `XSJ_NO_COMPOSITE`
`XSJ_WEATHER=rain|snow|fog|storm` `XSJ_WATER` `XSJ_NIGHT` `XSJ_BOSS` `XSJ_BOSS_HP` `XSJ_VILLAGE` `XSJ_MAP` `XSJ_PANEL`
`XSJ_GEAR` `XSJ_GEAR_PROBE` `XSJ_COMBAT_PROBE` `XSJ_CAVE_TP` `XSJ_PROBE` `XSJ_ASSET_TIMING` `XSJ_TIER` `XSJ_FAKE_HZ` `XSJ_FPS_WARN`

---

## 8. 团队现状

| 成员 | 边界 | 状态 |
|---|---|---|
| pixel-ui | `src/art.rs` | inactive（最后任务：剩余 HD 装饰件，无报告） |
| combat-ai | `src/game/**` | inactive（最后任务：矿脉采集，无报告） |
| world-sim | `src/world/**` | inactive（河流代码已落盘但有横条问题，默认关） |
| ops-deploy | `scripts/**`、`docs/` | inactive（perf-guard 基线最后一次刷在 build 1205-090820；当前线上已是 1206-210334，**基线需再刷一次**） |
| perf | `gfx` 性能 | inactive（帧率专项已交付 −19.3%） |
| subagent（不在团队面板） | — | **1ff4b27d：正在修"真机 30fps / 两套机制打架"** ← 迁移后请重新派 |

> 经验：teammate 交付完即 inactive（面板不显示在跑）；有硬指标的专项更适合给 subagent（交付更完整）。**一个文件一个负责人**。

---

## 9. 迁移到新会话怎么做

1. 新会话先读：`HANDOFF.md`（本文）→ `STATUS.md` 末 20 行 → `TODO.md`
2. 查线上是否仍是 `md5 60e1f3a53841`（若已变说明还有人在动）：
   `curl -s --max-time 150 -o /tmp/a.wasm https://iqiv.cn/sj/xsj.wasm && md5sum /tmp/a.wasm`
3. 迁移定时任务到新会话（**系统要求给出未来 DTSTART**）：
   ```
   schedule_view id=schedule-39ef6149-1717-41ae-a88f-15dd4f208bcf   # 取 updatedAt
   schedule_edit id=... action=update expectedUpdatedAt=<上一步的> target=this_session \
     rrule="DTSTART;TZID=Asia/Shanghai:20261205T140500\nRRULE:FREQ=MINUTELY;INTERVAL=10"
   ```
   （prompt 可沿用现有一份；里面已写明"活派团队、Lead 只集成部署验收、铁律"）
4. 立刻补的优先级：
   1. **P0 真机 30fps**：重新派 subagent 做第 4 节那套"离散档位 + 目标 fps 按刷新率 + 绝对像素预算 + 按序降效果"，验收用 `XSJ_FAKE_HZ=120` 注入
   2. 收口 DEV 遗留：网格边界横线、河流横条（两者默认关，修好再默认开）
   3. 让 ops-deploy 用当前构建（1206-210334）重刷 perf-guard 基线
   4. 请用户真机复测并把 `?diag=1` 的 `hz= / fps= / tier= / tier_reason=` 发回来
5. 给用户的话术要点：**比例不动、画质不偷降、降级先给对比图**；拿不到真机数字就不瞎调性能。

---

## 10. 与用户沟通的既有约定

- 中文汇报，先给结论与数字，再给解释；不吹"应该能行"，没数据就说"没测到/未取到 + 原因"
- 每轮汇报格式：**谁在改什么文件 / 探针数字 / 我验没验 / 部署了没**
- 用户偏好：看得见的改动优先（画面/玩法），且**极其在意比例与画质不被偷改**
- 手机验证方式：`https://iqiv.cn/sj/?diag=1`（面板可点击隐藏；魔改提示：清缓存后生效）

## ★ 手机测试铁律（2026-12-06 用户明确要求）

**以后跑任何"真机测试"（MCP 手机工具）一律用后台屏（不打扰模式），不许占用前台屏。**

- 读屏/截图：`screen({background:true})`（或用返回的 `b*` 屏号）
- 开应用：`open({app:"…", background:true})`
- 前台屏只在用户自己在用时不碰；后台屏操作完记得让用户回到原来的应用

**已知限制（实测 2026-12-06）**：
1. 后台屏**只能开 app，不能开链接**（`open({url})` 在 background 下直接报错"不支持链接"）。
2. Chrome 后台页的控件树**扫描不完整**（只读到 1 项"最近关闭的标签页"），拿不到地址栏 → 无法从后台屏输网址导航。
3. 因此"真机 FPS 长测（?diag=1 读 window.__xsjFps）"目前只能：**请用户自己在浏览器里打开**，或用户在后台屏把游戏留在标签页里，我再从后台屏读数值。**不许为了取数去抢前台。**

## 2026-12-06 全天收束（接手会话 session-4f9b68a9 之后的完整一天）

线上 `build 1206-151836`（wasm 2959306B / md5 随每次部署变，以 `docs/last-deploy.json` 为准），`cargo test --release` **112 passed**，真实 warning **4**（历史基线 8 → 现 4，因为删了 `mix/shade/alpha` 三个死代码）。

### 今天新增/修复（按层）
| 层 | 内容 |
|---|---|
| 性能 | 真机 33.4 → 68~119fps；RT 池预分配、HUD 合批（260→74 submits）、chunk mesh 第二材质修好（地表 0.419→0.115ms） |
| 开场 | 傲绝 logo（黑底白字）→ 反盗版页 → 加载（预加载字节经 Blob 复用，含心跳看门狗 + 回落）→ 登录/注册 → 选角 → 进游戏 |
| 账号 | PHP+SQLite；bcrypt、32hex token 30d、prepared statements、IP+账号维度限速、**登录等时处理**（不泄用户名）、`chars.php` 只读分支 |
| 一局 | 3 关（100/120/140 杀，击杀驱动 + 150s 兜底）→ 关底 BOSS（**血量按当前 DPS 反推，TTK 25s**）→ 结算（含历史最佳 + 新纪录高亮 + 用时定格） |
| 手感 | 命中顿帧（**每秒累计 ≤80ms** 硬上限，`XSJ_NO_HITSTOP` 可禁）、受击白闪（只提亮度）、屏抖三档 0.35/0.7/1.0、怪成片（波次 4~8、视口推导刷怪环）、连杀（3s 断连、每 10 连 +5%、上限 +50%） |
| 世界 | **空气墙 114→0**（真凶是"地表为 Air 的列被判不可通行"，渲染却画成草地）；夜间地板 0.18→0.27；地表立绘补齐（石柱/砖柱/水晶/墓碑/树冠/土堆，同一图集、`calls` 不涨） |
| 数据 | 存档 19 段：基础 13 + 装备 3 + 背包 1 + 个人最佳 1 + 村庄 1；**切槽不串号**（`apply_save` 无条件覆盖 + 清背包）；满载 blob 21530B < 软上限 24576B |
| 长期 | 村庄 4 设施 × 3 级（铁匠铺/猎人小屋/祭坛/仓库），合计 58800 金 + 246 魂晶 ≈ 13 局；HUD 有「村庄」按钮 + V 键 |
| 门禁 | `UiCmd` 穷尽 match（`define_ui_cmds!` 单一列表 → enum+COUNT+ALL）、空气墙回归（含"旧逻辑搬回必红"自证）、存档往返/老档兼容、切槽串号、TTK 区间、村庄花费区间 |

### 今天推翻过的错误判断（都靠实测）
1. `cp -rf` **会**带上点文件（不用显式 cp）
2. `save.php` 的 `saved!=='0'` 门会拦全量存档 → 改单槽
3. 看门狗用 `canvas.width>0` **恒真**（静态 canvas DOM 默认 300×150）→ 改成 stage 心跳
4. 空气墙不是"装饰块"而是 **`h` 层为 `Air`**
5. `XSJ_CAM_OFF=80768` 那个机位**不是石阵**（是森林+水晶簇）；要用 `XSJ_CAM_PIN` 钉目标格
6. stress 的 RSS 指标把"启动预热后回落"误判成泄漏 → 改成"前 1/3 峰值 vs 末值 + 尾段平台判据"

### 待办（按用户判断排序）
- **需要用户手感数据才能继续**：一局实际时长、BOSS 实际 TTK、哪里最没意思（全部数值都建在"9~10 分钟"这个估算上）
- 洞穴入口地标、词条池扩成"改变打法"、第二层矿脉
- 首次压缩装（加载页 wasm 已复用字节，但首屏仍下载一次）
- `Rubble/Moss/MushroomCap/Stem/Path/PlankFloor` 的 h+1 仍"有块无立绘"（碰撞已放开）

### ★ 检查项：跨槽/跨会话持久状态（今天被咬两次）
同一个模式今天咬了两次：
1. 2026-12-05 `state_from_slot` —— 没载入存档的"新鲜状态"被写盘 → 切槽覆盖别人的档（致命）
2. 2026-12-06 村庄设施等级 —— `new_game_in_slot` 没重置 `self.village` → 新角色继承旧槽的满级祭坛/仓库（P0）

**规矩**：凡是"跨槽/跨会话持久"的字段（存档里的每一段），必须同时具备
- 一处**显式重置**（新档/空档路径），位置在 `save_to_slot` **之前**
- 一条**"新档从零"的测试**（`Game::new` 天然全 0 的测试**不算** —— 它绕过了所有串档路径）
- 一条**"切槽往返"的测试**（A 槽有值 → 切 B → 回 A，两边都不串）
