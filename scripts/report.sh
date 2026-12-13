#!/usr/bin/env bash
# 快速巡检报告：线上状态 + 版本 + 体积 + 磁盘 + STATUS 最近 5 行。一次跑完，全部 stdout，无日志文件。
# 用法: bash scripts/report.sh            # 完整
#       bash scripts/report.sh --no-ssh   # 不连服务器（只看线上 + 本地）
set -uo pipefail

# 本地凭据（**不入库**）：scripts/deploy.env 里放 XSJ_DEPLOY_PASS / XSJ_DEPLOY_HOST / XSJ_LIVE_IP 等
# 没有这个文件就退回读环境变量；两者都没有就报错退出（见下面的 :? 检查）
if [ -z "${XSJ_DEPLOY_HOST:-}" ] && [ -f "$(dirname "$0")/deploy.env" ]; then
  # shellcheck disable=SC1091
  . "$(dirname "$0")/deploy.env"
fi

ROOT="/root/workspace/xsj"
LOCAL_WASM="$ROOT/target/wasm32-unknown-unknown/release/xsj.wasm"
LOCAL_HTML="$ROOT/web/index.html"
PUBLIC_URL="https://iqiv.cn/sj/"
SERVER_HOST="${XSJ_DEPLOY_HOST:?需要环境变量 XSJ_DEPLOY_HOST（部署服务器地址）}"; SERVER_PORT="51453"; SERVER_USER="root"
REMOTE_DIR="/www/wwwroot/ascv.cn/sj"
SSH_OPTS=(-o StrictHostKeyChecking=no -o ConnectTimeout=12 -o ServerAliveInterval=10)
export SSHPASS="${XSJ_DEPLOY_PASS:?需要环境变量 XSJ_DEPLOY_PASS（服务器密码）；本仓库不保存任何凭据}"
NO_SSH=0; [ "${1:-}" = "--no-ssh" ] && NO_SSH=1

hr() { printf '%s\n' "------------------------------------------------------------"; }
row() { printf '%-12s %s\n' "$1" "$2"; }
hum() { awk -v b="${1:-0}" 'BEGIN{ if(b>=1048576) printf "%.2f MB", b/1048576; else if(b>=1024) printf "%.0f KB", b/1024; else printf "%d B", b }'; }

TMPH="$(mktemp /tmp/xsj-report.XXXXXX.html)"
TMPW="$(mktemp /tmp/xsj-report.XXXXXX.wasm)"
trap 'rm -f "$TMPH" "$TMPW"' EXIT

# ---------- 线上 ----------
CODE=$(curl -s -o "$TMPH" -w '%{http_code}' --max-time 25 "$PUBLIC_URL" 2>/dev/null || echo 000)
[ "$CODE" = "200" ] || { sleep 2; CODE=$(curl -s -o "$TMPH" -w '%{http_code}' --max-time 25 "$PUBLIC_URL" 2>/dev/null || echo 000); }
HTML_B=$(stat -c%s "$TMPH" 2>/dev/null || echo 0)
BUILD=$(sed -n "s/.*var BUILD = '\([^']*\)'.*/\1/p" "$TMPH" 2>/dev/null | head -1)
[ -n "${BUILD:-}" ] || BUILD=$(grep -o 'mq_js_bundle.js?v=[A-Za-z0-9._-]*' "$TMPH" 2>/dev/null | head -1 | sed 's/.*?v=//')
[ -n "${BUILD:-}" ] || BUILD="(unknown)"

WCODE=$(curl -s -o "$TMPW" -w '%{http_code}' --max-time 90 "${PUBLIC_URL}xsj.wasm" 2>/dev/null || echo 000)
W_B=$(stat -c%s "$TMPW" 2>/dev/null || echo 0)
W_MD5=$(md5sum "$TMPW" 2>/dev/null | awk '{print $1}')
W_CT=$(curl -sI --max-time 25 "${PUBLIC_URL}xsj.wasm" 2>/dev/null | tr -d '\r' | awk -F': ' 'tolower($1)=="content-type"{print $2}' | tail -1)
# gzip 线上传输体积（手机首屏真实流量）
W_GZ=$(curl -s -o /dev/null --max-time 90 -H 'Accept-Encoding: gzip' -w '%{size_download}' "${PUBLIC_URL}xsj.wasm" 2>/dev/null || echo 0)
JS_CODE=$(curl -s -o /dev/null -w '%{http_code}' --max-time 25 "${PUBLIC_URL}mq_js_bundle.js" 2>/dev/null || echo 000)

