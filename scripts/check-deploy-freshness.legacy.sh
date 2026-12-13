#!/usr/bin/env bash
# 线上构建新鲜度检查：判"线上跑的构建是不是本地最新产物"，专门补 verify-page.sh 没覆盖到的
# 「页面结构全对、但 wasm/构建号还是旧的」这一类静默落后。
#
# 判据（按强度排序）：
#   1) 线上 /sj/xsj.wasm 的 字节数 + sha256 == 本地 target/wasm32-unknown-unknown/release/xsj.wasm
#   2) 线上 HTML 的 var BUILD='MMDD-HHMMSS'（deploy.sh 写入的构建戳）→ 部署时刻
#   3) 本地构建时刻：docs/last-deploy.json 的 built_at（deploy 时写入）优先，
#      否则退回 stat -c %y 本地 wasm 的 mtime
#   4) 时间差 = 本地构建时刻 - 线上部署时刻（>0 表示线上落后）
#
# 退出码：0 = FRESH（内容一致）  1 = STALE（线上落后/不一致）  2 = 无法判定（网络全挂/本地无产物）
# 纪律：3 次网络重试 + 指数退避；下载全部落 /tmp 且带 --max-filesize 上限；退出即删；绝不写无上限日志。
#
# 用法:
#   bash scripts/check-deploy-freshness.sh            # 一行结论 + 明细
#   bash scripts/check-deploy-freshness.sh --quiet    # 只打印那一行结论
#   bash scripts/check-deploy-freshness.sh --json     # 机器可读 JSON（CI/健康检查用）
#   bash scripts/check-deploy-freshness.sh --record   # 追加一行到 docs/deploy-freshness.log（64KB 轮转）
#   bash scripts/check-deploy-freshness.sh --ssh      # 额外用 ssh 核对线上文件 mtime（可选，失败仅降级告警）
set -uo pipefail

ROOT="/root/workspace/xsj"
PUBLIC_URL="${XSJ_PUBLIC_URL:-https://iqiv.cn/sj/}"
LOCAL_WASM="$ROOT/target/wasm32-unknown-unknown/release/xsj.wasm"
LASTDEPLOY="$ROOT/docs/last-deploy.json"
HISTLOG="$ROOT/docs/deploy-freshness.log"
LOG_MAX=$((64*1024))                      # 历史日志单文件 64KB 上限
DL_MAX=$((12*1024*1024))                  # 单个下载最多 12MB（wasm 约 2.7MB，足够）
SERVER_HOST="${XSJ_DEPLOY_HOST:?需要环境变量 XSJ_DEPLOY_HOST（部署服务器地址）}"
SERVER_PORT="51453"
SERVER_USER="root"
REMOTE_DIR="/www/wwwroot/ascv.cn/sj"
SSH_OPTS=(-o StrictHostKeyChecking=no -o ConnectTimeout=15 -o ServerAliveInterval=10)
export SSHPASS="${XSJ_DEPLOY_PASS:?需要环境变量 XSJ_DEPLOY_PASS（服务器密码）}"

QUIET=0; JSONOUT=0; RECORD=0; USE_SSH=0
for a in "$@"; do
  case "$a" in
    --quiet|-q)  QUIET=1 ;;
    --json)      JSONOUT=1; QUIET=1 ;;
    --record)    RECORD=1 ;;
    --ssh)       USE_SSH=1 ;;
    -h|--help)   sed -n '2,30p' "$0"; exit 0 ;;
    *) printf '[fresh][FAIL] 未知参数: %s\n' "$a" >&2; exit 2 ;;
  esac
done

say() { [ "$QUIET" -eq 1 ] && return 0; printf '[fresh] %s\n' "$*"; }

WORK="$(mktemp -d /tmp/xsj-fresh.XXXXXX)" || exit 2
cleanup() { rm -rf "$WORK"; }
trap cleanup EXIT INT TERM

# 磁盘预检：只拉 3MB 左右，留 200MB 就够
FREE_MB=$(df -Pk / | awk 'NR==2{printf "%d", $4/1024}')
if [ "${FREE_MB:-0}" -lt 200 ]; then
  printf '[fresh][FAIL] 磁盘只剩 %sMB(<200MB)，拒绝下载校验\n' "${FREE_MB:-0}" >&2
  exit 2
fi

# ---------- 3 次重试的网络抓取（失败只打 stderr，不落文件） ----------
BACKOFF=(2 5 10)
fetch() {  # $1=url $2=输出文件 $3=单次超时秒
  local url="$1" out="$2" tmo="${3:-40}" i
  for i in 1 2 3; do
    if curl -fsS --max-time "$tmo" --max-filesize "$DL_MAX" "$url" -o "$out" 2>/dev/null && [ -s "$out" ]; then
      return 0
    fi
    if [ "$i" -lt 3 ]; then
      printf '[fresh] 抓取失败（第 %d/3 次）%ss 后重试: %s\n' "$i" "${BACKOFF[$((i-1))]}" "$url" >&2
      sleep "${BACKOFF[$((i-1))]}"
    fi
  done
  rm -f "$out"
  return 1
}

