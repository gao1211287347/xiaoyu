# 小雨世界 · 账号系统接口（account-api）

服务地址：`https://iqiv.cn/sj/api/` ｜ 存储：SQLite `/www/wwwroot/xsj_private/xsj.db`（站点 docroot 之外，不可下载）
除 `health.php` 外**只接受 `POST` + `Content-Type: application/json`**（同源调用，无 CORS 头）。

## 通用约定

- 成功：`{"ok":true, ...}`；失败：`{"ok":false,"err":"CODE"}`（业务错误 **HTTP 200**，前端只看 `json.ok`）
- 协议层：非 POST → `405` `METHOD_NOT_ALLOWED`；CT 非 JSON → `415` `BAD_CONTENT_TYPE`；请求体 >64KB → `413`
- token：`bin2hex(random_bytes(16))`（32 位十六进制），有效期 **30 天**；每次登录发新 token，多端并存
- 限速（按 IP / 每分钟）：`login` ≤10，`reg` ≤3；**另加账号维度**：同一用户名每分钟登录失败 ≤8，超出 → `err:"RATE"`（IP 与账号两道限速并存，先到先拦）
- 用户名 `^[A-Za-z0-9_\x{4e00}-\x{9fa5}]{2,16}$`（允许中文）；密码 6..64

| err | 含义 |
|---|---|
| `BAD_TOKEN` | token 缺失/格式错/不存在/**已过期** |
| `BAD_USER` / `BAD_PASS` | 注册时用户名或密码不合规 |
| `BAD_PASS` | **登录失败统一码**：用户不存在与密码错误都返回它（防用户名枚举），前端显示「用户名或密码错误」 |
| `USER_EXISTS` | 用户名已被占用 |
| `BAD_SLOT` | slot 不是 0/1/2 |
| `TOO_BIG` | 存档 data >48KB（或请求体 >64KB） |
| `BAD_DATA` | `data` 缺失或不是 JSON 对象 |
| `BAD_CHARS` | `chars` 不是数组 / 元素字段类型错 |
| `BAD_JSON` / `RATE` / `SERVER` | JSON 解析失败 / 触发限速 / 服务端异常（不含细节） |

## 1. `POST reg.php` — 注册
请求 `{user, pass}` → `{ok:true, token, chars:[]}`（新号 chars 为空数组）

## 2. `POST login.php` — 登录
请求 `{user, pass}` → `{ok:true, token, chars:[{slot,name,cls,level}...]}`
- 失败一律 `{"ok":false,"err":"BAD_PASS"}`；用户不存在时服务端也跑一次等时的 `password_verify`（假 hash），响应耗时与"密码错"一致（实测均值 0.245s vs 0.249s），无法用时间差枚举

## 3. `POST save.php` — 上传存档（按 slot 覆盖）
请求 `{token, slot, data:{...}}` → `{ok:true, updated_at, bytes}`
- `slot` 0..2；`data` 任意 JSON 对象（服务端原样存取，不解析业务字段）
- 该 slot 尚无角色概要时，自动补一条 `chars`（从 `data.player.name/cls` 取，缺省 `勇者/warrior/1`）

## 4. `POST load.php` — 下载存档
请求 `{token, slot}` → `{ok:true, data:{...}, updated_at} | {ok:true, data:null, updated_at:null}`
- 没有存档返回 `data:null`（不是错误）。换浏览器/换设备后只要重新 `login` 拿新 token 就能读到同一份存档。

## 5. `POST chars.php` — 角色概要（选角界面用）
- **只读**：`{token}` → `{ok:true, chars:[{slot,name,cls,level}...]}`（无角色时 `chars:[]`，不是错误）
- **写入**：`{token, chars:[{slot,name,cls,level}...]}` → `{ok:true, chars:[...]}`（**全量替换**该账号的概要集合）
- 判定：请求体**没有 `chars` 字段**即只读；`"chars":null` 视为非法（`BAD_CHARS`）
- `name` ≤16 字符、`cls` ≤8 字符、`level` 0..9999；`slot` 唯一（0..2），返回按 `slot` 升序
- 换设备/清缓存后先 `login` 再 `chars {token}` 拉列表，**不要**因为拿到空列表就当新号建角色覆盖云端

## 6. `GET health.php` — 运维探活
→ `{ok:true, db:"ok", sqlite:"yes", dbpath:"ok", ob_private:true, ttl:"300", journal:"wal", wal:"ok"}`（**只读探测，无写事务；不回显版本号**）
失败时 `ok:false, err:"DB_EXT"|"DB_DIR"|"DB_OPEN"`，并附 `open_basedir` / `ob_private` / `ttl` 便于定位。

## curl 例子

```bash
API=https://iqiv.cn/sj/api
curl -s $API/health.php
curl -s -H 'Content-Type: application/json' -d '{"user":"小明","pass":"123456"}' $API/reg.php
curl -s -H 'Content-Type: application/json' -d '{"user":"小明","pass":"123456"}' $API/login.php
curl -s -H 'Content-Type: application/json' -d '{"token":"<T32HEX>","slot":0,"data":{"v":3,"gold":100}}' $API/save.php
curl -s -H 'Content-Type: application/json' -d '{"token":"<T32HEX>","slot":0}' $API/load.php
curl -s -H 'Content-Type: application/json' -d '{"token":"<T32HEX>","chars":[{"slot":0,"name":"小明","cls":"剑士","level":12}]}' $API/chars.php
```

## 部署注意（重要）

- `web/api/.user.ini` 是**必需文件**：站点根 `.user.ini` 把 `open_basedir` 限定在 `/www/wwwroot/ascv.cn/:/tmp/`，PHP 写不到 `xsj_private`；api 级 `.user.ini` 追加第三路径后 PDO 才能在 `/www/wwwroot/xsj_private/xsj.db` 建库。nginx 有 `.user.ini → 404` 规则，不会被下载。
- `.user.ini` 生效受 `user_ini.cache_ttl=300` 约束：**新部署后最多 ~5 分钟才生效**，期间 `health.php` 会报 `DB_DIR`。
- 表：`accounts` / `tokens` / `saves` / `chars`（第 4 张为角色概要，前三张与契约完全一致）。
- **备份必须连 `xsj.db-wal` 和 `xsj.db-shm` 一起拷**（WAL 模式下只拷 `xsj.db` 会丢最近未 checkpoint 的写入）；`health.php` 的 `wal:"err"` 表示 `-wal` 不可写，此时备份脚本应停手。
- **限速按 `REMOTE_ADDR`**：现在 nginx 直连客户端，正常；将来若上 CDN，`REMOTE_ADDR` 会变成回源 IP、限速退化为全站共享额度 —— 届时要改读 `X-Forwarded-For` 并只信任白名单内的回源网段（不能无条件信任该头，否则可伪造绕过）。
- **token 以明文存库**：当前单实例 + DB 在 docroot 外且 `0600`，可接受；若将来多实例 / 只读副本 / 异地备份，token 必须改存哈希（`sha256(token)`），否则任何一份库副本都等于可直接接管全部在线会话。
