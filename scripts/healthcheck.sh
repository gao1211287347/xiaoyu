#!/usr/bin/env bash
# /sj 线上巡检：一次性报告（全部 stdout，绝不产生日志文件），退出码 0=正常 1=异常
# 检查：本地磁盘/内存、本地 target 体积、服务器磁盘、/sj 目录体积、
#       首页状态码（重试容忍抖动）、wasm 字节+md5 与本地比对、loader js、
#       /www/wwwlogs 体积 Top3（只报告，不删别人的站点日志）、
#       线上构建新鲜度（var BUILD vs docs/last-deploy.json stamp）、
#       native 帧率烟雾测试（xvfb 软件 GL，best-of-2）
#
# 帧率探针阈值为什么不是 40：这台容器同一份代码同一配置的实测 spread 是 **30~48fps**
# （邻居编译/容器节流都会偷帧），40 会周期性误报。所以默认阈值压到 25，只当"灾难级"
# 烟雾测试；真正的回归判定交给 scripts/perf-guard.sh（墙钟毫秒 + 区间重叠 + best-of-N）。
# 可用 XSJ_FPS_WARN=<数字> 覆盖默认值；XSJ_SKIP_FPS=1 直接跳过探针。
set -uo pipefail

# 本地凭据（**不入库**）：scripts/deploy.env 里放 XSJ_DEPLOY_PASS / XSJ_DEPLOY_HOST / XSJ_LIVE_IP 等
# 没有这个文件就退回读环境变量；两者都没有就报错退出（见下面的 :? 检查）
if [ -z "${XSJ_DEPLOY_HOST:-}" ] && [ -f "$(dirname "$0")/deploy.env" ]; then
  # shellcheck disable=SC1091
  . "$(dirname "$0")/deploy.env"
fi

ROOT="/root/workspace/xsj"
LOCAL_WASM="$ROOT/target/wasm32-unknown-unknown/release/xsj.wasm"
LOCAL_JS="$ROOT/web/mq_js_bundle.js"
SERVER_HOST="${XSJ_DEPLOY_HOST:?需要环境变量 XSJ_DEPLOY_HOST（部署服务器地址）}"
SERVER_PORT="51453"
SERVER_USER="root"
REMOTE_DIR="/www/wwwroot/ascv.cn/sj"
PUBLIC_URL="https://iqiv.cn/sj/"
SSH_OPTS=(-o StrictHostKeyChecking=no -o ConnectTimeout=15 -o ServerAliveInterval=10)
export SSHPASS="${XSJ_DEPLOY_PASS:?需要环境变量 XSJ_DEPLOY_PASS（服务器密码）；本仓库不保存任何凭据}"

BAD=0
FAIL=()
WARN=()
NOTE=()
add_fail() { FAIL+=("$1"); BAD=1; }
add_warn() { WARN+=("$1"); }

# 注意：curl 失败时 -w 仍会打印 000，用 `|| echo 000` 会拼成 "000000"（曾把链路抖动误报成内容错误）
http_code() { local c; c=$(curl -s -o /dev/null -w '%{http_code}' --max-time "${2:-25}" "$1" 2>/dev/null) || c=000; printf '%s' "${c:-000}"; }

# ---------- 本地磁盘 / 内存 ----------
LOCAL_FREE_G=$(df -Pk / | awk 'NR==2{printf "%d", $4/1024/1024}')
[ "${LOCAL_FREE_G:-0}" -lt 5 ] && add_warn "本地磁盘剩${LOCAL_FREE_G}G(<5G)"

MEM_TOTAL_M=$(awk '/^MemTotal:/{printf "%d", $2/1024}' /proc/meminfo)
MEM_AVAIL_M=$(awk '/^MemAvailable:/{printf "%d", $2/1024}' /proc/meminfo)
[ "${MEM_AVAIL_M:-9999}" -lt 400 ] && add_warn "本地可用内存${MEM_AVAIL_M}MB(<400MB)"
[ "${MEM_TOTAL_M:-0}" -gt 0 ] || NOTE+=("读不到MemTotal")

