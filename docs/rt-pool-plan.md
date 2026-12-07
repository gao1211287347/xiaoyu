# RT 池化方案（B 方案）· gfx-rtpool / 小雨世界

目标：**从进游戏到退出，`render_target()`（= glTexImage2D + 清零 + 驱动同步）调用次数是个位数**。
真机 33fps 的根因是旧机制每隔一两帧重建两张 RT；档位状态机（`K_STEPS`/`lvl`，P0 已落盘）解决"谁降档"，
本方案解决"降档还要付重建代价"。分辨率状态机**一行不改**。

## 1. 池的档位表（`scene_scale = K_STEPS[lvl]/zoom`，RGBA8）

1440×2801 = 4.03M px（用户真机画布，`fit_zoom` → zoom=2.5，`top_lvl=1`，Ultra `cap_lvl=1`）：

| lvl | k | scene scale | scene RT | light scale（联动后） | light RT |
|---|---|---|---|---|---|
| 1 | 2.000 | 0.800 | 960×2240 = 2.58M px / 10.33MB | 0.750 | 1080×2100 = 2.27M / 9.08MB |
| 2 | 1.000 | 0.400 | 480×1120 = 645K / 2.58MB | 0.375 | 540×1050 = 567K / 2.27MB |
| 3 | 0.667 | 0.267 | 320×747 = 287K / 1.15MB | 0.250 | 360×700 = 252K / 1.01MB |
| 4 | 0.500 | 0.200 | 240×560 = 161K / 0.65MB | 0.188 | 270×525 = 142K / 0.57MB |
| 5 | 0.333 | 0.133 | 160×373 = 72K / 0.29MB | 0.125 | 180×350 = 63K / 0.25MB |

**最坏情况（5 档全建档，Ultra，1440×2801）：scene 15.0MB + light 13.2MB ≈ 28.2MB**
（1242×2688 同口径 26.2MB；480×270 只有 1.5MB）。lvl0 在 zoom≤3 下不可达 → 永不建档。

## 2. 惰性策略

- `Gfx::new()` **不建任何 RT**（`total=` 从 0 起算）；`init_zoom()` 只给**起始档**建档（2 张）。
- 切到没建过的档才建（`use_slot` → `ensure_slot`，命中就纯换 `RenderTarget` 句柄 = Arc/纹理句柄拷贝）。
- 屏幕尺寸/zoom/画质变了 → 该档尺寸校验不过才重建（`RtSlot` 存 `sc_w/sc_h/lt_w/lt_h/light_scale`）。
- `XSJ_RT_POOL=0` → 回退旧路径（每次切档重建，只留一张），A/B 与线上救急用。

## 3. light 联动公式 + 预算

`light_scale_eff = quality.light_scale() × (K_STEPS[lvl] / K_STEPS[cap_lvl])`，再
① 向下取整到 **1/32 网格**（纹素边界友好），② 夹到 `light_px ≤ budget`（`sqrt(budget/(w·h))`）。
`cap_lvl = min(top_lvl + quality.lvl_offset(), LVL_MIN)`。光照是低频信号，降采样几乎不掉观感；真机上它从
**2.27M px（比 scene 还大、48 光源全打在上面）** 降到 lvl2 的 567K。

## 4. 画质档 → 档位（重新接回分辨率）

`lvl_offset`：**Ultra 0 / Hd 1 / Standard 2**（相对 `top_lvl`）。
不用"`K_STEPS[l]/zoom ≤ scene_scale()`"取档的原因（实测算过）：`K_STEPS` 相邻档差 1.5~2 倍像素，
1242×2688 上 Ultra 会被压到 0.444（老版本实际跑 0.889）→ 等于画质偷降，踩用户红线。
偏移法保证：Ultra = 现分辨率不降、三档依次差一档、自动降档仍可继续往下。
`set_quality` 运行时改档 → 清空池（light 尺寸随画质变）+ 立即 `apply_zoom` 重定档并切池。

