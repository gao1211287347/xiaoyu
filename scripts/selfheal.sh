#!/usr/bin/env bash
# /sj 自愈：线上非 200 或 wasm 尺寸不一致 → 自动重跑 deploy.sh --skip-build；仍失败只打印诊断。
# 纪律：不重启宝塔面板、不动 nginx 全局配置、不删任何东西、不产生日志文件。
# 用法: bash scripts/selfheal.sh [--force]   (--force 无视检查直接部署一次)
set -uo pipefail

ROOT="/root/workspace/xsj"
SCRIPTS="$ROOT/scripts"
LOCAL_WASM="$ROOT/target/wasm32-unknown-unknown/release/xsj.wasm"
PUBLIC_URL="https://iqiv.cn/sj/"
WASM_URL="${PUBLIC_URL}xsj.wasm"

FORCE=0
[ "${1:-}" = "--force" ] && FORCE=1

say() { printf '[selfheal %s] %s\n' "$(date +%H:%M:%S)" "$*"; }
# curl 失败时 -w 仍打印 000，别用 `|| echo 000`（会拼成 000000）
code() { local c; c=$(curl -s -o /dev/null -w '%{http_code}' --max-time 25 "$1" 2>/dev/null) || c=000; printf '%s' "${c:-000}"; }

probe() {   # 输出 "PAGE WASM_CODE BYTES"
  local p w b
  p="$(code "$PUBLIC_URL")"
  w="$(code "$WASM_URL")"
  b=0
  [ "$w" = "200" ] && b="$(curl -s --max-time 90 "$WASM_URL" 2>/dev/null | wc -c | tr -d ' ')"
  printf '%s %s %s' "$p" "$w" "$b"
}

LOCAL_BYTES=0
[ -s "$LOCAL_WASM" ] && LOCAL_BYTES="$(stat -c%s "$LOCAL_WASM")"

read -r PAGE WCODE RBYTES <<<"$(probe)"
say "巡检: page=${PAGE} wasm=${WCODE}/${RBYTES}B local=${LOCAL_BYTES}B"

NEED=0; REASON=""
if [ "$FORCE" -eq 1 ]; then
  NEED=1; REASON="--force"
elif [ "$PAGE" != "200" ]; then
  NEED=1; REASON="页面非200(${PAGE})"
elif [ "$WCODE" != "200" ] || [ "$RBYTES" = "0" ]; then
  NEED=1; REASON="wasm不可下载(${WCODE})"
elif [ "$LOCAL_BYTES" != "0" ] && [ "$RBYTES" != "$LOCAL_BYTES" ]; then
  NEED=1; REASON="wasm尺寸不一致(线上${RBYTES} 本地${LOCAL_BYTES})"
fi

if [ "$NEED" -eq 0 ]; then
  say "健康，无需操作"
  exit 0
fi

say "触发部署: $REASON"
[ -f "$SCRIPTS/deploy.sh" ] || { say "[FAIL] 找不到 $SCRIPTS/deploy.sh，只上报"; exit 1; }

if bash "$SCRIPTS/deploy.sh" --skip-build 2>&1 | sed 's/^/    /'; then
  say "部署脚本执行完成，开始复核"
else
  say "[WARN] deploy.sh --skip-build 失败（可能是本地 wasm 产物缺失），改走完整构建部署"
  if ! bash "$SCRIPTS/deploy.sh" 2>&1 | sed 's/^/    /'; then
    say "[FAIL] 完整部署也失败，诊断如下（未做任何额外变更）："
    read -r P2 W2 B2 <<<"$(probe)"
    printf '    page=%s wasm=%s(%sB) local_wasm=%sB\n' "$P2" "$W2" "$B2" \
      "$([ -s "$LOCAL_WASM" ] && stat -c%s "$LOCAL_WASM" || echo MISSING)"
    printf '    本地 wasm: %s\n' "$LOCAL_WASM"
    printf '    建议排查: 1) cargo build 报错(见上方 deploy 输出) 2) scripts/verify-page.sh 不通过(它已内置在 deploy 里)'\n
    printf '              3) 服务器磁盘/sshd 抖动 4) nginx conf 是否被面板改写\n'
    exit 1
  fi
fi

read -r P3 W3 B3 <<<"$(probe)"
say "复核: page=${P3} wasm=${W3}/${B3}B local=${LOCAL_BYTES}B"
if [ "$P3" = "200" ] && [ "$W3" = "200" ] && \
   { [ "$LOCAL_BYTES" = "0" ] || [ "$B3" = "$LOCAL_BYTES" ]; }; then
  say "自愈成功"
  exit 0
fi
say "[FAIL] 自愈后仍异常，仅上报（未改动面板/nginx 全局）"
exit 1
