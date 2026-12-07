#!/usr/bin/env bash
# 真机 FPS 打点/归档（唯一能拿到"手机真实帧率"的路子）。
#
# 为什么是脚本 + 人工两步：MCP 手机工具（mcp__phone_open / screen）只能由 agent 调用，
# 纯 shell 跑不了。所以这里把「步骤清单 + 截图存放约定 + 读数正则 + OCR」固化下来，
# 以后每轮照着跑 3 条命令就行，读数口径不会飘。
#
# 用法:
#   bash scripts/device-fps.sh --checklist              # 打印本轮要走的 MCP 步骤（照做）
#   bash scripts/device-fps.sh --shot SHOT.png          # 归档截图 + OCR 读 fps/tier/GPU
#   bash scripts/device-fps.sh --text dump.txt          # 从 mcp__phone_screen 的文本里读数（不 OCR）
#   bash scripts/device-fps.sh --latest                 # 看最近一次归档的读数
#
# 存放约定: /root/preview/qa/device_fps_<MMDD-HHMMSS>.png
#           + 同名 .txt（读数行 + 原始 OCR 文本），只留最近 20 组
#
# 读数正则（diag 面板 ?diag=1 或长按封面标题 2s 唤出）:
#   fps=12.3            → window.__xsjFps（Rust 每帧 push，io.env.xsj_push_fps）
#   quality=N           → window.__xsjQuality
#   tier=N score=.. cap=..  → window.__xsjTier / __xsjGpuInfo
#   GPU: <renderer> gl2=true maxTex=.. aniso=..
#   screen: WxH dpr=..  → 真实 CSS 视口（判断是否真全屏）
# scene_scale 目前**没有**暴露到 diag 面板（只在 Rust gfx 里），脚本会明确报"未读到"。
#
# 纪律: 单文件日志 ≤2MB、OCR 中间文件放 /tmp 且退出即删、不写无上限日志。
set -uo pipefail

DOCS_DIR="/root/preview/qa"
ROOT="/root/workspace/xsj"
URL="https://iqiv.cn/sj/?diag=1"
LOG_MAX=$((2*1024*1024))
KEEP=20

say() { printf '[device-fps] %s\n' "$*"; }
die() { printf '[device-fps][FAIL] %s\n' "$*" >&2; exit 2; }

usage() { sed -n '2,26p' "$0"; }

checklist() {
  cat <<'TXT'
[device-fps] 本轮真机步骤（由 agent 亲自执行，shell 替代不了）
  1) mcp__phone_open { url: "https://iqiv.cn/sj/?diag=1" }      # 带 ?diag=1 免长按
  2) 等 10 秒（首帧编译 + 资源加载 + fps 打点至少累积 1 秒）
  3) mcp__phone_screen { image: true }                           # 截图 + 元素文本
     若显示海报层（"点击屏幕"）：需要人手点海报进游戏，或 mcp__phone_tap 点 #cover
     —— MCP 点不动时明确记录「需要用户手动点海报」，不要反复重试
  4) 把返回截图（/root/.dsh/attachments/v1/objects/**）归档：
       bash scripts/device-fps.sh --shot <那张图>
     面板文本也可直接喂：
       bash scripts/device-fps.sh --text <把 screen 的中部文本存成文件>
  5) 读数口径：fps= 是 Rust 侧 fps_smooth（每秒 push），不是瞬时帧；
     首屏 1~2 秒内偏低属正常，等 10 秒再截
TXT
}

# 从任意文本里抽真机读数（OCR 结果或 mcp__phone_screen 的元素文本都吃）
parse() {  # $1=文本文件 → stdout 读数行（读不到的项明确写"未读到"）
  local f="$1"
  [ -f "$f" ] || die "找不到文本文件: $f"
  local fps tier gpu gl2 maxt quality screen
  fps=$(grep -oE 'fps=[0-9]+(\.[0-9]+)?' "$f" | head -1 | cut -d= -f2)
  quality=$(grep -oE 'quality=[0-9]+' "$f" | head -1 | cut -d= -f2)
  tier=$(grep -oE '(^| )tier=-?[0-9?]+' "$f" | head -1 | grep -oE 'tier=-?[0-9?]+' | cut -d= -f2)
  treason=$(grep -oE 'tier_reason=[^ ]*' "$f" | head -1 | cut -d= -f2)
  gpu=$(sed -n 's/.*GPU:[[:space:]]*//p' "$f" | head -1 | sed 's/  *gl2=.*//' | cut -c1-48)
  gl2=$(grep -oE 'gl2=(true|false)' "$f" | head -1 | cut -d= -f2)
  maxt=$(grep -oE 'maxTex=[0-9]+' "$f" | head -1 | cut -d= -f2)
  screen=$(grep -oE 'screen: [0-9]+x[0-9]+(  *dpr=[0-9.]+)?' "$f" | head -1 | sed 's/screen: //')
  printf 'fps=%s\n'      "${fps:-未读到}"
  printf 'quality=%s\n'  "${quality:-未读到}"
  printf 'tier=%s\n'     "${tier:-未读到}"
  printf 'tier_reason=%s\n' "${treason:-未读到}"
  printf 'gpu=%s\n'      "${gpu:-未读到}"
  printf 'gl2=%s\n'      "${gl2:-未读到}"
  printf 'maxTex=%s\n'   "${maxt:-未读到}"
  printf 'screen=%s\n'   "${screen:-未读到}"
  printf 'scene_scale=未读到（diag 面板未暴露，只在 Rust gfx 内部）\n'
}

