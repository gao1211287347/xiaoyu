#!/usr/bin/env bash
# 部署 /sj (Rust+macroquad wasm 游戏) 到 https://iqiv.cn/sj/
# 可重复执行；失败会整轮重跑（幂等）；不在服务器留大文件。
#
# 用法: bash scripts/deploy.sh [--skip-build] [--no-nginx] [--retry-whole=N]
#   --retry-whole=N   整轮失败自动重跑，最多 N 轮（默认 2；1=不重跑）
#   XSJ_PUBLIC_URL    覆盖校验用的公网地址（演练链路抖动：指向不可解析域名）
#   XSJ_DEPLOY_FAST=1 演练用：把退避压到 0（重试次数不变，只是为了跑得快）
#
# 失败口径（别再混淆！）：
#   NETWORK_FLAKY     连接超时/DNS/000/5xx —— 重试或整轮重跑通常就能好
#   CONTENT_MISMATCH  拿到 200 但字节/md5/构建戳不对 —— 真要人看
#   包已上传成功、只是校验阶段抖动 → 不回滚、不报部署失败，打 WARN + 仍写 last-deploy.json
set -euo pipefail

# 本地凭据（**不入库**）：`scripts/deploy.env` 里放 XSJ_DEPLOY_PASS / XSJ_DEPLOY_HOST 等。
# 公开仓库里不保存任何凭据；本机部署靠这个文件或环境变量。
HERE="$(cd "$(dirname "$0")" && pwd)"
if [ -f "$HERE/deploy.env" ]; then . "$HERE/deploy.env"; fi

ROOT="/root/workspace/xsj"
WEB="$ROOT/web"
SERVER_HOST="${XSJ_DEPLOY_HOST:?需要环境变量 XSJ_DEPLOY_HOST（部署服务器地址）}"
SERVER_PORT="${XSJ_DEPLOY_PORT:-22}"
SERVER_USER="${XSJ_DEPLOY_USER:-root}"
REMOTE_DIR="/www/wwwroot/ascv.cn/sj"
REMOTE_TGZ="/tmp/sj-deploy.tgz"
PUBLIC_URL="${XSJ_PUBLIC_URL:-https://iqiv.cn/sj/}"
SSH_OPTS=(-o StrictHostKeyChecking=no -o ConnectTimeout=20 -o ServerAliveInterval=15)

ORIG_ARGS=("$@")          # 整轮重跑要原样带上参数（下面解析会吃掉 $@）
SKIP_BUILD=0
NO_NGINX=0
RETRY_WHOLE=2
while [ $# -gt 0 ]; do
  case "$1" in
    --skip-build)    SKIP_BUILD=1 ;;
    --no-nginx)      NO_NGINX=1 ;;
    --retry-whole=*) RETRY_WHOLE="${1#*=}" ;;
    --retry-whole)   shift; RETRY_WHOLE="${1:-2}" ;;
    *) echo "未知参数: $1" >&2; exit 2 ;;
  esac
  shift
done
case "${RETRY_WHOLE:-2}" in ''|*[!0-9]*) echo "--retry-whole 必须是正整数: ${RETRY_WHOLE}" >&2; exit 2 ;; esac

log()  { printf '[deploy] %s\n' "$*"; }
die()  { printf '[deploy][FAIL] %s\n' "$*" >&2; exit 1; }
warn() { printf '[deploy][WARN] %s\n' "$*" >&2; }
netw() { printf '[deploy][NETWORK_FLAKY] %s\n' "$*" >&2; }
cmiss(){ printf '[deploy][CONTENT_MISMATCH] %s\n' "$*" >&2; }

export SSHPASS="${XSJ_DEPLOY_PASS:?需要环境变量 XSJ_DEPLOY_PASS（服务器密码）；本仓库不保存任何凭据}"
command -v sshpass >/dev/null || die "缺少 sshpass"
command -v curl    >/dev/null || die "缺少 curl"

