# 部署上线清单（小雨世界 · 照做版）
红线：**要"删用户数据才能测"的，一律停下问**（存档与 `xsj_diag` 同住 localStorage）；**不在服务器上编译**；**不动同机其它站点的 nginx/配置**。
前置：`export PATH=$HOME/.cargo/bin:$PATH`；`pgrep -f 'perf-guard|stress.sh'` 应为空（有人在跑就别上）。
## 闸1 编译 0 error
`cargo build --release --target wasm32-unknown-unknown`
- 通过：退出码 0，且 `target/wasm32-unknown-unknown/release/xsj.wasm` 存在非空
- 失败：非 0 → 停，此时**未产生任何远端变更**
## 闸2 warning 真实条数（<= 8，且无我负责文件的新增）
`cargo build --release 2>&1 | grep '^warning:' | grep -v 'generated [0-9]* warnings' | wc -l`
- 通过：**<= 8** 且**不许有你负责文件带来的新增**。`deploy.sh` 不校验这条，一直是纯人工闸
- 别用 `grep -c '^warning'`：它把 `generated N warnings` 汇总行也算进去，历史"8 条"其实是 **7 真 + 1 汇总**
- 多于历史上限 → 定位到文件行，**谁的代码谁改**；少于历史值 → 正常（dead code 被用起来了），不是问题

## 闸3 页面自检 99 项（改过 `web/index.html` 就必须跑）
`bash scripts/verify-page.sh web/index.html`
- 通过：exit 0 且末行 `items: 99/99  result: PASS`
- 失败：非 0 = **失败项数**（脚本 `exit $fail`）→ 停，别部署

## 闸4 autoshot 确认 `gfx_en=true`（不能省）
`XSJ_AUTOSHOT=100 XSJ_SHOT=/tmp/g.png XSJ_SIZE=896x414 XSJ_QUALITY=2 xvfb-run -a target/release/xsj`
- 通过：输出含 `[autoshot] ... gfx_en=true`
- 失败：`false` 或缺失 = **shader 静默失效**（游戏照跑但画面变平）→ 停；顺手看 `/tmp/g.png` 与 rowdiff（干净 ~23/9，坏 ~77/12）
## 闸5 部署（Lead 执行）
`bash scripts/deploy.sh`（产物已就绪可加 `--skip-build`）
内含：上传包字节+md5 双校验 → 线上 HTML/wasm/loader-js 三路校验 → 写 `docs/last-deploy.json` 留痕。
- `exit 2` = 参数错｜`exit 1` = 真失败（`die`，含 CONTENT_MISMATCH），看 `[deploy][FAIL]` 那行
- ⚠ **`exit 0` 有两种含义**：①真成功 ②"已上传但校验抖动"。必须补验：
`python3 -c "import json;d=json.load(open('docs/last-deploy.json'));print(d['confirmed'],d['wasm_md5'],d['wasm_bytes'])"`
- `confirmed=false` → **不要重新部署**（包已到位），重跑闸6 复核即可

## 闸6 部署后校验
`bash scripts/check-deploy-freshness.sh; echo "exit=$?"` → 必须 **`FRESH` exit 0**
- `STALE_LOCAL`(10) = 线上没吃到新包｜`DRIFT_ONLINE`(11) = 线上≠留痕，**停下来查**｜`NETWORK_FLAKY`(12) = 下载被截断（字节≠Content-Length），**重试，不当失败**

## 回滚
- ⚠ `docs/last-deploy.json` **每次部署都被覆盖**，只留"最新一版"，**不能当上一版的备份源**；它的用途是核对"线上现在应该是什么"（`stamp`/`wasm_md5`/`wasm_bytes`）
- 真回滚：用**上一版源码/产物**重跑 `bash scripts/deploy.sh --skip-build`（产物须仍在本机）
- 事故时先确认线上到底是什么（只读，不手改）：`curl -s -o /tmp/a.wasm https://iqiv.cn/sj/xsj.wasm && md5sum /tmp/a.wasm`，对远端目录 `/www/wwwroot/ascv.cn/sj` 做只读核对
- nginx 配置**有**自动回滚：`nginx -t` 失败即从 `sj.conf.bak-MMDD-HHMM` 还原（`deploy.sh:218-219`）
- 上线后异常**优先前滚修复**；别在线手改文件 —— 会让线上≠留痕，闸6 立刻报 11
