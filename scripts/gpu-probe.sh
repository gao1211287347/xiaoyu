#!/usr/bin/env bash
# 真机 GPU 能力基线探测：把 scripts/gpu-probe.html 临时部署到 /sj/_gpuprobe.html，
# 手机用 MCP 打开读结果；读完 --cleanup 立刻删除（不在服务器留探针文件）。
#
# 用法:
#   bash scripts/gpu-probe.sh --deploy      # 上传探针页，打印手机 URL
#   bash scripts/gpu-probe.sh --cleanup     # 删除服务器上的探针页
#   bash scripts/gpu-probe.sh --url         # 只打印 URL（不部署）
#   bash scripts/gpu-probe.sh --store <文件>  # 把读回的文本存成 docs/device-probe-raw.txt
#
# 纪律：无日志炸弹（探针页本身 <16KB，全程无 chrome），不装任何东西到手机。
set -uo pipefail

# 本地凭据（**不入库**）：scripts/deploy.env 里放 XSJ_DEPLOY_PASS / XSJ_DEPLOY_HOST / XSJ_LIVE_IP 等
# 没有这个文件就退回读环境变量；两者都没有就报错退出（见下面的 :? 检查）
if [ -z "${XSJ_DEPLOY_HOST:-}" ] && [ -f "$(dirname "$0")/deploy.env" ]; then
  # shellcheck disable=SC1091
  . "$(dirname "$0")/deploy.env"
fi

ROOT="/root/workspace/xsj"
SRC="$ROOT/scripts/gpu-probe.html"
DOCS="$ROOT/docs"
SERVER_HOST="${XSJ_DEPLOY_HOST:?需要环境变量 XSJ_DEPLOY_HOST（部署服务器地址）}"; SERVER_PORT="51453"; SERVER_USER="root"
REMOTE_DIR="/www/wwwroot/ascv.cn/sj"
REMOTE_NAME="_gpuprobe.html"
PUBLIC="https://iqiv.cn/sj/$REMOTE_NAME"
SSH_OPTS=(-o StrictHostKeyChecking=no -o ConnectTimeout=20 -o ServerAliveInterval=10)
export SSHPASS="${XSJ_DEPLOY_PASS:?需要环境变量 XSJ_DEPLOY_PASS（服务器密码）；本仓库不保存任何凭据}"

say() { printf '[gpu-probe] %s\n' "$*"; }
die() { printf '[gpu-probe][FAIL] %s\n' "$*" >&2; exit 2; }

mkdir -p "$DOCS"

do_deploy() {
  [ -f "$SRC" ] || die "缺少 $SRC"
  local bytes; bytes=$(stat -c%s "$SRC")
  [ "$bytes" -lt 65536 ] || die "探针页过大（${bytes}B），拒绝上传"
  say "上传探针页（${bytes}B）→ ${REMOTE_DIR}/${REMOTE_NAME}"
  sshpass -e scp "${SSH_OPTS[@]}" -P "$SERVER_PORT" "$SRC" \
    "$SERVER_USER@$SERVER_HOST:/tmp/$REMOTE_NAME" >/dev/null || die "scp 失败"
  sshpass -e ssh "${SSH_OPTS[@]}" -p "$SERVER_PORT" "$SERVER_USER@$SERVER_HOST" "
    set -e
    install -m 644 /tmp/$REMOTE_NAME '$REMOTE_DIR/$REMOTE_NAME'
    rm -f /tmp/$REMOTE_NAME
    chown www:www '$REMOTE_DIR/$REMOTE_NAME'
    echo '[remote] installed:' \$(stat -c%s '$REMOTE_DIR/$REMOTE_NAME') 'bytes'
  " || die "远端安装失败"
  local code; code=$(curl -s -o /dev/null -w '%{http_code}' --max-time 25 "$PUBLIC" || echo 000)
  say "线上状态码: $code"
  [ "$code" = "200" ] || die "探针页不可访问（$code）"
  say "手机打开这个 URL：$PUBLIC"
}

do_cleanup() {
  say "删除服务器探针页 ..."
  sshpass -e ssh "${SSH_OPTS[@]}" -p "$SERVER_PORT" "$SERVER_USER@$SERVER_HOST" \
    "rm -f '$REMOTE_DIR/$REMOTE_NAME' && echo '[remote] removed' && ls '$REMOTE_DIR' | head -20" \
    || die "清理失败（请人工 rm -f $REMOTE_DIR/$REMOTE_NAME）"
  local code; code=$(curl -s -o /dev/null -w '%{http_code}' --max-time 20 "$PUBLIC" || echo 000)
  say "清理后状态码: $code（应为 200 走 index 兜底或 404）"
}

do_store() {
  local f="${1:-}"
  [ -f "${f:-}" ] || die "用法: --store <读回的文本文件>"
  local dst="$DOCS/device-probe-raw-$(date +%m%d-%H%M).txt"
  local max=$((256*1024))                     # 单文件 256KB 上限（探针输出就几 KB，防意外撑大）
  if [ "$(stat -c%s "$f")" -gt "$max" ]; then
    head -c "$max" "$f" > "$dst"
    say "输入超 256KB，已截断保存"
  else
    cp -f "$f" "$dst"
  fi
  ls -1t "$DOCS"/device-probe-raw-*.txt 2>/dev/null | tail -n +6 | xargs -r rm -f   # 只留最近 5 份
  say "已存: $dst（$(stat -c%s "$dst")B）"
  say "把它整理进 docs/DEVICE_PROBE.md 的表格，然后 bash scripts/gpu-probe.sh --cleanup"
}

case "${1:---deploy}" in
  --deploy)  do_deploy ;;
  --cleanup) do_cleanup ;;
  --url)     say "$PUBLIC" ;;
  --store)   do_store "${2:-}" ;;
  -h|--help) sed -n '2,18p' "$0" ;;
  *) die "未知参数: $1（--deploy | --cleanup | --url | --store <file>）" ;;
esac
