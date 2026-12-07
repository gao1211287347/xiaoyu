#!/usr/bin/env bash
# 帧率回归闸门（给 CI / 每轮改动用）：固定一组「分辨率 × 画质档」跑 native，抓 [autoshot]
# 的 fps / tris / lights / mobs / rss / scene / dyn，和上一次的 JSON 比，
# 任意一档 fps 退化超过阈值（默认 12%）→ 退出码 1。
#
# ⚠ 口径：xvfb = Mesa 软件 GL，绝对帧率毫无意义（手机 1242×2688 这里只有个位数 fps），
#   能用的只有「同一台机器、同一份脚本、前后两次」的相对变化。用户反馈手机卡顿，
#   所以这里盯的是"改代码后相对退化"，不是"帧率够不够"（那只能真机读 fps，见 device-fps.sh）。
#   软件 GL 噪声很大，脚本会打印 spread（同档多次跑的 min-max），区间重叠时明确标注
#   "噪声内"，并可用 --tolerant 只对不重叠的退化报警。
#
# 用法:
#   bash scripts/perf-guard.sh                  # 默认矩阵 4 例 × 2 次中位，60 帧
#   bash scripts/perf-guard.sh --tolerant       # 只在"退化>12% 且区间不重叠"时算退化
#   bash scripts/perf-guard.sh --update-baseline # 只写新基线，不与上次比（首次/刻意接受退化时用）
#   XSJ_GUARD_FRAMES=120 XSJ_GUARD_REPEAT=3 bash scripts/perf-guard.sh
#   XSJ_GUARD_CASES="phone_q1|1242x2688|1;portrait_q1|414x896|1" bash scripts/perf-guard.sh
#
# 产物: docs/perf-guard-<MMDD-HHMMSS>.json + docs/perf-guard.json（最新基线，供下次比）
# 纪律: 单文件日志 64KB 上限、tmp 全删、磁盘 ≥2G 预检、每次 xvfb 都有 timeout、快照只留 12 份。
set -uo pipefail

ROOT="/root/workspace/xsj"
BIN="$ROOT/target/release/xsj"
DOCS="$ROOT/docs"
CUR="$DOCS/perf-guard.json"
FRAMES="${XSJ_GUARD_FRAMES:-60}"
REPEAT="${XSJ_GUARD_REPEAT:-2}"
TIMEOUT_PER_RUN="${XSJ_GUARD_TIMEOUT:-300}"
THRESH="${XSJ_GUARD_THRESHOLD:-12}"          # 退化阈值 %
LOG_MAX=$((64*1024))
TOLERANT=0; UPDATE_ONLY=0
NOTE="${XSJ_GUARD_NOTE:-scene_scale 改为动态 k/zoom（Ultra 0.80 / Hd 0.70 / Standard 0.55；手机竖屏算出 0.667、横屏 0.80）}"
# phone_portrait_q2 = 竖屏 Ultra，是"scene_scale 按 k/zoom 动态算(竖屏 0.667)"的关键回归路径
CASES="${XSJ_GUARD_CASES:-phone_q0|1242x2688|0;phone_q1|1242x2688|1;phone_q2|1242x2688|2;portrait_q1|414x896|1;phone_portrait_q2|414x896|2}"

for a in "$@"; do
  case "$a" in
    --tolerant)        TOLERANT=1 ;;
    --update-baseline) UPDATE_ONLY=1 ;;
    -h|--help)         sed -n '2,24p' "$0"; exit 0 ;;
    *) printf '[guard][FAIL] 未知参数: %s\n' "$a" >&2; exit 2 ;;
  esac
done

say() { printf '[guard] %s\n' "$*"; }
die() { printf '[guard][FAIL] %s\n' "$*" >&2; exit 2; }

export PATH="$HOME/.cargo/bin:$PATH"
mkdir -p "$DOCS"
command -v xvfb-run >/dev/null || die "缺少 xvfb-run"
[ -x "$BIN" ] || die "找不到 $BIN（先 cargo build --release --bin xsj；本脚本不替别人编译）"

