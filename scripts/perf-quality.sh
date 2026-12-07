#!/usr/bin/env bash
# 画质档位性能基线（Standard / HD / Ultra）：XSJ_QUALITY=0/1/2 各跑一次 native，
# 抓 [autoshot] 里的 fps / lights / tris / chunks / rss，产出可版本化对比的 JSON + 表格。
#
# ⚠ 口径：xvfb = Mesa 软件 GL（llvmpipe），帧率远低于真机。这些数字只用于
#   「同一台机器、同一份代码、不同画质档之间」的相对比较，不能当帧率规格对外报。
#
# 用法:
#   bash scripts/perf-quality.sh                 # 默认 180 帧、896x414、复用已有二进制
#   bash scripts/perf-quality.sh --build         # 先编译 native（src 半成品时会失败，按约定忽略）
#   XSJ_FRAMES=240 XSJ_SIZE=414x896 bash scripts/perf-quality.sh
#   bash scripts/perf-quality.sh --no-fight      # 不刷怪（看空场景纯渲染开销）
#
# 产物: docs/perf-quality-<MMDD-HHMMSS>.json + docs/perf-quality.json（最新一份）
# 纪律: 单文件日志上限 64KB、临时文件落 /tmp 且退出即删、磁盘 ≥2G 预检、不留长跑进程。
set -uo pipefail

ROOT="/root/workspace/xsj"
BIN="$ROOT/target/release/xsj"
DOCS="$ROOT/docs"
FRAMES="${XSJ_FRAMES:-180}"
SIZE="${XSJ_SIZE:-896x414}"
# 钉住 art 档（XSJ_TIER），让三次跑的唯一变量只有 gfx 画质档，否则 mobs/chunks 也跟着变，没法比
TIER="${XSJ_TIER:-1}"
TIMEOUT_PER_RUN="${XSJ_TIMEOUT:-240}"
LOG_MAX=$((64*1024))
BUILD=0; FIGHT=1

for a in "$@"; do
  case "$a" in
    --build)    BUILD=1 ;;
    --no-build) BUILD=0 ;;
    --no-fight) FIGHT=0 ;;
    -h|--help)  sed -n '2,20p' "$0"; exit 0 ;;
    *) printf '[perfq][FAIL] 未知参数: %s\n' "$a" >&2; exit 2 ;;
  esac
done

say() { printf '[perfq] %s\n' "$*"; }
die() { printf '[perfq][FAIL] %s\n' "$*" >&2; exit 2; }

export PATH="$HOME/.cargo/bin:$PATH"
mkdir -p "$DOCS"
command -v xvfb-run >/dev/null || die "缺少 xvfb-run（装 xvfb，或本机不支持软件 GL 跑测）"

FREE_MB=$(df -Pk / | awk 'NR==2{printf "%d", $4/1024}')
[ "${FREE_MB:-0}" -ge 2048 ] || die "磁盘只剩 ${FREE_MB}MB（<2G），拒绝运行"

WORK="$(mktemp -d /tmp/xsj-perfq.XXXXXX)"
cleanup() { rm -rf "$WORK"; }
trap cleanup EXIT INT TERM

if [ "$BUILD" -eq 1 ]; then
  say "构建 native（release）..."
  if ! ( cd "$ROOT" && cargo build --release --bin xsj ) 2>"$WORK/build.err"; then
    tail -6 "$WORK/build.err" | sed 's/^/    /'
    die "native 构建失败（若 src 是别人半成品，去掉 --build 用现有二进制做相对基线）"
  fi
fi
[ -x "$BIN" ] || die "找不到 $BIN（先 cargo build --release --bin xsj）"

capsize() {
  local f="$1"
  [ -f "$f" ] || return 0
  if [ "$(stat -c%s "$f")" -gt "$LOG_MAX" ]; then
    tail -c "$LOG_MAX" "$f" > "$f.cap" && mv -f "$f.cap" "$f"
    say "日志超 64KB，已截断: $(basename "$f")" >&2
  fi
}

