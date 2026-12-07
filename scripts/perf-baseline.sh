#!/usr/bin/env bash
# native（Xvfb）性能基线：跑主工程，抓 [autoshot] 行，产出可版本化对比的 JSON。
# 两个方向都跑：横屏 896x414 + 竖屏 414x896。
# 纪律：单文件日志上限 64KB、跑完删临时文件、磁盘预检、不产生后台长跑进程。
# 用法:
#   bash scripts/perf-baseline.sh                # 默认 180 帧 × 2 方向
#   XSJ_FRAMES=240 bash scripts/perf-baseline.sh
#   bash scripts/perf-baseline.sh --no-build     # 复用已有 target/release/xsj
#   bash scripts/perf-baseline.sh --quality      # 转跑画质档位基线（Standard/HD/Ultra → scripts/perf-quality.sh）
set -uo pipefail

ROOT="/root/workspace/xsj"
BIN="$ROOT/target/release/xsj"
DOCS="$ROOT/docs"
FRAMES="${XSJ_FRAMES:-180}"
LOG_MAX=65536                    # 64KB 硬上限
TIMEOUT_PER_RUN="${XSJ_TIMEOUT:-180}"
BUILD=1
[ "${1:-}" = "--no-build" ] && BUILD=0
# 画质档位基线是另一件事（XSJ_QUALITY=0/1/2），转发过去，别在这里塞分支
if [ "${1:-}" = "--quality" ]; then
  shift
  exec bash "$(dirname "$0")/perf-quality.sh" "$@"
fi

say()  { printf '[perf] %s\n' "$*"; }
die()  { printf '[perf][FAIL] %s\n' "$*" >&2; exit 2; }

export PATH="$HOME/.cargo/bin:$PATH"
mkdir -p "$DOCS"
command -v xvfb-run >/dev/null || die "缺少 xvfb-run"

FREE_MB=$(df -Pk / | awk 'NR==2{printf "%d", $4/1024}')
[ "${FREE_MB:-0}" -ge 2048 ] || die "磁盘只剩 ${FREE_MB}MB（<2G），拒绝运行"

WORK="$(mktemp -d /tmp/xsj-perf.XXXXXX)"
cleanup() { rm -rf "$WORK"; }
trap cleanup EXIT INT TERM

if [ "$BUILD" -eq 1 ]; then
  say "构建 native（release）..."
  if ! ( cd "$ROOT" && cargo build --release --bin xsj ) 2>"$WORK/build.err"; then
    tail -8 "$WORK/build.err" | sed 's/^/    /'
    die "native 构建失败（若是 src/gfx 或 render2d.rs 的半成品错误，按约定忽略；否则先修）"
  fi
fi
[ -x "$BIN" ] || die "找不到 $BIN"

capsize() {  # 把日志压到 64KB 以内
  local f="$1"
  [ -f "$f" ] || return 0
  if [ "$(stat -c%s "$f")" -gt "$LOG_MAX" ]; then
    tail -c "$LOG_MAX" "$f" > "$f.cap" && mv -f "$f.cap" "$f"
    say "日志超 64KB，已截断: $f"
  fi
}

run_one() {  # $1=尺寸 $2=标签 → stdout: key=value 行
  local size="$1" tag="$2"
  local out="$WORK/run-$tag.txt"
  ( XSJ_FIGHT=1 XSJ_SIM=w XSJ_AUTOSHOT="$FRAMES" XSJ_SIZE="$size" \
      exec timeout "$TIMEOUT_PER_RUN" xvfb-run -a "$BIN" ) >"$out" 2>&1
  local rc=$?
  capsize "$out"
  local line; line=$(grep -m1 '^\[autoshot\] tier=' "$out" 2>/dev/null)
  if [ -z "$line" ]; then
    say "[$tag] 未拿到 [autoshot] 行（rc=$rc），末尾输出:"
    tail -5 "$out" | sed 's/^/    /'
    printf 'tag=%s size=%s ok=0 rc=%s\n' "$tag" "$size" "$rc"
    return 1
  fi
  local rss fps tris chunks mobs tier chests portals
  rss=$(sed -n 's/.*rss=\([0-9]*\)KB.*/\1/p' "$out" | head -1)
  fps=$(sed -n 's/.*fps=\([0-9-]*\).*/\1/p' <<<"$line")
  tris=$(sed -n 's/.*tris=\([0-9]*\).*/\1/p' <<<"$line")
  chunks=$(sed -n 's/.*chunks=\([0-9]*\).*/\1/p' <<<"$line")
  mobs=$(sed -n 's/.*mobs=\([0-9]*\).*/\1/p' <<<"$line")
  tier=$(sed -n 's/.*tier=\([0-9]*\).*/\1/p' <<<"$line")
  chests=$(sed -n 's/.*chests=\([0-9]*\).*/\1/p' <<<"$line")
  portals=$(sed -n 's/.*portals=\([0-9]*\).*/\1/p' <<<"$line")
  printf 'tag=%s size=%s ok=1 fps=%s tris=%s chunks=%s mobs=%s rss=%s tier=%s chests=%s portals=%s\n' \
    "$tag" "$size" "${fps:-0}" "${tris:-0}" "${chunks:-0}" "${mobs:-0}" "${rss:-0}" "${tier:-?}" "${chests:-?}" "${portals:-?}"
}

