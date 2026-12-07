#!/usr/bin/env bash
# dyn-audit.sh —— 把 P0（真机 30fps 修复）的运行输出变成**可判定的验收结论**。
#
# 只读日志，**不跑游戏、不编译、不渲染**。
#
# 支持两种探针行前缀（同一套列名）：
#   [dyn]   idx=<档位> fps=<f> target=<t> k=<k> scale=<s> rt_px=<像素> fx=<档> why=<原因>
#   [scale] fr=<帧> hz=<刷新率> target=<t> lvl=<档位> k=<k> scene=<s> zoom=<z> fps=<f> fx=<档> rt_px=<像素>
#
# 解析都**按列名**，缺列也能跑。档位列：优先 `idx=`，没有则用 `lvl=`（`lvl=2/5` 取斜杠前的 2）。
# rt_px 可能带后缀：`73K` / `1.79M` / 纯数字 / 带逗号 —— 统一换算成整数再比预算。
#
# 档位语义（src/gfx/mod.rs K_STEPS = [4, 2, 1, 2/3, 1/2, 1/3]）：
#   idx/lvl 越小 = 分辨率越高（0 满档，5 最糊）。**降档 = 档位数字变大**。
#
# 判定 + 退出码：
#   PASS_DOWN         档位确实降过 且 rt_px 全程 <= 预算                        exit 0
#   PASS_STEADY       档位全程不变 且 rt_px <= 预算 且 fps 全程 >= target*0.9    exit 0
#   WARN_STUCK_HIGH   档位全程不变、但有帧 fps < target*0.9（轻度，只提醒）      exit 0 + 警告行
#   FAIL_STUCK_HIGH   档位全程不变、末帧 fps 仍 < target*0.75（重度，状态机没响应）exit 21
#   FAIL_REBUILD      **同一档位被重复建 RT**（每帧重建 = P0 病根）              exit 23
#   FAIL_OVER_BUDGET  有帧 rt_px 超预算                                        exit 20
#   NO_DATA           日志里没有 [dyn]/[scale] 行                               exit 22
#
# 说明（两条口径，写死在这里避免来回改）：
#   - 降过档的用例（120Hz 注入 + 大画布）**只看 rt_px 预算，不看 fps**：容器软件渲染天然
#     ~10fps，fps 低是宿主机的事，验收要的是"档位一路降到底"。降到底仍不达标会额外提示
#     按序关效果（XSJ_FX_LEVEL）。
#   - PASS_STEADY 的 "全程 >= target*0.9" 跳过**首行预热帧**（fr=1 那一帧必然是冷启动低值，
#     拿它判等于让所有用例都失败）。该跳过只影响 STEADY 的判定，不影响低帧提醒。
#   - WARN / FAIL 分界用 target*0.75：94/110=0.85 是"该降没降"的提醒范围，
#     10.7/110=0.10 才是真坏（状态机/渲染失效）。这个阈值同时印在输出里，可核对。
#
# RT 池：分清"建池"与"重建"（这条踩过坑，别再按 total 总数增长告警）
#   建池 = 每档首次进入建 scene+light 两张 → 档位 1→5 时 total 从 2 涨到 10 是**正常**的；
#   重建 = **同一档位被建第二次**。两条信号：①同一 idx 的 alloc=1 对应不同 total；
#   ②相邻两行 idx 不变而 total 变大。命中即 FAIL_REBUILD(23)，并列出违规 idx 与帧号。
#   `rt_alloc_delta=` 保留输出（有诊断价值），但**不作为告警依据**；
#   正常建池只打一行信息 `pool_built: idx=A..B 共 N 张（每档只建一次，池化正常）`。
#
# 用法:
#   bash scripts/dyn-audit.sh <logfile> [--budget 3000000]
#   bash scripts/dyn-audit.sh --selftest
set -uo pipefail

BUDGET=3000000
LOGFILE=""; SELFTEST=0; QUIET=0
WARN_RATIO="0.75"

while [ $# -gt 0 ]; do
  case "$1" in
    --budget)    BUDGET="${2:-}"; shift 2 || shift ;;
    --budget=*)  BUDGET="${1#*=}"; shift ;;
    --warn-ratio)   WARN_RATIO="${2:-}"; shift 2 || shift ;;
    --warn-ratio=*) WARN_RATIO="${1#*=}"; shift ;;
    --selftest)  SELFTEST=1; shift ;;
    --quiet|-q)  QUIET=1; shift ;;
    -h|--help)   sed -n '2,42p' "$0"; exit 0 ;;
    -*)          printf '[dyn-audit][FAIL] 未知参数: %s\n' "$1" >&2; exit 2 ;;
    *)           LOGFILE="$1"; shift ;;
  esac
done

