# 代码体检报告 · 2026-12-14

一次针对整个仓库的自查：**静态检查 → 死代码 → 危险写法 → 结构 → 端到端**。
结论先说：**没有发现会导致崩溃或数据损坏的问题**；发现 1 个影响所有玩家的显示 bug、
一批"加载了但没人用"的资源、若干过期实现，全部已修；另有 4 处风格类问题保留。

体检前后：**warning 5 → 0**，wasm **3,147,999 → 3,139,704 字节**，测试始终 **366 passed**。

---

## 1. 体检方法与原始数据

| 检查 | 命令 | 结果 |
|---|---|---|
| 静态检查 | `cargo clippy --release` | **164 条**（0 error，全是风格类） |
| 编译警告 | `cargo build --release` | **5 条**（4 条死代码 + 1 条未用 import） |
| 危险写法 | 自写脚本按 `#[cfg(test)]` 切分 | **非测试代码 0 处 `unwrap/expect`**，0 处可触发 `panic!` |
| 占位符 | grep | `todo!/unimplemented!` **0**（唯一命中在注释里），`dbg!` **0** |
| unsafe | grep | 33 处，**全部**集中在平台 FFI（`input` / `save` 的 wasm extern） |
| 死代码 | 编译器 + 人工核对 | 14 处 `allow(dead_code)`，其中 12 处是"仅 native 用的探针"（合理） |
| 模块规模 | `wc -l` | 最大 `art.rs` 6435 行、`render2d.rs` 5171、`game/mod.rs` **4439**（原 6293，测试已拆到 `game/tests.rs`） |
| 测试分布 | `grep -c '#[test]'` | 366 条；最密集 `game/mod.rs` 57、`monster.rs` 26、`render2d.rs` 23 |
| 端到端 | `node scripts/e2e-touch.mjs` | **PASS**（真浏览器 + 触摸，见 `MIGRATION.md` §8 第 12 条） |

`clippy` 164 条的分布（前几类）：

```
26  manual implementation of `.is_multiple_of()`
10  initializer for `thread_local` value can be made `const`
 9  casting to the same type is unnecessary (i32 -> i32)
 8  this function has too many arguments (8/7)
 8  negated comparison on partially ordered types
 8  manual `!Range::contains` implementation
 5  this `if` has identical blocks          ← 逐条看过，其中 1 条是真 bug（见 2.1）
 3  clamp-like pattern without using clamp
```

---

## 2. 已修的问题

### 2.1 【显示 bug，影响所有玩家】HUD 里的角色名是写死的占位串

`src/ui/mod.rs` 画玩家面板时直接写了字面量：

```rust
self.text("TANGL SAN", nx, y + 22.0 * s, 13.0 * s, theme::paper());   // ← 占位串
let sub = format!("Lv.{} 斗者", g.player.level);                       // ← 职业也写死
```

也就是说：**任何玩家进游戏，名字都叫 TANGL SAN，职业都显示"斗者"**。
角色名其实早就从存档读进来了（`xsj_char` 的 `name`），只是放在一个**没人读的字段**里。

修法：名字取 `player.name`（空则"勇者"），副标题取 `class_name()`；顺带删掉那个只被赋值、
从未读取的 `char_name` 字段。截图确认现在显示「勇者 / Lv.1 战士」。

### 2.2 【资源浪费】9 + 4 张纹理构造完没人用

`Art::new_with_look` 里为地表建了 `grass(4) / sand(3) / water(2)` 三组贴图，
但地表渲染早已统一走 `art::Atlas`（`tile_src` 读的是 `a.grass`），这三组**一次都没被读**。
同理 `stone / snow / path / dirt` 四张单图、`tree_dead / tree_dead_hd / house / wall_tile` 也是死字段。

合起来 **约 20 次纹理生成 + 上传**，每次启动都白做。已全部连同构造一起删除。

> 这也解释了体检后 wasm 体积少了 8,295 字节（删掉的代码和字符串）。

### 2.3 【过期实现】两个从未被调用的 UI 方法

- `Ui::draw_float_text`：2D 投影版飘字。真正的飘字早已改到 `render2d` 的世界空间绘制，
  这个版本永远不会被调用（注释里也写了"改由 render2d 绘制"，但函数没删）。
- `Ui::draw_crosshair_hint`：攻击就绪时画一个小提示圈，从未接线（属于"想加没加"的功能）。

