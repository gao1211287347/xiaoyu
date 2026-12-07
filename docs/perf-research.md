# 帧率优化研究（小雨世界 · macroquad + WebGL2 + wasm）

> 只读研究文档，未改任何源码、未 build、未跑 xvfb、未 commit。
> 本文所有收益数字都是**估算**：本机 llvmpipe 是软件渲染、噪声 ±2 倍，任何收益判断都必须真机复核。

## 1. 事实核对：我们没用 WorldForge

`Cargo.toml` 只有 `macroquad = "0.4"`（实际锁定 0.4.16 / miniquad 0.4.11）、`noise`、`fastrand`；全仓 grep `worldforge|WorldForge|lvyunqi|three.js` 在 `*.rs/*.toml/*.html/*.js` 里 **0 命中**。所以不能套用它的实现，只能借鉴它的**思路**。

## 2. 那个仓库到底是什么（已实际抓取）

| 来源 | 结论 | 能用在哪儿 |
|---|---|---|
| https://github.com/lvyunqi/WorldForge | **Rust 内核 + TypeScript SDK**，2D 用 Canvas、3D 接 three.js；AGPLv3。技术栈与我们不同（我们全 Rust、自绘 WebGL2、无 three.js） | 只能借鉴调度与画质策略 |
| https://github.com/lvyunqi/WorldForge/blob/main/packages/engine-web/src/frame-loop.ts | rAF 回调里**每帧只 render 一次**，串行 `schedule()` 不自嵌套；`document.hidden()` 时**不发 rAF** | 我们掉后台/切 tab 时可整帧跳过（现在是靠浏览器停 rAF，行为一致，不必改） |
| .../src/fixed-step.ts | 固定步累加器 + `maxStepsPerFrame` **丢弃超额步** | 真机 33fps 时物理一步跨 30ms，`fix_dt` 若按 dt 积分会雪崩；可加 max 步丢弃 |
| .../src/quality.ts | `AdaptiveResolution`：1s 窗口、滞回 `>1.24×goal` 降档、`<1.06×goal` 连续 4 次才升、改档后 1200ms dwell | 我们已经等价实现（`target×0.90/0.97` + `hold_t`），**不用改**；它比我们乐观（1.24 vs 1.10） |
| .../src/terrain-lod.ts | 地形分块 LOD | 只在大地图有意义，我们 tile 已按 chunk 处理，收益未知 |

## 3. 关键推导（本次最重要的发现）

**`high_dpi: true` 让后备缓冲是逻辑尺寸的 3.75² ≈ 14 倍，而三趟渲染里只有"合成趟 + HUD"落在后备缓冲上。**

- `src/main.rs:window_conf` → `high_dpi: true`；`web/mq_js_bundle.js` 里 `dpi_scale()` = `high_dpi ? devicePixelRatio : 1` = 3.75。
- 因此 `canvas.width = clientWidth × 3.75 = 1440`，而 macroquad `screen_width()` = `context.screen_width / dpi_scale()` = **384**，`screen_height()` ≈ **747**。
- `Gfx::resize_if_needed`（`src/gfx/mod.rs:1181`）用的正是 `screen_width()`，所以：
  - scene RT = 384×747×scale²，scale=0.8 时 ≈ **0.184M px**
  - 合成趟 `composite()` 走 `set_default_camera()` → 视口是**后备缓冲** = **4.03M px**
  - 比值 **≈ 22 倍**。这正好解释"把 scene RT 从 645K 砍到 161K，帧时间没改善甚至更慢"——**scene RT 根本不是大头，合成趟才是，而合成趟与 scene RT 尺寸无关**。
- ⚠️ 连带一个口径错误（一条探针就能证伪，需真机确认）：`Gfx::rt_px()` 用逻辑像素算，`budget`(3.0M) 也是逻辑口径 → 真机 `rt_px` 应显示 **≈180K，不会出现 `docs/real-device-check.md` 判据表里的 `rt_px≈2580`**；同时 3.0M 预算**永远不会触发**，"像素预算兜底"实际不生效。这不是崩溃点，但探针判据表和 3.0M 的自述当前对不上，先修正读数口径再看数据。

已确认不需要再优化的地方（省得白干）：
- 合成 shader 的天气段已有 early-out（`u_fx.w>0.5 && u_weather.z>0.001`，`src/gfx/mod.rs:306,315`），晴天不白算噪声。
- 48 个光源同纹理同材质 → macroquad 会合批成极少 draw call；`light_pass` 已有屏外剔除（`src/gfx/mod.rs:1266`）。光照趟省的是 fill 不是调用。
- `sample_count: 1`，没开 MSAA，已经是对的。
- RT 池化已根治"每帧 glTexImage2D"。

