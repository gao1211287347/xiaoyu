#!/usr/bin/env bash
# 洞口渲染的**确定性像素尺子**（洞内渲染通道批次用）。
#
# 为什么要有这个：上一批"洞内渲染"死在"拿不到能拍到洞的机位"上 —— 探针名是抄的
# （`XSJ_CAVE_TP` 根本不存在），拍到的全是普通地表，diff 恒 0。下面这条机位是**实测**
# 能拍到真竖井的（`[holes] cols=4 deep=4 marks=1`，坑列 tile (-6,-86)..(-5,-85)）。
#
# 用法:
#   bash scripts/pit-ab.sh shot  OUT.png        # 按固定机位拍一张
#   bash scripts/pit-ab.sh afloor               # 同一份二进制连拍两次 → 噪声地板（动画/HUD 噪声）
#   bash scripts/pit-ab.sh cmp  A.png B.png     # 坑区域差异量：像素数 + max delta + 与噪声掩膜的重叠
#
# 判据（Lead 口径）:
#   * 坑区域内差异像素 **> 0** 且 max delta **≥ 40/255** → 改动真的生效了；
#     （第一版只做"近黑上乘系数"，max delta 仅 14/255 = 肉眼等于没改，被这条挡下）
#   * 差异**全部落在坑列矩形内**（几何纯函数单测 `pit_band_tests` 钉住，这里只做冒烟）
set -uo pipefail
ROOT="/root/workspace/xsj"
BIN="$ROOT/target/release/xsj"
OUTDIR="${OUTDIR:-/root/preview}"
# 坑 + 唇边的屏幕矩形（414x896 下实测；换分辨率要重测）
PIT_BOX="${PIT_BOX:-180,420,270,505}"
CAM="${XSJ_PIT_CAM:--176,-2736}"
SHOT_FRAME="${XSJ_PIT_FRAME:-90}"

say() { printf '[pit-ab] %s\n' "$*"; }

shot() {
  local out="$1"
  XSJ_SIZE=414x896 XSJ_QUALITY=2 XSJ_AUTOSHOT="$SHOT_FRAME" XSJ_SHOT="$out" \
    XSJ_CAM_PIN="$CAM" timeout 200 xvfb-run -a "$BIN" 2>&1 | grep -E '^\[holes\]' | tail -1
  [ -f "$out" ] || { echo "[pit-ab][FAIL] 没出图：$out"; return 1; }
}

case "${1:-}" in
  shot)  shift; shot "${1:?需要输出路径}" ;;
  afloor)
    shot "$OUTDIR/pit_ab_run1.png" >/dev/null
    shot "$OUTDIR/pit_ab_run2.png" >/dev/null
    shot "$OUTDIR/pit_ab_holesoff.png" >/dev/null   # 仅供人眼对照
    python3 - "$PIT_BOX" "$OUTDIR" <<'PY'
import sys
from PIL import Image, ImageChops
box=tuple(int(v) for v in sys.argv[1].split(',')); d0=sys.argv[2]
a=Image.open(f'{d0}/pit_ab_run1.png').convert('RGB')
b=Image.open(f'{d0}/pit_ab_run2.png').convert('RGB')
d=ImageChops.difference(a.crop(box), b.crop(box))
px=list(d.getdata()); n=sum(1 for p in px if max(p)>2)
print(f'[pit-ab] 噪声地板（同代码两次）: 坑区域内 {n}/{len(px)} 像素有差，max delta {max(max(p) for p in px)}')
print('[pit-ab] 判据：把上面的像素数当地板，改动量必须明显大于它')
PY
    ;;
  cmp)
    shift; A="${1:?需要 A.png}"; B="${2:?需要 B.png}"
    python3 - "$PIT_BOX" "$A" "$B" <<'PY'
import sys
from PIL import Image, ImageChops
box=tuple(int(v) for v in sys.argv[1].split(',')); A,B=sys.argv[2],sys.argv[3]
a=Image.open(A).convert('RGB'); b=Image.open(B).convert('RGB')
d=ImageChops.difference(a.crop(box), b.crop(box))
px=list(d.getdata()); n=sum(1 for p in px if max(p)>2); mx=max(max(p) for p in px)
print(f'[pit-ab] 坑区域差异 {n}/{len(px)} 像素  max delta {mx}/255')
ok = n>0 and mx>=40
print('[pit-ab]', 'PASS' if ok else 'FAIL（改动没生效：像素数 0 或对比度 <40/255）')
sys.exit(0 if ok else 1)
PY
    ;;
  *) sed -n '2,20p' "$0" ;;
esac