# 每个下载后再兜一层体积上限，防 --max-filesize 不被支持时失控
cap() {
  local f="$1"
  [ -f "$f" ] || return 0
  if [ "$(stat -c%s "$f")" -gt "$DL_MAX" ]; then
    tail -c "$DL_MAX" "$f" > "$f.cap" 2>/dev/null && mv -f "$f.cap" "$f" || rm -f "$f"
  fi
}

human_secs() {  # 秒 → "1h12m" / "3m20s" / "45s"
  local s="$1" neg=""
  [ "$s" -lt 0 ] && { neg="-"; s=$(( -s )); }
  if   [ "$s" -ge 86400 ]; then printf '%s%dd%dh' "$neg" $(( s/86400 )) $(( (s%86400)/3600 ))
  elif [ "$s" -ge 3600 ];  then printf '%s%dh%dm' "$neg" $(( s/3600 )) $(( (s%3600)/60 ))
  elif [ "$s" -ge 60 ];    then printf '%s%dm%ds' "$neg" $(( s/60 )) $(( s%60 ))
  else printf '%s%ds' "$neg" "$s"; fi
}

# ---------- 本地产物 ----------
LOCAL_BYTES=0; LOCAL_SHA="-"; LOCAL_MD5="-"; LOCAL_MTIME=0
if [ -s "$LOCAL_WASM" ]; then
  LOCAL_BYTES=$(stat -c%s "$LOCAL_WASM")
  LOCAL_SHA=$(sha256sum "$LOCAL_WASM" | awk '{print $1}')
  LOCAL_MD5=$(md5sum "$LOCAL_WASM" | awk '{print $1}')
  LOCAL_MTIME=$(stat -c %Y "$LOCAL_WASM")
else
  say "本地无 wasm 产物：$LOCAL_WASM（先构建再比）"
fi

