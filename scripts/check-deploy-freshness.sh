#!/usr/bin/env bash
# 线上构建新鲜度：一句话判定"线上跑的是不是当前代码"。三路比对。
#
#   ① 线上 https://iqiv.cn/sj/xsj.wasm  → 落盘后算 md5 + 字节数
#   ② 本地 target/wasm32-unknown-unknown/release/xsj.wasm → md5 + 字节数
#   ③ docs/last-deploy.json → wasm_md5 / wasm_bytes / stamp（部署留痕）
#
# 输出一行结论 + 退出码：
#   FRESH         线上 == 本地 == 留痕                     exit 0
#   STALE_LOCAL   线上 == 留痕，但本地已改还没部署          exit 10
#   DRIFT_ONLINE  线上 != 留痕（有人在别处部署/手改线上）    exit 11
#   NETWORK_FLAKY 下载字节数与 Content-Length 不符 / 重试 2 次仍失败  exit 12
#
# ⚠ 关键纪律（HANDOFF §5.4 / §6 踩坑两次）：
#   - 下载常被截断，**字节数和 md5 都要看**，截断的 md5 会伪造成"内容不同"。
#   - curl 失败时 `-w` 已经打印 000，**不要**再 `|| echo 000` 拼一个（会变成 000000）。
#   - 因此：只有"字节数 == Content-Length 且 \0asm 魔数正确 且 二次下载 md5 一致"的
#     样本才算可信；可信样本才允许判 DRIFT_ONLINE。**NETWORK_FLAKY 绝不升级成 DRIFT_ONLINE**
#     —— 判 DRIFT_ONLINE 前一定再下载一次做二次确认，两次不一致即降级为 NETWORK_FLAKY。
#
# 兼容性：--json 输出的 "verdict" 字段仍是旧口径（FRESH/STALE/NETWORK_FLAKY/UNKNOWN），
#   新口径在 "status" 字段里；healthcheck.sh 的 --json 消费逻辑保持不变。
#   旧实现完整保留在 scripts/check-deploy-freshness.legacy.sh。
#
# 用法:
#   bash scripts/check-deploy-freshness.sh            # 一行结论 + 明细
#   bash scripts/check-deploy-freshness.sh --quiet    # 只打那一行结论
#   bash scripts/check-deploy-freshness.sh --json     # 机器可读（末尾一行 JSON）
#   bash scripts/check-deploy-freshness.sh --record   # 追加一行到 docs/deploy-freshness.log
#   bash scripts/check-deploy-freshness.sh --dry-run  # 只打印将执行的命令，不发任何请求
set -uo pipefail

ROOT="${XSJ_ROOT:-/root/workspace/xsj}"
PUBLIC_URL="${XSJ_PUBLIC_URL:-https://iqiv.cn/sj/}"
WASM_URL="${PUBLIC_URL%/}/xsj.wasm"
LOCAL_WASM="$ROOT/target/wasm32-unknown-unknown/release/xsj.wasm"
LASTDEPLOY="$ROOT/docs/last-deploy.json"
HISTLOG="$ROOT/docs/deploy-freshness.log"
LOG_MAX=$((64*1024))
TMO_DL="${XSJ_FRESH_TMO:-120}"
TMO_HEAD=20
MAX_TRIES=3          # 首次 + 2 次重试

QUIET=0; JSONOUT=0; RECORD=0; DRYRUN=0
for a in "$@"; do
  case "$a" in
    --quiet|-q) QUIET=1 ;;
    --json)     JSONOUT=1; QUIET=1 ;;
    --record)   RECORD=1 ;;
    --dry-run|--dryrun|-n) DRYRUN=1 ;;
    -h|--help)  sed -n '2,40p' "$0"; exit 0 ;;
    *) printf '[fresh][FAIL] 未知参数: %s（--help 看用法）\n' "$a" >&2; exit 2 ;;
  esac
done

say() { [ "$QUIET" -eq 1 ] && return 0; printf '[fresh] %s\n' "$*"; }
warn() { printf '[fresh][WARN] %s\n' "$*" >&2; }

# ---------------- --dry-run：只打印命令，不发请求，不读产物 ----------------
if [ "$DRYRUN" -eq 1 ]; then
  cat <<EOF