# /tmp 大文件扫描：防止脚本/浏览器把日志写爆磁盘（>200MB 直接 ERR 并点名）
TMP_BIG=$(find /tmp -maxdepth 2 -type f -size +200M -printf '%s\t%p\n' 2>/dev/null | sort -rn | head -5)
if [ -n "$TMP_BIG" ]; then
  TMP_BIG_TXT=$(awk -F'\t' '{printf "%s:%.0fMB ", $2, $1/1048576}' <<<"$TMP_BIG")
  add_fail "/tmp 有 >200MB 文件 [${TMP_BIG_TXT}]（立刻清理，勿留无轮转日志）"
fi
TMP_MAXMB=$(awk -F'\t' '{printf "%d", $1/1048576}' <<<"${TMP_BIG:-0}" | head -1)

TARGET_G=$(( $(du -sk "$ROOT/target" 2>/dev/null | awk '{print $1+0}') / 1024 / 1024 ))
[ "$TARGET_G" -ge 3 ] && add_warn "本地target ${TARGET_G}G(>3G,建议 cargo clean)"

LOCAL_BYTES=0; LOCAL_MD5="-"
if [ -s "$LOCAL_WASM" ]; then
  LOCAL_BYTES=$(stat -c%s "$LOCAL_WASM")
  LOCAL_MD5=$(md5sum "$LOCAL_WASM" | awk '{print $1}')
else
  NOTE+=("本地无wasm构建产物")
fi

# ---------- 线上：首页 + wasm + loader ----------
CODE=000
for i in 1 2 3; do                       # 首次 + 2 次重试，容忍瞬时抖动
  CODE=$(http_code "$PUBLIC_URL" 20)
  [ "$CODE" = "200" ] && break
  [ "$i" -lt 3 ] && sleep 2
done
if [ "$CODE" != "200" ]; then
  case "$CODE" in
    000|5*) add_warn "首页HTTP=$CODE（链路抖动/服务端抖，非内容错误）" ;;
    *)      add_fail "首页HTTP=$CODE" ;;
  esac
fi

WASM_CODE=$(http_code "${PUBLIC_URL}xsj.wasm" 60)
REMOTE_BYTES=0; REMOTE_MD5="-"

# 下载助手：落盘 + 重试。空文件=链路抖动，绝不拿"空内容"去算 md5
# （md5("") = d41d8cd9，曾被当成"线上是旧文件"，其实只是没下下来）
dl() {  # $1=url $2=输出文件 $3=超时 $4=次数
  local url="$1" out="$2" tmo="${3:-120}" tries="${4:-3}" i
  for i in $(seq 1 "$tries"); do
    curl -s --max-time "$tmo" "$url" -o "$out" 2>/dev/null
    [ -s "$out" ] && return 0
    [ "$i" -lt "$tries" ] && sleep 2
  done
  rm -f "$out"
  return 1
}

WASM_TMP="/tmp/.xsj-hc-wasm.$$"
if [ "$WASM_CODE" = "200" ]; then
  if dl "${PUBLIC_URL}xsj.wasm" "$WASM_TMP" 120 3; then
    REMOTE_BYTES=$(stat -c%s "$WASM_TMP")
    REMOTE_MD5=$(md5sum "$WASM_TMP" | awk '{print $1}')
  else
    add_warn "wasm 下载 3 次都为空（链路抖动，非内容错误）"
    WASM_CODE="000"
  fi
  # 字节不一致：再下一遍复核（部署瞬间可能读到半截）
  if [ "${LOCAL_BYTES:-0}" != "0" ] && [ "$REMOTE_BYTES" != "0" ] && [ "$REMOTE_BYTES" != "$LOCAL_BYTES" ]; then
    sleep 3
    if dl "${PUBLIC_URL}xsj.wasm" "$WASM_TMP" 120 2; then
      REMOTE_BYTES=$(stat -c%s "$WASM_TMP")
      REMOTE_MD5=$(md5sum "$WASM_TMP" | awk '{print $1}')
    fi
    [ "$REMOTE_BYTES" = "$LOCAL_BYTES" ] || \
      add_fail "wasm尺寸不一致 线上${REMOTE_BYTES} vs 本地${LOCAL_BYTES}"
  fi
  # md5 对比（字节相同但内容不同 = 另一构建/缓存命中旧文件）
  if [ "${LOCAL_BYTES:-0}" != "0" ] && [ "$REMOTE_BYTES" = "$LOCAL_BYTES" ] && \
     [ "${REMOTE_MD5:--}" != "-" ] && [ "$REMOTE_MD5" != "$LOCAL_MD5" ]; then
    add_fail "wasm md5 不一致 线上${REMOTE_MD5:0:8} vs 本地${LOCAL_MD5:0:8}(字节同为${REMOTE_BYTES}；线上是另一构建 → bash scripts/deploy.sh 同步)"
  fi
  rm -f "$WASM_TMP"
