#!/usr/bin/env bash
# 部署前自检：确认 index.html 里所有关键绑定/插件/元素都在。
# 起因：一次字符串区间替换误删了 cover 的 pointerdown 绑定，导致"点海报没反应"却无人发现。
# 覆盖面（v3）：加载页 / 海报层 / 存档槽 / 角色创建捏脸 / 背包操作层 / 设置菜单（含画质档）/
#               大地图按钮位码 / 光照相关 canvas / PWA / miniquad 插件 ↔ Rust wasm import。
# 注意：这里只管"页面结构与绑定"，不管"线上 wasm 是不是最新"——后者用
#       scripts/check-deploy-freshness.sh（构建号 + 字节 + sha256）。
set -uo pipefail
F="${1:-}"
[[ -f "$F" ]] || F="/root/workspace/xsj/web/index.html"
fail=0
n_ok=0
n_all=0
check() {
  local pat="$1" desc="$2"
  n_all=$((n_all+1))
  if grep -q -- "$pat" "$F"; then
    printf "  ok   %s\n" "$desc"
    n_ok=$((n_ok+1))
  else
    printf "  MISS %s   (pattern: %s)\n" "$desc" "$pat"
    fail=1
  fi
}
echo "[verify-page] $F"
# ============ 1. 核心层 / 主 canvas ============
check 'id="cover"'            "海报层 #cover"
check 'id="loading"'          "加载层 #loading"
check 'id="boot"'             "启动层 #boot"
check 'id="glcanvas"'         "canvas #glcanvas"
check 'id="touch"'            "触控层 #touch"
check 'id="stick-zone"'       "虚拟摇杆区 #stick-zone"
check 'id="err"'              "错误层 #err"
check 'id="retry-btn"'        "重试按钮 #retry-btn"
check 'id="diag-panel"'       "诊断面板 #diag-panel"
# ============ 2. 海报层 / 启动进度 ============
check 'id="cover-art"'        "海报 canvas #cover-art"
check 'id="cover-ui"'         "海报 UI 容器"
check 'id="cover-bar"'        "海报进度条"
check 'id="cover-fill"'       "海报进度填充"
check 'id="cover-pct"'        "海报进度数字"
check 'id="cover-tip"'        "海报提示语"
check 'id="l-fill"'           "加载条填充 #l-fill"
check 'id="l-pct"'            "加载百分比 #l-pct"
check 'id="l-stage"'          "加载阶段文案 #l-stage"
check 'id="bar-fill"'         "启动条填充 #bar-fill"
check 'id="pct"'              "启动百分比 #pct"
check 'setProgress'           "进度更新 setProgress"
check 'paintPoster'           "海报绘制 paintPoster"
check 'var tapper'            "海报点击处理函数"
check "cover.addEventListener('pointerdown'" "cover 点击绑定"
# ============ 3. 存档槽（账号） ============
check 'id="slots"'            "存档槽界面 #slots"
check 'id="sl-cards"'         "存档卡片容器 #sl-cards"
check 'parseSlots'            "槽位解析 parseSlots"
check 'xsj_choice_read'       "槽位选择桥 xsj_choice_read"
check 'CHOICE_KEY'            "选择键 CHOICE_KEY"
check 'xsj_slot_active'       "活动槽键 xsj_slot_active"
check 'xsj_slot_'             "分槽键前缀 xsj_slot_"
check "localStorage.setItem(CHOICE_KEY" "槽位选择写回 localStorage"
# ============ 4. 角色创建 / 捏脸 + 外观预览 canvas ============
check 'id="creator"'          "捏脸界面 #creator"
check 'id="cc-preview"'       "外观预览 canvas #cc-preview"
check 'id="cc-name"'          "名字输入 #cc-name"
check 'id="cc-class"'         "职业选项 #cc-class"
check 'id="cc-skin"'          "肤色选项 #cc-skin"
check 'id="cc-hair"'          "发型选项 #cc-hair"
check 'id="cc-outfit"'        "衣色选项 #cc-outfit"
check 'id="cc-body"'          "体型选项 #cc-body"
check 'id="cc-start"'         "进入世界按钮 #cc-start"
check 'CHAR_KEY'              "外观持久化键 CHAR_KEY"
# ============ 5. 战斗 HUD 触控 ============
check 'id="btn-atk"'          "攻击按钮"
check 'id="btn-sk1"'          "技能按钮1"
check 'id="btn-sk2"'          "技能按钮2"
check 'id="btn-sk3"'          "技能按钮3"
check 'id="btn-sk4"'          "技能按钮4"
check 'id="btn-stats"'        "属性面板按钮"
check 'id="btn-map"'          "大地图按钮"
check 'id="btn-talk"'         "NPC 交互按钮"
check 'S.map ? 256 : 0'       "大地图位码 256（Rust 侧 bit8）"
check 'id="mute-btn"'         "静音按钮"
check 'MUTE_KEY'              "静音持久化键"
# ============ 6. 设置菜单（含画质档 0自动/1低/2中/3高） ============
check 'id="gear-btn"'         "设置入口 #gear-btn"
check 'id="settings"'         "设置面板 #settings"
check 'id="st-x"'             "设置关闭 ✕ #st-x"
check 'id="st-close"'         "设置关闭按钮 #st-close"
check 'id="st-quality"'       "画质档 #st-quality"
check 'id="st-sound"'         "音效开关 #st-sound"
check 'id="st-vibe"'          "震动开关 #st-vibe"
check 'id="st-stick"'         "摇杆灵敏度 #st-stick"
check 'id="st-recreate"'      "重新捏脸 #st-recreate"
check 'id="st-reset"'         "重置存档 #st-reset"
check 'id="st-about"'         "构建信息 #st-about"
check 'QUALITY_LABELS'        "画质档标签表"
check '__xsjQualityOverride'  "画质档传给 Rust 的钩子"
check 'SET_KEY'               "设置持久化 SET_KEY"
check "localStorage.setItem(SET_KEY" "设置写回 localStorage"
# ============ 7. 全屏 / PWA ============
check 'id="fs-btn"'           "全屏按钮"
check 'body.fake-full'        "假全屏样式"
check "goFullscreen"          "全屏调用"
check "fakeFullscreen"        "假全屏兜底"
check 'screenfull.js'         "screenfull 引入"
check 'rel="manifest"'        "PWA manifest 引入"
check 'id="ios-hint"'         "iOS 添加主屏提示"
# ============ 8. WebGL / 光照管线前置 ============
check 'checkWebGL'            "WebGL 前置检测"
check "getContext('webgl2')"  "优先要 WebGL2（光照 3 趟渲染走 RGBA 渲染目标）"
check "getContext('webgl')"   "WebGL1 兜底"
check "var BUILD = '"         "构建号 var BUILD（deploy 注入的时间戳）"
check 'xsj.wasm?v='           "wasm 走构建号破缓存"
# ============ 9. miniquad 插件（与 Rust 侧 wasm import 必须一一对应） ============
check "name: 'xsj_input'"     "插件 xsj_input"
check "name: 'xsj_storage'"   "插件 xsj_storage"
check 'xsj_btn_bits'          "xsj_btn_bits"
check 'xsj_stick_x'           "xsj_stick_x"
check 'xsj_talk_visible'      "xsj_talk_visible"
check 'xsj_set_rect'          "xsj_set_rect"
check 'xsj_sfx'               "xsj_sfx"
check 'xsj_vibrate'           "xsj_vibrate"
check 'xsj_ls_write'          "xsj_ls_write"
check 'startGame'             "startGame"
# 加载门闩：xsj_ready() 之前加载页不许消失（Rust 若不调就是永久白屏），两侧都要在
check 'io.env.xsj_stage'      "JS 侧桥 io.env.xsj_stage"
check 'window.__xsjStage'     "页面侧 window.__xsjStage"
check 'io.env.xsj_ready'      "JS 侧桥 io.env.xsj_ready"
check 'window.__xsjReady'     "页面侧 window.__xsjReady（门闩，重复调用只生效一次）"
check 'io.env.xsj_push_fps'   "JS 侧桥 io.env.xsj_push_fps（真机 fps 打点）"
check 'window.__xsjFps'       "页面侧 window.__xsjFps（诊断面板读它）"
check 'io.env.xsj_push_quality' "JS 侧桥 io.env.xsj_push_quality（真机画质档回传）"
check 'window.__xsjQuality'   "页面侧 window.__xsjQuality（诊断面板读 quality=）"
# ============ 10. 结构数量下限（区间误删时的兜底） ============
ID_N=$(grep -o 'id="[a-zA-Z0-9_-]*"' "$F" | sort -u | wc -l | tr -d ' ')
n_all=$((n_all+1))
if [ "${ID_N:-0}" -ge 40 ]; then
  printf "  ok   id= 元素数 ${ID_N}（下限 40）\n"
  n_ok=$((n_ok+1))
else
  printf "  MISS id= 元素只剩 ${ID_N} 个（下限 40，疑似结构被误删）\n"
  fail=1
fi
echo "[verify-page] items: $n_ok/$n_all  result: $([[ $fail -eq 0 ]] && echo PASS || echo FAIL)"
exit $fail