case "${BUDGET:-}" in ''|*[!0-9]*) printf '[dyn-audit][FAIL] --budget 必须是正整数（收到 %s）\n' "${BUDGET:-空}" >&2; exit 2 ;; esac

# ---------------- 工具 ----------------
f_fmt() { awk -v v="$1" 'BEGIN{printf "%.1f", v}'; }

# 按列名取一行里的某列值（key=value，值里不含空格）
col() {
  local line="$1" key="$2" tok
  for tok in $line; do
    case "$tok" in
      "$key"=*) printf '%s' "${tok#*=}"; return 0 ;;
    esac
  done
  return 1
}

# "73K" / "1.79M" / "1,452,300" / "518400" -> 纯整数字符串
num_norm() {
  local v="${1:-}"
  v="${v//,/}"
  [ -n "$v" ] || return 1
  case "$v" in
    *[Kk]) awk -v x="${v%[Kk]}" 'BEGIN{printf "%d", x*1000}' ;;
    *[Mm]) awk -v x="${v%[Mm]}" 'BEGIN{printf "%d", x*1000000}' ;;
    *[Gg]) awk -v x="${v%[Gg]}" 'BEGIN{printf "%d", x*1000000000}' ;;
    *)     awk -v x="$v" 'BEGIN{ if (x ~ /^[0-9]+$/) printf "%d", x; else printf "%d", x+0 }' ;;
  esac
}

# k= 归一化成 ×1000 的整数：日志是 k=1.000（真值），面板是 k=500（已×1000），两种都要吃
k_norm() {
  local v="${1:-}"
  [ -n "$v" ] || return 1
  case "$v" in *[!0-9.]*) return 1 ;; esac
  awk -v x="$v" 'BEGIN{ if (x+0 >= 10) x = x/1000; printf "%d", (x*1000)+0.5 }'
}

# 档位：优先 idx=，回退 lvl=（lvl=2/5 -> 2）
lvl_of() {
  local rest="$1" v
  if v=$(col "$rest" idx) && [ -n "$v" ]; then printf '%s' "$v"; return 0; fi
  if v=$(col "$rest" lvl) && [ -n "$v" ]; then printf '%s' "${v%%/*}"; return 0; fi
  return 1
}