else
  case "$WASM_CODE" in
    000|5*) add_warn "wasmHTTP=$WASM_CODE（链路抖动，非内容错误）" ;;
    *)      add_fail "wasmHTTP=$WASM_CODE" ;;
  esac
fi
WASM_CT=$( ( curl -sI --max-time 25 "${PUBLIC_URL}xsj.wasm" || true) 2>/dev/null | tr -d '\r' \
          | awk -F': ' 'tolower($1)=="content-type"{print $2}' | tail -1) || WASM_CT=""
case "${WASM_CT:-}" in
  application/wasm*) : ;;
  *) add_warn "wasm content-type=${WASM_CT:-none}(非application/wasm)" ;;
esac

JS_CODE=$(http_code "${PUBLIC_URL}mq_js_bundle.js" 30)
if [ "$JS_CODE" != "200" ]; then
  case "$JS_CODE" in
    000|5*) add_warn "loader.js HTTP=$JS_CODE（链路抖动，非内容错误）" ;;
    *)      add_fail "loader.js HTTP=$JS_CODE" ;;
  esac
fi
JS_MD5="-"
L_JS=""
[ -s "$LOCAL_JS" ] && L_JS=$(md5sum "$LOCAL_JS" | awk '{print $1}')
if [ "$JS_CODE" = "200" ] && [ -n "$L_JS" ]; then
  JS_TMP="/tmp/.xsj-hc-js.$$"
  if dl "${PUBLIC_URL}mq_js_bundle.js" "$JS_TMP" 60 3; then
    R_JS=$(md5sum "$JS_TMP" | awk '{print $1}')
    if [ "$R_JS" = "$L_JS" ]; then JS_MD5="${L_JS:0:8}(一致)"
    else JS_MD5="${R_JS:0:8}!=本地${L_JS:0:8}"; add_warn "loader.js 与本地不一致(线上可能是旧文件)"; fi
  else
    JS_MD5="下载失败"; add_warn "loader.js 下载 3 次都为空（链路抖动，非内容错误）"
  fi
  rm -f "$JS_TMP"
fi

# ---------- index.html 关键绑定自检（本地 + 线上） ----------
V_LOCAL="skip"; V_LIVE="skip"
if [ -f "$ROOT/scripts/verify-page.sh" ] && [ -f "$ROOT/web/index.html" ]; then
  if bash "$ROOT/scripts/verify-page.sh" "$ROOT/web/index.html" >/dev/null 2>&1; then V_LOCAL="pass"; else V_LOCAL="FAIL"; add_fail "verify-page 本地 index.html 不通过"; fi
  LIVE="/tmp/.xsj-hc-live.$$"
  if curl -s --max-time 40 "$PUBLIC_URL" -o "$LIVE" 2>/dev/null && [ -s "$LIVE" ]; then
    if bash "$ROOT/scripts/verify-page.sh" "$LIVE" >/dev/null 2>&1; then V_LIVE="pass"; else V_LIVE="FAIL"; add_fail "verify-page 线上 index.html 不通过"; fi
  else
    V_LIVE="fetch_fail"; add_fail "线上 index.html 抓取失败"
  fi
  rm -f "$LIVE"
else
  NOTE+=("无 verify-page.sh，跳过绑定自检")
fi