# 网络抖一下不该让部署整体失败：ssh/scp 各 3 次尝试，失败后指数退避 3s / 8s / 20s（远端脚本均幂等）
BACKOFF=(3 8 20)
# 演练/验收用：XSJ_DEPLOY_FAST=1 把退避压到 0（重试次数不变，节省 4 分钟）
[ "${XSJ_DEPLOY_FAST:-0}" = "1" ] && BACKOFF=(0 0 0)
NET_TRIES=4                      # 每个"内容校验"项各自重试 4 次（退避 3/8/20s）
rscp() { # <本地> <远端路径>
  local i
  for i in 1 2 3; do
    sshpass -e scp "${SSH_OPTS[@]}" -P "$SERVER_PORT" "$1" "$SERVER_USER@$SERVER_HOST:$2" >/dev/null 2>&1 && return 0
    if [ "$i" -lt 3 ]; then
      log "scp 失败（第 $i/3 次），${BACKOFF[$((i-1))]}s 后重试 ..." >&2
      sleep "${BACKOFF[$((i-1))]}"
    fi
  done
  return 1
}
rssh() { # <远端命令>（远端输出照常进 stdout，重试日志走 stderr，便于命令替换取纯输出）
  local i
  for i in 1 2 3; do
    sshpass -e ssh "${SSH_OPTS[@]}" -p "$SERVER_PORT" "$SERVER_USER@$SERVER_HOST" "$1" && return 0
    if [ "$i" -lt 3 ]; then
      log "ssh 失败（第 $i/3 次），${BACKOFF[$((i-1))]}s 后重试 ..." >&2
      sleep "${BACKOFF[$((i-1))]}"
    fi
  done
  return 1
}

# ---------- 0. 整轮重试（每步都幂等，抖动时重跑一轮最省事） ----------
if [ "${XSJ_DEPLOY_INNER:-0}" != "1" ] && [ "${RETRY_WHOLE:-2}" -gt 1 ]; then
  _attempt=0
  while [ "$_attempt" -lt "$RETRY_WHOLE" ]; do
    _attempt=$((_attempt+1))
    log "===== 第 ${_attempt}/${RETRY_WHOLE} 轮部署 ====="
    _rc=0
    XSJ_DEPLOY_INNER=1 bash "$0" "${ORIG_ARGS[@]}" || _rc=$?
    # 0=成功（含"已部署未确认"的 WARN）；其它=真失败
    [ "$_rc" -eq 0 ] && exit 0
    if [ "$_attempt" -lt "$RETRY_WHOLE" ]; then
      warn "整轮失败（rc=$_rc，第 ${_attempt}/${RETRY_WHOLE} 轮），${BACKOFF[1]:-8}s 后整轮重跑"
      sleep "${BACKOFF[1]:-8}"
    fi
  done
  die "整轮重跑 ${RETRY_WHOLE} 轮仍失败（看上面每轮的分类：NETWORK_FLAKY 继续重试，CONTENT_MISMATCH 必须先修内容）"
fi

STAGE="$(mktemp -d /tmp/xsj-stage.XXXXXX)"
LOCAL_TGZ="$(mktemp /tmp/xsj-deploy.XXXXXX.tgz)"
LIVE_HTML="$(mktemp /tmp/xsj-live.XXXXXX.html)"
LIVE_WASM="$(mktemp /tmp/xsj-wasm.XXXXXX.bin)"
cleanup() {
  rm -rf "$STAGE" "$LOCAL_TGZ" "$LIVE_HTML" "$LIVE_WASM"
  # 远端临时包清理（尽力而为，不因失败中断）
  sshpass -e ssh "${SSH_OPTS[@]}" -p "$SERVER_PORT" "$SERVER_USER@$SERVER_HOST" \
    "rm -f $REMOTE_TGZ" >/dev/null 2>&1 || true
}
trap cleanup EXIT

# ---------- 1. 构建 ----------
WASM="$ROOT/target/wasm32-unknown-unknown/release/xsj.wasm"
if [ "$SKIP_BUILD" -eq 0 ]; then
  log "构建 wasm ..."
  ( cd "$ROOT" && PATH="$HOME/.cargo/bin:$PATH" cargo build --release --target wasm32-unknown-unknown ) \
    || die "cargo build 失败（本地构建有问题，未做任何远端变更）"
else
  log "跳过构建（--skip-build）"
fi
[ -s "$WASM" ] || die "wasm 不存在或为空: $WASM"
# 同步给本地 `web/`（`python3 -m http.server -d web` 与 e2e 都读这份）——
# 早先不同步过，结果本地起服务验的还是上一次的 wasm（2026-12-14 踩到）。
cp -f "$WASM" "$ROOT/web/xsj.wasm"
LOCAL_BYTES="$(stat -c%s "$WASM")"
# 本地 wasm md5：校验与留痕都要用（之前只有定义 REMOTE_*，set -u 下会直接报 unbound）
LOCAL_WASM_MD5="$(md5sum "$WASM" | awk '{print $1}')"
log "wasm 体积: ${LOCAL_BYTES} 字节"

# ---------- 1.4 页面自检（关键绑定/插件必须在）----------
# 单测门禁：**红着的树不许上线**（2026-12-07 教训：某次 cargo test 恰好红着，
# wasm 构建是绿的，deploy.sh 一路放过，线上跑的是"测试没通过"的代码）。
# 单测 ~1 秒，成本可忽略。
( cd "$ROOT" && PATH="$HOME/.cargo/bin:$PATH" cargo test --release ) \
  || die "cargo test 失败（有测试红着，拒绝部署）"