## 5. 预算默认值

`RT_BUDGET_DEFAULT = 3_000_000`（`XSJ_RT_BUDGET` 覆盖）。这是"**不比现状更糊**"的下限保护，不是画质目标：
lvl1 scene 2.58M 正是老版本实际分辨率；1.6M 会把人一上来钉在 lvl2（糊 4 倍）。改一个常量即生效。

## 6. 探针

`[scale]`（列名 = ops-deploy `dyn-audit.sh` 的契约，只追加不改名）：
`fr= idx= lvl= k= scale= scene= zoom= rt_px= fx= hz= target= fps= alloc= total= light_px= pool=`；
`[dyn]` 同行 + `low_t= hold_t=`（诊断"掉帧不降档"）；`[gpu]` 见 §7。

`total=` 预期曲线（1440×2801 Ultra，档位 1→5 一路降）：起手 2（lvl1 建档）→ 每首次进新档 +2
→ 到底 = 10；**反复升降档不再增长**（命中池）。`XSJ_RT_POOL=0` 时每次切档 +2（对照值）。

## 6.5 真机取证通道（wasm 上 `[scale]` 根本不存在）

`[scale]` 整块在 `#[cfg(not(target_arch = "wasm32"))]`、`[gpu]` 靠环境变量 → **手机上读不到**。修法：
1. **`io.env.xsj_diag_flags()`**（永不 throw）：`1=?diag=1 / 2=?gpu=1 / 4=?scale=1`；Rust 启动读一次 +
   每秒重读（面板可运行时开关）。
2. **面板 `?diag=1` 固定两行**（列名可 grep，`?diag=1&gpu=1` 才有 gpu 行）：
   ```
   dyn idx=1 lvl=1 k=2000 scale=800 rt_px=2580 fx=0 hz=120 target=110 alloc=0 total=3 light_px=2270 pool=3
   gpu scene=6.2 light=1.4 comp=12.9 hud=0.8 rest=- calls=- gpu_timer=ok
   ```
   （`dyn` 由 Rust 每秒 `xsj_push_dyn()` 一次塞 12 个 i32 推送；`gpu` 取自 `window.__xsjGpuMs`；
   `rest=/calls=` 是 Rust 侧量、面板取不到 → `-`，完整值看 console 的 `[gpu]` 行。）
3. **`[dyn]` 是真机另一条硬通道**：`probe_dyn()` 在**改档那一帧无条件打印**，带 `rt_px/alloc/total/
   light_px/pool/low_t/hold_t/why`；`?scale=1` 时再加每秒心跳（wasm 下 `println!` → console.log）。
4. `why=deadzone`：fps 落在 `target×0.90…0.97` 死区时打这个，说明"低于目标但故意不降档"——
   实测降分辨率不保证提速，为 6% 差距降档 = 画质掉了帧率没回来。**死区清零语义保留，不改。**

## 7. GPU 分段计时探针（`[gpu]`，已接线）

依赖里的 `ElapsedQuery` 是空壳（`is_supported()`=`unimplemented!()`；`glGetQueryObjectiv` 的 JS 胶水调
WebGL2 不存在的 `gl.getQueryObject` → wasm trap），所以走 **JS 取计时**：`io.env.xsj_gpu_timer(id, phase)`
（id 0..3=scene/light/comp/hud；phase 0=begin 1=end 2=read），`EXT_disjoint_timer_query_webgl2`
（回退 WebGL1 变体）+ `getQueryParameter(QUERY_RESULT)`。**永不 throw**：无扩展/上下文返回 `-1`；
read 不阻塞（`QUERY_RESULT_AVAILABLE` 假就返回上次值）。结果缓存 `window.__xsjGpuMs`。
Rust 侧 `main::gpu_timer()` 同名 extern，native 恒 `-1` → `gpu_timer=unavailable` + CPU 四段照常。