[dry-run] 以下命令**不会真的执行**（零网络请求、零文件写入）：

  # ② 本地产物
  stat -c%s  $LOCAL_WASM
  md5sum     $LOCAL_WASM

  # ③ 部署留痕
  sed -n 's/.*"wasm_md5"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p'  $LASTDEPLOY
  sed -n 's/.*"wasm_bytes"[[:space:]]*:[[:space:]]*\([0-9]*\).*/\1/p'  $LASTDEPLOY
  sed -n 's/.*"stamp"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p'      $LASTDEPLOY

  # ① 线上 wasm（--max-filesize 兜底，-H 禁 gzip 让 Content-Length 可比）
  curl -sS -I --max-time $TMO_HEAD -H 'Accept-Encoding: identity'  $WASM_URL
  curl -sS --max-time $TMO_DL --max-filesize $((12*1024*1024)) \\
       -H 'Accept-Encoding: identity' -o <mktemp>/live.wasm \\
       -w '%{http_code} %{size_download}'  $WASM_URL
  md5sum <mktemp>/live.wasm
  # 判 DRIFT_ONLINE 前再下载一次做二次确认（两次 md5 不一致 -> NETWORK_FLAKY）

  # ① 线上构建戳（只用于明细，不影响判定）
  curl -sS --max-time $TMO_HEAD  ${PUBLIC_URL}?fresh=<rand>   |  grep -o "var BUILD = '[^']*'"

判定口径: 线上==本地==留痕 -> FRESH(0) / 本地未部署 -> STALE_LOCAL(10) /
          线上!=留痕 -> DRIFT_ONLINE(11) / 下载不可信 -> NETWORK_FLAKY(12)
EOF
  exit 0
fi

WORK="$(mktemp -d /tmp/xsj-fresh.XXXXXX)" || exit 12
cleanup() { rm -rf "$WORK"; }
trap cleanup EXIT INT TERM

# ---------------- ② 本地产物 ----------------
LOCAL_BYTES=0; LOCAL_MD5=""; LOCAL_OK=0
if [ -s "$LOCAL_WASM" ]; then
  LOCAL_BYTES=$(stat -c%s "$LOCAL_WASM" 2>/dev/null || echo 0)
  LOCAL_MD5=$(md5sum "$LOCAL_WASM" 2>/dev/null | awk '{print $1}')
  [ -n "$LOCAL_MD5" ] && LOCAL_OK=1
fi