# ---------------- 核心分析 ----------------
# 设置 V_VERDICT / V_RC / V_TABLE / ALLOC_NOTE / V_WARNLINE
analyze() {
  local file="$1"
  local -a LVL=() K=() FPS=() TGT=() RT=() AL=() TOT=()
  local line rest v

  while IFS= read -r line; do
    case "$line" in
      *'[dyn]'*|*'[scale]'*) ;;
      *) continue ;;
    esac
    rest="${line#*\[dyn\]}"; rest="${rest#*\[scale\]}"
    if v=$(lvl_of "$rest") && [ -n "$v" ]; then LVL+=("$v"); else LVL+=(""); fi
    if v=$(col "$rest" fps) && [ -n "$v" ]; then FPS+=("$v"); else FPS+=(""); fi
    if v=$(col "$rest" target) && [ -n "$v" ]; then TGT+=("$v"); else TGT+=(""); fi
    if v=$(col "$rest" k) && [ -n "$v" ]; then K+=("$(k_norm "$v" || echo '')"); else K+=(""); fi
    if v=$(col "$rest" rt_px) && [ -n "$v" ]; then RT+=("$(num_norm "$v" || echo '')"); else RT+=(""); fi
    if v=$(col "$rest" alloc) && [ -n "$v" ]; then AL+=("$(num_norm "$v" || echo '')"); else AL+=(""); fi
    if v=$(col "$rest" total) && [ -n "$v" ]; then TOT+=("$(num_norm "$v" || echo '')"); else TOT+=(""); fi
  done < "$file"

  local n=${#LVL[@]}
  ALLOC_NOTE=""; V_WARNLINE=""
  if [ "$n" -eq 0 ]; then
    V_VERDICT="NO_DATA"; V_RC=22
    V_TABLE="[dyn-audit] $file
  没有 [dyn]/[scale] 行（探针没开？确认以 XSJ_PROBE=1 跑过，或档位发生过变化）"
    return 0
  fi

  # ---- 档位轨迹 ----
  # ⚠ 判"降档/升档/单调"**一律按 `k=` 比大小**：档位阶梯会插新档（K_STEPS 已从 6 档变 7 档，
  #   插了 k=3.0），idx/lvl 这类**索引数字会整体位移**，拿它比阈值必然错一档。
  #   idx/lvl 只用于"是否变化过"和给人看的标签。
  local have_k=0
  local k_first="" k_min="" k_max="" k_changes=0 k_down=0 k_up=0 k_mono=1 p_k="" i
  for ((i=0; i<n; i++)); do
    local kv="${K[i]}"
    case "$kv" in ''|*[!0-9]*) continue ;; esac
    have_k=1
    if [ -z "$k_first" ]; then k_first="$kv"; k_min="$kv"; k_max="$kv"; fi
    [ "$kv" -lt "$k_min" ] && k_min="$kv"
    [ "$kv" -gt "$k_max" ] && k_max="$kv"
    if [ -n "$p_k" ]; then
      [ "$kv" -ne "$p_k" ] && k_changes=$((k_changes+1))
      [ "$kv" -lt "$p_k" ] && { k_down=$((k_down+1)); }     # k 变小 = 分辨率降 = 降档
      [ "$kv" -gt "$p_k" ] && { k_up=$((k_up+1)); k_mono=0; }
    fi
    p_k="$kv"
  done

  local idx_first="" idx_min="" idx_max="" idx_changes=0 idx_down=0 idx_up=0 p_i=""
  for ((i=0; i<n; i++)); do
    local xi="${LVL[i]}"
    case "$xi" in ''|*[!0-9]*) continue ;; esac
    if [ -z "$idx_first" ]; then idx_first="$xi"; idx_min="$xi"; idx_max="$xi"; fi
    [ "$xi" -lt "$idx_min" ] && idx_min="$xi"
    [ "$xi" -gt "$idx_max" ] && idx_max="$xi"
    if [ -n "$p_i" ]; then
      [ "$xi" -ne "$p_i" ] && idx_changes=$((idx_changes+1))
      [ "$xi" -gt "$p_i" ] && idx_down=$((idx_down+1))       # 索引变大 = 分辨率降（回退用）
      [ "$xi" -lt "$p_i" ] && idx_up=$((idx_up+1))
    fi
    p_i="$xi"
  done

  # 主判据取 k=；日志若完全没有 k 列才回退到 idx 索引（并标出来）
  local changes downgraded upscaled mono res_src
  if [ "$have_k" -eq 1 ]; then
    changes=$k_changes; downgraded=$k_down; upscaled=$k_up; mono=$k_mono; res_src="k="
  else
    changes=$idx_changes; downgraded=$idx_down; upscaled=$idx_up
    mono=1; [ "$idx_up" -gt 0 ] && mono=0; res_src="idx(无k列)"
  fi
  local kf_txt="?"; [ -n "$k_first" ] && kf_txt=$(awk -v v="$k_first" 'BEGIN{printf "%.3f", v/1000}')

  # ---- rt_px ----
  local rt_max=0 over=0 over_list=""
  for ((i=0; i<n; i++)); do
    local r="${RT[i]}"
    case "$r" in ''|*[!0-9]*) continue ;; esac
    [ "$r" -gt "$rt_max" ] && rt_max="$r"
    if [ "$r" -gt "$BUDGET" ]; then
      over=$((over+1))
      [ "$over" -le 3 ] && over_list+="${over_list:+, }L$((i+1)):$r"
    fi
  done

  # ---- fps ----
  local fps_first="" fps_last="" tgt_last="" low_any=0 low_nonwarm=0 low_cnt=0 min_ratio_last=""
  local ratios=""
  for ((i=0; i<n; i++)); do
    local f="${FPS[i]}" t="${TGT[i]}"
    [ -n "$f" ] && { [ -z "$fps_first" ] && fps_first="$f"; fps_last="$f"; }
    [ -n "$t" ] && tgt_last="$t"
    case "$f" in ''|*[!0-9.]*) continue ;; esac
    case "$t" in ''|*[!0-9.]*) continue ;; esac
    local ratio; ratio=$(awk -v f="$f" -v t="$t" 'BEGIN{ if (t>0) printf "%.4f", f/t; else print "" }')
    [ -n "$ratio" ] || continue
    ratios+="${ratios:+,}${ratio}"
    # 首行是预热帧（fr=1 冷启动），只统计不参与 PASS_STEADY 的"全程"判定
    if awk -v r="$ratio" 'BEGIN{exit !(r<0.9)}'; then
      low_any=$((low_any+1)); low_cnt=$((low_cnt+1))
      [ "$i" -ne 0 ] && low_nonwarm=$((low_nonwarm+1))
    fi
    min_ratio_last="$ratio"
  done

  # ---- RT 池：区分"建池"与"重建" ----
  # 判据（Lead 定，别再拿 total 总数增长当告警）：
  #   "建池" = 每档首次进入建 scene+light 两张 → 档位 1→5 时 total 每档 +2 是**正常**的；
  #   "重建" = **同一档位被建了第二次**。两条独立信号：
  #     (a) 同一 idx 的 alloc=1 事件对应**不同的 total**（不同 total = 不同建池事件，
  #         天然去掉 [scale]/[dyn] 同帧重复打点的干扰）；
  #     (b) 相邻两行 idx 不变而 total 变大（同档被重建）。
  local a_first="" a_last="" t_first="" t_last="" which="" delta=""
  for ((i=0; i<n; i++)); do
    [ -n "${AL[i]}" ]  && { [ -z "$a_first" ] && a_first="${AL[i]}"; a_last="${AL[i]}"; }
    [ -n "${TOT[i]}" ] && { [ -z "$t_first" ] && t_first="${TOT[i]}"; t_last="${TOT[i]}"; }
  done
  if [ -n "$t_first" ] && [ -n "$t_last" ]; then which="total"; delta=$(( t_last - t_first ))
  elif [ -n "$a_first" ] && [ -n "$a_last" ]; then which="alloc"; delta=$(( a_last - a_first )); fi

  local -A IDX_TOTS=()          # idx -> " t1 t2 ..."（该档 alloc=1 事件对应的不同 total）
  local -A REBUILT=()           # idx -> 证据串（按 idx 去重：同一个病只算一处）
  local p_idx="" p_tot="" v
  for ((i=0; i<n; i++)); do
    local ci="${LVL[i]}" ca="${AL[i]}" ct="${TOT[i]}"
    if [ "$ca" = "1" ] && [ -n "$ci" ] && [ -n "$ct" ]; then
      case " ${IDX_TOTS[$ci]:-} " in
        *" $ct "*) : ;;                                  # 同 total = 同一次建池的重复打点，去重
        *) IDX_TOTS[$ci]="${IDX_TOTS[$ci]:-} $ct" ;;
      esac
    fi
    # (b) 同档 total 变大 = 同档被重建一次
    if [ -n "$p_idx" ] && [ "$ci" = "$p_idx" ] && [ -n "$ct" ] && [ -n "$p_tot" ] && [ "$ct" -gt "$p_tot" ]; then
      REBUILT[$ci]="${REBUILT[$ci]:-}L$((i+1))($p_tot→$ct) "
    fi
    p_idx="$ci"; [ -n "$ct" ] && p_tot="$ct"
  done
  for v in "${!IDX_TOTS[@]}"; do                          # (a) 某档建池事件 >=2
    local cnt; cnt=$(printf '%s' "${IDX_TOTS[$v]}" | wc -w)
    [ "$cnt" -ge 2 ] && REBUILT[$v]="${REBUILT[$v]:-}建了${cnt}次 "
  done
  local REBUILD_LIST="" rebuild_n=${#REBUILT[@]}
  for v in "${!REBUILT[@]}"; do
    REBUILD_LIST+="${REBUILD_LIST:+, }idx=$v[$(printf '%s' "${REBUILT[$v]}" | sed 's/ $//')]"
  done

  local pool_built=""
  if [ -n "$delta" ]; then
    # 数字保留（有诊断价值），但**不再作为告警依据**
    ALLOC_NOTE="rt_alloc_delta=$delta ($which: $([ "$which" = total ] && echo "$t_first → $t_last" || echo "$a_first → $a_last"))  仅供参考·不据此告警"
  fi
  if [ "$rebuild_n" -eq 0 ] && [ -n "$t_last" ] && [ -n "$idx_min" ]; then
    pool_built="pool_built: 经过 ${changes} 次变档、共 ${t_last} 张（每档只建一次，池化正常）"
  fi

  # ---- 表 ----
  local mono_txt="no"; [ "$mono" -eq 1 ] && mono_txt="yes"
  local thresh90; thresh90=$( [ -n "$tgt_last" ] && awk -v t="$tgt_last" 'BEGIN{printf "%.1f", t*0.9}' || echo "?" )
  local thresh75; thresh75=$( [ -n "$tgt_last" ] && awk -v t="$tgt_last" -v w="$WARN_RATIO" 'BEGIN{printf "%.1f", t*w}' || echo "?" )
  V_TABLE="[dyn-audit] $(basename "$file")  lines=$n budget=$BUDGET
  档位    : 判据=$res_src k_first=$kf_txt k_min=$([ -n "$k_min" ] && awk -v v="$k_min" 'BEGIN{printf "%.3f", v/1000}' || echo '?') k_max=$([ -n "$k_max" ] && awk -v v="$k_max" 'BEGIN{printf "%.3f", v/1000}' || echo '?')
  变档    : changes=$changes 降档=$downgraded次 升档=$upscaled次 res_mono_down=$mono_txt  (idx ${idx_first:-?}..${idx_max:-?}，标签仅参考)
  rt_px   : max=$rt_max over_budget=$over$([ -n "$over_list" ] && echo "  [$over_list]")
  fps     : first=$([ -n "$fps_first" ] && f_fmt "$fps_first" || echo '?') last=$([ -n "$fps_last" ] && f_fmt "$fps_last" || echo '?') target=${tgt_last:-?} 低帧<0.9t=${low_cnt}次(含首帧预热)
  阈值    : target*0.9=$thresh90  target*${WARN_RATIO}=$thresh75"
  [ -n "$ALLOC_NOTE" ] && V_TABLE+="
  realloc : $ALLOC_NOTE"
  [ -n "$pool_built" ] && V_TABLE+="
  $pool_built"

  # ---- 判定（优先级：NO_DATA > REBUILD > OVER_BUDGET > 降档 > 不变档位的 fps 分档）----
  # FAIL_REBUILD 最高：同档被重建 = P0 病根还在，这时 fps 好看也不算过（Lead 口径）
  if [ "$rebuild_n" -gt 0 ]; then
    V_VERDICT="FAIL_REBUILD"; V_RC=23
    V_TABLE+=$'\n'"  判定: FAIL_REBUILD —— 同一档位被重复建 RT（${rebuild_n} 处）: ${REBUILD_LIST} → 每帧重建渲染目标，P0 病根还在"
  elif [ "$over" -gt 0 ]; then
    V_VERDICT="FAIL_OVER_BUDGET"; V_RC=20
    V_TABLE+=$'\n'"  判定: FAIL_OVER_BUDGET —— $over 帧 rt_px 超预算 $BUDGET（最大 $rt_max）"
  elif [ "$downgraded" -gt 0 ]; then
    V_VERDICT="PASS_DOWN"; V_RC=0
    V_TABLE+=$'\n'"  判定: PASS_DOWN —— k 降过 $downgraded 次（${kf_txt} 起，最低到了 $([ -n "$k_min" ] && awk -v v="$k_min" 'BEGIN{printf "%.3f", v/1000}')），rt_px 全程<=预算"
    if [ "$low_any" -gt 0 ] && [ -n "$min_ratio_last" ] && awk -v r="$min_ratio_last" 'BEGIN{exit !(r<0.9)}'; then
      V_TABLE+=$'\n'"     注意: 降到底后 fps=$(f_fmt "$fps_last") 仍 < target*0.9=$thresh90（软件渲染宿主机常见）；真机若还低 → 按序关效果 XSJ_FX_LEVEL"
    fi
  elif [ "$changes" -eq 0 ] || [ "$downgraded" -eq 0 ]; then
    if [ "$low_nonwarm" -eq 0 ]; then
      V_VERDICT="PASS_STEADY"; V_RC=0
      V_TABLE+=$'\n'"  判定: PASS_STEADY —— k 全程不变（=${kf_txt}），rt_px<=预算，fps 全程>=target*0.9"
    elif [ -n "$min_ratio_last" ] && awk -v r="$min_ratio_last" -v w="$WARN_RATIO" 'BEGIN{exit !(r<w)}'; then
      V_VERDICT="FAIL_STUCK_HIGH"; V_RC=21
      V_TABLE+=$'\n'"  判定: FAIL_STUCK_HIGH —— 档位从头到尾没降（changes=$changes），末帧 fps=$(f_fmt "$fps_last") < target*${WARN_RATIO}=$thresh75 → 状态机没响应"
    else
      V_VERDICT="WARN_STUCK_HIGH"; V_RC=0
      V_TABLE+=$'\n'"  判定: WARN_STUCK_HIGH —— 档位全程不变，但有 $low_cnt 帧 fps < target*0.9=$thresh90（末帧 $(f_fmt "$fps_last")），该降没降，提醒 Lead 看一眼"
      V_WARNLINE="WARN_STUCK_HIGH k 没动（=${kf_txt}）但 fps 末值 $(f_fmt "$fps_last") < target*0.9=$thresh90：状态机没响应降档"
    fi
  fi
  : # （rt_alloc_delta 只作参考，不据此告警；真重建由 FAIL_REBUILD 判）
  return 0
}