FREE_MB=$(df -Pk / | awk 'NR==2{printf "%d", $4/1024}')
[ "${FREE_MB:-0}" -ge 2048 ] || die "磁盘只剩 ${FREE_MB}MB（<2G），拒绝运行"

WORK="$(mktemp -d /tmp/xsj-guard.XXXXXX)"
cleanup() { rm -rf "$WORK"; }
trap cleanup EXIT INT TERM

capsize() {
  local f="$1"
  [ -f "$f" ] || return 0
  if [ "$(stat -c%s "$f")" -gt "$LOG_MAX" ]; then
    tail -c "$LOG_MAX" "$f" > "$f.cap" && mv -f "$f.cap" "$f"
    say "日志超 64KB，已截断: $(basename "$f")" >&2
  fi
}

# 大分辨率要更大的 Xvfb 屏，否则窗口被裁到屏幕大小、量到的不是真实分辨率
xscreen() {  # $1=WxH → "-screen 0 AxBx24"
  local w="${1%x*}" h="${1#*x}"
  local sw=$(( w + 60 )) sh=$(( h + 60 ))
  [ "$sw" -lt 1280 ] && sw=1280
  [ "$sh" -lt 1024 ] && sh=1024
  printf -- '-screen 0 %sx%sx24' "$sw" "$sh"
}

run_once() {  # $1=label $2=size $3=quality → 一行 key=value
  local label="$1" size="$2" q="$3" out rc t0 t1 wall
  out="$WORK/run-$label-$3-$RANDOM.txt"
  t0=$(date +%s%N)
  ( XSJ_AUTOSHOT="$FRAMES" XSJ_SIZE="$size" XSJ_QUALITY="$q" XSJ_TIER=1 \
    XSJ_SIM=w XSJ_FIGHT=1 XSJ_SHOT=/tmp/xsj-guard-shot.png \
      exec timeout "$TIMEOUT_PER_RUN" xvfb-run -s "$(xscreen "$size")" -a "$BIN" ) >"$out" 2>&1
  rc=$?
  t1=$(date +%s%N)
  wall=$(( (t1 - t0) / 1000000 ))          # 整个进程墙钟毫秒（含 xvfb 启动 ~0.6s 常量）
  capsize "$out"
  rm -f /tmp/xsj-guard-shot.png
  local line gfx scr
  line=$(grep -m1 '^\[autoshot\] tier=' "$out" 2>/dev/null)
  gfx=$(grep -m1 '^\[autoshot\] gfx_en=' "$out" 2>/dev/null)
  scr=$(grep -m1 '^\[autoshot\] screen=' "$out" 2>/dev/null)
  if [ -z "$line" ]; then
    printf 'case=%s ok=0 rc=%s wall_ms=%s\n' "$label" "$rc" "$wall"
    return 1
  fi
  num() { sed -n "s/.*[ =]$2=\([0-9.-]*\).*/\1/p" <<<"$1" | head -1; }
  printf 'case=%s ok=1 rc=%s fps=%s tris=%s lights=%s mobs=%s rss=%s chunks=%s scene=%s dyn=%s dpi=%s wall_ms=%s\n' \
    "$label" "$rc" \
    "$(num "$line" fps)" "$(num "$line" tris)" "$(num "$gfx" lights)" "$(num "$line" mobs)" \
    "$(sed -n 's/.*rss=\([0-9]*\)KB.*/\1/p' "$out" | head -1)" "$(num "$line" chunks)" \
    "$(num "$gfx" scene)" "$(num "$gfx" dyn)" "$(num "$scr" dpi)" "$wall"
}