## 4. 外部资料（只列我实际抓到正文的）

| URL | 能用在哪儿 |
|---|---|
| https://webglfundamentals.org/webgl/lessons/webgl-resizing-the-canvas.html | canvas **后备尺寸 vs CSS 显示尺寸**是两回事，后备尺寸是 fill 成本的唯一乘数 → 支撑第 5 节 C1 |
| https://webglfundamentals.org/webgl/lessons/webgl-anti-patterns.html | `preserveDrawingBuffer` 保持默认 false；别 `readPixels`/逐帧回读（会强制同步，等同我们已修掉的病根） |
| https://developer.mozilla.org/en-US/docs/Web/API/WebGLRenderingContext/drawingBufferWidth | `drawingBufferWidth` = 后备尺寸 = `canvas.width`，与 `screen_width()` 相差 dpr 倍 |
| https://developer.mozilla.org/en-US/docs/Web/API/WebGL2RenderingContext/invalidateFramebuffer | RT 用完 `invalidateFramebuffer` 可省 TBDR 的 tile 回写带宽。**但 miniquad 0.4.11 的 JS 胶水里没实现这个 import**（`js/gl.js`、`mq_js_bundle.js` grep `glInvalidateFramebuffer` = 0 命中），只有 decl 没有实现 → **本版本用不了**，要用得自己补胶水 |
| https://github.com/not-fl3/miniquad/pull/703 | 上游把 Stream buffer 更新改成"换 storage 而非原地写"，正是我们每帧传顶点/实例的路径；0.4.11 未包含（是否已合未核） |
| https://github.com/not-fl3/miniquad/pull/692 | shader 异步编译——解决卡顿/首帧，不解决稳态帧率 |
| https://developer.arm.com/documentation/101897/latest/ | 只拿到 JS 壳，正文**未查到** |
| https://www.khronos.org/opengl/wiki/Performance | 403（Cloudflare），**未查到** |
| GitHub issues 搜 "macroquad performance mobile" / "slow on Android" | GitHub Search API 分别 **0 条 / 仅 4 条不相关**（autorelease、shader 编译、buffer storage）→ 相关已知坑**未查到**，说明这条栈没有"著名移动端坑"，我们的成本是真成本 |

## 5. 可执行清单

### A 级：零画质损失

| # | 改哪里（文件+函数） | 行数 | 预期收益（估算） | 怎么验证 | 影响画面 |
|---|---|---|---|---|---|
| A1 | `src/render2d.rs:21` `MESH_CACHE_OFF` 默认值：`env::var("XSJ_MESHCACHE").is_err()` → 反过来（默认开网格缓存） | 1 | 地表 18% 那部分里 draw call 从"每格一次"降到"每 chunk 一次"（z 序相同，**fill 不变**，省的是 CPU 提交 + wasm↔JS 边界）。上限不超过 ground 的 CPU 占比 | `?diag=1&gpu=1` 看 `calls=` 与 fps；`XSJ_MESHCACHE=1` 对照。**注意**：这条路依赖 `chunk_meshes` 的 key/tick，若 tick 每帧变就等于每帧重建网格（CPU 反而更贵）——先单测 tick 变化频率 | 0 |
| A2 | `src/ui/mod.rs` 的 `draw_player_panel` 等：39 处 `format!` 每帧重建字符串 → 改成"值变了才 format!"，缓存进 `String`/`Itoa` 缓冲 | 30~60 | HUD 占 15%，其中每帧分配 + `measure_text` + `draw_text` 字形批是 CPU 侧主成本；估算省 HUD 的一半上下（不改变 fill） | 同 A1，看 `calls=`、fps、GC 抖动 | 0 |
| A3 | 同上：`draw_rectangle`/`draw_circle` 相邻同色矩形合并（同色块拼 1 个 quad） | 20~30 | HUD fill 大幅下降（HUD 是**全屏后备缓冲上的实心矩形**，每个都是 4.03M 面积的候选），估算省 HUD fill 的 40%+ | `XSJ_COMPOSITE_BLIT=1` 关掉合成后单看 HUD 段 | 0 |
| A4 | 屏外剔除补齐：`src/render2d.rs` 装饰/粒子/水面每帧 `Vec::new` 15 处 → 复用 scratch `Vec`（`clear()` 不 `new`） | 15~25 | 去掉每帧堆分配；对帧率是小数，但能削掉毛刺 | `get_time()` 分段（探针 `hud=`） | 0 |
| A5 | `src/gfx/mod.rs:composite`：每帧 `std::env::var("XSJ_WEATHER_FORCE")` → 提到构造期缓存进 `bool` | 3~5 | wasm 上 `env::var` 是 host 调用，每帧一次纯浪费；小但白拿 | 代码走查即可 | 0 |

