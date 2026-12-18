<div align="center">

# 小雨世界 · XIAOYU WORLD

一个 Rust 写的 2D 俯视角像素 ARPG，编译成单个 wasm 文件在浏览器里跑。
手机触屏和桌面键鼠走同一套输入。

[![在线试玩](https://img.shields.io/badge/%E5%9C%A8%E7%BA%BF%E8%AF%95%E7%8E%A9-iqiv.cn%2Fsj-2ea043?style=for-the-badge)](https://iqiv.cn/sj/)
[![Rust](https://img.shields.io/badge/Rust-2021-dea584?style=for-the-badge&logo=rust)](https://www.rust-lang.org/)
[![wasm](https://img.shields.io/badge/wasm32-3.0%20MB-654ff0?style=for-the-badge&logo=webassembly)](https://webassembly.org/)
[![Tests](https://img.shields.io/badge/tests-366%20passing-3fb950?style=for-the-badge)](./scripts)

<sub>没有游戏引擎，素材基本靠代码画。59,003 行 Rust，366 条单测，三个依赖。</sub>

</div>

---

## 目录

1. [游戏内容](#1-游戏内容)
2. [截图](#2-截图)
3. [技术实现](#3-技术实现)
4. [规模与数字](#4-规模与数字)
5. [技术栈](#5-技术栈)
6. [目录结构](#6-目录结构)
7. [一帧的执行流程](#7-一帧的执行流程)
8. [手机触控](#8-手机触控)
9. [存档格式](#9-存档格式)
10. [测试与门禁](#10-测试与门禁)
11. [踩过的坑](#11-踩过的坑)
12. [构建与运行](#12-构建与运行)
13. [服务端](#13-服务端)
14. [待做](#14-待做)
15. [许可](#15-许可)

---

## 1. 游戏内容

俯视角即时战斗，核心循环是「进关清怪 → 按用时和击杀评星 → 拿奖励 → 变强 → 下一关」。
8 关一条主线，中间穿插村庄升级、商店养成、装备掉落、守村防守和一条带引导的任务链。

不是 Roguelike（地图是固定的），也不是纯塔防（守村只是支线）。玩法更接近掌机上的动作 RPG：
关卡固定、难度曲线明确、养成线清楚。

| 系统 | 内容 |
|---|---|
| 关卡 | 8 关，每关 3 段 + 关底 BOSS。1~3 星按「用时 vs par」和击杀数评定，首通给 150~800 魂晶 |
| 限时悬赏 | 每局 35% 概率出现：`悬赏 12/18 · 41s` 显示在段进度条下，杀满给魂晶（L1 杀18 给4、L8 杀46 给8）。**不额外刷怪 → 血量池 +0%，par 不受影响**；达成后 45% 概率**追赏**（最多连 2 单：需求 ×1.5、奖励 +50%+1、时限 60s） |
| 宝箱怪 | 每波 4% 概率、与精英互斥；见人就跑（14 格内必逃）、血 ×2.5，**打死必掉传说装备 + 2 魂晶 + 25 金币**，染青绿 + 头顶「宝」 |
| 精英怪 | 6%~13% 概率出精英（血 2.6×、伤害 1.35×、体型 1.12×，金币 ×3、35% 必掉装备），整体染成金色，一眼能认出来 |
| 战斗 | 普攻加 5 个技能槽，12 个技能可选（震荡、旋风、冲刺、治疗、冰环、连锁、陷阱等）。有连杀计数、顿帧、击退，BOSS 有独立技能组 |
| 装备 | 武器/护甲/饰品三部位，4 档稀有度，13 种词条（含「减伤」「技能伤害」）。掉落时自动比强度，背包详情里显示「↑ +8 / ↓ −7 / 持平」 |
| 商店 | 三条线：永久强化（4 项 × 5 级）、装备铺（品质档 × 等级定价，两段式购买）、局内补给（5 条，含「护符」复活一次） |
| 村庄 | 4 个设施 × 3 级（铁匠铺、猎人小屋、神龛、仓库），影响掉落品质下限、金币收益、祭坛复活和背包容量 |
| 大厅 | 开局主页面。中间是角色，左右是属性和装备，底部五个按钮。打完一局自动回大厅 |
| 任务链 | 8 步主线，每步有目标类型（NPC/村庄/洞窟/关卡），给方向箭、距离和地图上的目标环，也可以点「自动前往」让角色自己走 |
| 排行榜 | 本机榜（会话内）+ 全区榜（PHP + SQLite，按关卡分页） |
| 地图 | 小地图随相机朝向旋转；全屏大地图分帧采样，有地形图例、村庄/洞窟/NPC 标注 |
| 时停 | 打开任何面板时世界冻结：怪不动，本局计时不走，HUD 上显示「时停」 |

---

## 2. 截图

<table>
<tr>
<td width="50%" align="center">

**大厅**
<br>
<sub>中间是角色，左边属性，右边装备，底部五个按钮</sub>

<img src="./docs/shots/lobby.png" width="330">

</td>
<td width="50%" align="center">

**全屏大地图**
<br>
<sub>六档地形配色，240 格视野，底部图例</sub>

<img src="./docs/shots/bigmap.png" width="330">

</td>
</tr>
<tr>
<td width="50%" align="center">

**商店 · 装备铺**
<br>
<sub>点一次选中预览（金边、按钮变「确认」），再点一次才扣魂晶</sub>

<img src="./docs/shots/shop-preview.png" width="330">

</td>
<td width="50%" align="center">

**全区排行榜**
<br>
<sub>本机/全区两个页签，8 个关卡切换</sub>

<img src="./docs/shots/leaderboard.png" width="330">

</td>
</tr>
<tr>
<td width="50%" align="center">

**任务卡展开**
<br>
<sub>展开面板加左侧罗盘箭头，给方向和距离</sub>

<img src="./docs/shots/quest.png" width="330">

</td>
<td width="50%" align="center">

**背包**
<br>
<sub>15 格网格，选中详情第 5 行是和身上同部位的强度差</sub>

<img src="./docs/shots/bag.png" width="330">

</td>
</tr>
<tr>
<td width="50%" align="center">

**洞窟**
<br>
<sub>没有贴图，按深度切片和腔室足迹逐格算出来的</sub>

<img src="./docs/shots/cave.png" width="330">

</td>
<td width="50%" align="center">

**HUD**
<br>
<sub>第几关、第几段、击杀进度、本局计时</sub>

<img src="./docs/shots/hud.png" width="330">

</td>
</tr>
</table>

---

## 3. 技术实现

下面挑几个实现细节写，都是这个项目里花时间比较多的地方。

### 3.1 布局和数值写成纯函数

凡是能算的，都不依赖渲染上下文。面板几何（按钮矩形、行高、页签、关卡按钮）都是
`fn layout(sw, sh, s) -> Layout` 这样的纯函数，星级、排行榜排序、商店报价、词条汇总、
经验曲线也是。连存档编码和 TSV 解析都是纯函数。

好处是 366 条单测里有一大半在测几何和数值，`cargo test` 跑完不到一秒，不需要开窗口。
渲染代码不进单测（macroquad 有线程局部断言），只能靠探针和截图看。

```rust
// 排行榜面板的布局。关卡按钮要同时躲开「页签下沿」和「关闭按钮下沿」，
// 横向还要停在关闭按钮左边，所以位置全部由尺寸推出来，不写按比例估的常数。
pub fn board_layout(sw: f32, sh: f32, s: f32) -> BoardLayout {
    let close = (x + w - b - 6.0 * s, y + 6.0 * s, b, b);
    let tabs  = [(x + 12.0 * s, y + 8.0 * s, tw, th), /* … */];
    let ly    = (tabs[0].1 + tabs[0].3).max(close.1 + close.3) + 6.0 * s;
    let lw    = (((close.0 - 6.0 * s) - (x + 12.0 * s) - gap * 7.0) / 8.0).max(22.0);
    /* … */
}
```

### 3.2 同一个东西只留一处定义

被这条规则救过几次的具体例子：

| 东西 | 现在的唯一来源 | 之前各写一份时的后果 |
|---|---|---|
| 小地图矩形 | `ui::minimap_rect(s)` | 绘制一处、DOM 热区写死 `30vw × 16vh`，结果点背包打开了地图 |
| 装备报价 | `shop::gear_price_of(slot, lv)` | 面板算一次、扣费算一次，面板写 62 实际扣 60 |
| 词条种类 | `AFFIX_POOL` 的下标 | 存档侧另存一份数量常量，加词条后老档被静默截断 |
| 地形配色 | `theme::terrain_color(level)` | 小地图、大地图、主画面各一套，石头看起来像草地 |

### 3.3 存档向后兼容

存档是段式文本，词条种类就是池子下标。加新词条时的规则是只在末尾追加：

```rust
pub const AFFIX_POOL: [AffixKind; 11] = [
    Atk, Hp, Speed, Crit, CritDmg, Cd, KillHeal, BossDmg,  // 码 0..=7，永不重排
    XpGain, GoldGain, MpMax,                               // 码 8..=10，后来加的
];
```

单测钉了两件事：池子下标和存档码一一对应，老八种的码仍然是 0..=7。
所以加词条对老存档是无感的。

### 3.4 时停

面板打开时在 `Game::update` 开头直接返回，世界、怪、刷怪、掉落、本局计时都不推进。
探针照走，方便验证「世界真的停了」：

```rust
pub fn update(&mut self, dt: f32) {
    if self.ui_paused {
        self.native_run_probe(dt);
        return;
    }
    /* … 正常一帧 … */
}
```

开面板后本局计时恒为 `t=0.0`，关掉继续走。

### 3.5 大地图分帧采样

240×240 格一次采完，手机上一帧要停 49 ms。现在每帧只采 6 行，
用 `thread_local` 的零分配缓冲累积，大约 40 帧铺满。玩家看到的是地图慢慢变清晰，帧率不掉。

配色也重做过一轮：原来石头是深绿，和草地分不开。现在六档地形（水/沙/草/石/林/地标）
亮度和色相都拉开，并且有单测断言两两色差。

### 3.6 洞窟的三层叠加

洞窟和暗腔的观感是三层叠出来的，全是逐格矩形，没有一张贴图：

1. 深度切片（`pit_bands`）：同一条洞按 `open / wet / glow` 三种状态给不同亮度的带
2. 腔室足迹（`chamber_tiles`）：5/7/9 环的腔室，按环给不同 alpha（0.18 起步，每环 +0.11，封顶 0.62）
3. 装饰标记（`decor_mark`）：每格两个错位小方块，代表苔、菇、水洼

有一条「受光带比暗部至少亮 40/255」的断言，防止改完「看着像变了」其实只差 14/255。

### 3.7 自动前往

**2026-12-14 改成网格 A\***：之前是"直线朝目标走 + 卡住 1.2 秒放弃"，玩家反馈会卡在墙上。

现在先在**可走格**上 A* 规划一条路点（`game/pathfind.rs`），再沿路点走：

```rust
find_path(walk, from, to, MAX_NODES) -> Option<Vec<Cell>>  // 8 邻接 + 拐角检查
```

- **纯函数**：把"某格能不能走"作为入参，所以能脱离世界单测（6 条：直线 / 绕墙 / 封死 / 不许切角 / 节点上限 / 原地）
- 8 邻接 + **拐角检查**（斜穿两堵墙的缝不许走，否则会贴角卡住）
- 节点上限 6000：目标不可达时不至于把整张地图展开
- 运行时：走到路点 0.7 格内换下一个；真卡住先**重规划两次**，再不行才放弃并提示
- 方向仍走 `set_move_input`（与摇杆同一入口），所以碰撞/贴地/动画全部走原路径
- 玩家一推摇杆立刻取消，不会和手动操作抢方向

### 3.8 门禁跟着事故走

每踩过的一次坑都变成一条检查，现在有这些：

- 手机上按钮点不动 → `live-smoke.sh` 检查 `#tap-layer` 这类前端标识是否真的上线了
- 我把触摸桥写崩过（`io` 作用域写错）→ `js-check.sh` 检查 `io.env.*` 必须在插件注册之后
- 压测的 fps 一直在菜单里测（26~38 好看但没意义）→ 改成只报数，并加 `XSJ_NO_LOBBY=1` 让压测真在关卡里跑

---

## 4. 规模与数字

| 指标 | 数值 |
|---|---|
| Rust 源码 | 59,003 行 / 43 个文件 |
| 单元测试 | 366 条，`cargo test --release` 不到 1 秒 |
| 前端和脚本 | 6,843 行（`web/index.html` 加 `scripts/`） |
| 运行时依赖 | 3 个（macroquad / noise / fastrand） |
| wasm 产物 | 3,146,677 字节，约 3.0 MB |
| 源码体积 | 7.7 MB，其中 `assets/` 2.1 MB（中文字体 1.9 MB） |
| git 提交 | 71 次 |
| 静态检查 | `cargo build` **0 warning**；`cargo clippy` 164 条风格类（逐条看过，见 [docs/AUDIT.md](./docs/AUDIT.md)） |

---

## 5. 技术栈

| 层 | 用的什么 | 原因 |
|---|---|---|
| 语言 | Rust 2021 | 单文件 wasm，没有 GC 抖动，适合 2D 像素游戏 |
| 图形 | macroquad 0.4（miniquad，WebGL2/OpenGL） | 即时模式，几行就能画矩形和纹理，不带场景树 |
| 编译目标 | `wasm32-unknown-unknown` | 手机浏览器直接跑，不用安装 |
| 前端 | 手写 `index.html`，没有框架 | 加载页、触控热区、诊断面板都是原生 DOM |
| 服务端 | PHP 8 + SQLite，没有框架 | 账号、存档、全区排行榜，一台小机器够用 |

---

## 6. 目录结构

```
src/
├── main.rs              入口：帧循环、UiCmd 落地、native 探针、平台桥
├── input.rs             输入归一：键盘 / 触控 / DOM 坐标桥（tap_point）
├── world.rs             体素地形和世界生成（确定性 hash，无外部数据）
├── render2d.rs          绘制：地形图集、洞窟剖面、装饰、光照、云影
├── art.rs               纯几何美术：像素精灵、UI 边框、字体排版
├── save.rs              存档编解码：段式文本、版本迁移、脏数据夹紧
├── game/
│   ├── mod.rs           Game 主体：状态机、属性派生、装备、商店、等级
│   ├── player.rs        移动、挥击、技能、死亡复活
│   ├── combat.rs        怪物 AI、伤害结算、掉落、BOSS
│   ├── run.rs           关卡/段/星级/节奏（波次间隔、杀数表）
│   ├── levels.rs        8 关配置表（杀数三档、par、主题、小传）
│   ├── quest.rs         8 步主线，QuestTarget 到坐标的解析
│   ├── shop.rs          三条商店线的数据和定价公式
│   ├── board.rs         排行榜纯逻辑：排序、裁剪、汇总、TSV 解析
│   ├── village.rs       村庄设施和派生加成
│   └── siege.rs         守村防守战（5 波、建塔、村血）
└── ui/
    ├── mod.rs           面板调度、时停、点击命中、大地图、小地图
    ├── lobby.rs         大厅和排行榜面板
    ├── bag.rs           背包：15 格网格、详情、装备对比
    ├── shop_panel.rs    商店：三个页签、两段式购买、滚动
    ├── skill_panel.rs   技能：4 槽 × 候选、解锁条件
    ├── levels_panel.rs  选关：星级、杀数门槛、解锁链
    ├── quest.rs         任务卡：展开面板、方向箭头
    ├── village_panel.rs 村庄设施升级
    ├── siege_hud.rs     守村 HUD
    └── run.rs           HUD：关卡段击杀计时、结算、横幅
web/index.html           加载器、触控桥、诊断面板（?diag=1）
web/api/*.php            服务端：注册、登录、存档、全区排行榜
scripts/                 门禁和运维脚本
docs/                    MIGRATION（工程笔记）、截图
```

---

## 7. 一帧的执行流程

```mermaid
flowchart TD
    A[input::begin_frame] --> B[读输入：键盘 / 触控 / DOM 坐标桥]
    B --> C[推给 JS：屏幕尺寸 / 小地图矩形 / 是否有面板]
    C --> D{有面板或大厅?}
    D -- 是 --> E[Game::update 早退，世界冻结]
    D -- 否 --> F[Game::update：玩家 / AI / 战斗 / 掉落 / 关卡节奏]
    F --> G[Render2D：地形 → 洞窟 → 装饰 → 实体 → 玩家]
    E --> H[Ui：面板 / HUD / 大地图 / 小地图]
    G --> H
    H --> I[UiCmd 落地：StartRun / ToggleShop / PickLevel …]
    I --> J[保存：段式文本 → localStorage / PHP]
```

没有 ECS，没有场景树，没有消息总线。`Game` 是一个大结构体，子系统用 `impl Game` 分文件扩展。
UI 只通过返回一个 `UiCmd` 枚举表达意图，由 `main` 统一落地，改世界只有一条路径。

`UiCmd` 的每个变体都有单测覆盖（`UNWIRED_UI_CMDS` 必须为空），防止「枚举加了但 `match` 没接」。

---

## 8. 手机触控

**问题**：HUD 按钮、面板行、背包格都是 `draw_rectangle` 画在 canvas 里的。
桌面用鼠标没问题，手机上 `touches()` 在部分 WebView 返回空数组，合成的鼠标事件也不一定进引擎，
七个按钮全都点不动。

**做法**：加一层全屏 DOM 坐标层 `#tap-layer`，把点在哪告诉 Rust。

```mermaid
sequenceDiagram
    participant U as 手指
    participant D as #tap-layer
    participant J as JS 桥
    participant W as wasm 线性内存
    participant R as Rust

    U->>D: pointerdown(clientX, clientY)，CSS 像素
    D->>J: 换算到引擎空间（引擎每帧推 xsj_screen）
    J->>W: 写 xsj_tap_x / xsj_tap_y / xsj_tap_seq
    R->>W: 读 seq，本帧变过就是一次新点击
    R->>R: tap_point()（帧内粘性）→ click_point() → 命中 → UiCmd
```

跟着这个方案又踩了三个坑，现在都有对应的桥和检查：

1. 坐标不能猜 dpr。直接 `canvas.width / rect.width` 在某些机型上是错的，
   要让引擎每帧把自己的 `screen_width()/screen_height()` 报给 JS（`xsj_screen`）
2. DOM 长按热区会抢点击。摇杆热区 `46vw × 46vh` 会盖住大厅按钮和面板底部，
   面板打开时要给它 `pointer-events: none`（`xsj_ui_blocking`）
3. 热区要和画面对齐。小地图热区原来写死 `30vw × 16vh`，正好盖住 HUD 的背包按钮，
   改成每帧按 `minimap_rect()` 精确摆放（`xsj_map_zone`）

---

## 9. 存档格式

存档是段式文本，每段一个前缀，读档时逐段解析，缺段给默认值：

```
v2|SEG_NAME=阿岚|SEG_LV=7|SEG_SHARDS=320|SEG_STARS=33210000|SEG_SKILLS=1,5,7,12|…
```

| 做法 | 目的 |
|---|---|
| 缺段给默认值 | 老存档读进新版不会崩 |
| 新增字段只在末尾追加 | 老存档码不位移 |
| 脏数据夹紧而不是报错 | 手改坏的存档也能进游戏 |
| 数值用最短精确表示 | f32 存下来读回来逐位相等 |

单测里有 `equipment_survives_roundtrip`：三件不同装备编码再解码，字段逐一相等，
同时断言存档侧的镜像常量必须等于运行时（这条抓到过「加词条忘了同步」）。

---

## 10. 测试与门禁

```bash
cargo test --release          # 366 条单测：几何、数值、编码、排序
bash scripts/verify-page.sh   # 页面自检 99 项：关键绑定、插件、资源引用
bash scripts/js-check.sh      # JS 自检：语法、桥标识、io.env 运行期顺序
bash scripts/stress.sh        # 长跑压测：RSS 趋势、实体数、tris（fps 只记录）
bash scripts/live-smoke.sh    # 线上冒烟 9 条：前端桥是否上线、wasm md5 一致
bash scripts/deploy.sh        # 以上全跑一遍再上传，任一红就拒绝部署
```

| 层 | 能抓什么 | 抓不到什么 |
|---|---|---|
| 单测 | 逻辑、几何、编码、排序 | 长什么样、真的连上了吗 |
| 页面自检 | 关键 DOM/插件/资源是否齐 | 运行期顺序、线上是否已部署 |
| JS 自检 | 语法、桥标识、`io.env` 顺序 | 浏览器里的实际行为 |
| 压测 | 内存泄漏趋势、实体数爆炸 | 手感、数值平衡 |
| 线上冒烟 | 部署后线上是否真带了新桥 | 交互细节 |

几何类改动还会走一遍「探针开面板 → 截图 → 看一眼」。有一次靠这套流程一晚上找出 8 个排版问题
（6 处压叠、1 处标签写错、1 处看不懂的裸数字），这些单测都抓不到。

---

## 10.5 代码体检

`docs/AUDIT.md` 是对整个仓库的一次自查记录（2026-12-14）：静态检查、死代码、
危险写法（`unwrap`/`panic`/`unsafe`）、模块规模、测试分布、真浏览器端到端。

结论是没有会导致崩溃或数据损坏的问题，但抓到 1 个影响所有玩家的显示 bug
（HUD 里的角色名写成了占位串）、约 20 次无用的纹理生成、2 个过期实现。

## 11. 踩过的坑

完整版在 [`docs/MIGRATION.md`](./docs/MIGRATION.md) §6，共 17 条。挑几条有意思的：

1. 文件写好了不等于功能生效。曾经有个 11.7 KB 的 `shop.rs` 从来没参与编译，
   测试全绿但功能根本不存在。现在要求查三件事：`mod` 接线、单测绿、探针数字真的变了。
2. 注释里的量级要先算。这个项目三次出现「注释和代码差一个数量级」：
   一关魂晶 39~101 但注释写 100、一关金币 1700~4300 但注释写 150~250、par 时间根本达不到。
3. 布局里带 `max()` 下限的尺寸，位置必须由它的真实边缘推算，不能另写按比例估的常数。
   这条一晚上咬了两次，都是控件互相压叠。
4. 别用 `re.sub` 或字符串切片改自己的源码。一次吃掉 670 行测试，一次吃掉文档首行。
5. 整屏像素 A/B 在这个项目里不能用。HUD、云影、精灵动画会让「同代码连拍两次」差 163,190 像素。
   有效口径是同区域加噪声掩膜求差。
6. curl 的 `ttfb` 是从发起算起的绝对值。判断服务端慢不慢要看它和 conn/tls 的差，
   或者直接看 `dns=`。三次「线上变慢」里没有一次是站点：一次链路长尾，一次是本机 DNS 卡了 6 秒。

---

## 12. 构建与运行

**桌面**（迭代最快）

```bash
cargo run --release
# F1 调试 · K 背包 · C 技能 · V 村庄 · L 关卡 · M 大地图 · Esc 回大厅
```

**浏览器**

```bash
rustup target add wasm32-unknown-unknown
cargo build --release --target wasm32-unknown-unknown
cp target/wasm32-unknown-unknown/release/xsj.wasm web/
python3 -m http.server -d web 8000
# 打开 http://localhost:8000/?diag=1
```

`?diag=1` 展开诊断面板：fps、分辨率档、渲染各段耗时、触控坐标换算、引擎屏幕尺寸。

**调试用探针**（只在 native 生效）

| 环境变量 | 作用 |
|---|---|
| `XSJ_NO_LOBBY=1` | 跳过大厅直接进关。测 HUD 必须带，否则点击先被大厅吃掉 |
| `XSJ_MAP=1` / `XSJ_SHOP_OPEN=1` / `XSJ_SHOP_TAB=1` | 开局打开大地图 / 商店 / 商店某一页 |
| `XSJ_BOARD=1` / `XSJ_BOARD_REMOTE=1` | 开局打开排行榜 / 并切到全区页 |
| `XSJ_QUEST_OPEN=1` | 开局展开任务卡 |
| `XSJ_CLICK_AT="x,y@帧;x2,y2@帧"` | 注入点击，走真实命中链路 |
| `XSJ_AUTO_GO="x,z"` | 开局自动前往该坐标 |
| `XSJ_SIZE=414x896` `XSJ_SHOT=out.png` | 固定窗口尺寸截图 |

---

## 13. 服务端

`web/api/` 是 PHP 8 + SQLite 的实现。不部署也能玩，存档退化为本地，全区榜显示「暂无数据」。

| 文件 | 作用 |
|---|---|
| `reg.php` / `login.php` | 注册登录：bcrypt、等时校验防枚举、IP 限流 |
| `save.php` / `load.php` | 存档读写：段式文本、48 KB 上限、按账号分槽 |
| `board.php` | 全区排行榜：`POST` 提交、`GET ?level=N&n=20` 读取、`&fmt=tsv` 给纯文本 |

几个实现上的选择：

- 匿名按 IP 区分。第一版所有匿名共用一个 key，一测就发现互相覆盖
- 同一人同一关只留最好一条：星级高优先，同星用时短优先，都同时击杀多优先
- 字段校验按游戏真值（`level 1..8`、`stars 1..3`、`run_t 5..3600`），离谱就整条拒
- 给 `&fmt=tsv` 的原因：客户端是 Rust，没有引入 serde，为一张榜加个 JSON 解析器不划算

---

## 14. 待做

- [x] 8 关主线、星级、首通奖励
- [x] 装备、词条、商店三条线、村庄 4 设施
- [x] 大厅、排行榜（本机 + 全区）、面板时停
- [x] 手机触控桥、大地图、任务引导和自动前往
- [ ] 更多关卡和怪物种类
- [ ] 装备外观（现在只有数值差异）
- [ ] 端到端自动化：用 playwright 跑通「进关 → 打完 → 回大厅」
- [ ] 音效和 BGM（现在是 WebAudio 合成的哔哔啵啵）

---

## 15. 许可

**保留所有权利。**

代码和素材只供阅读和学习，未经许可请勿商用或再分发。需要授权或合作可以开 issue。

---

<div align="center">
<sub>小雨世界 · XIAOYU WORLD ｜ 一个人写的，所以每个决定都留了理由。</sub>
</div>