say "跑基线：${FRAMES} 帧 × 2 方向（XSJ_FIGHT=1 SIM=w）"
LAND=$(run_one "896x414" "landscape") || true
PORT=$(run_one "414x896" "portrait")   || true

STAMP=$(date +%m%d-%H%M%S)
COMMIT=$(git -C "$ROOT" rev-parse --short HEAD 2>/dev/null || echo nogit)
WASM_BYTES=$([ -s "$ROOT/target/wasm32-unknown-unknown/release/xsj.wasm" ] && stat -c%s "$ROOT/target/wasm32-unknown-unknown/release/xsj.wasm" || echo 0)
BIN_BYTES=$([ -x "$BIN" ] && stat -c%s "$BIN" || echo 0)

json_of() {  # $1="k=v k=v ..." → 逗号分隔 JSON 片段
  local s="$1" out="" k v
  for kv in $s; do
    k="${kv%%=*}"; v="${kv#*=}"
    case "$v" in ''|*[!0-9]*) printf -v v '"%s"' "$v" ;; esac
    out+="\"$k\":$v,"
  done
  printf '%s' "${out%,}"
}

JSON="$DOCS/perf-baseline.json"
cat > "$JSON" <<EOF
{
  "schema": 1,
  "stamp": "$STAMP",
  "commit": "$COMMIT",
  "frames": $FRAMES,
  "env": { "runner": "xvfb-run+native", "sim": "w", "fight": true, "log_cap_bytes": $LOG_MAX },
  "sizes": { "native_bin_bytes": $BIN_BYTES, "wasm_bytes": $WASM_BYTES },
  "landscape": { $(json_of "$LAND") },
  "portrait": { $(json_of "$PORT") }
}
EOF
cp -f "$JSON" "$DOCS/perf-baseline-$STAMP.json"
ls -1t "$DOCS"/perf-baseline-*.json 2>/dev/null | tail -n +9 | xargs -r rm -f

# 校验 JSON 合法（有 python3 就用它，没有就跳过）
if command -v python3 >/dev/null; then
  python3 -c "import json,sys;json.load(open('$JSON'));print('[perf] JSON 合法')" || die "生成的 JSON 不合法"
fi

say "结果:"
awk -F'[ =]' '/^(tag|LAND|PORT)/ {print "    "$0}' <<<"$LAND"$'\n'"$PORT"
printf '    landscape fps=%s tris=%s mobs=%s rss=%sKB\n' \
  "$(sed -n 's/.*fps=\([0-9-]*\).*/\1/p' <<<"$LAND")" "$(sed -n 's/.*tris=\([0-9]*\).*/\1/p' <<<"$LAND")" \
  "$(sed -n 's/.*mobs=\([0-9]*\).*/\1/p' <<<"$LAND")" "$(sed -n 's/.*rss=\([0-9]*\).*/\1/p' <<<"$LAND")"
printf '    portrait  fps=%s tris=%s mobs=%s rss=%sKB\n' \
  "$(sed -n 's/.*fps=\([0-9-]*\).*/\1/p' <<<"$PORT")" "$(sed -n 's/.*tris=\([0-9]*\).*/\1/p' <<<"$PORT")" \
  "$(sed -n 's/.*mobs=\([0-9]*\).*/\1/p' <<<"$PORT")" "$(sed -n 's/.*rss=\([0-9]*\).*/\1/p' <<<"$PORT")"
say "JSON: $JSON （另存 $DOCS/perf-baseline-$STAMP.json）"

case "$LAND" in *ok=1*) : ;; *) exit 1 ;; esac
case "$PORT" in *ok=1*) : ;; *) exit 1 ;; esac
exit 0