# ---------- 线上构建新鲜度（线上 wasm 是否落后于本地产物）----------
FRESH_LINE="n/a"; FRESH_BUILD="n/a"
if [ -f "$ROOT/scripts/check-deploy-freshness.sh" ]; then
  FJ="$(bash "$ROOT/scripts/check-deploy-freshness.sh" --json 2>/dev/null | tail -1)"
  case "$FJ" in
    \{*)
      FRESH_LINE=$(sed -n 's/.*"verdict":"\([^"]*\)".*/\1/p' <<<"$FJ")
      FRESH_BUILD=$(sed -n 's/.*"build":"\([^"]*\)".*/\1/p' <<<"$FJ")
      FRESH_DETAIL=$(sed -n 's/.*"detail":"\([^"]*\)".*/\1/p' <<<"$FJ")
      [ "$FRESH_LINE" = "STALE" ] && add_warn "线上构建落后（${FRESH_DETAIL}），等 deploy 刷新"
      # 线上 BUILD 与本地部署留痕的 stamp 必须同一个：不一致说明线上被绕过 deploy.sh 改过，
      # 或者本地刚部署但留痕没更新——两种都要人看一眼（这是"线上跑旧构建没人发现"的兜底）
      LD_STAMP_HC=$(sed -n 's/.*"stamp"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$ROOT/docs/last-deploy.json" 2>/dev/null | head -1)
      if [ -n "${LD_STAMP_HC:-}" ] && [ -n "${FRESH_BUILD:-}" ] && [ "$FRESH_BUILD" != "n/a" ] \
         && [ "$FRESH_BUILD" != "$LD_STAMP_HC" ]; then
        add_warn "线上BUILD=${FRESH_BUILD} 与本地docs/last-deploy.json stamp=${LD_STAMP_HC} 不一致（线上被手改？或留痕过期）"
        BUILD_MISMATCH=1
      fi
      BUILD_MISMATCH=${BUILD_MISMATCH:-0}
      ;;
    *) FRESH_LINE="unknown"; NOTE+=("构建新鲜度脚本无输出") ;;
  esac
else
  NOTE+=("无 check-deploy-freshness.sh，跳过构建新鲜度")
fi

