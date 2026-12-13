#!/usr/bin/env bash
# 线上冒烟：不看浏览器也能验的几件事（部署后跑一遍）。
#
# 为什么需要它：`deploy.sh` 已经验了 HTTP 200 / wasm md5 / verify-page 99 项，
# 但**没有任何一条**保证"新加的关键前端标识真的到了线上" —— 2026-12-12 手机按钮修复
# 就属于这类：`#tap-layer` 少一个，手机上七颗按钮全点不动，而当时所有门禁都是绿的。
#
# 用法: bash scripts/live-smoke.sh
# 判据: 每条 ok 才 PASS；任一 fail → exit 1
set -uo pipefail

# 本地凭据（**不入库**）：scripts/deploy.env 里放 XSJ_DEPLOY_PASS / XSJ_DEPLOY_HOST / XSJ_LIVE_IP 等
# 没有这个文件就退回读环境变量；两者都没有就报错退出（见下面的 :? 检查）
if [ -z "${XSJ_DEPLOY_HOST:-}" ] && [ -f "$(dirname "$0")/deploy.env" ]; then
  # shellcheck disable=SC1091
  . "$(dirname "$0")/deploy.env"
fi
ROOT="/root/workspace/xsj"
IP="${XSJ_LIVE_IP:?需要 XSJ_LIVE_IP（线上服务器 IP，用于 --resolve 绕开本机 DNS）}"
URL="https://iqiv.cn/sj/"
say()  { printf '[live-smoke] %s\n' "$*"; }
ok=0; bad=0
check() { # check <名字> <条件命令...>
  local name="$1"; shift
  if "$@" >/dev/null 2>&1; then printf '  ok   %s\n' "$name"; ok=$((ok+1));
  else printf '  FAIL %s\n' "$name"; bad=$((bad+1)); fi
}

# 绕开本机 DNS（`dsh-app` 会把 /etc/resolv.conf 改回路由器优先，解析能慢 6s）
CURL=(curl -s --max-time 25 --resolve "iqiv.cn:443:$IP")

say "拉线上 HTML（--resolve 绕 DNS）"
HTML=$("${CURL[@]}" "$URL?diag=1") || { say "拿不到 HTML"; exit 1; }
say "HTML $(printf '%s' "$HTML" | wc -c) 字节"

# 每条都对应"少一个就真坏"的东西（落临时文件再 grep，省得跟引号打架）
TMP=$(mktemp); printf '%s' "$HTML" > "$TMP"
check "#glcanvas 存在"                grep -q 'id="glcanvas"'  "$TMP"
check "#tap-layer 存在（手机坐标桥）"  grep -q 'id="tap-layer"' "$TMP"
check "xsj_tap_seq 桥存在"            grep -q 'xsj_tap_seq'    "$TMP"
check "#touch 层存在"                 grep -q 'id="touch"'     "$TMP"
check "miniquad 插件注册"             grep -q 'miniquad_add_plugin' "$TMP"
check "diag 面板有 tap seq= 行"        grep -q 'tap seq='       "$TMP"
# **触摸桥的接线必须在**：`xsj_screen`（引擎尺寸同步）与 `__xsjToCanvas`（坐标换算）。
# 2026-12-13 我把 `io.env.xsj_screen` 写进了"io 还不存在"的作用域 → 整个 IIFE 抛异常，
# 触摸桥静默失效，而当时所有门禁都是绿的。这两条就是防它。
check "xsj_screen 桥存在（坐标换算依赖它）" grep -q 'xsj_screen'    "$TMP"
check "__xsjToCanvas 存在（坐标换算函数）"   grep -q '__xsjToCanvas' "$TMP"
rm -f "$TMP"

# wasm 与留痕一致（deploy.sh 已验，这里再独立确认一次）
LOCAL_WASM="$ROOT/target/wasm32-unknown-unknown/release/xsj.wasm"
[ -f "$LOCAL_WASM" ] || LOCAL_WASM="$ROOT/web/xsj.wasm"
if [ -f "$LOCAL_WASM" ]; then
  LIVE_MD5=$("${CURL[@]}" "$URL"xsj.wasm | md5sum | cut -d' ' -f1)
  LOCAL_MD5=$(md5sum "$LOCAL_WASM" | cut -d' ' -f1)
  check "线上 wasm == 本地 wasm（$LOCAL_MD5）" test "$LIVE_MD5" = "$LOCAL_MD5"
else
  say "（跳过 wasm 比对：找不到本地 wasm）"
fi

printf '\n[live-smoke] ok=%d fail=%d → %s\n' "$ok" "$bad" "$([ "$bad" -eq 0 ] && echo PASS || echo FAIL)"
[ "$bad" -eq 0 ]