`[gpu]`（`XSJ_GPU_PROBE=1`，每 60 帧）：
`scene= light= comp= hud= rest= ft= gpu_timer=<ok|unavailable> g_scene= g_light= g_comp= g_hud= fps= lights= tris= chunks= calls= alloc= total= pool=`
- `scene/light/comp/hud` = 各趟**命令记录** CPU ms；`rest = ft − 四段` ≈ 帧末提交/GPU/交换缓冲 → `rest` 占比大 = GPU 侧瓶颈。
- `g_*` = 真机 GPU ms（llvmpipe/无扩展时恒 0 且 `gpu_timer=unavailable`）。
- `calls=` = 我方相机/RT/材质切换次数（**下界**：`QuadGl::draw_calls_count` 私有、0.4.16 无 `get_internal_gl`）。

## 8. 实测（本机 llvmpipe + Xvfb，串行单 xvfb）

| 用例 | 结果 |
|---|---|
| 1242×2688 hz120 | lvl 1→2→3→4→5，rt 2638K→659K→293K→165K→73K，light 1878K→470K→209K→117K→52K，`total=` 2→4→6→8→**10 后 480 帧不涨**，fx 0→1→2→3 |
| 1440×2801 hz120 | 起手 lvl1 rt **2581K**（= 老版本分辨率，未被预算砍）→2→3→4→5，`total=` 2→4→6→8→10 |
| 480×270 hz120 | 起手 lvl2 rt 129K（画质上限档）→ 因本机 <99fps 降到 5，`total=` 2→…→8 |
| 896×414 画质三档 | Std 59K / Hd 106K / **Ultra 237K**（三档 rt_px 各不相同，Ultra = 历史 0.800） |
| 1440×2801 对比图 | `XSJ_RT_LVL=2` rt 645K ft **120.57ms** vs `XSJ_RT_LVL=4` rt 161K ft **139.28ms** |

**结论：scene RT 分辨率在本机不是瓶颈**（合成趟固定 4.03M px 全屏，与 scene 大小无关），
"降档能救命"目前**无证据**，等真机 `[gpu]` 的 `g_*`/`rest`。待 Lead 定：面板 `?diag=1` 要显示
`scene/light/comp` → `window.__xsjGpuMs` 已在 JS 侧缓存，面板加 2 行即可（本次 html 只授权加 1 个函数）。

## 10. 自适应默认关闭（用户命令）与物理像素口径

- **`dyn` 默认 0**：档位钉在 `cap_lvl`（画质档允许的最高档），自动降档关机（`?dyn=1`/`XSJ_DYN=1` 恢复）。
  依据：同一台机器 idx=5→43.1fps、idx=4→49.3fps（噪声级差异）→ **降档换不来帧率，是纯亏**；
  用户原话「开局很清晰，后面糊了，不要这样，要一直清晰的」。探针 `why=frozen-user`、面板 `frozen=1`。
- **抖动根因（用户直觉正确）**：`screen_width()` 在 `high_dpi:true` 下是**逻辑**尺寸（真机 360×792），
  旧代码把 scene RT 建在逻辑口径（0.285M），于是 **1 RT 像素 = 4 屏幕像素**；相机连续亚像素移动 →
  Nearest 采样只能按 4 像素格跳 → "跟随抖动"。修复 = `zeff = zoom × dpi`（物理像素口径，`?phys=1`）。
- **`?phys` 默认 0**（旧口径，用户不改 URL 零影响）：`phys=1` 会把场景 RT 从 0.285M 抬到 4.56M（16×），
  真机是"抖动消失/略降"还是"腰斩"**仍无数据**，由用户 `?phys=1` 亲手试后再翻默认。
- 预算语义随口径变：`phys=0` 时按**逻辑**像素（旧行为，真机永不触发）；`phys=1` 时才按**物理**像素，
  `XSJ_RT_BUDGET=3.0M` 真正生效（实测 dpi=4 会被自动从 4.56M 压到 1.14M）。`XSJ_DPR_CAP` 可压 dpi。