# ---------------- selftest ----------------
ST_TMP=""
run_selftest() {
  local ok=1 got
  # EXIT trap 触发时函数作用域已销毁，set -u 下 local 变量会 unbound -> 用全局 ST_TMP
  ST_TMP="$(mktemp -d /tmp/xsj-dynaudit.XXXXXX)" || { echo "SELFTEST FAIL: mktemp"; return 1; }
  local tmp="$ST_TMP"
  trap 'rm -rf "${ST_TMP:-}"' EXIT INT TERM
  QUIET=1

  # ① 真实样本：120Hz 注入 + 大画布，档位一路降到底（Lead 实取，含 [scale] 前缀 + lvl= + K 后缀）
  cat > "$tmp/real120.log" <<'EOF'
[scale] fr=1   hz=120 target=110 lvl=2 k=1.000 scene=0.444 zoom=2.25 fps=60.0 fx=0 rt_px=659K
[scale] fr=30  hz=120 target=110 lvl=3 k=0.667 scene=0.296 zoom=2.25 fps=16.6 fx=0 rt_px=292K
[scale] fr=60  hz=120 target=110 lvl=4 k=0.500 scene=0.222 zoom=2.25 fps=8.7  fx=0 rt_px=164K
[scale] fr=120 hz=120 target=110 lvl=5 k=0.333 scene=0.148 zoom=2.25 fps=9.5  fx=1 rt_px=73K
[scale] fr=150 hz=120 target=110 lvl=5 k=0.333 scene=0.148 zoom=2.25 fps=10.7 fx=3 rt_px=73K
[autoshot] gfx_en=true q=2 lights=15 ... hz=120 target=110 lvl=5/5 dyn=0.17 k=0.33 scene=0.148 rt_px=73K fx=3
EOF
  # ② 480x270「该保持最高档」样本：档位不动，但 fps 96.5/94.0 低于 99 -> 该降没降 -> WARN（不判 FAIL）
  cat > "$tmp/real480.log" <<'EOF'
[scale] fr=1   hz=120 target=110 lvl=2 k=1.000 scene=1.000 zoom=1.00 fps=60.0 fx=0 rt_px=129K
[scale] fr=120 hz=120 target=110 lvl=2 k=1.000 scene=1.000 zoom=1.00 fps=96.5 fx=0 rt_px=129K
[scale] fr=300 hz=120 target=110 lvl=2 k=1.000 scene=1.000 zoom=1.00 fps=94.0 fx=0 rt_px=129K
EOF
  # ③ 真 PASS_STEADY：档位不动且 fps 全程 >= 99
  cat > "$tmp/steady.log" <<'EOF'
[scale] fr=1   hz=120 target=110 lvl=2 k=1.000 scene=1.000 zoom=1.00 fps=60.0 fx=0 rt_px=129K
[scale] fr=60  hz=120 target=110 lvl=2 k=1.000 scene=1.000 zoom=1.00 fps=104.2 fx=0 rt_px=129K
[scale] fr=300 hz=120 target=110 lvl=2 k=1.000 scene=1.000 zoom=1.00 fps=106.0 fx=0 rt_px=129K
EOF
  # ④ FAIL_STUCK_HIGH：档位不动，末帧 fps 远低于 target*0.75
  cat > "$tmp/sfail.log" <<'EOF'
[scale] fr=1  hz=120 target=110 lvl=0 k=4.000 scene=1.000 zoom=2.25 fps=29.8 fx=0 rt_px=900K
[scale] fr=90 hz=120 target=110 lvl=0 k=4.000 scene=1.000 zoom=2.25 fps=30.4 fx=0 rt_px=900K
EOF
  # ⑤ FAIL_OVER_BUDGET：rt_px 带 M 后缀超预算
  cat > "$tmp/over.log" <<'EOF'
[scale] fr=1  hz=120 target=110 lvl=0 k=4.000 scene=1.000 zoom=2.25 fps=30.0 fx=0 rt_px=3.49M alloc=0 total=7
[scale] fr=60 hz=120 target=110 lvl=1 k=2.000 scene=0.500 zoom=2.25 fps=40.0 fx=0 rt_px=3.10M alloc=1 total=12
[scale] fr=120 hz=120 target=110 lvl=2 k=1.000 scene=0.250 zoom=2.25 fps=90.0 fx=0 rt_px=425K alloc=1 total=19
EOF
  # ⑥ NO_DATA
  cat > "$tmp/none.log" <<'EOF'
[autoshot] gfx_en=true q=2 lights=48
nothing else here
EOF
  # ⑦ 真实真机日志（Lead 1440x2801 + XSJ_FAKE_HZ=120 实跑，逐档 1->5，每档只建一次）
  #    关键：这种"档位下降导致 total 从 2 涨到 10"**不是**每帧重建，不许再出 WARN。
  cat > "$tmp/p0pool.log" <<'EOF'
[scale] fr=1 idx=1 lvl=1 k=2.000 scale=0.800 scene=0.800 zoom=2.50 rt_px=2581401 fx=0 hz=120 target=110 fps=60 alloc=0 total=2 light_px=2268810 pool=1
[dyn] idx=1 lvl=1 fps=20.3 target=110 k=2.000 scale=0.800 rt_px=2581401 fx=0 light_px=2268810 alloc=0 total=2 pool=1 why=tick
[scale] fr=25 idx=2 lvl=2 k=1.000 scale=0.400 scene=0.400 zoom=2.50 rt_px=645350 fx=0 hz=120 target=110 fps=16 alloc=1 total=4 light_px=567202 pool=2
[dyn] idx=2 lvl=2 fps=15.0 target=110 k=1.000 scale=0.400 rt_px=645350 fx=0 light_px=567202 alloc=0 total=4 pool=2 why=tick
[scale] fr=56 idx=3 lvl=3 k=0.667 scale=0.267 scene=0.267 zoom=2.50 rt_px=286822 fx=0 hz=120 target=110 fps=7 alloc=1 total=6 light_px=252090 pool=3
[scale] fr=87 idx=4 lvl=4 k=0.500 scale=0.200 scene=0.200 zoom=2.50 rt_px=161337 fx=0 hz=120 target=110 fps=6 alloc=1 total=8 light_px=141800 pool=4
[scale] fr=118 idx=5 lvl=5 k=0.333 scale=0.133 scene=0.133 zoom=2.50 rt_px=71705 fx=0 hz=120 target=110 fps=6 alloc=1 total=10 light_px=63022 pool=5
[scale] fr=300 idx=5 lvl=5 k=0.333 scale=0.133 scene=0.133 zoom=2.50 rt_px=71705 fx=3 hz=120 target=110 fps=6 alloc=0 total=10 light_px=63022 pool=5
EOF
  # ⑧ 同一 idx 被建两次（同档 total 增长）-> FAIL_REBUILD 23
  cat > "$tmp/rebuild.log" <<'EOF'
[scale] fr=1  idx=2 lvl=2 k=1.000 scene=0.400 zoom=2.50 rt_px=645350 fx=0 hz=120 target=110 fps=60 alloc=1 total=2 pool=1
[scale] fr=30 idx=2 lvl=2 k=1.000 scene=0.400 zoom=2.50 rt_px=645350 fx=0 hz=120 target=110 fps=60 alloc=0 total=2 pool=1
[scale] fr=60 idx=2 lvl=2 k=1.000 scene=0.400 zoom=2.50 rt_px=645350 fx=0 hz=120 target=110 fps=60 alloc=1 total=4 pool=1
EOF

  # ⑨ 7 档新阶梯（K_STEPS 插了 k=3.0）：索引位移后，按 k= 判仍应正确判出降档
  cat > "$tmp/ladder7.log" <<'EOF'
[scale] fr=1   idx=1 lvl=1 k=3.000 scale=0.600 scene=0.600 zoom=2.50 rt_px=900000 fx=0 hz=120 target=110 fps=20 fx=0
[scale] fr=30  idx=2 lvl=2 k=2.000 scale=0.400 scene=0.400 zoom=2.50 rt_px=400000 fx=0 hz=120 target=110 fps=40 fx=0
[scale] fr=60  idx=3 lvl=3 k=1.000 scale=0.200 scene=0.200 zoom=2.50 rt_px=100000 fx=0 hz=120 target=110 fps=90 fx=0
[scale] fr=90  idx=5 lvl=5 k=0.500 scale=0.100 scene=0.100 zoom=2.50 rt_px=25000 fx=0 hz=120 target=110 fps=112 fx=0
EOF
  # ⑩ **回归关键**：同一个 k、不同的 idx 标签（旧档位 idx=2 / 新阶梯同一档 idx=3）
  #    —— 这**不是**降档。若有人把判定写回按 idx 比大小，这条立刻会错判成 PASS_DOWN。
  cat > "$tmp/samek.log" <<'EOF'
[scale] fr=1   idx=2 lvl=2 k=1.000 scale=0.200 scene=0.200 zoom=2.50 rt_px=100000 fx=0 hz=120 target=110 fps=118 fx=0
[scale] fr=60  idx=3 lvl=3 k=1.000 scale=0.200 scene=0.200 zoom=2.50 rt_px=100000 fx=0 hz=120 target=110 fps=120 fx=0
EOF

  # ⑦ 旧 [dyn] 前缀仍要认（前缀双向兼容）
  cat > "$tmp/legacydyn.log" <<'EOF'
[dyn] idx=0 fps=29.8 target=110 k=4.000 scale=1.000 rt_px=1500000 fx=0 why=init
[dyn] idx=3 fps=118.0 target=110 k=0.667 scale=0.167 rt_px=93021 fx=0 why=downgrade-fps
EOF

  check() { # $1=文件 $2=期望verdict $3=期望rc
    BUDGET=3000000; WARN_RATIO=0.75
    analyze "$1" >/dev/null
    got="$V_VERDICT/$V_RC"
    if [ "$got" = "$2/$3" ]; then
      printf '[selftest] %-16s -> %-20s OK\n' "$(basename "$1")" "$got"
    else
      printf '[selftest] %-16s -> %-20s FAIL (期望 %s/%s)\n' "$(basename "$1")" "$got" "$2" "$3"; ok=0
    fi
  }
  check "$tmp/real120.log"   PASS_DOWN         0
  check "$tmp/real480.log"   WARN_STUCK_HIGH   0
  check "$tmp/steady.log"    PASS_STEADY       0
  check "$tmp/sfail.log"     FAIL_STUCK_HIGH  21
  check "$tmp/over.log"      FAIL_OVER_BUDGET 20
  check "$tmp/none.log"      NO_DATA          22
  check "$tmp/legacydyn.log" PASS_DOWN         0
  check "$tmp/p0pool.log"    PASS_DOWN         0
  check "$tmp/rebuild.log"   FAIL_REBUILD     23
  check "$tmp/ladder7.log"   PASS_DOWN         0
  check "$tmp/samek.log"     PASS_STEADY       0

  # WARN 必须带警告行（不能静默通过）
  BUDGET=3000000; analyze "$tmp/real480.log" >/dev/null
  case "$V_WARNLINE" in
    WARN_STUCK_HIGH*) printf '[selftest] %-16s -> %-20s OK（警告行已输出）\n' "warnline" "-";;
    *) printf '[selftest] %-16s -> FAIL（WARN 没有警告行）\n' "warnline"; ok=0;;
  esac

  # rt_px 后缀解析：73K -> 73000, 1.79M -> 1790000
  local k1 k2
  k1=$(num_norm "73K"); k2=$(num_norm "1.79M")
  if [ "$k1" = "73000" ] && [ "$k2" = "1790000" ]; then
    printf '[selftest] %-16s -> %-20s OK（K/M 后缀换算）\n' "rt_px-suffix" "$k1/$k2"
  else
    printf '[selftest] %-16s -> FAIL（73K->%s 1.79M->%s）\n' "rt_px-suffix" "$k1" "$k2"; ok=0
  fi

  # alloc 列 delta 必须报出来
  BUDGET=3000000; analyze "$tmp/over.log" >/dev/null
  case "$V_TABLE" in
    *"rt_alloc_delta=12"*) printf '[selftest] %-16s -> %-20s OK（rt_alloc_delta=12 已输出）\n' "alloc-column" "delta";;
    *) printf '[selftest] %-16s -> FAIL（没输出 rt_alloc_delta）\n' "alloc-column"; ok=0;;
  esac

  # 7 档阶梯：降档次数必须按 k= 算出 3 次（3.000→2.000→1.000→0.500）
  BUDGET=3000000; analyze "$tmp/ladder7.log" >/dev/null
  case "$V_TABLE" in
    *"降档=3次"*) printf '[selftest] %-16s -> %-20s OK（按 k= 判档，索引位移无影响）\n' "ladder7" "-";;
    *) printf '[selftest] %-16s -> FAIL（降档次数应按 k= 算出 3 次）\n' "ladder7"; ok=0;;
  esac
  # 同 k 不同 idx 不许算降档（必须先重跑 analyze，别复用上一份 V_TABLE）
  BUDGET=3000000; analyze "$tmp/samek.log" >/dev/null
  case "$V_TABLE" in
    *"降档=0次"*) printf '[selftest] %-16s -> %-20s OK（同 k 不同 idx 不算降档）\n' "samek" "-";;
    *) printf '[selftest] %-16s -> FAIL（同 k 不同 idx 被判成降档 = 又按 idx 比大小了）\n' "samek"; ok=0;;
  esac

  # 真实日志：必须出 pool_built，且一个字 WARN 都不许有（旧 delta>=5 逻辑的误报点）
  BUDGET=3000000; analyze "$tmp/p0pool.log" >/dev/null
  case "$V_TABLE" in
    *pool_built*) ;; *) printf '[selftest] %-16s -> FAIL（缺 pool_built 信息行）\n' "pool-built"; ok=0 ;;
  esac
  case "$V_TABLE" in
    *WARN*) printf '[selftest] %-16s -> FAIL（真实日志被误报成 WARN）\n' "no-false-warn"; ok=0 ;;
    *) printf '[selftest] %-16s -> %-20s OK（真机日志不再误报 WARN）\n' "no-false-warn" "$V_VERDICT/$V_RC" ;;
  esac

  if [ "$ok" -eq 1 ]; then echo "SELFTEST OK"; return 0; else echo "SELFTEST FAILED"; return 1; fi
}

# ---------------- 主流程 ----------------
if [ "$SELFTEST" -eq 1 ]; then
  run_selftest
  exit $?
fi

if [ -z "${LOGFILE:-}" ]; then
  printf '[dyn-audit][FAIL] 缺日志文件。用法: bash scripts/dyn-audit.sh <logfile> [--budget N] | --selftest\n' >&2
  exit 2
fi
if [ ! -f "$LOGFILE" ] || [ ! -r "$LOGFILE" ]; then
  printf '[dyn-audit][FAIL] 日志不存在/不可读: %s\n' "$LOGFILE" >&2
  exit 22
fi

analyze "$LOGFILE"
if [ "$QUIET" -eq 0 ]; then
  printf '%s\n' "$V_TABLE"
  [ -n "$V_WARNLINE" ] && printf '%s\n' "$V_WARNLINE"
fi
exit "$V_RC"