# 本地构建时刻：last-deploy.json 的 built_at 优先（deploy 时写入），退回 wasm mtime
LOCAL_TIME="$LOCAL_MTIME"
LOCAL_TIME_SRC="wasm-mtime"
LD_STAMP=""
if [ -f "$LASTDEPLOY" ]; then
  LD_STAMP=$(sed -n 's/.*"stamp"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$LASTDEPLOY" | head -1)
  LD_AT=$(sed -n 's/.*"built_at"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$LASTDEPLOY" | head -1)
  if [ -n "${LD_AT:-}" ] && T=$(date -d "$LD_AT" +%s 2>/dev/null); then
    LOCAL_TIME="$T"; LOCAL_TIME_SRC="last-deploy.json"
  fi
fi

# ---------- 线上 ----------
HTML="$WORK/live.html"
if ! fetch "${PUBLIC_URL}?fresh=$RANDOM" "$HTML" 40; then
  printf '[fresh][NETWORK_FLAKY] 抓不到线上首页（3 次重试全失败，连接/DNS/超时）: %s\n' "$PUBLIC_URL" >&2
  exit 2
fi
cap "$HTML"

BUILD=$(sed -n "s/.*var BUILD = '\([^']*\)'.*/\1/p" "$HTML" | head -1)
if [ -z "${BUILD:-}" ]; then
  # 兜底：accept 双引号写法
  BUILD=$(sed -n 's/.*var BUILD = "\([^"]*\)".*/\1/p' "$HTML" | head -1)
fi

# BUILD → 部署时刻（MMDD-HHMMSS，可带 -commit 后缀）
LIVE_TIME=0
if [[ "${BUILD:-}" =~ ^([0-9]{2})([0-9]{2})-([0-9]{2})([0-9]{2})([0-9]{2}) ]]; then
  MON=$((10#${BASH_REMATCH[1]})); DAY=$((10#${BASH_REMATCH[2]}))
  HH=$((10#${BASH_REMATCH[3]})); MI=$((10#${BASH_REMATCH[4]})); SS=$((10#${BASH_REMATCH[5]}))
  YR=$(date +%Y)
  T=$(date -d "$YR-$MON-$DAY $HH:$MI:$SS" +%s 2>/dev/null || echo 0)
  # 跨年：1 月看 12 月的构建戳
  if [ "${T:-0}" -gt $(( $(date +%s) + 172800 )) ]; then
    T=$(date -d "$((YR-1))-$MON-$DAY $HH:$MI:$SS" +%s 2>/dev/null || echo 0)
  fi
  LIVE_TIME="${T:-0}"
fi

WASM="$WORK/live.wasm"
WASM_OK=0
LIVE_BYTES=0; LIVE_SHA="-"; LIVE_MD5="-"
if fetch "${PUBLIC_URL}xsj.wasm?fresh=$RANDOM" "$WASM" 120 && [ -s "$WASM" ]; then
  cap "$WASM"
  LIVE_BYTES=$(stat -c%s "$WASM")
  LIVE_SHA=$(sha256sum "$WASM" | awk '{print $1}')
  LIVE_MD5=$(md5sum "$WASM" | awk '{print $1}')
  WASM_OK=1
else
  # 空文件（截断/连接被掐）绝不能当内容不一致：判 NETWORK_FLAKY
  printf '[fresh][NETWORK_FLAKY] 线上 wasm 3 次重试都拿不到非空响应（截断/超时），不做内容判定\n' >&2
  WASM_OK=0
fi

# 可选：ssh 核对线上文件 mtime（失败只降级，不影响结论）
LIVE_FS_TIME="n/a"; LIVE_FS_BYTES="n/a"
if [ "$USE_SSH" -eq 1 ]; then
  FSINFO=$(sshpass -e ssh "${SSH_OPTS[@]}" -p "$SERVER_PORT" "$SERVER_USER@$SERVER_HOST" \
    "stat -c '%Y %s' '$REMOTE_DIR/xsj.wasm' 2>/dev/null" 2>/dev/null || true)
  if [ -n "${FSINFO:-}" ]; then
    LIVE_FS_TIME=$(printf '%s\n' "$FSINFO" | awk '{print $1}')
    LIVE_FS_BYTES=$(printf '%s\n' "$FSINFO" | awk '{print $2}')
    [ "$LIVE_FS_BYTES" != "$LIVE_BYTES" ] && say "注意：边缘缓存字节($LIVE_BYTES) ≠ 服务器文件字节($LIVE_FS_BYTES)，可能是 CDN"
  else
    say "ssh 核对失败（忽略，HTTP 判据仍然有效）"
  fi
fi

# ---------- 判定 ----------
VERDICT="UNKNOWN"; RC=2; DETAIL=""
BYTE_DELTA=$(( LOCAL_BYTES - LIVE_BYTES ))
STAMP_MATCH="n/a"
if [ -n "${LD_STAMP:-}" ] && [ -n "${BUILD:-}" ]; then
  if [ "$BUILD" = "$LD_STAMP" ]; then STAMP_MATCH="yes"; else STAMP_MATCH="NO"; fi
fi
if [ "$WASM_OK" -eq 1 ] && [ "$LOCAL_BYTES" -gt 0 ]; then
  if [ "$LIVE_SHA" = "$LOCAL_SHA" ] && [ "$LIVE_BYTES" = "$LOCAL_BYTES" ]; then
    VERDICT="FRESH"; RC=0
    DETAIL="wasm 字节+sha256 与本地一致"
  else
    VERDICT="STALE"; RC=1
    if [ "$BYTE_DELTA" -gt 0 ]; then
      DETAIL="线上落后 ${BYTE_DELTA} 字节"
    elif [ "$BYTE_DELTA" -lt 0 ]; then
      DETAIL="线上比本地多 $(( -BYTE_DELTA )) 字节（本地产物未部署，或是另一构建）"
    else
      DETAIL="字节数相同但 sha256 不同（内容不同，线上是另一构建）"
    fi
  fi
elif [ "$LOCAL_BYTES" -eq 0 ]; then
  VERDICT="NO_LOCAL_BUILD"; RC=2; DETAIL="本地没有 wasm 产物，无法比对"
elif [ "$WASM_OK" -eq 0 ]; then
  VERDICT="NETWORK_FLAKY"; RC=2; DETAIL="线上 wasm 拿不到非空响应（截断/超时），不是内容不一致"
fi

# 构建戳不一致直接判 STALE（即使 wasm 恰好同字节：说明线上被绕过 deploy 手改过）
if [ "$STAMP_MATCH" = "NO" ] && [ "$VERDICT" != "NETWORK_FLAKY" ] && [ "$VERDICT" != "NO_LOCAL_BUILD" ]; then
  VERDICT="STALE"; RC=1
  DETAIL="线上 BUILD=${BUILD} ≠ 本地 docs/last-deploy.json stamp=${LD_STAMP}（线上跑的不是最近一次部署的构建）${DETAIL:+ / }${DETAIL}"
fi

# 时间差（本地构建时刻 - 线上部署时刻；正值 = 线上落后）
TD_SECS="n/a"; TD_HUMAN="n/a"
if [ "$LIVE_TIME" -gt 0 ] && [ "${LOCAL_TIME:-0}" -gt 0 ]; then
  TD_SECS=$(( LOCAL_TIME - LIVE_TIME ))
  TD_HUMAN=$(human_secs "$TD_SECS")
fi

# 时间与内容冲突时的口径：内容一致但时间差很大 → 说明只是重部署（同一产物），只提示不判失败
TIME_HINT=""
case "$VERDICT" in
  FRESH)
    if [ "$TD_SECS" != "n/a" ] && [ "$TD_SECS" -gt 600 ]; then
      TIME_HINT="（内容一致，时间差 ${TD_HUMAN} 来自重复部署同一产物，不算落后）"
    fi ;;
  STALE)
    if [ "$TD_SECS" != "n/a" ] && [ "$TD_SECS" -gt 0 ]; then
      DETAIL+=" / 时间差 ${TD_HUMAN}（本地构建 ${LOCAL_TIME_SRC} 比线上部署新）"
    elif [ "$TD_SECS" != "n/a" ]; then
      DETAIL+=" / 时间差 ${TD_HUMAN}（本地构建时间并不比线上新，但内容不同）"
    fi ;;
esac

ONE_LINE=$(printf '%s build=%s stamp_match=%s %s' "$VERDICT" "${BUILD:-<no-build>}" "$STAMP_MATCH" "$DETAIL")
[ -n "$TIME_HINT" ] && ONE_LINE+="$TIME_HINT"

# ---------- 输出 ----------
if [ "$JSONOUT" -eq 1 ]; then
  jstr() { local v="$1"; v=${v//\\/\\\\}; v=${v//\"/\\\"}; printf '"%s"' "$v"; }
  printf '{"verdict":"%s","build":%s,"stamp_match":"%s","local_bytes":%s,"live_bytes":%s,"byte_delta":%s,"local_md5":%s,"live_md5":%s,"local_sha256":%s,"live_sha256":%s,"local_time":%s,"live_time":%s,"time_delta_secs":%s,"local_time_src":%s,"url":%s,"detail":%s}\n' \
    "$VERDICT" "$(jstr "${BUILD:-}")" "$STAMP_MATCH" "$LOCAL_BYTES" "$LIVE_BYTES" "$BYTE_DELTA" \
    "$(jstr "$LOCAL_MD5")" "$(jstr "$LIVE_MD5")" \
    "$(jstr "$LOCAL_SHA")" "$(jstr "$LIVE_SHA")" "${LOCAL_TIME:-0}" "$LIVE_TIME" \
    "$( [ "$TD_SECS" = "n/a" ] && echo null || echo "$TD_SECS" )" \
    "$(jstr "$LOCAL_TIME_SRC")" "$(jstr "$PUBLIC_URL")" "$(jstr "$DETAIL")"
else
  say "线上构建号 : ${BUILD:-<未找到 var BUILD>}"
  say "线上部署时刻: $( [ "$LIVE_TIME" -gt 0 ] && date -d "@$LIVE_TIME" '+%m-%d %H:%M:%S' || echo 未知 )"
  say "本地构建时刻: $( [ "${LOCAL_TIME:-0}" -gt 0 ] && date -d "@$LOCAL_TIME" '+%m-%d %H:%M:%S' || echo 未知 )（来源 $LOCAL_TIME_SRC）"
  say "wasm 本地  : ${LOCAL_BYTES}B md5 ${LOCAL_MD5:0:12} sha ${LOCAL_SHA:0:16}"
  say "wasm 线上  : ${LIVE_BYTES}B md5 ${LIVE_MD5:0:12} sha ${LIVE_SHA:0:16}（HTTP，落盘后校验非空）"
  [ "$USE_SSH" -eq 1 ] && say "wasm 服务器: ${LIVE_FS_BYTES}B mtime $( [ "$LIVE_FS_TIME" != "n/a" ] && date -d "@$LIVE_FS_TIME" '+%m-%d %H:%M:%S' || echo 未知 )"
  say "时间差     : ${TD_HUMAN}（正=线上落后）"
  printf '[fresh] %s\n' "$ONE_LINE"
fi

if [ "$RECORD" -eq 1 ]; then
  mkdir -p "$ROOT/docs"
  if [ -f "$HISTLOG" ] && [ "$(stat -c%s "$HISTLOG")" -gt "$LOG_MAX" ]; then
    mv -f "$HISTLOG" "$HISTLOG.1" 2>/dev/null || rm -f "$HISTLOG"
  fi
  printf '%s %s\n' "$(date '+%m-%d %H:%M:%S')" "$ONE_LINE" >> "$HISTLOG"
fi

exit "$RC"