if [ -f "$ROOT/scripts/verify-page.sh" ]; then
  if ! bash "$ROOT/scripts/verify-page.sh" "$ROOT/web/index.html"; then
    die "页面自检失败：index.html 缺关键绑定/插件，拒绝部署"
  fi
fi

# JS 门禁：内联脚本语法 + 关键桥标识 + 运行期顺序（`io.env.*` 必须在插件注册之后）。
# 2026-12-13 我写坏过一次触摸桥，而 cargo test / verify-page / stress 全绿 —— 这条就是补那个洞。
if [ -f "$ROOT/scripts/js-check.sh" ]; then
  if ! bash "$ROOT/scripts/js-check.sh"; then
    die "JS 自检失败：index.html 内联脚本有语法错误/桥标识缺失/顺序不对，拒绝部署"
  fi
fi

# ---------- 1.5 bundle 补丁（幂等）----------
if [ -f "$ROOT/scripts/patch-bundle.mjs" ]; then
  node "$ROOT/scripts/patch-bundle.mjs" || log "bundle 补丁跳过"
fi

# ---------- 2. staging ----------
STAMP="$(date +%m%d-%H%M%S)"
if git -C "$ROOT" rev-parse --short HEAD >/dev/null 2>&1; then
  STAMP="$STAMP-$(git -C "$ROOT" rev-parse --short HEAD)"
fi
log "build stamp: $STAMP"