# 单档位跑一次 → stdout 一行 key=value
run_q() {  # $1=0/1/2
  local q="$1"
  local out="$WORK/run-q$q.txt" rc line
  ( XSJ_AUTOSHOT="$FRAMES" XSJ_SIZE="$SIZE" XSJ_QUALITY="$q" XSJ_TIER="$TIER" XSJ_SIM=w \
    XSJ_FIGHT="$FIGHT" XSJ_SHOT="/tmp/xsj-perfq-q$q.png" \
      exec timeout "$TIMEOUT_PER_RUN" xvfb-run -a "$BIN" ) >"$out" 2>&1
  rc=$?
  capsize "$out"
  rm -f "/tmp/xsj-perfq-q$q.png"

  line=$(grep -m1 '^\[autoshot\] tier=' "$out" 2>/dev/null)
  local gfx; gfx=$(grep -m1 '^\[autoshot\] gfx_en=' "$out" 2>/dev/null)
  if [ -z "$line" ]; then
    printf 'q=%s ok=0 rc=%s\n' "$q" "$rc"
    return 1
  fi
  local fps tris chunks mobs chests portals tier artq rss
  fps=$(sed -n 's/.*fps=\([0-9-]*\).*/\1/p' <<<"$line")
  tris=$(sed -n 's/.*tris=\([0-9]*\).*/\1/p' <<<"$line")
  chunks=$(sed -n 's/.*chunks=\([0-9]*\).*/\1/p' <<<"$line")
  mobs=$(sed -n 's/.*mobs=\([0-9]*\).*/\1/p' <<<"$line")
  tier=$(sed -n 's/.*tier=\([0-9]*\).*/\1/p' <<<"$line")
  artq=$(sed -n 's/.* q=\([0-9.]*\).*/\1/p' <<<"$line")
  chests=$(sed -n 's/.*chests=\([0-9]*\).*/\1/p' <<<"$line")
  portals=$(sed -n 's/.*portals=\([0-9]*\).*/\1/p' <<<"$line")
  rss=$(sed -n 's/.*rss=\([0-9]*\)KB.*/\1/p' "$out" | head -1)
  local gfx_en gfx_q lights amb day
  gfx_en=$(sed -n 's/.*gfx_en=\([a-z]*\).*/\1/p' <<<"$gfx")
  gfx_q=$(sed -n 's/.*gfx_en=[a-z]* q=\([0-9]*\).*/\1/p' <<<"$gfx")
  lights=$(sed -n 's/.*lights=\([0-9]*\).*/\1/p' <<<"$gfx")
  amb=$(sed -n 's/.*amb=(\([^)]*\)).*/\1/p' <<<"$gfx")
  day=$(sed -n 's/.*day=\([0-9.-]*\).*/\1/p' <<<"$gfx")   # 注意 gfx 行末尾还有 water=，别用 $ 锚定
  printf 'q=%s ok=1 rc=%s fps=%s lights=%s tris=%s chunks=%s mobs=%s rss=%s gfx_en=%s gfx_q=%s artq=%s tier=%s day=%s chests=%s portals=%s\n' \
    "$q" "$rc" "${fps:-0}" "${lights:-0}" "${tris:-0}" "${chunks:-0}" "${mobs:-0}" "${rss:-0}" \
    "${gfx_en:-?}" "${gfx_q:-?}" "${artq:-?}" "${tier:-?}" "${day:-?}" "${chests:-0}" "${portals:-0}"
}

# 同一档跑 N 次取中位数（软件 GL 抖动 ±10%，单次样本不足以下结论）
REPEAT="${XSJ_REPEAT:-3}"
run_median() {  # $1=0/1/2 → 一行 key=value（fps 中位那次）
  local q="$1" i f="$WORK/m-q$1.txt"
  : > "$f"
  for ((i=0; i<REPEAT; i++)); do run_q "$q" >> "$f" || true; done
  awk '
    {   # awk 里 \b 是退格不是词边界，别用正则提取；按空格切字段找 fps=
        line[NR]=$0; key[NR]=0; cnt=split($0, a, " ")
        for (i=1; i<=cnt; i++) if (a[i] ~ /^fps=/) { v=a[i]; sub(/^fps=/,"",v); key[NR]=v+0 }
        n=NR }
    END {
      if (n == 0) { exit 1 }
      # 按 fps 插入排序后的中位序号
      for (i=1; i<=n; i++) ord[i]=i
      for (i=1; i<=n; i++) for (j=i+1; j<=n; j++) if (key[ord[j]] < key[ord[i]]) { t=ord[i]; ord[i]=ord[j]; ord[j]=t }
      m = int((n+1)/2)
      printf "%s fps_min=%d fps_max=%d n=%d\n", line[ord[m]], key[ord[1]], key[ord[n]], n
    }' "$f"
}