# 截图 OCR（PIL 放大 2 倍再 tesseract，面板小字直接 OCR 命中率很低）
ocr() {  # $1=png $2=输出文本
  local png="$1" out="$2" tmpd
  tmpd="$(mktemp -d /tmp/xsj-ocr.XXXXXX)"
  if python3 - "$png" "$tmpd/big.png" <<'PY' 2>/dev/null
import sys
from PIL import Image
im = Image.open(sys.argv[1]).convert('L')
im = im.resize((im.width*2, im.height*2), Image.LANCZOS)
im.save(sys.argv[2])
PY
  then
    tesseract "$tmpd/big.png" "$tmpd/o" -l eng --psm 6 >/dev/null 2>&1 || true
    [ -f "$tmpd/o.txt" ] && cp -f "$tmpd/o.txt" "$out"
  else
    tesseract "$png" "${out%.txt}" -l eng --psm 6 >/dev/null 2>&1 || true
  fi
  rm -rf "$tmpd"
  [ -s "$out" ] || return 1
  # 兜底体积上限
  if [ "$(stat -c%s "$out")" -gt "$LOG_MAX" ]; then head -c "$LOG_MAX" "$out" > "$out.c" && mv -f "$out.c" "$out"; fi
  return 0
}

do_shot() {  # $1=截图路径
  local src="$1"
  [ -f "$src" ] || die "找不到截图: $src"
  mkdir -p "$DOCS_DIR"
  local stamp; stamp="$(date +%m%d-%H%M%S)"
  local png="$DOCS_DIR/device_fps_$stamp.png"
  local txt="$DOCS_DIR/device_fps_$stamp.txt"
  cp -f "$src" "$png"
  say "截图: $png ($(stat -c%s "$png") 字节)"
  if ocr "$png" "$txt"; then
    say "OCR 结果（原始文本 $txt）:"
    sed -n '1,20p' "$txt" | sed 's/^/    /'
  else
    say "OCR 没出文字（暗底小字常见），只能人工看截图"
    : > "$txt"
  fi
  say "读数:"
  parse "$txt" | sed 's/^/    /'
  printf '%s\n' "$(date '+%m-%d %H:%M:%S') $(parse "$txt" | tr '\n' ' ')" > "$txt.reading"
  say "归档: $png / $txt / $txt.reading"
  ls -1t "$DOCS_DIR"/device_fps_*.png 2>/dev/null | tail -n +$((KEEP+1)) | while read -r old; do
    rm -f "$old" "${old%.png}.txt" "${old%.png}.txt.reading"
  done
}

do_text() {  # $1=文本文件（mcp__phone_screen 的元素文本）
  local f="$1"
  mkdir -p "$DOCS_DIR"
  local stamp; stamp="$(date +%m%d-%H%M%S)"
  local txt="$DOCS_DIR/device_fps_$stamp.txt"
  cp -f "$f" "$txt"
  { printf '%s\n' "$(date '+%m-%d %H:%M:%S') $(parse "$txt" | tr '\n' ' ')"; } | tee "$txt.reading"
  say "读数:"
  parse "$txt" | sed 's/^/    /'
  say "归档: $txt"
}

do_latest() {
  local last
  last="$(ls -1t "$DOCS_DIR"/device_fps_*.txt.reading 2>/dev/null | head -1)"
  [ -n "${last:-}" ] || die "还没归档过任何真机读数（先 --shot 或 --text）"
  say "最近一次: $last"
  sed 's/^/    /' "$last"
  local png="${last%.txt.reading}.png"
  [ -f "$png" ] && say "截图: $png"
}

case "${1:---checklist}" in
  --checklist) checklist ;;
  --shot)   do_shot "${2:-}" ;;
  --text)   do_text "${2:-}" ;;
  --latest) do_latest ;;
  -h|--help) usage ;;
  *) die "未知参数: $1（--checklist | --shot <png> | --text <txt> | --latest）" ;;
esac