两个都删了。准星提示如果想做，属于**新功能**，需要单独决定（见第 4 节）。

### 2.4 【可读性】三处重复分支

| 位置 | 原样 | 现在 |
|---|---|---|
| `art.rs` | `x0 + if s == 0 { 0 } else { 0 }`、`let gy = if s == 0 { 24 } else { 24 }` | 直接 `x0` / `24`（重构残留） |
| `combat.rs` | `if kind == Boss { Gear } else if roll < 0.06 { Gear }` | `if kind == Boss \|\| roll < 0.06`（行为不变） |
| `main.rs` | 天气：`if clear { 晴 } else if r < 0.40 { 晴 }` | `if clear \|\| r < 0.40`（行为不变） |

### 2.5 【工程】warning 从 5 条降到 0

- 删掉 4 条死代码（见 2.2 / 2.3）
- `board.rs` 的模块级 `#![allow(dead_code)]` 去掉（实测里面**没有**死代码，是当初防御性加的）
- 修 3 条小问题：未用 import、多余的 `mut`、`BoardHit` 可见性不一致

### 2.6 一个容易踩的坑（记录）

删 `fx::glow_boost_from_shots` 时，`cargo build --release` 报"never used"，
但 `cargo test` 立刻红——**单测在用**。release 构建看不到 `#[cfg(test)]` 的引用。

教训：`never used` 要先 `cargo test` 再说。恢复后给它加了
`#[cfg_attr(not(test), allow(dead_code))]` 和一句说明（运行时还没接线）。

---

## 3. 看过但**不改**的

| 项 | 为什么不改 |
|---|---|
| HD 树变体 `th_var < 4` 与 `< 8` 落到同一张贴图 | `clippy` 报"identical blocks"，但这是**有意的兜底**：HD 只有 `tree_pine_hd` / `tree_birch_hd` 两种，没有 32 版中间那种的高清图。真要修需要新素材，不是改代码 |
| 8 个函数"参数过多"（8/7） | 大多是"若干只读数据 + 出参"的绘制函数，拆结构体反而更难读；已逐个看过，没有把无关东西揉一起 |
| 26 处 `is_multiple_of`、10 处 `const thread_local` 等 | 纯风格，改动面大收益低，且会让 diff 淹没真正的修复 |
| 33 处 `unsafe` | 全在 wasm FFI（`extern "C"` 声明 + 调用），是这套桥的固有成本；已确认没有裸指针算术 |
| `art.rs` 6435 行偏大 | 里面是**逐像素画素材**的代码（每个精灵一段），拆文件只会让"改一个素材要跳三个文件"。有 23 条测试 + `pit-ab.sh` 守着 |

---

## 4. 建议的后续（按价值排序）

1. ~~把 `glow_boost_from_shots` 接进 `u_glow`~~ —— **已完成（2026-12-14）**：`Game::note_skill_cast/recent_skill_casts(0.25)` 记环形窗口，`main` 每帧写进 `gfx.glow_boost`，着色器里按 35% 权重并入 `u_glow`（不按昼夜缩放，白天也看得见）。补了 2 条单测（窗口计数 / 环形上限 8）。
2. ~~准星提示~~ —— **已完成（2026-12-14）**：改成更直接的「目标提示环」—— 只给**最近的活怪**画脚下椭圆环，可打=金色脉动、差一步=灰；判定是纯函数 `Art::target_hint(dist, reach, near)`，5 条断言。
3. `clippy` 的 `is_multiple_of` / `const thread_local` 批量清一遍（纯机械，可交给子代理，但要一次一提交、每步跑测试）。
4. ~~`game/mod.rs` 拆文件~~ —— **已完成（2026-12-14）**：实测该文件 32% 的篇幅是测试（15 个 `#[cfg(test)] mod`、1926 行），把它们整体搬到 `src/game/tests.rs`，`mod.rs` **6293 → 4439 行**。属性派生那族暂不拆：它们与 `Player` 字段耦合紧，拆出去反而要多开一层 `impl`。

---

## 5. 复现命令

```bash
cargo clippy --release                       # 164 条风格类
cargo build --release 2>&1 | grep -c warning # 0
cargo test --release                         # 366 passed
bash scripts/verify-page.sh                  # 99/99
bash scripts/js-check.sh                     # PASS
bash scripts/stress.sh                       # PASS
python3 -m http.server -d web 8099 & node scripts/e2e-touch.mjs   # PASS
```
