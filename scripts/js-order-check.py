#!/usr/bin/env python3
"""检查 web/index.html 里 `io.env.*` 是否都出现在 `io` 定义**之后**。

2026-12-13 的事故：我把 `io.env.xsj_screen = …` 写进了一个 `io` 还不存在的作用域，
整个 IIFE 抛 ReferenceError 中止 → `pointerdown` 绑定没执行、触摸桥静默失效，
而 `cargo test` / `verify-page` / `stress` / `node --check` **全绿**。
语法检查抓不到"运行期顺序"这类错，所以单独来一条。
"""
import re
import sys
import pathlib


def main(path: str) -> int:
    src = pathlib.Path(path).read_text(encoding="utf-8")
    # 去注释，避免注释里的 `io.env` 误判
    src = re.sub(r"/\*.*?\*/", "", src, flags=re.S)
    src = re.sub(r"//[^\n]*", "", src)
    # `io` 是 miniquad 插件回调的参数（`miniquad_add_plugin({ register: function(io) … })`），
    # 所以"合法的 io.env.*"必然出现在 `miniquad_add_plugin(` **之后**。
    # 早于它的 `io.env.*` 一定在 io 还不存在的作用域里 —— 就是 2026-12-13 那类事故。
    plugin = [m.start() for m in re.finditer(r"miniquad_add_plugin\s*\(", src)]
    uses = [m.start() for m in re.finditer(r"\bio\.env\.", src)]
    if not uses:
        print("  WARN 没有找到 io.env.* 调用（不该发生）")
        return 0
    first_def = min(plugin) if plugin else -1
    bad = [u for u in uses if first_def < 0 or u < first_def]
    if bad:
        print(
            f"  FAIL io.env.* 出现在 io 定义之前（{len(bad)} 处，最早 offset={min(bad)}，"
            f"miniquad_add_plugin offset={first_def}）"
        )
        return 1
    print(f"  ok   io.env.* 全部在插件注册之后（{len(uses)} 处）")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1] if len(sys.argv) > 1 else "web/index.html"))