# ---------- 本地 ----------
L_B=0; L_MD5="-"
if [ -s "$LOCAL_WASM" ]; then L_B=$(stat -c%s "$LOCAL_WASM"); L_MD5=$(md5sum "$LOCAL_WASM" | awk '{print $1}'); fi
L_HTML_B=$(stat -c%s "$LOCAL_HTML" 2>/dev/null || echo 0)
L_DISK_G=$(df -Pk / | awk 'NR==2{printf "%d", $4/1024/1024}')
L_MEM_M=$(awk '/^MemAvailable:/{printf "%d", $2/1024}' /proc/meminfo)
TARGET_G=$(( $(du -sk "$ROOT/target" 2>/dev/null | awk '{print $1+0}') / 1024 / 1024 ))

echo "===== /sj 巡检报告 $(date '+%m-%d %H:%M:%S') ====="
hr
row "线上" "$PUBLIC_URL  HTTP ${CODE}"
row "版本" "${BUILD}   (本地 target 无 stamp, 以线上 HTML 为准)"
row "HTML" "线上 $(hum "$HTML_B") / 本地 $(hum "$L_HTML_B")"
if [ "$WCODE" = "200" ] && [ "${L_B}" != "0" ] && [ "$W_MD5" = "$L_MD5" ]; then
  WASM_SYNC="一致 md5 ${L_MD5:0:10}"
elif [ "${W_B}" = "${L_B}" ]; then
  WASM_SYNC="字节一致但 md5 不同（本地有未部署的新构建 → 跑 deploy.sh 同步）"
else
  WASM_SYNC="不一致（线上 ${W_B}B vs 本地 ${L_B}B）"
fi
row "wasm" "线上 $(hum "$W_B") (gzip 传输 $(hum "${W_GZ:-0}"), 压缩率 $(awk -v g="${W_GZ:-0}" -v b="${W_B:-1}" 'BEGIN{if(b>0)printf "%.0f%%", g/b*100; else print "?"}'))"
row "wasm 同步" "${WASM_SYNC}   content-type=${W_CT:-none}"
row "loader js" "HTTP ${JS_CODE}"
hr
row "本地磁盘" "剩 ${L_DISK_G}G  | 可用内存 ${L_MEM_M}MB  | target ${TARGET_G}G"

if [ "$NO_SSH" -eq 1 ]; then
  row "服务器" "(已跳过 --no-ssh)"
else
  SRV=$(sshpass -e ssh "${SSH_OPTS[@]}" -p "$SERVER_PORT" "$SERVER_USER@$SERVER_HOST" '
FREE=$(df -Pk / | awk "NR==2{printf \"%d\", \$4/1024}"); DIR=$(du -sk '"$REMOTE_DIR"' 2>/dev/null | awk "{printf \"%d\", \$1/1024}")
LOG=$(du -sk /www/wwwlogs 2>/dev/null | awk "{printf \"%d\", \$1/1024}")
N=$(ls '"$REMOTE_DIR"' 2>/dev/null | wc -l | tr -d " ")
LOAD=$(awk "{print \$1}" /proc/loadavg)
echo "free=${FREE} dir=${DIR} log=${LOG} files=${N} load=${LOAD}"
' 2>/dev/null)
  if [ -z "$SRV" ]; then
    row "服务器" "SSH 不可达"
  else
    eval "$SRV" 2>/dev/null || true
    row "服务器" "磁盘剩 ${free:-?}MB  | /sj ${dir:-?}MB (${files:-?} 个文件) | wwwlogs ${log:-?}MB | load ${load:-?}"
  fi
fi
hr
echo "STATUS.md 最近 5 行:"
tail -5 "$ROOT/STATUS.md" 2>/dev/null | sed 's/^/  /' || echo "  (无 STATUS.md)"
hr
# 一句话结论
if [ "$CODE" = "200" ] && [ "$WCODE" = "200" ] && [ "${L_B}" != "0" ] && [ "$W_MD5" = "$L_MD5" ]; then
  echo "结论: OK — 线上可访问，wasm 与本地一致，可直接交付"
  exit 0
fi
echo "结论: 需处理 — 见上（线上 HTTP=${CODE}, wasm HTTP=${WCODE}, 同步=${WASM_SYNC}）"
exit 1
