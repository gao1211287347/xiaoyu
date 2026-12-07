# 前端同步修复（2025-12-05 · web/index.html）

本轮只改 `web/index.html`（另加本说明）。`web/api/**`、`web/mq_js_bundle.js`、`web/screenfull.js`、
`web/manifest.json`、`src/**`、`scripts/**` 一行未动。

## 存档格式（拆分依据，来自 src/save.rs，不是猜的）

```
xsj_save_v1 = "xsj2\nxsj_slot_active=N\nxsj_slot_1=…\nxsj_slot_2=…\nxsj_slot_3=…\n"
单槽值      = name|cls|level|xp|gold|shards|weapon_lv|gear_lv|kills|ach|playtime|updated_at[|x,y,z;…]
```

* 值内不含换行（`esc()` 把 `\n` 转成 `%0A`），所以「单槽」= 整份 blob 里 `xsj_slot_N=` 之后的整行内容。
* 第 12 段 `updated_at` 是 Rust 侧时钟（`set_clock` 没接桥时退化成累计游玩秒数），**不能**和
  服务器的 unix `updated_at` 比较 —— 所以冲突基线另存本地元信息 `xsj_cloud_v1`。

## 改了什么

| 编号 | 位置 | 做法 |
|---|---|---|
| P0-1 | `syncUp` / `pushSlot` / `srvSlotValue` / `applyServerSave` | 上行只带当前槽：`{v:2,slot:N,value:"<单槽值>"}`（service 端 `data` 里不再有整份 blob）；下行只 `putSlotValue(N)`。冲突用 `load.php` 的 `updated_at` 对比本地基线：服务器更新 → 用服务器（覆盖前把本机那份存进 `xsj_conflict_N`）；否则上行本机。 |
| P0-2 | `cloudErr()`（所有云回调的统一出口） | `BAD_TOKEN` → 清 token、`cloudDead=true`、`stopSaveSync()`、toast「登录已过期，请重新登录」、置 `xsj_reauth=1` 后回 ④（`backToAuth()`；`?autostart=1` 下不重载）。`RATE/SERVER/NET` 只 toast 不跳。 |
| P0-3 | `pushSlot` / `scheduleRetry` / `setSyncPending` | 失败 → `· 待同步`（左上角 `#sync-flag` + ⑤ 账号行末尾），退避 10s/30s/120s 最多 3 次；`TOO_BIG` 单独提示「存档过大，未上传，请反馈」且不重试。 |
| P1-4 | `gotoChars` / `recoverChars` / `charsState` | 缓存缺失时不再渲染「三空槽＋新建」：先探 3 次 `load.php`（只读）把已存在的角色位显示出来；有任一位没问到就显示「离线/无法获取角色 · 只能继续用本机存档」并锁住空位（`#sl-cards .sl-card.locked`，点了只 toast 不新建）。`chars.php` 写返回后用 `refreshFromCharsPayload()` 刷新。 |
| 小修 1 | 长按删档 | 文案改为「只删除本机；云端存档还在，下次选这个位会从云端恢复」（与单槽同步后的真实语义一致）。 |
| 小修 2 | `clickGuardAt` | confirm 之后 320ms 内吃掉卡片 click，不再直接进捏脸。 |
| 小修 3 | `hasSave()` | `{}` / `null` / `''` 一律当「没存档」（`Object.keys().length`），不再走有档分支。 |

## 剩余风险

1. **同一槽在两台设备同时改**：服务端 `save.php` 是 last-write-wins，本地判冲突只看 `updated_at`，
   两边都在 25s 窗口内改同一槽时，晚提交的一方会盖掉另一方（本机那份会留在 `xsj_conflict_N`）。
   不同槽同时玩不再互相覆盖（P0-1 已修）。
2. **游戏进程会重写整份 blob**：Rust 只在 setup 读一次 3 槽，之后 autosave 把三槽一起写回本地，
   所以本机其它槽可能被"启动时的旧值"覆盖；只影响本机缓存，不影响云端（上行只带当前槽）。
3. **服务端没有 chars 只读接口**：`recoverChars` 只能靠 `load.php` 反推（名字/职业/等级都从单槽值里取），
   暂时拿不到「有角色但没上传过存档」的账号。等 `chars.php` 加只读接口后可直接替换这一处。
4. `st-reset`（设置里的重置存档）只清本机并跳过当次下行；云端那一行要等该位重新开档、新的单槽存档上行后才被覆盖。
