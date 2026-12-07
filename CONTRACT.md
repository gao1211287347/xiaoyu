# 模块契约 v2（3D 方向，并行开发必须遵守）

**项目**：Rust + macroquad 0.4 → wasm32-unknown-unknown，浏览器 **低多边形体素 3D 开放世界打怪**游戏。
**视觉**：3D 方块世界（顶点色烘焙光照，不用自定义 shader）+ 面向相机的像素精灵角色 + 像素风 2D HUD 叠加。
**线上**：https://iqiv.cn/sj/ ｜ **本地**：/root/workspace/xsj

## 铁律
1. **只改自己 scope 内文件**。Lead 独占 `src/main.rs`、`Cargo.toml`、`ROADMAP.md`、`CONTRACT.md`、`STATUS.md`（可追加一行）。
2. 禁止改 `Cargo.toml`。需要新 crate → 发消息给 lead（说明 crate/版本/用途/体积影响）。
3. 编译校验：`export PATH=$HOME/.cargo/bin:$PATH && cargo build --release --target wasm32-unknown-unknown`（约 20-60s）。**不要**构建本机 native（缺 X11 库）。
4. wasm 环境：**禁止** std::fs / std::thread / 系统时间以外的平台调用；存档用 localStorage 由 lead 处理。不要写无限增长的日志（只在状态变化时 `info!`，macroquad 的 `println!` 会进浏览器控制台）。
5. 本机磁盘剩 ~18G，服务器剩 ~6.8G。不要产生大文件；素材总量控制在 **8MB 以内**。
6. 素材优先 CC0（Kenney 等），必须真正下载验证可用；不要用带版权水印的东西。像素素材统一最近邻过滤。

## 3D 世界与坐标约定
- 右手 Y-up；1 方块 = 1.0 世界单位；玩家身高约 1.8。
- 分块 CHUNK_XZ = 16×16 方块；世界高度 0..64。
- 相机：第三人称斜俯视（fovy 45~60，距角色 18~26），由 main.rs 负责创建与跟随。
- 渲染顺序（main.rs 负责）：`set_camera(&cam3d)` → world.draw → game.draw → 切 default camera → ui 叠加。

## src/world/mod.rs —— owner: world-sim
```rust
pub const CHUNK: i32 = 16;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Block { Air, Grass, Dirt, Stone, Sand, Water, Wood, Leaf, Snow, Path }

pub struct World { /* seed + HashMap<(i32,i32), Chunk> + 网格缓存(VertexBuffer) */ }

impl World {
    pub fn new(seed: u64) -> Self;

    // ---- 生命周期 / 内存控制 ----
    pub fn ensure_loaded(&mut self, center: IVec2, radius: i32);   // 生成 chunk + 构建 mesh
    pub fn unload_far(&mut self, center: IVec2, radius: i32);      // 卸载远处 chunk（含 GL buffer 释放）
    pub fn stats(&self) -> (usize, usize);                         // (chunk 数, 三角面数)

    // ---- 查询 ----
    pub fn block(&self, x: i32, y: i32, z: i32) -> Block;
    pub fn height_at(&self, x: i32, z: i32) -> i32;                // 地表方块 y
    /// 世界 XZ 处的可站立高度（世界坐标 Y），角色贴地用
    pub fn surface_y(&self, x: f32, z: f32) -> f32;
    /// 该 XZ 是否可通行（水/深水/陡坡/树 = 不可）
    pub fn walkable(&self, x: f32, z: f32) -> bool;
    /// 地形导航网格粗采样（0..=4 高度等级），给 UI 小地图用
    pub fn minimap_sample(&self, x: i32, z: i32) -> u8;
    pub fn spawn_point(&self) -> Vec3;                             // 保证在陆地可走动处

    // ---- 渲染 ----
    /// 只画与相机视锥/距离内的 chunk（顶点色烘焙：顶面亮、侧面暗、随机微差 + 简单 AO）
    pub fn draw(&self, cam: &Camera3D);
}
```

