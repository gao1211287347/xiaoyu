#!/usr/bin/env bash
# 把 web/index.html 里的**内联 <script>** 逐个抽出来做语法检查（node --check）。
#
# 为什么需要：2026-12-13 我把 `io.env.xsj_screen` 写进了一个 `io` 还不存在的作用域，
# 整个 IIFE 抛异常 → 触摸桥（坐标换算 + pointerdown 绑定）**静默失效**，
# 而 `cargo test` / `verify-page` / `stress` **全绿**。这类错误只有 JS 引擎能发现，
# 所以放进门禁：语法错误 → 立刻红；顺带检查我们在意的几个桥标识是否还在。
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
HTML="$ROOT/web/index.html"
TMP="$(mktemp -d)"; trap 'rm -rf "$TMP"' EXIT

python3 - "$HTML" "$TMP" <<'PY'
import re, sys, pathlib
html = pathlib.Path(sys.argv[1]).read_text(encoding='utf-8')
out = pathlib.Path(sys.argv[2])
# 只取内联脚本（有 src 的跳过：那些是库里自带的 bundle）
blocks = re.findall(r'<script(?![^>]*\bsrc=)[^>]*>(.*?)</script>', html, re.S)
for i, b in enumerate(blocks):
    (out / f"inline_{i}.js").write_text(b, encoding='utf-8')
print(len(blocks))
PY

fail=0; n=0
for f in "$TMP"/*.js; do
  n=$((n+1))
  if ! node --check "$f" 2>"$TMP/err.txt"; then
    printf '  FAIL %s\n' "$(basename "$f")"
    sed -n '1,6p' "$TMP/err.txt"
    fail=$((fail+1))
  fi
done
printf '  ok   %d 段内联脚本语法通过\n' "$((n - fail))"

# 关键桥标识：少一个手机上就点不动
for k in xsj_tap_seq xsj_tap_x __xsjToCanvas xsj_screen ioTapGuard; do :; done
for k in xsj_tap_seq xsj_tap_x __xsjToCanvas xsj_screen; do
  if grep -q "$k" "$HTML"; then printf '  ok   %s 在\n' "$k"; else printf '  FAIL %s 丢了\n' "$k"; fail=$((fail+1)); fi
done

# 运行期顺序：`io.env.*` 必须在 miniquad 插件注册之后（今天的桥失效事故就是破了这条）
if python3 "$ROOT/scripts/js-order-check.py" "$HTML"; then :; else fail=$((fail+1)); fi

if [ "$fail" -eq 0 ]; then echo "[js-check] PASS"; else echo "[js-check] FAIL ($fail)"; exit 1; fi