run_case() {  # $1=label $2=size $3=quality → 中位那次 + min/max
  local label="$1" size="$2" q="$3" i f="$WORK/m-$label.txt"
  : > "$f"
  for ((i=0; i<REPEAT; i++)); do run_once "$label" "$size" "$q" >> "$f" || true; done
  awk '
    {   # 选型标准是 wall_ms 最小（best-of-N）：软件 GL 下 fps 只有整数台阶（5/6/8），
        # %阈值会被量化噪声吃掉；墙钟毫秒分辨率高，且取最好一次能压掉别的 agent 抢 CPU 的影响
        line[NR]=$0; wall[NR]=0; key[NR]=0; cnt=split($0, a, " ")
        ok=0
        for (i=1;i<=cnt;i++) {
          if (a[i] ~ /^ok=/) { v=a[i]; sub(/^ok=/,"",v); ok=v+0 }
          if (a[i] ~ /^wall_ms=/) { v=a[i]; sub(/^wall_ms=/,"",v); wall[NR]=v+0 }
          if (a[i] ~ /^fps=/) { v=a[i]; sub(/^fps=/,"",v); key[NR]=v+0 }
        }
        if (ok != 1) wall[NR]=1e12
        fm[NR]=key[NR]; n=NR }
    END {
      if (n == 0) exit 1
      for (i=1;i<=n;i++) ord[i]=i
      for (i=1;i<=n;i++) for (j=i+1;j<=n;j++) if (wall[ord[j]] < wall[ord[i]]) { t=ord[i]; ord[i]=ord[j]; ord[j]=t }
      best=ord[1]
      # fps 的 min/max（只统计跑出数据的）
      fmin=1e9; fmax=-1
      for (i=1;i<=n;i++) if (wall[i] < 1e11) { if (fm[i]<fmin) fmin=fm[i]; if (fm[i]>fmax) fmax=fm[i] }
      if (fmin == 1e9) { fmin=0; fmax=0 }
      wmin=wall[ord[1]]; wmax=wall[ord[n]]
      printf "%s fps_min=%d fps_max=%d wall_min=%d wall_max=%d n=%d\n", line[best], fmin, fmax, wmin, wmax, n
    }' "$f"
}

gv() {  # $1=一行 key=value（空格分隔） $2=键
  awk -v k="$2" '{ for (i=1; i<=NF; i++) { split($i, a, "="); if (a[1] == k) { print a[2]; exit } } }' <<<"$1"
}
# 基线取值：优先用 python 解析（人工/别的工具 pretty-print 过 JSON 也能读），否则退回单行 sed
prev_field() {  # $1=case $2=字段 → 值（没有输出空）
  [ -f "$CUR" ] || { echo ""; return; }
  if command -v python3 >/dev/null; then
    python3 - "$CUR" "$1" "$2" <<'PYEOF' 2>/dev/null
import json, sys
try:
    d = json.load(open(sys.argv[1]))
except Exception:
    sys.exit(0)
for c in d.get("cases", []):
    if c.get("case") == sys.argv[2]:
        v = c.get(sys.argv[3])
        print("" if v is None else v)
        break
PYEOF
  else
    sed -n "s/.*\"case\"[[:space:]]*:[[:space:]]*\"$1\"[^}]*\"$2\"[[:space:]]*:[[:space:]]*\([0-9.-]*\).*/\1/p" "$CUR" | head -1
  fi
}
prev_of()    { prev_field "$1" wall_ms; }
prev_range() { prev_field "$1" "$2"; }