# ---------------- ③ 部署留痕 ----------------
REC_BYTES=""; REC_MD5=""; REC_STAMP=""
if [ -f "$LASTDEPLOY" ]; then
  REC_BYTES=$(sed -n 's/.*"wasm_bytes"[[:space:]]*:[[:space:]]*\([0-9][0-9]*\).*/\1/p' "$LASTDEPLOY" | head -1)
  REC_MD5=$(sed -n 's/.*"wasm_md5"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$LASTDEPLOY" | head -1)
  REC_STAMP=$(sed -n 's/.*"stamp"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$LASTDEPLOY" | head -1)
else
  warn "留痕缺失: $LASTDEPLOY"
fi

# ---------------- ① 线上 ----------------
# Content-Length（禁 gzip，让 CL 与落盘字节数可比）。拿不到就退化为 unknown。
CL=""
CL_RAW=$(curl -sS -I --max-time "$TMO_HEAD" -H 'Accept-Encoding: identity' "$WASM_URL" 2>/dev/null)
if [ -n "${CL_RAW:-}" ]; then
  CL=$(printf '%s\n' "$CL_RAW" | tr -d '\r' | awk 'tolower($1)=="content-length:"{print $2}' | tail -1)
fi
case "${CL:-}" in ''|*[!0-9]*) CL="" ;; esac

# 一次下载：输出 "http_code size_download"，退出码 = curl 的退出码
fetch_once() {  # $1=out
  local out="$1" w
  w=$(curl -sS --max-time "$TMO_DL" --max-filesize $((12*1024*1024)) \
        -H 'Accept-Encoding: identity' -o "$out" \
        -w '%{http_code} %{size_download}' "$WASM_URL" 2>/dev/null)
  local rc=$?
  # curl 失败时 -w 已输出 000 0，这里只补空值，不再拼 000（踩坑记录 #7）
  [ -n "${w:-}" ] || w="000 0"
  printf '%s' "$w"
  return "$rc"
}

# 下载并校验是否可信；成功则设置 ON_* 全局并返回 0
TRY_CODE=""; TRY_SIZE=""
download_checked() {  # 最多 MAX_TRIES 次
  local i out; out="$WORK/live.wasm"
  for ((i=1; i<=MAX_TRIES; i++)); do
    local w; w=$(fetch_once "$out"); local rc=$?
    TRY_CODE=${w%% *}; TRY_SIZE=${w##* }
    local have=0; [ -f "$out" ] && have=$(stat -c%s "$out" 2>/dev/null || echo 0)
    # 可信条件：HTTP 200 + 有内容 + 落盘字节数 == size_download + (CL 未知 或 相等) + \0asm 魔数
    if [ "$rc" -eq 0 ] && [ "$TRY_CODE" = "200" ] && [ "$have" -gt 0 ] && [ "$have" = "$TRY_SIZE" ] \
       && { [ -z "$CL" ] || [ "$have" = "$CL" ]; } \
       && [ "$(head -c4 "$out" | od -An -tx1 | tr -d ' \n')" = "0061736d" ]; then
      ON_BYTES=$have
      ON_MD5=$(md5sum "$out" 2>/dev/null | awk '{print $1}')
      ON_FILE="$out"
      [ -n "$ON_MD5" ] && return 0
    fi
    if [ "$i" -lt "$MAX_TRIES" ]; then
      warn "下载不可信（第 $i/$MAX_TRIES 次: http=$TRY_CODE size_download=$TRY_SIZE 落盘=$have CL=${CL:-unknown}）→ 重试"
      sleep 3
    fi
  done
  return 1
}

ON_BYTES=0; ON_MD5=""; ON_FILE=""
ON_OK=0
if download_checked; then
  ON_OK=1
else
  # 补一条直观原因
  FLAKY_WHY="下载 $MAX_TRIES 次都不可信"
  [ -n "${CL:-}" ] && FLAKY_WHY="$FLAKY_WHY（http=$TRY_CODE 落盘=$TRY_SIZE CL=$CL）"
  [ -z "${CL:-}" ] && FLAKY_WHY="$FLAKY_WHY（http=$TRY_CODE 落盘=$TRY_SIZE，CL 不可知）"
fi

# 线上构建戳（明细用，不参与判定）
BUILD=""
if [ -f "$WORK/live.html" ] || curl -sS --max-time "$TMO_HEAD" -o "$WORK/live.html" "${PUBLIC_URL}?fresh=$RANDOM" 2>/dev/null; then
  BUILD=$(sed -n "s/.*var BUILD = '\([^']*\)'.*/\1/p" "$WORK/live.html" 2>/dev/null | head -1)
fi

# ---------------- 判定 ----------------
STATUS=""; RC=12; DETAIL=""; LEGACY=""
if [ "$ON_OK" -ne 1 ]; then
  STATUS="NETWORK_FLAKY"; LEGACY="NETWORK_FLAKY"; RC=12
  DETAIL="$FLAKY_WHY，不做内容判定（不是线上内容不对）"
else
  ON_BYTES_EQ_REC=0; ON_MD5_EQ_REC=0; ON_MD5_EQ_LOC=0; ON_BYTES_EQ_LOC=0
  { [ -n "$REC_MD5" ] && [ "$ON_MD5" = "$REC_MD5" ]; } && ON_MD5_EQ_REC=1
  { [ -n "$REC_BYTES" ] && [ "$ON_BYTES" = "$REC_BYTES" ]; } && ON_BYTES_EQ_REC=1
  { [ "$LOCAL_OK" -eq 1 ] && [ "$ON_MD5" = "$LOCAL_MD5" ]; } && ON_MD5_EQ_LOC=1
  { [ "$LOCAL_OK" -eq 1 ] && [ "$ON_BYTES" = "$LOCAL_BYTES" ]; } && ON_BYTES_EQ_LOC=1

  HAVE_REC=0
  { [ -n "$REC_MD5" ] && [ -n "$REC_BYTES" ]; } && HAVE_REC=1

  if [ "$HAVE_REC" -eq 1 ]; then
    if [ "$ON_MD5_EQ_REC" -eq 1 ] && [ "$ON_BYTES_EQ_REC" -eq 1 ]; then
      # 线上 == 留痕
      if [ "$LOCAL_OK" -eq 0 ]; then
        STATUS="FRESH"; LEGACY="FRESH"; RC=0
        DETAIL="线上==留痕（本地无 wasm 产物，只核对了这两路）"
      elif [ "$ON_MD5_EQ_LOC" -eq 1 ] && [ "$ON_BYTES_EQ_LOC" -eq 1 ]; then
        STATUS="FRESH"; LEGACY="FRESH"; RC=0
        DETAIL="线上==本地==留痕，三方一致"
      else
        STATUS="STALE_LOCAL"; LEGACY="STALE"; RC=10
        DETAIL="线上==留痕但本地变了（本地 ${LOCAL_BYTES}B/${LOCAL_MD5:0:12} vs 线上 ${ON_BYTES}B/${ON_MD5:0:12}）→ 本地已改未部署"
      fi
    else
      # 线上 != 留痕 —— 二次确认后才敢判 DRIFT_ONLINE
      conf_out="$WORK/confirm.wasm"
      w2=$(fetch_once "$conf_out"); rc2=$?
      c_code=${w2%% *}; c_size=${w2##* }
      have2=0; [ -f "$conf_out" ] && have2=$(stat -c%s "$conf_out" 2>/dev/null || echo 0)
      c_md5=$(md5sum "$conf_out" 2>/dev/null | awk '{print $1}')
      c_ok=0
      if [ "$rc2" -eq 0 ] && [ "$c_code" = "200" ] && [ "$have2" -gt 0 ] && [ "$have2" = "$c_size" ] \
         && { [ -z "$CL" ] || [ "$have2" = "$CL" ]; } && [ -n "$c_md5" ]; then
        c_ok=1
      fi
      if [ "$c_ok" -ne 1 ]; then
        STATUS="NETWORK_FLAKY"; LEGACY="NETWORK_FLAKY"; RC=12
        DETAIL="二次确认下载不可信（http=$c_code 落盘=$have2 CL=${CL:-unknown}）→ 不敢判 DRIFT_ONLINE"
      elif [ "$c_md5" != "$ON_MD5" ]; then
        STATUS="NETWORK_FLAKY"; LEGACY="NETWORK_FLAKY"; RC=12
        DETAIL="两次下载 md5 不一致（${ON_MD5:0:12} vs ${c_md5:0:12}）→ 下载被截断/缓存不一致，不是线上内容不对"
      else
        STATUS="DRIFT_ONLINE"; LEGACY="STALE"; RC=11
        if [ "$ON_MD5_EQ_LOC" -eq 1 ]; then
          DETAIL="线上(${ON_BYTES}B/${ON_MD5:0:12})==本地但 != 留痕(${REC_BYTES}B/${REC_MD5:0:12}) → 留痕过期/半完成部署，需人工核对"
        else
          DETAIL="线上(${ON_BYTES}B/${ON_MD5:0:12}) != 留痕(${REC_BYTES}B/${REC_MD5:0:12}) 且 != 本地 → 有人在别处部署或手改了线上"
        fi
      fi
    fi
  else
    # 留痕不可用：退回线上 vs 本地
    if [ "$LOCAL_OK" -eq 1 ] && [ "$ON_MD5_EQ_LOC" -eq 1 ] && [ "$ON_BYTES_EQ_LOC" -eq 1 ]; then
      STATUS="FRESH"; LEGACY="FRESH"; RC=0
      DETAIL="留痕缺失/不可解析，按 线上==本地 判定"
    elif [ "$LOCAL_OK" -eq 1 ]; then
      STATUS="STALE_LOCAL"; LEGACY="STALE"; RC=10
      DETAIL="留痕缺失，线上(${ON_BYTES}B/${ON_MD5:0:12}) != 本地(${LOCAL_BYTES}B/${LOCAL_MD5:0:12})"
    else
      STATUS="NETWORK_FLAKY"; LEGACY="NETWORK_FLAKY"; RC=12
      DETAIL="留痕缺失且本地无 wasm，三路都无法比对（线上 ${ON_BYTES}B/${ON_MD5:0:12} 已取到）"
    fi
  fi
fi

STAMP_MATCH="n/a"
if [ -n "${REC_STAMP:-}" ] && [ -n "${BUILD:-}" ]; then
  if [ "$BUILD" = "$REC_STAMP" ]; then STAMP_MATCH="yes"; else STAMP_MATCH="NO"; fi
fi

# ---- 源码比本地 wasm 新？（2026-12-07 教训：FRESH 只能证明"线上==本地产物"，
#      证明不了"本地产物==最新源码"。曾出现源码 04:03 改、wasm 还是 04:00 的，三者仍判 FRESH。）
# 只在原本 FRESH 时降级，避免盖掉更严重的 NETWORK_FLAKY / DRIFT_ONLINE。
if [ "$STATUS" = "FRESH" ]; then
  # 只把"比 wasm 新 **且 与 HEAD 不同**"的源码算作未部署改动。
  # 只看 mtime 会误报：临时改一改再改回来（如截图时临时 open=true）mtime 就变新了，
  # 但内容与已提交版本一致 —— 那不是"未部署"，那是"改回原样"。
  NEWER=$(find src -name '*.rs' -newer target/wasm32-unknown-unknown/release/xsj.wasm 2>/dev/null)
  if [ -n "$NEWER" ]; then
    DIRTY=$(git -C "$ROOT" status --porcelain -- src 2>/dev/null | head -3 | tr '\n' ' ')
    [ -z "$DIRTY" ] && NEWER=""
    [ -n "$NEWER" ] && NEWER=$(printf '%s ' $NEWER)
  fi
  if [ -n "$NEWER" ]; then
    STATUS="STALE_SOURCE"; LEGACY="STALE_SOURCE"; RC=13
    DETAIL="以下源码比本地 wasm 新（未重新构建）：$NEWER"
  fi
fi

# ---------------- 输出 ----------------
if [ "$JSONOUT" -eq 1 ]; then
  jstr() { local v="${1:-}"; v=${v//\\/\\\\}; v=${v//\"/\\\"}; printf '"%s"' "$v"; }
  # "verdict" 保持旧口径（healthcheck.sh 依赖）; "status" 是新口径
  printf '{"status":"%s","verdict":"%s","build":%s,"stamp":%s,"stamp_match":"%s","local_bytes":%s,"live_bytes":%s,"record_bytes":%s,"local_md5":%s,"live_md5":%s,"record_md5":%s,"content_length":%s,"url":%s,"detail":%s}\n' \
    "$STATUS" "$LEGACY" "$(jstr "$BUILD")" "$(jstr "$REC_STAMP")" "$STAMP_MATCH" \
    "$LOCAL_BYTES" "$ON_BYTES" "$( [ -n "$REC_BYTES" ] && echo "$REC_BYTES" || echo null )" \
    "$(jstr "$LOCAL_MD5")" "$(jstr "$ON_MD5")" "$(jstr "$REC_MD5")" \
    "$( [ -n "${CL:-}" ] && echo "$CL" || echo null )" \
    "$(jstr "$PUBLIC_URL")" "$(jstr "$DETAIL")"
else
  say "线上 wasm : ${ON_BYTES}B md5 ${ON_MD5:0:12}（HTTP, 落盘字节==$([ -n "${CL:-}" ] && echo "CL($CL)" || echo 'CL未知')）"
  say "本地 wasm : ${LOCAL_BYTES}B md5 ${LOCAL_MD5:0:12}"
  say "部署留痕 : ${REC_BYTES:-?}B md5 ${REC_MD5:0:12} stamp ${REC_STAMP:-?}"
  say "线上构建戳: ${BUILD:-<未取到>}（stamp_match=$STAMP_MATCH，仅明细）"
  say "$STATUS $DETAIL"
fi

ONE_LINE="$STATUS $DETAIL"
if [ "$RECORD" -eq 1 ]; then
  mkdir -p "$ROOT/docs" 2>/dev/null
  if [ -f "$HISTLOG" ] && [ "$(stat -c%s "$HISTLOG" 2>/dev/null || echo 0)" -gt "$LOG_MAX" ]; then
    mv -f "$HISTLOG" "$HISTLOG.1" 2>/dev/null || rm -f "$HISTLOG"
  fi
  printf '%s %s\n' "$(date '+%m-%d %H:%M:%S')" "$ONE_LINE" >> "$HISTLOG" 2>/dev/null
fi

# JSON 模式下必须让 JSON 是**最后一行**：healthcheck.sh 用 `--json | tail -1` 再 `case \{*` 解析。
# （曾经这里无条件打一行人类可读结论，导致 tail -1 拿到纯文本，healthcheck 判"脚本无输出"。）
[ "$JSONOUT" -eq 0 ] && printf '%s\n' "$ONE_LINE"
exit "$RC"