qname() { case "$1" in 0) echo Standard ;; 1) echo HD ;; 2) echo Ultra ;; *) echo "Q$1" ;; esac; }

say "画质档位基线：${FRAMES} 帧 × 3 档 × ${REPEAT} 次取中位（XSJ_SIZE=$SIZE, FIGHT=$FIGHT, XSJ_TIER=$TIER 钉死, 软件 GL）"
R0=$(run_median 0) || true
R1=$(run_median 1) || true
R2=$(run_median 2) || true

gv() { sed -n "s/.*\b$2=\([^ ]*\).*/\1/p" <<<"$1"; }
FPS0=$(gv "$R0" fps); FPS0=${FPS0:-0}
FPS0_MIN=$(gv "$R0" fps_min); FPS0_MAX=$(gv "$R0" fps_max)
# 区间重叠 = 这档和 Standard 的差异被噪声吃掉，不能当结论（软件 GL + 多人共用机器）
overlaps() {  # $1=该档 min $2=该档 max
  awk -v a="${1:-0}" -v b="${2:-0}" -v c="${FPS0_MIN:-0}" -v d="${FPS0_MAX:-0}" \
    'BEGIN{ if (a<=d && b>=c) exit 0; exit 1 }'
}

LOADAVG=$(sed -n '1s/ .*//p' /proc/loadavg 2>/dev/null || echo 0)
[ -z "${LOADAVG:-}" ] && LOADAVG=0
NCPU=$(nproc 2>/dev/null || echo 1)
STAMP=$(date +%m%d-%H%M%S)
COMMIT=$(git -C "$ROOT" rev-parse --short HEAD 2>/dev/null || echo nogit)
BIN_BYTES=$(stat -c%s "$BIN" 2>/dev/null || echo 0)
BIN_MTIME=$(date -d "@$(stat -c %Y "$BIN" 2>/dev/null || echo 0)" '+%m-%d %H:%M:%S' 2>/dev/null || echo "?")
WASM_BYTES=$([ -s "$ROOT/target/wasm32-unknown-unknown/release/xsj.wasm" ] && stat -c%s "$ROOT/target/wasm32-unknown-unknown/release/xsj.wasm" || echo 0)

# fps 相对 Standard 的变化百分比（整数，1 位小数）
dpct() {  # $1=该档 fps
  local f="${1:-0}"
  if [ "${FPS0:-0}" -le 0 ]; then echo 0; return; fi
  awk -v a="$f" -v b="$FPS0" 'BEGIN{ printf "%.1f", (a-b)*100.0/b }'
}

json_run() {  # $1=run line
  local s="$1" q; q=$(gv "$s" q)
  printf '    {"quality":%s,"name":"%s","ok":%s,"fps":%s,"lights":%s,"tris":%s,"chunks":%s,"mobs":%s,"rss_kb":%s,"gfx_en":"%s","gfx_q":%s,"art_quality":%s,"day":%s,"fps_delta_pct":%s}' \
    "${q:-0}" "$(qname "${q:-0}")" "$(gv "$s" ok | sed 's/^1$/true/;s/^0$/false/')" \
    "$(gv "$s" fps)" "$(gv "$s" lights)" "$(gv "$s" tris)" "$(gv "$s" chunks)" "$(gv "$s" mobs)" \
    "$(gv "$s" rss)" "$(gv "$s" gfx_en)" "$(gv "$s" gfx_q)" "$(gv "$s" artq)" "$(gv "$s" day)" \
    "$(dpct "$(gv "$s" fps)")"
}