# ---------- 服务器 ----------
REMOTE_INFO=$(sshpass -e ssh "${SSH_OPTS[@]}" -p "$SERVER_PORT" "$SERVER_USER@$SERVER_HOST" '
FREE_KB=$(df -Pk / | awk "NR==2{print \$4}")
DIR_KB=$(du -sk '"$REMOTE_DIR"' 2>/dev/null | awk "{print \$1}")
LOG_KB=$(du -sk /www/wwwlogs 2>/dev/null | awk "{print \$1}")
TOPLOG=$(find /www/wwwlogs -maxdepth 1 -type f -printf "%s\t%f\n" 2>/dev/null | sort -rn | head -3 | awk "{printf \"%s:%dMB \", \$2, int(\$1/1048576)}")
echo "free_mb=$(( ${FREE_KB:-0} / 1024 )) dir_mb=$(( ${DIR_KB:-0} / 1024 )) log_mb=$(( ${LOG_KB:-0} / 1024 ))"
echo "toplog=${TOPLOG:-none}"
' 2>/dev/null)

SRV_FREE_MB="n/a"; SJ_MB="n/a"; LOG_MB="n/a"; TOPLOG="n/a"
if [ -z "$REMOTE_INFO" ]; then
  add_fail "服务器SSH不可达"
else
  SRV_FREE_MB=$(sed -n 's/.*free_mb=\([0-9]*\).*/\1/p' <<<"$REMOTE_INFO" | head -1)
  SJ_MB=$(sed -n 's/.*dir_mb=\([0-9]*\).*/\1/p' <<<"$REMOTE_INFO" | head -1)
  LOG_MB=$(sed -n 's/.*log_mb=\([0-9]*\).*/\1/p' <<<"$REMOTE_INFO" | head -1)
  TOPLOG=$(sed -n 's/^toplog=//p' <<<"$REMOTE_INFO" | head -1)
  [ "${SRV_FREE_MB:-0}" -lt 2048 ] && add_warn "服务器磁盘剩${SRV_FREE_MB}MB(<2G)"
fi

# ---------- 帧率健康（xvfb 软件 GL，只当相对回归警报，不当硬门槛）----------
FPS_PROBE="skip"
if [ "${XSJ_SKIP_FPS:-0}" != "1" ] && [ -x "$ROOT/target/release/xsj" ] && command -v xvfb-run >/dev/null; then
  FPS_OUT="/tmp/.xsj-hc-fps.$$"
  # 跑 2 次取较好的一次：软件 GL + 共用机器下单次 fps 能抖 ±50%（见过 16/39/42/48），
  # 单次读数会让"<40 WARN"变成纯噪声报警
  FPS_NOW=0
  for _pass in 1 2; do
    ( XSJ_AUTOSHOT=120 XSJ_SIZE=896x414 XSJ_QUALITY=1 XSJ_TIER=1 XSJ_SIM=w XSJ_FIGHT=1 \
      XSJ_SHOT="$FPS_OUT.png" exec timeout 120 xvfb-run -a "$ROOT/target/release/xsj" ) >"$FPS_OUT" 2>&1
    _f=$(sed -n 's/.*fps=\([0-9]*\).*/\1/p' "$FPS_OUT" | head -1)
    [ -n "${_f:-}" ] && [ "$_f" -gt "$FPS_NOW" ] && FPS_NOW="$_f"
  done
  [ "$FPS_NOW" = "0" ] && FPS_NOW=""
  rm -f "$FPS_OUT" "$FPS_OUT.png"    # export_png 必须给 .png 路径，/dev/null 会 panic（format Unknown）
  if [ -n "${FPS_NOW:-}" ]; then
    FPS_PROBE="${FPS_NOW}fps"
    # 阈值可配：默认 25（见文件头说明：同码实测 30~48，用 40 会周期性误报）
    [ "$FPS_NOW" -lt "${XSJ_FPS_WARN:-25}" ] && \
      add_warn "native中画质120帧只有 ${FPS_NOW}fps(<${XSJ_FPS_WARN:-25}，软件GL常态30~48→查渲染回归)"
  else
    FPS_PROBE="n/a"; NOTE+=("帧率探针没跑出 fps 行")
  fi
elif [ "${XSJ_SKIP_FPS:-0}" = "1" ]; then
  FPS_PROBE="skipped"
fi

# ---------- 结论 ----------
STAT="OK"
[ "$BAD" -ne 0 ] && STAT="FAIL"
[ "$BAD" -eq 0 ] && [ "${#WARN[@]}" -gt 0 ] && STAT="WARN"

LINE="${STAT} $(date +%H:%M:%S)"
LINE+=" | page=${CODE} wasm=${WASM_CODE}/${REMOTE_BYTES}B(md5 ${REMOTE_MD5:0:8} vs 本地 ${LOCAL_MD5:0:8}) ct=${WASM_CT:-none}"
LINE+=" | js=${JS_CODE}/${JS_MD5} | verify:local=${V_LOCAL} live=${V_LIVE}"
LINE+=" | build=${FRESH_BUILD} fresh=${FRESH_LINE} stamp_match=$([ "${BUILD_MISMATCH:-0}" = "1" ] && echo NO || echo yes) fps=${FPS_PROBE}"
LINE+=" | local: disk=${LOCAL_FREE_G}G mem=${MEM_AVAIL_M}/${MEM_TOTAL_M}MB target=${TARGET_G}G tmp_max=${TMP_MAXMB:-0}MB"
LINE+=" | srv: disk=${SRV_FREE_MB}MB sj=${SJ_MB}MB wwwlogs=${LOG_MB}MB"
LINE+=" | top_log=[${TOPLOG:-n/a}]"
[ "${#FAIL[@]}" -gt 0 ] && LINE+=" | ERR:$(IFS=';'; echo "${FAIL[*]}")"
[ "${#WARN[@]}" -gt 0 ] && LINE+=" | WARN:$(IFS=';'; echo "${WARN[*]}")"
[ "${#NOTE[@]}" -gt 0 ] && LINE+=" | NOTE:$(IFS=';'; echo "${NOTE[*]}")"

printf '%s\n' "$LINE"
exit "$BAD"