### B 级：需要真机数据才能判断（**探针先上线，别盲改**）

| # | 方案 | 判断依据 | 影响画面 |
|---|---|---|---|
| B1 | 合成趟降精度/分段：把曝光-饱和-暗角-夜色合并成一次 LUT 查表，或每帧只跑一次全屏 pass 而非三次 | 真机 `gpu comp=` 若 >8ms 才值得做 | 轻微（LUT 量化） |
| B2 | 光照图稀疏化 / 每 N 帧更新一次 light RT | `gpu light=` >2ms 才做 | 有（光晕更新变钝） |
| B3 | 云影/水面高光改成隔帧更新、双缓冲 | `gpu scene=` 中 ground+decoration 占比高才做 | 有（动画 30/60Hz） |
| B4 | `high_dpi:false` 但**保留** `image-rendering:pixelated`，即 C1 的"温和版"（dpr 3.75→1.0） | 我们需要先看 C1 的对比图 | 几乎无（见下） |

### C 级：保底降画质（**顺序不可换**，每级先出对比图再上）

铁律：**先降渲染分辨率 → 再关云影/水面高光 → 再关特效 → 最后才动光照采样**。我们现有 `fx_level` 0~3 的顺序是对的，缺的是第 0 步"降分辨率"落在**画布**而不是 RT 上。

| 级 | 做什么 | 落点 | 预期收益（估算） | 影响画面 |
|---|---|---|---|---|
| **C1** | **画布后备分辨率分档**：`window_conf` 用 `high_dpi:false` 拿到 384×747 = 0.287M（14 倍 fill 下降）；或做 0.75/1.0 两档动态 | `src/main.rs:window_conf`（1 行）+ 可选分档 10 行 | **单项最大**：合成 + HUD 两段的像素数同比例下降；合成按 36% 估、HUD 15% 估，理论可让这两段接近免费的 13/14。**必须真机验证** | **几乎无**：scene 本来就按 384 渲染再放大，现在只是把"宏四边形放大"从 shader 阶段换成合成器阶段；`#glcanvas` 已有 `image-rendering:pixelated`。唯一可见差异是 HUD 文字锐度 |
| C2 | 关云影 + 水面高光条（`draw_water_fx` / `art.draw_clouds`，已有 `fx_level≥1` 门） | `src/main.rs` 调用点已就绪 | 小（14% 里的一部分） | 有（少氛围） |
| C3 | 关其余装饰特效（粒子/飘字/雨雪雾→保留闪电） | `composite` 的 `weather_on` + `fx_level≥2` | 中（天气三段噪声是 shader 最贵一段） | 明显 |
| **C4** | **最后**才动光照采样（`light_scale` 往下、最近邻、每 2 帧一更） | `gfx::light_scale_for` | 11% 的一部分 | 明显（光照变糊/发跳） |

## 6. 建议执行顺序（先做哪 3 条，为什么）

1. **先修探针口径 + 上线真机分段**（`rt_px` 逻辑像素 vs 后备像素；`gpu scene=/light=/comp=/hud=`）。
   没有真机分段，A/B/C 全是猜；我们目前只有 "33.4fps / 4.03M / Adreno 840" 三个数。
2. **C1 画布后备分辨率分档**（`high_dpi:false` 或 0.75 档）。
   理由：合成趟是固定 4.03M 全屏成本且与 scene RT 无关，这是唯一能同时按比例砍掉"合成 36% + HUD 15%"的开关，且对像素画观感几乎无损。**先出对比图**（同场景 `?scale` 截图并排）再合入。
3. **A1 + A2 + A3 三连（零画质）**：开 chunk meshcache、HUD 只在值变时 format、HUD 同色矩形合并。
   理由：完全不动画面，先把 CPU 提交与 HUD fill 拿掉，再回头判断 B 级和 C4 还剩多少空间。