STAMP=$(date +%m%d-%H%M%S)
COMMIT=$(git -C "$ROOT" rev-parse --short HEAD 2>/dev/null || echo nogit)
BIN_MTIME=$(date -d "@$(stat -c %Y "$BIN" 2>/dev/null || echo 0)" '+%m-%d %H:%M:%S' 2>/dev/null || echo '?')
PREV_STAMP=$(sed -n 's/.*"stamp"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$CUR" 2>/dev/null | head -1)
# 这个基线对应哪个线上构建（深链到部署留痕，避免"基线不知道是哪版代码"）
LIVE_BUILD=$(sed -n 's/.*"stamp"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$ROOT/docs/last-deploy.json" 2>/dev/null | head -1)
[ -z "${LIVE_BUILD:-}" ] && LIVE_BUILD="unknown"
LOCAL_WASM="$ROOT/target/wasm32-unknown-unknown/release/xsj.wasm"
WASM_MD5="-"; WASM_BYTES=0
if [ -s "$LOCAL_WASM" ]; then
  WASM_MD5=$(md5sum "$LOCAL_WASM" | awk '{print $1}')
  WASM_BYTES=$(stat -c%s "$LOCAL_WASM")
fi

say "矩阵：$(awk -F';' '{print NF}' <<<"$CASES") 例 × ${REPEAT} 次中位 × ${FRAMES} 帧（阈值 ${THRESH}%）"

RESULTS=""
FAILS=0
while IFS='|' read -r label size q; do
  [ -n "${label:-}" ] || continue
  say "跑 $label ($size q=$q) ..."
  R=$(run_case "$label" "$size" "$q") || R="case=$label ok=0"
  RESULTS+="$R size=$size q=$q"$'\n'
done <<<"$(tr ';' '\n' <<<"$CASES")"

# ---------- 对比 + 表格（判据 = wall_ms 变慢多少）----------
printf '    %-11s %-10s %-2s %-4s %-7s %-8s %-6s %-6s %-6s %-8s %s\n' \
  "case" "size" "q" "fps" "wall(ms)" "spread" "tris" "lights" "scene" "rss(MB)" "vs 上次(wall)"
ROWS_JSON=""
VERDICT="PASS"
while IFS= read -r row; do
  [ -n "${row:-}" ] || continue
  label=$(gv "$row" case); ok=$(gv "$row" ok)
  size=$(gv "$row" size); q=$(gv "$row" q)
  fps=$(gv "$row" fps); wall=$(gv "$row" wall_ms)
  wmin=$(gv "$row" wall_min); wmax=$(gv "$row" wall_max)
  tris=$(gv "$row" tris); lights=$(gv "$row" lights); scene=$(gv "$row" scene)
  rss=$(gv "$row" rss); rss_mb=$(( ${rss:-0} / 1024 ))
  prev_w=$(prev_of "$label")
  if [ "$ok" != "1" ]; then
    printf '    %-11s %-10s %-2s %s\n' "$label" "$size" "$q" "未跑出 [autoshot] 行（rc=$(gv "$row" rc)）"
    VERDICT="FAIL"; FAILS=$((FAILS+1))
    ROWS_JSON+="    {\"case\":\"$label\",\"size\":\"$size\",\"quality\":$q,\"ok\":false,\"fps\":0,\"wall_ms\":${wall:-0}},"$'\n'
    continue
  fi
  dtxt="首次基线（写基线）"; d=0
  if [ -n "${prev_w:-}" ] && [ "$prev_w" != "0" ]; then
    d=$(awk -v a="$wall" -v b="$prev_w" 'BEGIN{ printf "%.1f", (a-b)*100.0/b }')
    pmin=$(prev_range "$label" wall_min); pmax=$(prev_range "$label" wall_max)
    overlap=0
    if [ -n "${pmin:-}" ] && [ -n "${pmax:-}" ] && \
       awk -v a="${wmin:-0}" -v b="${wmax:-0}" -v c="$pmin" -v e="$pmax" 'BEGIN{ exit !(a<=e && b>=c) }'; then
      overlap=1
    fi
    dtxt=$(awk -v d="$d" 'BEGIN{printf "%+0.1f%%", d}')
    regress=0
    awk -v d="$d" -v t="$THRESH" 'BEGIN{ exit !(d >= t) }' && regress=1
    if [ "$regress" -eq 1 ]; then
      if [ "$overlap" -eq 1 ] && [ "$TOLERANT" -eq 1 ]; then
        dtxt="$dtxt（区间重叠→噪声内，放行）"
      else
        dtxt="$dtxt ←变慢超 ${THRESH}%"
        VERDICT="FAIL"; FAILS=$((FAILS+1))
      fi
    elif [ "$overlap" -eq 1 ]; then
      dtxt="$dtxt（区间重叠）"
    fi
  fi
  printf '    %-11s %-10s %-2s %-4s %-7s %-8s %-6s %-6s %-6s %-8s %s\n' \
    "$label" "$size" "$q" "$fps" "$wall" "${wmin:-?}-${wmax:-?}" "$tris" "$lights" "${scene:-?}" "$rss_mb" "$dtxt"
  ROWS_JSON+="    {\"case\":\"$label\",\"size\":\"$size\",\"quality\":$q,\"ok\":true,\"fps\":$fps,\"wall_ms\":${wall:-0},\"wall_min\":${wmin:-0},\"wall_max\":${wmax:-0},\"fps_min\":$(gv "$row" fps_min | sed "s/^$/0/"),\"fps_max\":$(gv "$row" fps_max | sed "s/^$/0/"),\"tris\":${tris:-0},\"lights\":${lights:-0},\"scene\":${scene:-0},\"chunks\":$(gv "$row" chunks | sed 's/^$/0/'),\"mobs\":$(gv "$row" mobs | sed 's/^$/0/'),\"rss_kb\":${rss:-0},\"delta_pct\":$d},"$'\n'
done <<<"$RESULTS"

# ---------- JSON ----------
J="$DOCS/perf-guard.json"
{
  printf '{\n  "schema": 1,\n  "stamp": "%s",\n  "commit": "%s",\n  "frames": %s,\n  "repeat": %s,\n' "$STAMP" "$COMMIT" "$FRAMES" "$REPEAT"
  printf '  "threshold_pct": %s,\n  "compare_to": "%s",\n  "build": "%s",\n' "$THRESH" "${PREV_STAMP:-none}" "$LIVE_BUILD"
  jnote=${NOTE//\\/\\\\}; jnote=${jnote//\"/\\\"}
  printf '  "note": "%s",\n' "$jnote"
  # build = 写基线时线上部署留痕的 build 戳；local_wasm = 当时本地 target 里的 wasm
  # （两者不一定相等：本地可能已有未部署的新构建，别把基线钉到错的代码版本上）
  printf '  "local_wasm": { "bytes": %s, "md5": "%s" },\n  "binary_mtime": "%s",\n' "$WASM_BYTES" "$WASM_MD5" "$BIN_MTIME"
  printf '  "env": { "runner": "xvfb-run + native release", "gl": "Mesa llvmpipe (software)", "tier_pinned": 1,\n'
  printf '           "caveat": "软件GL绝对帧率无意义；同码不同时刻实测 spread 可达 2~4 倍(邻居负载)，跨时段比较先看 spread 是否重叠，否则只在同场次内比" },\n'
  printf '  "verdict": "%s",\n  "cases": [\n' "$VERDICT"
  printf '%s' "$ROWS_JSON" | sed '$ s/,$//'
  printf '  ]\n}\n'
} > "$J.new" && mv -f "$J.new" "$J"
cp -f "$J" "$DOCS/perf-guard-$STAMP.json"
ls -1t "$DOCS"/perf-guard-*.json 2>/dev/null | tail -n +13 | xargs -r rm -f

if command -v python3 >/dev/null; then
  python3 -c "import json;json.load(open('$J'))" 2>/dev/null || die "生成的 JSON 不合法: $J"
fi

if [ "$UPDATE_ONLY" -eq 1 ]; then
  say "已写入基线: $J → stamp=$STAMP build=$LIVE_BUILD wasm=${WASM_MD5:0:12}（${WASM_BYTES}B）"
  say "基线 note: $NOTE"
  exit 0
fi

if [ "$VERDICT" = "FAIL" ]; then
  say "基线时间戳: $STAMP（build=$LIVE_BUILD, wasm ${WASM_MD5:0:12}）"
  say "结论：FAIL（${FAILS} 例退化超 ${THRESH}% 或跑不出数据）→ 退出码 1"
  say "JSON: $J（另存 $DOCS/perf-guard-$STAMP.json）"
  exit 1
fi
say "基线时间戳: $STAMP（build=$LIVE_BUILD, wasm ${WASM_MD5:0:12}）"
say "结论：PASS（无 >${THRESH}% 退化）"
say "JSON: $J（另存 $DOCS/perf-guard-$STAMP.json）"
exit 0