JSON="$DOCS/perf-quality.json"
cat > "$JSON" <<EOF
{
  "schema": 1,
  "stamp": "$STAMP",
  "commit": "$COMMIT",
  "frames": $FRAMES,
  "repeat": $REPEAT,
  "size": "$SIZE",
  "fight": $( [ "$FIGHT" -eq 1 ] && echo true || echo false ),
  "art_tier": $TIER,
  "load": { "loadavg": $LOADAVG, "ncpu": $NCPU },
  "env": {
    "runner": "xvfb-run + native release",
    "gl": "Mesa llvmpipe (software)",
    "caveat": "软件渲染，帧率仅供同机版本间相对比较，不可当真机帧率",
    "log_cap_bytes": $LOG_MAX
  },
  "binary": { "path": "target/release/xsj", "bytes": $BIN_BYTES, "mtime": "$BIN_MTIME" },
  "sizes": { "wasm_bytes": $WASM_BYTES },
  "runs": [
$(json_run "$R0"),
$(json_run "$R1"),
$(json_run "$R2")
  ]
}
EOF
cp -f "$JSON" "$DOCS/perf-quality-$STAMP.json"
# 快照只留最近 8 份，防 docs 无限增长（每个 ~1KB，主要是防事）
ls -1t "$DOCS"/perf-quality-*.json 2>/dev/null | tail -n +9 | xargs -r rm -f

if command -v python3 >/dev/null; then
  python3 -c "import json;json.load(open('$JSON'))" 2>/dev/null && say "JSON 合法: $JSON" || die "生成的 JSON 不合法"
fi

# ---------- 表格 ----------
say "结果（软件 GL，只看相对值）："
printf '    %-9s %-4s %-7s %-6s %-8s %-7s %-5s %-9s %-6s %s\n' \
  "档位" "q" "lights" "tris" "chunks" "mobs" "fps" "rss(MB)" "spread" "Δfps vs Standard"
for s in "$R0" "$R1" "$R2"; do
  q=$(gv "$s" q)
  rss=$(gv "$s" rss); rss_mb=$(( ${rss:-0} / 1024 ))
  d=$(dpct "$(gv "$s" fps)")
  if [ "$q" = "0" ]; then
    dtxt="—（基准）"
  elif overlaps "$(gv "$s" fps_min)" "$(gv "$s" fps_max)"; then
    dtxt=$(awk -v d="$d" 'BEGIN{printf "%+0.1f%%（区间重叠→噪声内，不算结论）", d}')
  else
    dtxt=$(awk -v d="$d" 'BEGIN{printf "%+0.1f%%", d}')
  fi
  if [ "$(gv "$s" ok)" = "1" ]; then
    spread="$(gv "$s" fps_min)-$(gv "$s" fps_max)"
    printf '    %-9s %-4s %-7s %-6s %-8s %-7s %-6s %-9s %-6s %s\n' \
      "$(qname "$q")" "$q" "$(gv "$s" lights)" "$(gv "$s" tris)" "$(gv "$s" chunks)" \
      "$(gv "$s" mobs)" "$(gv "$s" fps)" "$rss_mb" "$spread" "$dtxt"
  else
    printf '    %-9s %-4s 未取到 [autoshot] 行（rc=%s）\n' "$(qname "$q")" "$q" "$(gv "$s" rc)"
  fi
done
awk -v l="$LOADAVG" -v c="$NCPU" 'BEGIN{ if (c>0 && l > c/2) exit 1; exit 0 }' || \
  say "⚠ 采样时 loadavg=${LOADAVG}（${NCPU} 核）——别的 agent 在编译会偷帧率，这轮数字只能看 tris/lights，fps 别当结论"
printf '    lights = 本帧参与光照的灯数；art_quality 由 XSJ_TIER 决定，XSJ_QUALITY 只切 gfx 档\n'
say "JSON: $JSON（另存 $DOCS/perf-quality-$STAMP.json）"

for s in "$R0" "$R1" "$R2"; do
  [ "$(gv "$s" ok)" = "1" ] || { say "有档位没跑出数据，退出码 1"; exit 1; }
done
exit 0