## src/game/mod.rs —— owner: combat-ai
依赖 `crate::world::{World}`；**禁止**依赖 `crate::ui`。
```rust
pub struct Player { pub pos: Vec3, pub vel: Vec3, pub yaw: f32, pub hp: f32, pub hp_max: f32,
                    pub mp: f32, pub mp_max: f32, pub level: u32, pub xp: f32, pub gold: u32,
                    pub atk_cd: f32, pub swing: f32 /*挥击动画计时*/, pub dead: bool }

pub enum MonsterKind { Slime, Wolf, Bat, Golem, Boss }
pub struct Monster { pub id: u32, pub kind: MonsterKind, pub pos: Vec3, pub hp: f32, pub hp_max: f32,
                     pub state: AiState, pub anim: f32, pub atk_cd: f32 }

pub enum AiState { Idle, Chase, Attack, Flee, Dead }
pub struct FloatingText { pub pos: Vec3, pub text: String, pub life: f32, pub color: Color }
pub struct Drop { pub pos: Vec3, pub kind: DropKind, pub life: f32 }

pub struct Game { pub player: Player, pub monsters: Vec<Monster>, pub world: World,
                  pub texts: Vec<FloatingText>, pub drops: Vec<Drop>, pub log: Vec<(String, f32)>, }

impl Game {
    pub fn new(seed: u64) -> Self;
    pub fn update(&mut self, dt: f32);              // 读键盘 WASD/移动 + 鼠标左键攻击 + 空格技能
    pub fn draw(&self, cam: &Camera3D);             // 怪物用面向相机的 billboard 像素精灵；玩家同
    pub fn camera_target(&self) -> Vec3;            // 相机跟随点（玩家位置 + 高度偏移）
    /// 移动输入注入（供 UI 虚拟摇杆/手机触屏用）
    pub fn set_move_input(&mut self, dir: Vec2);
    pub fn player_hud(&self) -> (f32, f32, f32, f32, u32, f32, f32); // hp, hp_max, mp, mp_max, lv, xp, xp_need
}
```
要求：怪物按玩家距离做 LOD（>80 单位不更新 AI），实体数量上限 200，掉落物上限 100，全部 vec 用 retain 清理死亡实体，禁止无限增长。

## src/ui/mod.rs —— owner: pixel-ui
只读 `&Game`，指令通过返回值下发。scope：`src/ui/**` 与 `assets/**`（素材）。
```rust
pub enum UiCmd { None, Skill(u8), ToggleInventory, Respawn }

pub struct Ui { /* 像素字体句柄、图标纹理、摇杆、动画计时、面板状态 */ }
impl Ui {
    pub async fn new() -> Self;      // 允许 async 加载纹理（macroquad::texture::load_texture）
    pub fn update_and_draw(&mut self, game: &crate::game::Game) -> UiCmd;
    pub fn move_axis(&self) -> Vec2; // 虚拟摇杆输出的移动向量，main.rs 每帧喂给 game.set_move_input
}
```
HUD 必含：左上角色面板（等级/HP 条/MP 条/经验条，像素描边）、底部技能栏（5 格 + 冷却扇形）、右上小地图（读 `minimap_sample`）、左下消息日志、伤害飘字（读 `game.texts`）、触屏虚拟摇杆、FPS/调试角标。
连击提示、暴击金字、状态图标等自行发挥。字体：加载现成像素字体（如 Press Start 2P / m5x7，OFL 许可），中文文本用 macroquad 默认字体兜底。

## 部署 / 运维 —— owner: ops-deploy
scope：`scripts/**`、`web/**`（index.html + loader JS）、服务器 `/www/wwwroot/ascv.cn/sj`。不碰 src。
- 参考 macroquad wasm 加载方式：`mq_js_bundle.js` + `index.html`（可从 https://github.com/not-fl3/macroquad 的 js 目录取）。
- 部署：`scp` wasm + html 到服务器，`chown www:www`，验证 `curl -sI https://iqiv.cn/sj/` 200 且 `curl -s https://iqiv.cn/sj/xsj.wasm | wc -c` 与本地一致。
- 纪律：只改 ascv.cn.conf 里 /sj 相关 location（或新建独立 conf 后 `nginx -t && nginx -s reload`）。不得动其他站点、不得重启面板、不得写无轮转日志。
- 端到端验收：真实浏览器打开、检查 console 报错、FPS、wasm 体积（目标 <3MB）、移动端可用。

## 交付节奏
- 先交能编译的最小实现 → 编译通过 → 追加一行到 `STATUS.md` → `send_message` 给 `lead`。
- 不要等完美；v0.1 先跑通再迭代。