cp -f "$WASM" "$STAGE/xsj.wasm"
[ -s "$STAGE/xsj.wasm" ] || die "staging 中 wasm 拷贝失败"
[ -f "$WEB/index.html" ] || die "缺少 $WEB/index.html"
[ -s "$WEB/mq_js_bundle.js" ] || die "缺少 $WEB/mq_js_bundle.js"
cp -f "$WEB/index.html" "$STAGE/index.html"
cp -f "$WEB/mq_js_bundle.js" "$STAGE/mq_js_bundle.js"
# 任意其他静态资源（favicon/图标/字体）一并带上
for f in "$WEB"/*; do
  b="$(basename "$f")"
  case "$b" in
    index.html|mq_js_bundle.js|nginx-sj.conf) continue ;;
    *.orig.js|*.bak|*.bak-*|*.md|*.txt|*.swp|*.tmp) log "跳过非发布文件: $b"; continue ;;
  esac
  cp -rf "$f" "$STAGE/$b"
done
# 账号系统的 open_basedir 靠 web/api/.user.ini 补第三路径（/www/wwwroot/xsj_private/）；
# 全量重装时少了它 → PHP 打不开 DB → 登录/存档全挂，要等 user_ini.cache_ttl(300s) 才恢复。
# 注意（实测结论）：上面 `cp -rf` 拷的是**目录** api/，`cp -r` 会带上目录内的点文件，
# 所以它其实一直进包了（`tar tzf | grep 'api/.user.ini$'` → ./api/.user.ini）。
# 这里显式再拷一次是为了"万一以后有人把循环改成只 glob 文件"时不静默丢文件；
# 真正的硬保证是打包后的门禁（见下）。
mkdir -p "$STAGE/api"
if [ -f "$WEB/api/.user.ini" ]; then
  cp -f "$WEB/api/.user.ini" "$STAGE/api/.user.ini"
  log "api/.user.ini 已打入包（open_basedir 第三路径）"
else
  warn "本地缺 $WEB/api/.user.ini —— 打包门禁会拦住，账号系统需要它"
fi
# 游戏资源（字体/贴图）随包发布
if [ -d "$ROOT/assets" ]; then
  cp -rf "$ROOT/assets" "$STAGE/assets"
  log "assets: $(du -sh "$ROOT/assets" | cut -f1)"
fi
# 版本号击穿：把 __BUILD__ 换成时间戳+commit
sed -i "s/__BUILD__/$STAMP/g" "$STAGE/index.html"
grep -q "$STAMP" "$STAGE/index.html" || die "index.html 版本号替换失败"
# version.json：开场 logo 页读它显示版本号（读不到时代码里容错省略，但还是要有）。
# **只写打包目录 $STAGE，绝不写 web/**（web 是源码目录，写了会污染工作树）。
printf '{"version":"%s"}' "$STAMP" > "$STAGE/version.json"
log "version.json: $(cat "$STAGE/version.json")"
chmod -R a+rX "$STAGE"
find "$STAGE" -type f -exec chmod 644 {} +
find "$STAGE" -type d -exec chmod 755 {} +

tar czf "$LOCAL_TGZ" -C "$STAGE" .
TGZ_BYTES="$(stat -c%s "$LOCAL_TGZ")"
log "打包完成: ${TGZ_BYTES} 字节"
# 硬门禁：包内必须有 api/.user.ini。宁可部署失败，也不要"看起来成功但少文件"。
# 先把清单读进变量再 grep：直接 `tar tzf | grep -q` 在 pipefail 下会因 grep 提前退出
# 触发 tar 的 SIGPIPE(141)，把"文件其实在"误判成"缺文件"。
TAR_LIST="$(tar tzf "$LOCAL_TGZ")"
if ! printf '%s\n' "$TAR_LIST" | grep -E '(^|/)api/\.user\.ini$' >/dev/null; then
  die "包内缺少 api/.user.ini（open_basedir 会失效，账号系统登录/存档全挂）"
fi
log "包内自检: api/.user.ini 存在"
# version.json 是"可有可无"（代码容错），这里只提示不拦，避免它挡住整次部署
printf '%s\n' "$TAR_LIST" | grep -E '(^|/)version\.json$' >/dev/null \
  && log "包内自检: version.json 存在" \
  || warn "包内没有 version.json（logo 页会省略版本号，不阻断部署）"
[ "$TGZ_BYTES" -lt 8000000 ] || die "部署包 >8MB（${TGZ_BYTES}），拒绝上传以保护服务器磁盘"

# ---------- 3. 上传 ----------
log "上传到服务器 ${SERVER_USER}@${SERVER_HOST}:${REMOTE_TGZ} ..."
rscp "$LOCAL_TGZ" "$REMOTE_TGZ" || die "scp 上传失败（3 次尝试 + 退避重试后仍失败）"

# 上传完整性：字节数 + md5 双校验，防止网络抖动传成半截包后被解压进生产目录
LOCAL_TGZ_MD5="$(md5sum "$LOCAL_TGZ" | awk '{print $1}')"
REMOTE_TGZ_INFO="$(rssh "md5sum $REMOTE_TGZ 2>/dev/null | awk '{print \$1}'; stat -c%s $REMOTE_TGZ 2>/dev/null")" || die "远端无法读取上传包信息"
REMOTE_TGZ_MD5="$(printf '%s\n' "$REMOTE_TGZ_INFO" | sed -n 1p | tr -d '\r')"
REMOTE_TGZ_BYTES="$(printf '%s\n' "$REMOTE_TGZ_INFO" | sed -n 2p | tr -d '\r')"
[ "$REMOTE_TGZ_BYTES" = "$TGZ_BYTES" ] || die "上传包字节不一致: 本地 $TGZ_BYTES / 远端 ${REMOTE_TGZ_BYTES:-?}"
[ "$REMOTE_TGZ_MD5" = "$LOCAL_TGZ_MD5" ] || die "上传包 md5 不一致: 本地 $LOCAL_TGZ_MD5 / 远端 ${REMOTE_TGZ_MD5:-?}"
log "上传校验通过（${TGZ_BYTES} 字节, md5 ${LOCAL_TGZ_MD5:0:8}）"

# ---------- 4. nginx（仅 /sj 独立 conf） ----------
if [ "$NO_NGINX" -eq 0 ]; then
  log "同步 /sj nginx 配置 ..."
  rscp "$ROOT/scripts/nginx-sj.conf" "/tmp/sj-nginx.conf" || die "scp nginx conf 失败"
  rssh '
set -e
EXT=/www/server/panel/vhost/nginx/extension/ascv.cn
DST=$EXT/sj-static.conf
mkdir -p "$EXT"
BAK=""
if [ -f "$DST" ]; then
  if cmp -s /tmp/sj-nginx.conf "$DST"; then
    echo "[nginx] conf 无变化，跳过 reload"
    rm -f /tmp/sj-nginx.conf
    exit 0
  fi
  BAK="$DST.bak-$(date +%m%d-%H%M)"
  cp -f "$DST" "$BAK"
  echo "[nginx] 旧 conf 备份: $BAK"
fi
install -m 644 /tmp/sj-nginx.conf "$DST"
rm -f /tmp/sj-nginx.conf
# 注意：nginx -t 的退出码不能被管道吞掉，这里显式判定
if NGXOUT=$(/www/server/nginx/sbin/nginx -t 2>&1); then
  echo "$NGXOUT" | tail -2
  /www/server/nginx/sbin/nginx -s reload
  echo "[nginx] reload OK (conf=$DST${BAK:+ backup=$BAK})"
else
  echo "$NGXOUT" | tail -6
  echo "[nginx][FAIL] nginx -t 不通过，回滚"
  if [ -n "$BAK" ]; then cp -f "$BAK" "$DST"; else rm -f "$DST"; fi
  exit 1
fi' || die "远端 nginx 配置步骤失败"
fi

# ---------- 5. 解压到目标目录（ssh 也重试：链路抖一下不该让整轮白跑）----------
log "解压到 $REMOTE_DIR ..."
# 远端 tar 包不在这一步删：重试要能重放（清理由 trap 负责）
if ! rssh "
set -e

# 本地凭据（**不入库**）：scripts/deploy.env 里放 XSJ_DEPLOY_PASS / XSJ_DEPLOY_HOST / XSJ_LIVE_IP 等
# 没有这个文件就退回读环境变量；两者都没有就报错退出（见下面的 :? 检查）
if [ -z "${XSJ_DEPLOY_HOST:-}" ] && [ -f "$(dirname "$0")/deploy.env" ]; then
  # shellcheck disable=SC1091
  . "$(dirname "$0")/deploy.env"
fi
mkdir -p '$REMOTE_DIR'
# 清掉历史遗留的非发布文件（避免把备份/补丁副本暴露到线上）
rm -f '$REMOTE_DIR/mq_js_bundle.orig.js'
tar xzf '$REMOTE_TGZ' -C '$REMOTE_DIR'
chown -R www:www '$REMOTE_DIR'
chmod -R a+rX '$REMOTE_DIR'
chmod 755 '$REMOTE_DIR'
echo '[remote] files:'
ls -la '$REMOTE_DIR'
df -h / | tail -1
"; then
  netw "远端解压/授权失败（ssh 3 次重试均失败，或远端命令报错；包仍在 $REMOTE_TGZ）"
  die "远端解压失败（链路/ssh 抖动，不是内容错误；整轮重跑通常可恢复）"
fi

# ---------- 5.5 账号系统健康检查（**非致命**：账号系统挂了不该阻止静态资源上线）----------
ACA_BODY="$(curl -s -m 10 "${PUBLIC_URL}api/health.php" 2>/dev/null || true)"
if printf '%s' "${ACA_BODY:-}" | grep -E '"ok"[[:space:]]*:[[:space:]]*true' >/dev/null; then
  log "account-api ok"
else
  warn "account-api: $(printf '%s' "${ACA_BODY:-<无响应/超时>}" | head -c 200 | tr '\n' ' ')"
  warn "提示：若错误与 DB_DIR/open_basedir 相关，.user.ini 的 user_ini.cache_ttl=300s，等 5 分钟再试"
fi

# ---------- 6. 严格校验（链路抖动 ≠ 内容错误）----------
log "校验线上（每项单独重试 ${NET_TRIES} 次，退避 ${BACKOFF[0]}/${BACKOFF[1]}/${BACKOFF[2]}s）..."
UPLOADED=1                        # 包已上传且 md5 校验通过，后面只是"确认"
WARN_UNCONFIRMED=0
WARN_LIST=()
HTML_CONFIRMED=0; WASM_CONFIRMED=0; JS_CONFIRMED=0
PLUGIN_N="?"; ID_N="?"; CTYPE="?"
WASM_CODE="000"; JS_CODE="000"; CODE="000"; REMOTE_BYTES=0; REMOTE_WASM_MD5="-"

# 失败分类：把"连不上/超时/000/5xx"和"拿到了但内容不对"分开报
post_fail() {  # $1=NETWORK_FLAKY|CONTENT_MISMATCH  $2=描述   （NETWORK_FLAKY 在已上传时降级为 WARN 并返回 0）
  local kind="$1" msg="$2"
  if [ "$kind" = "NETWORK_FLAKY" ]; then
    netw "$msg"
    if [ "${UPLOADED:-0}" -eq 1 ]; then
      WARN_UNCONFIRMED=1
      WARN_LIST+=("$msg")
      warn "校验抖动，已部署但未确认：$msg"
      return 0
    fi
  else
    cmiss "$msg"
  fi
  return 1
}

# 状态码探测：只在 000 时退避重试，4 次都 000 才回 000
http_code4() {  # $1=url $2=超时秒
  local url="$1" tmo="${2:-25}" i c
  for i in $(seq 1 "$NET_TRIES"); do
    c=$(curl -s -o /dev/null -w '%{http_code}' --max-time "$tmo" "$url" 2>/dev/null) || c="000"
    c=${c:-000}
    [ "$c" != "000" ] && { printf '%s' "$c"; return 0; }
    if [ "$i" -lt "$NET_TRIES" ]; then
      warn "HTTP 探测抖动（第 $i/$NET_TRIES 次 HTTP 000）：$url，${BACKOFF[$((i-1))]}s 后重试"
      sleep "${BACKOFF[$((i-1))]}"
    fi
  done
  printf '000'
}

# 下载：0=ok(200 且非空) 1=4 次都是 000/5xx（链路） 2=拿到非 200（内容/发布）
fetch4() {  # $1=url $2=输出文件 $3=超时秒
  local url="$1" out="$2" tmo="${3:-60}" i c
  for i in $(seq 1 "$NET_TRIES"); do
    c=$(curl -s -o "$out" -w '%{http_code}' --max-time "$tmo" "$url" 2>/dev/null) || c="000"
    c=${c:-000}
    [ "$c" = "200" ] && [ -s "$out" ] && return 0
    case "$c" in
      000|5*)
        if [ "$i" -lt "$NET_TRIES" ]; then
          warn "下载抖动（第 $i/$NET_TRIES 次 HTTP $c）：$url，${BACKOFF[$((i-1))]}s 后重试"
          sleep "${BACKOFF[$((i-1))]}"
        fi ;;
      *) rm -f "$out"; return 2 ;;   # 4xx 等：内容/发布问题，重试没意义
    esac
  done
  rm -f "$out"; return 1
}

# 6.1 首页状态码
CODE=$(http_code4 "$PUBLIC_URL" 25)
if [ "$CODE" != "200" ]; then
  case "$CODE" in
    000|5*) post_fail NETWORK_FLAKY "首页不可用（${NET_TRIES} 次重试仍 HTTP $CODE）: $PUBLIC_URL" \
              || die "首页校验未通过（$CODE）" ;;
    *)      post_fail CONTENT_MISMATCH "首页返回 HTTP $CODE（应 200）: $PUBLIC_URL" \
              || die "首页校验未通过（内容/发布问题，非链路抖动）" ;;
  esac
else
  log "首页 HTTP 200"
fi

# 6.2 线上 HTML：字节 / 构建戳 / 绑定自检（这才是"线上是不是本次产物"的硬证据）
if fetch4 "$PUBLIC_URL" "$LIVE_HTML" 40; then
  LIVE_HTML_BYTES="$(stat -c%s "$LIVE_HTML")"
  STAMPED_BYTES="$(stat -c%s "$STAGE/index.html")"
  if [ "$LIVE_HTML_BYTES" -le 1000 ]; then
    post_fail CONTENT_MISMATCH "线上 index.html 体积异常（${LIVE_HTML_BYTES} 字节）" || die "线上 HTML 异常"
  elif [ "$LIVE_HTML_BYTES" != "$STAMPED_BYTES" ]; then
    post_fail CONTENT_MISMATCH "线上 HTML 与本次产物不一致：线上 ${LIVE_HTML_BYTES}B / 期望 ${STAMPED_BYTES}B（CDN/缓存未刷新？）" || die "线上 HTML 与产物不一致"
  elif ! grep -q -- "$STAMP" "$LIVE_HTML"; then
    post_fail CONTENT_MISMATCH "线上 HTML 里没有本次 build stamp $STAMP（拿到旧文件）" || die "线上是旧文件"
  elif grep -q '__BUILD__' "$LIVE_HTML"; then
    post_fail CONTENT_MISMATCH "线上 HTML 仍含未替换的 __BUILD__ 占位符" || die "线上 HTML 占位符未替换"
  else
    if [ -f "$ROOT/scripts/verify-page.sh" ]; then
      bash "$ROOT/scripts/verify-page.sh" "$LIVE_HTML" \
        || { cmiss "线上 index.html 未通过关键绑定/插件自检（scripts/verify-page.sh）"; die "线上自检不通过"; }
    fi
    PLUGIN_N="$(grep -o 'xsj_[a-z0-9_]*' "$LIVE_HTML" | sort -u | wc -l | tr -d ' ')"
    ID_N="$(grep -o 'id="[a-zA-Z0-9_-]*"' "$LIVE_HTML" | sort -u | wc -l | tr -d ' ')"
    [ "$PLUGIN_N" -ge 10 ] || { cmiss "线上 HTML 的 xsj_* 标识只剩 ${PLUGIN_N} 种（<10），疑似绑定被误删"; die "线上绑定疑似被删"; }
    [ "$ID_N" -ge 20 ]     || { cmiss "线上 HTML 的 id= 元素只剩 ${ID_N} 个（<20），疑似结构被误删"; die "线上结构疑似被删"; }
    HTML_CONFIRMED=1
  fi
else
  _rc=$?
  if [ "$_rc" -eq 2 ]; then
    post_fail CONTENT_MISMATCH "抓取线上 index.html 返回非 200（文件没到位/被拦截）" || die "线上 index.html 不可用"
  else
    post_fail NETWORK_FLAKY "抓取线上 index.html ${NET_TRIES} 次都失败（连接/超时 000）" || true
    LIVE_HTML_BYTES=0; PLUGIN_N="?"; ID_N="?"
  fi
fi

# 6.3 wasm：字节 + md5（一次下载同时判状态码）
if fetch4 "${PUBLIC_URL}xsj.wasm" "$LIVE_WASM" 120; then
  WASM_CODE="200"
  REMOTE_BYTES="$(stat -c%s "$LIVE_WASM")"
  REMOTE_WASM_MD5="$(md5sum "$LIVE_WASM" | awk '{print $1}')"
  if [ "$REMOTE_BYTES" != "$LOCAL_BYTES" ]; then
    post_fail CONTENT_MISMATCH "wasm 字节不一致: 本地 $LOCAL_BYTES / 线上 $REMOTE_BYTES" || die "wasm 字节不一致"
  elif [ "$REMOTE_WASM_MD5" != "$LOCAL_WASM_MD5" ]; then
    post_fail CONTENT_MISMATCH "wasm md5 不一致: 本地 $LOCAL_WASM_MD5 / 线上 $REMOTE_WASM_MD5" || die "wasm md5 不一致"
  else
    WASM_CONFIRMED=1
  fi
else
  _rc=$?
  if [ "$_rc" -eq 2 ]; then
    post_fail CONTENT_MISMATCH "wasm 返回非 200（文件没上传到位/被拦截）" || die "wasm 不可用"
  else
    post_fail NETWORK_FLAKY "wasm ${NET_TRIES} 次重试都连不上（HTTP 000）" || true
  fi
fi

# 6.3b content-type（拿不到只警告；拿到了但不是 application/wasm 是真错）
# 注意 pipefail：curl 失败会让整条管道非 0，在 set -e 下会直接踹掉脚本 —— 这里显式吞掉
CTYPE="$( ( curl -sI --max-time 30 "${PUBLIC_URL}xsj.wasm" || true) 2>/dev/null \
          | tr -d '\r' | awk -F': ' 'tolower($1)=="content-type"{print $2}' | tail -1 )" || CTYPE=""
if [ -z "${CTYPE:-}" ]; then
  post_fail NETWORK_FLAKY "读不到 wasm 的 content-type 响应头（链路抖动）" || true
  CTYPE="<none>"
else
  case "$CTYPE" in
    application/wasm*) : ;;
    *) post_fail CONTENT_MISMATCH "wasm content-type 不是 application/wasm（实际 ${CTYPE}），浏览器会拒绝流式编译" || die "content-type 不对" ;;
  esac
fi

# 6.4 loader js：状态码 + md5
LOCAL_JS_MD5="$(md5sum "$WEB/mq_js_bundle.js" | awk '{print $1}')"
if fetch4 "${PUBLIC_URL}mq_js_bundle.js" "$STAGE/.live-js" 60; then
  JS_CODE="200"
  REMOTE_JS_MD5="$(md5sum "$STAGE/.live-js" | awk '{print $1}')"
  if [ "$REMOTE_JS_MD5" != "$LOCAL_JS_MD5" ]; then
    post_fail CONTENT_MISMATCH "loader js md5 不一致（线上是旧文件）: 本地 $LOCAL_JS_MD5 / 线上 $REMOTE_JS_MD5" || die "loader js 不一致"
  else
    JS_CONFIRMED=1
  fi
  rm -f "$STAGE/.live-js"
else
  _rc=$?
  if [ "$_rc" -eq 2 ]; then
    post_fail CONTENT_MISMATCH "mq_js_bundle.js 返回非 200（文件没到位）" || die "loader js 不可用"
  else
    post_fail NETWORK_FLAKY "mq_js_bundle.js ${NET_TRIES} 次重试都连不上（HTTP 000）" || true
  fi
fi

# 6.5 附带静态资源：每项独立 4 次重试
for f in manifest.json icon-192.png icon-512.png screenfull.js; do
  [ -f "$WEB/$f" ] || continue
  c="$(http_code4 "${PUBLIC_URL}$f" 30)"
  case "$c" in
    200) : ;;
    000|5*) post_fail NETWORK_FLAKY "静态资源 ${f} 不可访问（${NET_TRIES} 次重试仍 HTTP $c）" || true ;;
    *)      post_fail CONTENT_MISMATCH "静态资源 ${f} 返回 HTTP $c（应 200）" || die "静态资源 ${f} 缺失" ;;
  esac
done

# ---------- 7. 部署留痕（供 scripts/check-deploy-freshness.sh 判定"线上是否最新"）----------
# 只要包上传并校验过就写：校验抖动时写 confirmed=false，别让"留痕和线上不一致"。
# 只写 1 个小 JSON（<1KB），失败不影响部署结论。
LOCAL_SHA_FULL="$(sha256sum "$WASM" | awk '{print $1}')"
if [ "$WARN_UNCONFIRMED" -eq 1 ]; then CONFIRMED=false; else CONFIRMED=true; fi
# 抖动原因拼成合法 JSON 数组（空列表必须是 []，不能留尾逗号）
REASONS_JSON="[]"
if [ "${#WARN_LIST[@]}" -gt 0 ]; then
  _rj="$(printf '"%s",' ${WARN_LIST[@]+"${WARN_LIST[@]}"})"
  REASONS_JSON="[${_rj%,}]"
fi
mkdir -p "$ROOT/docs" 2>/dev/null || true
cat > "$ROOT/docs/last-deploy.json" <<JSON || true
{
  "stamp": "$STAMP",
  "built_at": "$(date -d "@$(stat -c %Y "$WASM")" --iso-8601=seconds)",
  "built_at_epoch": $(stat -c %Y "$WASM"),
  "deployed_at": "$(date --iso-8601=seconds)",
  "confirmed": $CONFIRMED,
  "unconfirmed_reasons": $REASONS_JSON,
  "wasm_bytes": $LOCAL_BYTES,
  "wasm_md5": "$LOCAL_WASM_MD5",
  "wasm_sha256": "$LOCAL_SHA_FULL",
  "live_html_bytes": ${LIVE_HTML_BYTES:-0},
  "tgz_bytes": $TGZ_BYTES,
  "url": "$PUBLIC_URL"
}
JSON
if command -v python3 >/dev/null; then
  python3 -c "import json;json.load(open('$ROOT/docs/last-deploy.json'))" 2>/dev/null \
    || warn "last-deploy.json 不是合法 JSON（不影响部署，但新鲜度脚本可能读不到时间戳）"
fi

if [ "$WARN_UNCONFIRMED" -eq 1 ]; then
  printf '\n===== 已部署，但校验阶段抖动，未完全确认 =====\n'
  printf 'URL        : %s（首页 HTTP %s）\n' "$PUBLIC_URL" "$CODE"
  printf 'HTML       : %s 字节, build=%s, 自检=%s\n' "${LIVE_HTML_BYTES:-?}" "$STAMP" "$([ "$HTML_CONFIRMED" -eq 1 ] && echo 通过 || echo 未确认)"
  printf 'wasm       : 本地 %s 字节 md5 %s / 线上 %s（未确认）\n' "$LOCAL_BYTES" "${LOCAL_WASM_MD5:0:12}" "$REMOTE_BYTES"
  printf 'loader js  : HTTP %s, md5=%s\n' "$JS_CODE" "$([ "$JS_CONFIRMED" -eq 1 ] && echo 一致 || echo 未确认)"
  printf '抖动项     : %s\n' "${WARN_LIST[*]:-无}"
  printf '留痕       : docs/last-deploy.json（confirmed=false）\n'
  printf '建议       : 稍后跑 bash scripts/check-deploy-freshness.sh 复核一次即可，不用重新部署\n'
  exit 0
fi

printf '\n===== 部署成功 =====\n'
printf 'URL        : %s (HTTP %s)\n' "$PUBLIC_URL" "$CODE"
printf 'HTML       : %s 字节, build=%s, 自检通过, xsj_* 标识 %s 种 / id= 元素 %s 个\n' "$LIVE_HTML_BYTES" "$STAMP" "$PLUGIN_N" "$ID_N"
printf 'wasm       : %s 字节 md5 %s（本地=线上）, content-type=%s\n' "$REMOTE_BYTES" "${LOCAL_WASM_MD5:0:12}" "$CTYPE"
printf 'loader js  : HTTP %s, md5 %s\n' "$JS_CODE" "${LOCAL_JS_MD5:0:12}"
printf '上传包     : %s 字节 md5 %s（远端已校验）\n' "$TGZ_BYTES" "${LOCAL_TGZ_MD5:0:8}"
printf '远端目录   : %s\n' "$REMOTE_DIR"
printf '包/临时文件: 已清理（本地 staging + %s）\n' "$REMOTE_TGZ"
printf '部署留痕   : docs/last-deploy.json (stamp=%s, wasm=%sB sha=%s)\n' "$STAMP" "$LOCAL_BYTES" "${LOCAL_SHA_FULL:0:12}"
