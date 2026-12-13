<div align="center">

# 小雨世界 · XIAOYU WORLD

**一个用 Rust 手搓的 2D 俯视角像素 ARPG**
编译成单个 wasm 文件，在浏览器里跑；手机触屏与桌面键鼠共用同一套输入。

[![Live](https://img.shields.io/badge/%E5%9C%A8%E7%BA%BF%E8%AF%95%E7%8E%A9-iqiv.cn%2Fsj-2ea043?style=for-the-badge)](https://iqiv.cn/sj/)
[![Rust](https://img.shields.io/badge/Rust-2021-dea584?style=for-the-badge&logo=rust)](https://www.rust-lang.org/)
[![wasm](https://img.shields.io/badge/wasm32-3.0%20MB-654ff0?style=for-the-badge&logo=webassembly)](https://webassembly.org/)
[![Tests](https://img.shields.io/badge/tests-366%20passing-3fb950?style=for-the-badge)](./scripts)
[![License](https://img.shields.io/badge/license-All%20Rights%20Reserved-lightgrey?style=for-the-badge)](./README.md#12-%E8%AE%B8%E5%8F%AF)

<sub>无游戏引擎 · 无美术外包 · 1 个 crate · 3 个依赖 · 59,003 行 Rust · 366 条测试</sub>

</div>

---

> **一句话**：这不是一个「跟着教程做出来的 demo」，而是一个把**工程纪律**当成玩法一部分来做的项目 ——
> 每一次数值调整都有公式推导，每一处 UI 都有几何断言，每一个线上事故都被写成一条可执行的规则。

---

## 目录

| # | 章节 |
|---|---|
| 1 | [它到底是个什么游戏](#1-它到底是个什么游戏) |
| 2 | [截图](#2-截图) |
| 3 | [技术亮点（这个仓库最值钱的部分）](#3-技术亮点这个仓库最值钱的部分) |
| 4 | [项目规模（实测数字）](#4-项目规模实测数字) |
| 5 | [技术栈](#5-技术栈) |
| 6 | [代码结构与职责](#6-代码结构与职责) |
| 7 | [架构：一帧里发生了什么](#7-架构一帧里发生了什么) |
| 8 | [手机触控是怎么解决的](#8-手机触控是怎么解决的) |
| 9 | [存档格式与向后兼容](#9-存档格式与向后兼容) |
| 10 | [门禁：五层防线](#10-门禁五层防线) |
| 11 | [工程方法论（17 条，全部来自真实事故）](#11-工程方法论17-条全部来自真实事故) |
| 12 | [本地构建与运行](#12-本地构建与运行) |
| 13 | [服务端（可选）](#13-服务端可选) |
| 14 | [路线图](#14-路线图) |
| 15 | [许可](#15-许可) |

---

## 1. 它到底是个什么游戏

**俯视角即时战斗 ARPG**，核心循环是「进关清怪 → 按用时与击杀评星 → 拿奖励 → 变强 → 打下一关」，
8 关一条主线，中间穿插村庄经营、商店养成、装备掉落、守村防守战和一段带引导的任务链。

不是 Roguelike（没有随机地图乱序），也不是塔防（守村只是支线玩法）——
更接近**掌机时代的动作 RPG**：关卡固定、难度曲线明确、养成线清晰。

### 玩家能做什么

| 系统 | 内容 |
|---|---|
| 🗺️ **关卡** | 8 关（青草原野 → 亡者王座），每关 3 段 + 关底 BOSS；1~3 星按「用时 vs par」与击杀数评定；首通给魂晶奖励（150~800） |
| ⚔️ **战斗** | 普攻 + 5 个技能槽，12 个技能可选（震荡 / 旋风 / 冲刺 / 治疗 / 冰环 / 连锁 / 陷阱 …），连杀计数、顿帧、击退；BOSS 有独立技能组 |
| 🎒 **装备** | 武器 / 护甲 / 饰品三部位 × 4 档稀有度 × **11 种词条**；掉落自动比强度，面板显示「↑ +8 / ↓ −7 / 持平」 |
| 🏪 **商店** | 三条独立线：**永久强化**（4 项 × 5 级）、**装备铺**（品质档 × 等级定价、两段式购买防误触）、**局内补给**（5 条消耗品，含「护符」复活一次） |
| 🏘️ **村庄** | 4 个设施 × 3 级（铁匠铺 / 猎人小屋 / 神龛 / 仓库），影响掉落品质下限、金币收益、祭坛复活与背包容量 |
| 🏠 **大厅** | 开局主页面：中间是角色（按职业换色、呼吸+眨眼），左右是属性与装备，底部五键；**打完一局自动回大厅** |
| 📜 **任务链** | 8 步主线，每步带目标类型（NPC / 村庄 / 洞窟 / 关卡）→ 方向箭 + 距离 + 地图目标环，可一键**「自动前往」** |
| 🏆 **排行榜** | 本机榜（会话内 + 排序规则）+ **全区榜**（服务端 PHP + SQLite，按关卡分页查看） |
| 🕸️ **地图** | 小地图（随相机朝向旋转）+ 全屏大地图（分帧采样、地形图例、村庄/洞窟/NPC 标注、任务目标环） |
| **时停** | 打开任何面板时世界完全冻结（怪不动、本局计时不走），HUD 显示「⏸ 时停」 |

---

## 2. 截图

<table>
<tr>
<td width="50%" align="center">

**大厅（主页面）**
<br>
中间是角色、左边属性、右边装备、底部五键与进度摘要
<br>
<img src="./docs/shots/lobby.png" width="330" align="center">

</td>
<td width="50%" align="center">

**全屏大地图**
<br>
地形六档配色、240 格视野、图例、任务目标金环
<br>
<img src="./docs/shots/bigmap.png" width="330" align="center">

</td>
</tr>
<tr>
<td width="50%" align="center">

**商店 · 装备铺（两段式购买）**
<br>
第一次点只选中预览（金边 + 「确认」），第二次才扣魂晶
<br>
<img src="./docs/shots/shop-preview.png" width="330" align="center">

</td>
<td width="50%" align="center">

**全区排行榜**
<br>
本机 / 全区双页签、8 个关卡切换、服务端 TSV
<br>
<img src="./docs/shots/leaderboard.png" width="330" align="center">

</td>
</tr>
<tr>
<td width="50%" align="center">

**任务卡展开 + 方向指引**
<br>
展开面板 + 左侧罗盘箭头（目标方向与距离）
<br>
<img src="./docs/shots/quest.png" width="330" align="center">

</td>
<td width="50%" align="center">

**背包（含装备对比行）**
<br>
15 格网格、选中详情、第 5 行是「与身上同部位」的强度差
<br>
<img src="./docs/shots/bag.png" width="330" align="center">

</td>
</tr>
<tr>
<td width="50%" align="center">

**洞窟：分层剖面渲染**
<br>
按深度切片 + 腔室足迹（不是贴图，是逐格算出来的）
<br>
<img src="./docs/shots/cave.png" width="330" align="center">

</td>
<td width="50%" align="center">

**HUD：关卡 · 段 · 击杀进度**
<br>
「第 1 关 · 第 1 段  0/47  0:06」
<br>
<img src="./docs/shots/hud.png" width="330" align="center">

</td>
</tr>
</table>

---

## 3. 技术亮点（这个仓库最值钱的部分）

> 下面每一条都不是「我用了什么库」，而是**这个问题在这里是怎么被解决的**。

### 3.1 纯函数优先：几何与数值可以脱离渲染测试

这个项目**最硬的约束**是：凡是能算的，都不许依赖渲染上下文。

- 面板几何（按钮矩形、行高、页签、关卡按钮）全部是 `fn layout(sw, sh, s) -> Layout` 的纯函数
- 数值与排序（星级、排行榜、报价、词条汇总、经验曲线）全部是纯函数
- 连「存档编码」「TSV 解析」都是纯函数

结果：**366 条单测**，其中一大半在测几何与数值，`cargo test` 跑完 **不到 1 秒**。

```rust
// 例：排行榜面板的布局是纯函数，测试可以喂任意屏幕尺寸
pub fn board_layout(sw: f32, sh: f32, s: f32) -> BoardLayout {
    let close = (x + w - b - 6.0 * s, y + 6.0 * s, b, b);
    let tabs  = [(x + 12.0 * s, y + 8.0 * s, tw, th), /* … */];
    // 关卡按钮要同时躲开「页签下沿」和「关闭按钮下沿」，横向停在关闭按钮左边
    let ly  = (tabs[0].1 + tabs[0].3).max(close.1 + close.3) + 6.0 * s;
    let lw  = (((close.0 - 6.0 * s) - (x + 12.0 * s) - gap * 7.0) / 8.0).max(22.0);
    /* … */
}
```

反过来，**渲染代码一律不进单测**（macroquad 有线程局部断言），只能靠探针 + 截图 —— 这个分工一以贯之。

### 3.2 单一真源：任何「第二个真相」都是 bug 温床

被这条规则救过很多次的具体例子：

| 东西 | 唯一真源 | 曾经的双份（导致 bug） |
|---|---|---|
| 小地图矩形 | `ui::minimap_rect(s)` | 绘制一份 + DOM 热区写死 `30vw × 16vh` → **点背包打开了地图** |
| 装备报价 | `shop::gear_price_of(slot, lv)` | 面板算一次、扣费算一次 → 面板写 62 扣 60 |
| 词条种类 | `AFFIX_POOL` 下标 | 存档侧另存一份数量常量 → 加词条后读档静默截断 |
| 地形配色 | `theme::terrain_color(level)` | 小地图/大地图/主画面各一套 → 石头看起来像草地 |

### 3.3 存档向后兼容：只在末尾追加

存档是**段式文本**（`SEG_*` 分段），词条种类 = 池子下标。加新词条时的硬规则：

```rust
pub const AFFIX_POOL: [AffixKind; 11] = [
    Atk, Hp, Speed, Crit, CritDmg, Cd, KillHeal, BossDmg,  // 老八种，码 0..=7 永不重排
    XpGain, GoldGain, MpMax,                               // 2026-12-13 追加，码 8..=10
];
```

单测钉死两件事：**池子下标 ↔ 存档码一一对应**、**老八种的码还是 0..=7**。
所以「加词条」这件事对老存档是完全无感的。

### 3.4 时停（Time-Stop）：一行早退，而不是撒 200 个判断

```rust
pub fn update(&mut self, dt: f32) {
    if self.ui_paused {          // ← 面板开着
        self.native_run_probe(dt);  // 探针照走，方便验证"世界真的停了"
        return;                     // 世界、怪、刷怪、掉落、本局计时 全部不推进
    }
    /* … 正常一帧 … */
}
```

配套的验证方式也很直接：开面板后本局计时 `t=0.0` **恒不动**，关掉后继续走。

### 3.5 大地图：分帧采样，把 49 ms 拆成 3 ms

240×240 格的全屏地图如果一次性采样，手机上一帧要掉 49 ms。做法是**每帧只采 6 行**，
用 `thread_local` 的零分配缓冲累积，约 40 帧铺满 —— 玩家看到的是「地图渐渐清晰」，而帧率不掉。

配色也重做过一轮：原来石头是深绿、和草地分不开；现在六档地形（水 / 沙 / 草 / 石 / 林 / 地标）亮度与色相都拉开，
并且**有单测断言两两色差**。

### 3.6 洞窟：不是贴图，是按深度切片算出来的

洞窟/暗腔的观感来自三层叠加：

1. **深度切片**（`pit_bands`）：同一条洞按 `open / wet / glow` 三个状态给不同亮度的带
2. **腔室足迹**（`chamber_tiles`）：5/7/9 环的腔室按环给不同 alpha（0.18 起、每环 +0.11、封顶 0.62）
3. **装饰标记**（`decor_mark`）：每格两个错位小方块（苔/菇/水洼）

全部是**逐格矩形**，没有一张贴图；并且有一条「受光带必须比暗部亮 ≥ 40/255」的断言，
防止「改完看着像变了、其实差 14/255 肉眼无感」。

### 3.7 手机触控：DOM 坐标桥 + 帧内粘性

浏览器里 `touches()` 在部分 WebView **恒空**，合成鼠标事件也不一定进引擎 ——
于是画在 canvas 里的按钮**全部点不动**（真机反馈）。解决方案见 [第 8 节](#8-手机触控是怎么解决的)。

关键设计是 **`tap_point()` 的帧内粘性**：一次点击在它到达的那一帧，对**所有**消费者可见，
而不是「谁先问谁吃掉」。这条有纯函数单测（`tap_visible`）。

### 3.8 自动前往：把寻路写成「朝目标的方向 + 三种放弃条件」

```rust
fn steer_to(from, target, arrive_r) -> Option<(f32, f32)>   // 纯函数：到达半径内给 None
// 运行时：到达 / 卡住 1.2s / 超时 25s → 自动停并提示；玩家一推摇杆立刻取消
```

不写 A*，因为目标都是「村口 / 洞口 / NPC / 关卡门」这种开阔地标；直线走 + 卡住检测已经够用，
而且**行为可测**（`steer_to` 有单测：单位长度 / 到达返回 None / NaN 不给方向）。

### 3.9 门禁文化：让「绿」真的等于「没退化」

这个仓库的 `PASS` 是有分工的（详见 [第 10 节](#10-门禁五层防线)）：
**能算的交给单测，能量的交给探针，只有「长什么样」才交给眼睛**。
并且踩过的坑会变成**新的门禁**：

- 手机上按钮点不动 → 新增 `live-smoke.sh`，检查 `#tap-layer` 这类**前端标识是否真到线上了**
- 我把触摸桥写崩（`io` 作用域错）→ 新增 `js-check.sh`，检查 **`io.env.*` 必须在插件注册之后**
- 压测的 fps 一直在菜单里测（26~38 好看但无意义）→ 改成「只报数不判线」+ `XSJ_NO_LOBBY=1`

---

## 4. 项目规模（实测数字）

| 指标 | 数值 |
|---|---|
| **Rust 源码** | **59,003 行 / 43 个文件** |
| 单元测试 | **366 条**（`cargo test --release` < 1 s） |
| 前端 + 脚本 | 6,843 行（`web/index.html` + `scripts/*`） |
| 运行时依赖 | **3 个**（`macroquad` / `noise` / `fastrand`） |
| wasm 产物 | **3,146,677 字节 ≈ 3.0 MB** |
| 源码体积（不含构建缓存） | 7.7 MB（`assets/` 2.1 MB，其中中文字体 1.9 MB） |
| git 提交 | **69 次**（单人开发，2025-12 → 2026-12） |
| 线上 | <https://iqiv.cn/sj/> |

---

## 5. 技术栈

| 层 | 用什么 | 为什么 |
|---|---|---|
| 语言 | **Rust 2021** | 单文件 wasm + 零 GC 抖动，2D 像素游戏正合适 |
| 图形 | **macroquad 0.4**（miniquad → WebGL2/OpenGL） | 极简即时模式，几行就能画矩形/纹理，不带场景树 |
| 目标 | `wasm32-unknown-unknown` | 手机浏览器直接跑，无需下载安装 |
| 前端 | 手写 `index.html`（**无框架**） | 加载页 + 触控热区 + 诊断面板，全部原生 DOM |
| 服务端 | **PHP 8 + SQLite**（无框架 / 无 Composer） | 账号、存档、全区排行榜；一台小机器足够 |
| 测试 | `cargo test` + 自研脚本 | 几何/数值纯函数化后，单测就够用了 |

---

## 6. 代码结构与职责

```
src/
├── main.rs              入口：帧循环、UiCmd 落地、native 探针、平台桥（screen/map_zone/blocking）
├── input.rs             输入归一：键盘 / 触控 / DOM 坐标桥（tap_point，帧内粘性）
├── world.rs             体素地形与世界生成（确定性 hash，无外部数据）
├── render2d.rs          绘制：地形图集、洞窟剖面、装饰、光照、云影
├── art.rs               纯几何美术：像素精灵、UI 边框、字体排版（无美术素材也能跑）
├── save.rs              存档编解码：段式文本、版本迁移、向后兼容、脏数据夹紧
├── game/
│   ├── mod.rs           Game 主体：状态机、属性派生、装备、商店、等级、探针
│   ├── player.rs        移动、挥击、技能、死亡与复活
│   ├── combat.rs        怪物 AI、伤害结算、掉落、BOSS
│   ├── run.rs           关卡/段/星级/节奏（波次间隔、杀数表）
│   ├── levels.rs        8 关配置表（杀数三档 / par / 主题 / 小传）
│   ├── quest.rs         8 步主线 + QuestTarget → 坐标解析
│   ├── shop.rs          三条商店线的数据与定价公式（唯一真源）
│   ├── board.rs         排行榜纯逻辑：排序 / 裁剪 / 汇总 / 编码 / TSV 解析
│   ├── village.rs       村庄设施与派生加成
│   └── siege.rs         守村防守战（5 波、建塔、村血）
└── ui/
    ├── mod.rs           面板调度、时停、点击命中、大地图、小地图
    ├── lobby.rs         大厅（主页面）+ 排行榜面板
    ├── bag.rs           背包：15 格网格、详情、装备对比行
    ├── shop_panel.rs    商店：三个页签、两段式购买、滚动
    ├── skill_panel.rs   技能：4 槽 × 候选、解锁条件
    ├── levels_panel.rs  选关：星级、杀数门槛、解锁链
    ├── quest.rs         任务卡：展开面板、方向箭头（左侧罗盘）
    ├── village_panel.rs 村庄：4 设施升级
    ├── siege_hud.rs     守村 HUD
    └── run.rs           HUD：关卡·段·击杀·计时、结算、横幅
web/index.html           加载器、触控桥、诊断面板（`?diag=1`）
web/api/*.php            服务端：注册 / 登录 / 存档 / 全区排行榜
scripts/                 门禁与运维（见第 10 节）
docs/                    MIGRATION（工程方法论）、截图、部署留痕
```

---

## 7. 架构：一帧里发生了什么

```mermaid
flowchart TD
    A[input::begin_frame] --> B[读输入: 键盘/触控/DOM 坐标桥]
    B --> C[Ui::update_and_draw 之前: push_screen / map_zone / ui_blocking]
    C --> D{有面板或大厅?}
    D -- 是 --> E[Game::update 早退 · 世界冻结]
    D -- 否 --> F[Game::update: 玩家/AI/战斗/掉落/关卡节奏]
    F --> G[Render2D: 地形 → 洞窟 → 装饰 → 实体 → 玩家]
    E --> H[Ui: 面板 / HUD / 大地图 / 小地图]
    G --> H
    H --> I[UiCmd 落地: StartRun / ToggleShop / PickLevel ...]
    I --> J[保存: 段式文本 → localStorage / PHP]
```

**设计取向**：没有 ECS、没有场景树、没有消息总线。
`Game` 是一个大结构体，子系统用 `impl Game` 分文件扩展；UI 通过**返回一个 `UiCmd` 枚举**表达意图，
由 `main` 统一落地 —— 这样「谁改了世界」只有一条路径，可测、可审计。

`UiCmd` 的每个变体都被一条单测覆盖（`UNWIRED_UI_CMDS` 必须为空），
防止「枚举加了、`match` 没接」这种静默失效。

---

## 8. 手机触控是怎么解决的

**问题**：所有 HUD 按钮、面板行、背包格都是 `draw_rectangle` 画在 canvas 里的。
桌面鼠标没问题；手机上 `touches()` 在部分 WebView 返回空数组，合成的鼠标事件也不一定进引擎 ——
**七个按钮全点不动**。

**方案**：加一层全屏 DOM 坐标层 `#tap-layer`，把「点在哪」原样交给 Rust。

```mermaid
sequenceDiagram
    participant U as 手指
    participant D as #tap-layer (DOM)
    participant J as JS 桥
    participant W as wasm 线性内存
    participant R as Rust

    U->>D: pointerdown(clientX, clientY)  ← CSS 像素
    D->>J: 换算到引擎空间（引擎每帧推 xsj_screen）
    J->>W: 写 xsj_tap_x / xsj_tap_y / xsj_tap_seq
    R->>W: 读 seq（本帧变过 = 一次新点击）
    R->>R: tap_point() 帧内粘性 → click_point() → 命中 → UiCmd
```

**三条踩出来的规则**：

1. **换算不能猜 dpr**：直接 `canvas.width / rect.width` 在部分机型上是错的 ——
   要让引擎**每帧自报** `screen_width()/screen_height()`（`xsj_screen` 桥）
2. **DOM 长按热区会抢点击**：摇杆热区 `46vw × 46vh` 会盖住大厅按钮与面板底部 →
   面板打开时必须给它 `pointer-events: none`（`xsj_ui_blocking` 桥）
3. **热区要和画面对齐**：小地图热区原本写死 `30vw × 16vh`，正好盖住 HUD 的「背包」按钮
   → 改成每帧按 `minimap_rect()` 精确摆放（`xsj_map_zone` 桥）

> 这三条各对应一次真机 bug，现在都有对应门禁（`live-smoke.sh` 9 条 / `js-check.sh` 4 类）。

---

## 9. 存档格式与向后兼容

存档是**段式文本**，每个段落一个前缀，读档时逐段解析、缺段给默认值：

```
v2|SEG_NAME=阿岚|SEG_LV=7|SEG_SHARDS=320|SEG_STARS=33210000|SEG_SKILLS=1,5,7,12|…
```

| 设计 | 好处 |
|---|---|
| 缺段给默认 | 老存档读进新版不会崩 |
| 新增字段**只在末尾追加** | 老存档码不位移（词条种类就是这么加的） |
| 脏数据**夹紧**不报错 | 手工改坏的存档也能进游戏（数值夹到合法区间） |
| 数值用最短精确表示 | `f32` 存下来读回来**逐位相等**，有单测钉死 |

单测里有 `equipment_survives_roundtrip`：3 件不同装备 → 编码 → 解码 → 字段逐一相等，
并且断言**存档侧镜像常量必须等于运行时**（这条抓到过「加词条忘了同步」的 bug）。

---

## 10. 门禁：五层防线

```bash
cargo test --release          # ① 366 条单测（几何/数值/编码/排序）
bash scripts/verify-page.sh   # ② 页面自检 99 项（关键绑定 / 插件 / 资源引用）
bash scripts/js-check.sh      # ③ JS 自检 4 类（语法 / 桥标识 / io.env 运行期顺序）
bash scripts/stress.sh        # ④ 长跑压测（RSS 趋势 / 实体数 / tris / fps 仅记录）
bash scripts/live-smoke.sh    # ⑤ 线上冒烟 9 条（前端桥真的到线上了 + wasm md5 一致）
bash scripts/deploy.sh        # 以上全跑一遍再上传，任一红即拒绝部署
```

| 层 | 抓什么 | 抓不到什么 |
|---|---|---|
| 单测 | 逻辑、几何、编码、排序 | 长什么样、真的连上了吗 |
| 页面自检 | 关键 DOM/插件/资源是否齐 | 运行时顺序、线上是否已部署 |
| JS 自检 | 语法、桥标识、`io.env` 顺序 | 浏览器里的实际行为 |
| 压测 | 泄漏趋势、实体数爆炸 | 手感、数值平衡 |
| 线上冒烟 | 部署后**线上**是否真的带了新桥 | 交互细节（要人/截图） |

**plus**：几何类改动走「探针开面板 → 截图 → 肉眼过一遍」。
一晚上靠这套流程抓出 **8 个真问题**（6 处压叠 + 1 处语义错标 + 1 处可读性）。

---

## 11. 工程方法论（17 条，全部来自真实事故）

完整版在 [`docs/MIGRATION.md`](./docs/MIGRATION.md) §6。摘几条最贵的：

1. **「文件写好了」≠「功能生效」**：必须查 ①`mod` 接线 ②单测绿 ③**探针数字真的变了**
   （曾出现 11.7 KB 的 `shop.rs` 从未参与编译）
2. **子代理报 `failed` ≠ 零产出**：先看 `git status` 与测试，再看状态字符串
3. **小样本均值型指标不能做 A/B**：要么用确定性量（帧数/计数），要么 ≥4 次取中位数
4. **报警先 `git diff` 再判断**：`STALE_SOURCE` 曾被当 mtime 噪声，实际抓到「面板盖住摇杆热区」的真机 bug
5. **注释里的「量级」必须先算一遍再用**：本项目三次出现「注释与代码真值差一个数量级」
   （一关魂晶、一关金币、par 可达性）
6. **布局里带 `max()` 下限的尺寸，位置必须由它的真实边缘推算** ——
   不能另写一个按比例估的常数（这条一晚上咬了两次，都是压叠）
7. **别用 `re.sub` / 字符串切片改自己的源码**：曾吃掉 670 行测试、吃掉文档首行
8. **`io.env.*` 必须在插件注册之后**：写错一次让整个触摸桥静默失效，而所有门禁都绿
9. **整屏像素 A/B 在本项目永远不可用**：HUD/云影/精灵让「同代码连拍两次」差 163,190 像素 ——
   有效口径是「同区域 + 与噪声掩膜求差」
10. **`curl` 的 `ttfb` 是从发起算起的绝对值**：判服务端慢不慢要看它与 conn/tls 的**差**，
    或直接看 `dns=`（三次「线上变慢」里没有一次是站点：一次链路长尾、一次是本机 DNS 6 秒）

---

## 12. 本地构建与运行

### 桌面（迭代最快，宏键全在）

```bash
cargo run --release
# F1 调试 · K 背包 · C 技能 · V 村庄 · L 关卡 · M 大地图 · Esc 回大厅
```

### 浏览器

```bash
rustup target add wasm32-unknown-unknown
cargo build --release --target wasm32-unknown-unknown
cp target/wasm32-unknown-unknown/release/xsj.wasm web/
python3 -m http.server -d web 8000
# 打开 http://localhost:8000/?diag=1
```

`?diag=1` 会展开诊断面板：fps / 分辨率档 / 渲染段耗时 / 触控坐标换算 / 引擎屏幕尺寸。

### 常用探针（native only）

| 环境变量 | 作用 |
|---|---|
| `XSJ_NO_LOBBY=1` | 跳过大厅直接进关（**测 HUD 必须带**，否则点击先被大厅吃掉） |
| `XSJ_MAP=1` / `XSJ_SHOP_OPEN=1` / `XSJ_SHOP_TAB=1` | 开局打开大地图 / 商店 / 商店某页签 |
| `XSJ_BOARD=1` / `XSJ_BOARD_REMOTE=1` | 开局打开排行榜 / 并切到全区页 |
| `XSJ_QUEST_OPEN=1` | 开局展开任务卡（验「自动前往」按钮排版） |
| `XSJ_CLICK_AT="x,y@帧;x2,y2@帧"` | 注入多点点击，走真实命中链路 |
| `XSJ_AUTO_GO="x,z"` | 开局自动前往该坐标 |
| `XSJ_SIZE=414x896` `XSJ_SHOT=out.png` | 固定窗口尺寸截图（视觉回归用） |

---

## 13. 服务端（可选）

`web/api/` 是 PHP 8 + SQLite 的实现，**不部署也能玩**（存档退化为本地、全区榜显示「暂无数据」）：

| 文件 | 作用 |
|---|---|
| `reg.php` / `login.php` | 注册 / 登录：bcrypt、**等时校验防枚举**、IP 限流 |
| `save.php` / `load.php` | 存档读写：段式文本、48 KB 上限、按账号分槽 |
| `board.php` | 全区排行榜：`POST` 提交、`GET ?level=N&n=20` 读取、`&fmt=tsv` 供无 JSON 解析器的客户端使用 |

设计要点：

- **匿名也按 IP 区分**（第一版所有匿名共用一个 key，一测就发现互相覆盖）
- **去重规则**：同一人同一关只留最好一条（星级高 → 用时短 → 击杀多）
- **字段校验按游戏真值**（`level 1..8 / stars 1..3 / run_t 5..3600`），离谱就整条拒
- **为什么给 TSV**：客户端是 Rust 且**没有引入 serde** —— 为一张榜引一个 JSON 解析器不值得

---

## 14. 路线图

- [x] 8 关主线 + 星级 + 首通奖励
- [x] 装备/词条/商店三条线/村庄 4 设施
- [x] 大厅 · 排行榜（本机 + 全区）· 面板时停
- [x] 手机触控桥 · 大地图 · 任务引导 + 自动前往
- [ ] 更多关卡（9~16）与怪物种类
- [ ] 装备外观（现在只有数值差异）
- [ ] 端到端自动化：playwright 脚本跑通「进关 → 打完 → 回大厅」
- [ ] 音效与 BGM（现在是 WebAudio 合成的哔哔啵啵）

---

## 15. 许可

**保留所有权利（All Rights Reserved）**

代码与素材仅用于**阅读与学习**。未经许可请勿商用、再分发或用于商业产品。
如需授权、合作或转载，请开 issue 联系。

---

<div align="center">
<sub>

**小雨世界 · XIAOYU WORLD** — 用 Rust 写的第 N 个「一个人的游戏」
但这一次，每一处细节都留了证据。

</sub>
</div>
