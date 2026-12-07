#!/usr/bin/env bash
# 端到端验收（沙箱 CDP）+ 暖缓存连刷回归。
# 纪律（硬性）：
#   * 所有临时文件都放 /tmp/xsj-run/，退出时整体删除（--keep-logs 才保留）
#   * 任何日志单文件上限 2MB（ulimit -f 兜底 + 超限轮转，只留 1 个 .1）
#   * 开跑前检查磁盘剩余，<2G 直接拒绝运行（防止再次日志撑爆磁盘）
# 用法:
#   bash scripts/acceptance.sh                 # 10 轮暖缓存连刷
#   bash scripts/acceptance.sh --runs 3        # 3 轮
#   bash scripts/acceptance.sh --shots         # 额外保存截图到 /tmp/xsj-run/shots
set -uo pipefail

ROOT="/root/workspace/xsj"
PUBLIC_URL="https://iqiv.cn/sj/"
RUNS=10
SHOTS=0
KEEP=0
for a in "$@"; do
  case "$a" in
    --runs) shift; RUNS="${1:-10}" ;;
    --shots) SHOTS=1 ;;
    --keep-logs) KEEP=1 ;;
  esac
done

LOG_MAX=$((2*1024*1024))          # 单文件 2MB
# 优先 chrome-headless-shell：本机完整 chrome 现在启动即被 ProcessSingleton 掐死
# （"Failed to create a ProcessSingleton ... Aborting"），headless_shell 没这问题，且 WebGL1/2 都能用。
HS_BIN=/root/.cache/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-linux-arm64/chrome-headless-shell
FULL_BIN=/root/.cache/ms-playwright/chromium-1255/chrome-linux-arm64/chrome
if [ -n "${XSJ_CHROME:-}" ]; then CHROME="$XSJ_CHROME"
elif [ -x "$HS_BIN" ]; then CHROME="$HS_BIN"
else CHROME="$FULL_BIN"; fi
case "$(basename "$CHROME")" in
  chrome-headless-shell) HEADLESS_FLAG="" ;;
  *) HEADLESS_FLAG="--headless=new" ;;
esac
CDP_PORT="${XSJ_CDP_PORT:-9333}"
WORK="/tmp/xsj-run"
PROF="$WORK/prof"
say()  { printf '[accept %s] %s\n' "$(date +%H:%M:%S)" "$*"; }
die()  { printf '[accept][FAIL] %s\n' "$*" >&2; exit 2; }

# 日志上限：超限轮转，只保留 1 个旧文件
cap_log() {
  local f="$1"
  [ -f "$f" ] || return 0
  if [ "$(stat -c%s "$f")" -gt "$LOG_MAX" ]; then
    rm -f "$f.1"
    mv -f "$f" "$f.1"
    : > "$f"
    say "日志超 2MB 已轮转: $f -> $f.1"
  fi
}

# ---------- 预检：磁盘 ----------
FREE_MB=$(df -Pk / | awk 'NR==2{printf "%d", $4/1024}')
[ "${FREE_MB:-0}" -ge 2048 ] || die "磁盘只剩 ${FREE_MB}MB（<2G），拒绝运行以免写爆日志"
[ -x "$CHROME" ] || die "找不到 chrome: $CHROME"
command -v node >/dev/null || die "缺少 node"

rm -rf "$WORK"; mkdir -p "$WORK/shots" "$PROF"
cleanup() {
  # 兜底：杀掉本脚本起的 chrome（按 profile 匹配，避免误杀别人的浏览器）
  pkill -f "user-data-dir=$PROF" 2>/dev/null || true
  if [ "$KEEP" -eq 1 ]; then
    say "保留日志: $WORK（$(du -sh "$WORK" | cut -f1)）"
  else
    rm -rf "$WORK"
  fi
}
trap cleanup EXIT INT TERM

CHROME_LOG="$WORK/chrome.err"
NODE_LOG="$WORK/node.jsonl"

# ---------- 线上基本信息 ----------
GZ=$(curl -s -o /dev/null --max-time 90 -H 'Accept-Encoding: gzip' -w '%{size_download}' "${PUBLIC_URL}xsj.wasm" 2>/dev/null || echo 0)
RAW=$(curl -sI --max-time 25 "${PUBLIC_URL}xsj.wasm" 2>/dev/null | tr -d '\r' | awk -F': ' 'tolower($1)=="content-length"{print $2}' | tail -1)
BUILD=$(curl -s --max-time 25 "$PUBLIC_URL" 2>/dev/null | sed -n "s/.*var BUILD = '\([^']*\)'.*/\1/p" | head -1)
say "线上: ${PUBLIC_URL} build=${BUILD:-?} wasm=${RAW:-?}B gzip=${GZ}B"
[ "${GZ:-0}" -gt 0 ] || say "警告: 没测到 gzip 传输体积（可能 nginx/CDN 未开压缩）"

# ---------- 单轮 CDP 脚本 ----------
cat > "$WORK/run.mjs" <<'JS'
const PORT = +(process.env.CDP_PORT || 9333);
const SHOTS = process.env.SHOTS_DIR || '';
const sleep = ms => new Promise(r => setTimeout(r, ms));
const fs = await import('node:fs');
async function cdpList() {
  for (let i = 0; i < 60; i++) {
    try { const j = await (await fetch(`http://127.0.0.1:${PORT}/json/list`)).json(); if (j.length) return j; } catch {}
    await sleep(250);
  }
  throw new Error('no cdp');
}
const t = (await cdpList()).find(x => x.type === 'page');
const ws = new WebSocket(t.webSocketDebuggerUrl);
let id = 0; const pend = new Map();
let logs = [], exc = [], ttf = [];
ws.addEventListener('message', e => {
  const m = JSON.parse(e.data);
  if (m.id && pend.has(m.id)) { pend.get(m.id)(m); pend.delete(m.id); }
  if (m.method === 'Runtime.consoleAPICalled') logs.push('C/' + m.params.type + ': ' + m.params.args.map(a => a.value ?? a.description ?? ('[' + (a.className || a.type) + ']')).join(' '));
  if (m.method === 'Log.entryAdded') logs.push('L/' + m.params.entry.level + ': ' + String(m.params.entry.text));
  if (m.method === 'Runtime.exceptionThrown') exc.push(String(m.params.exceptionDetails.exception?.description || m.params.exceptionDetails.text));
  if (m.method === 'Network.requestWillBeSent') { const u = m.params.request.url; if (/\.ttf/i.test(u)) ttf.push(u); }
});
await new Promise(r => ws.addEventListener('open', r));
const send = (method, params = {}, ms = 20000) => Promise.race([
  new Promise(res => { const i = ++id; pend.set(i, res); ws.send(JSON.stringify({ id: i, method, params })); }),
  new Promise(res => setTimeout(() => res({ __timeout: true }), ms)),
]);
const ev = async (expr, ms = 20000) => {
  const r = await send('Runtime.evaluate', { expression: expr, returnByValue: true }, ms);
  if (r?.__timeout) return '__TIMEOUT__';
  return r?.result?.result?.value ?? r?.result?.value ?? null;
};
const tap = async (x, y) => {
  await send('Input.dispatchMouseEvent', { type: 'mousePressed', x, y, button: 'left', clickCount: 1, pointerType: 'touch' }, 8000);
  await send('Input.dispatchMouseEvent', { type: 'mouseReleased', x, y, button: 'left', clickCount: 1, pointerType: 'touch' }, 8000);
  await sleep(350);
};
const shot = async name => {
  if (!SHOTS) return;
  const r = await send('Page.captureScreenshot', { format: 'png' }, 15000);
  if (r?.result?.data) fs.writeFileSync(`${SHOTS}/${name}.png`, Buffer.from(r.result.data, 'base64'));
};
const PROBE = `(()=>{const g=id=>document.getElementById(id);const L=g('loading'),C=g('glcanvas'),CR=g('creator');
 const op=e=>{if(!e)return null;const cs=getComputedStyle(e);return cs.display==='none'?0:+cs.opacity};
 return JSON.stringify({load:op(L),canvas:C?C.width+'x'+C.height:null,creator:op(CR),err:((g('err')||{}).textContent||'').slice(0,60)})})()`;

await send('Runtime.enable'); await send('Log.enable'); await send('Network.enable'); await send('Page.enable');
await send('Emulation.setDeviceMetricsOverride', { width: 414, height: 896, deviceScaleFactor: 2, mobile: true }, 8000);
await send('Page.navigate', { url: 'https://iqiv.cn/sj/' }, 30000);
await sleep(5000);
await shot('01_poster');
await tap(207, 448);
await sleep(1200);
let cs = null; try { cs = JSON.parse(await ev(PROBE, 15000)); } catch {}
await shot('02_creator');
if (cs && cs.creator > 0) {
  await ev(`(()=>{const n=document.getElementById('cc-name');if(n){n.value='YG';n.dispatchEvent(new Event('input',{bubbles:true}))}return 1})()`, 8000);
  const b = await ev(`(()=>{const x=document.getElementById('cc-start');if(!x)return null;const r=x.getBoundingClientRect();return JSON.stringify({x:Math.round(r.x+r.width/2),y:Math.round(r.y+r.height/2)})})()`, 8000);
  try { const bb = JSON.parse(b); if (bb) await tap(bb.x, bb.y); } catch {}
  await sleep(1000);
}
await sleep(9000);
const stRaw = await ev(PROBE, 20000);
await shot('03_game');
let st = null; try { st = JSON.parse(stRaw); } catch {}
const PATTERN = /PanicHookInfo|unreachable|file_loaded|Unknown file loaded|Missed function|register_plugin|Failed to load shader/i;
const panics = logs.filter(l => PATTERN.test(l));
const ok = !!(st && st.canvas && st.canvas !== '300x150' && st.load === 0 && !(st.err || '').length);
console.log('@@RUN@@' + JSON.stringify({
  ok, canvas: st && st.canvas, loadOpacity: st && st.load, state: stRaw,
  panicCount: panics.length, panics: panics.map(p => p.slice(0, 240)),
  excCount: exc.length, exc: exc.map(x => x.slice(0, 200)),
  ttfCount: ttf.length, ttf: [...new Set(ttf)],
}));
ws.close();
JS

OK=0; FAILS=0; PANICRUNS=0; TTFTOTAL=0
printf '\n%-4s %-4s %-10s %-6s %-5s %s\n' "run" "ok" "canvas" "panic" "ttf" "state"
for i in $(seq 1 "$RUNS"); do
  cap_log "$CHROME_LOG"; cap_log "$NODE_LOG"
  rm -f "$PROF/Singleton"*
  # 日志实时限流：chrome 的 stderr 走 tail -c 65536（只保留最后 64KB，内存/磁盘都封顶）。
  # 注意：不能用 ulimit -f 限 chrome —— 那会把它自己 profile 里 >2MB 的缓存文件也写死（SIGXFSZ）。
  # 每轮给一个干净的 XDG_RUNTIME_DIR：否则上次被 kill 的实例会在 /tmp 留下 SingletonSocket，
  # 下一轮 chrome 启动时 bind() 失败直接 abort（"Failed to create a ProcessSingleton"）。
  RT="$WORK/rt/r$i"; rm -rf "$RT"; mkdir -p "$RT"; chmod 700 "$RT"
  # 注意：stderr **不能**接管道（`| tail -c` 会让 chrome 的 zygote 拿到 broken pipe 直接死），
  # 用普通文件重定向 + 每轮/每秒 cap_log 轮转来封顶。
  ( TMPDIR="$RT" XDG_RUNTIME_DIR="$RT" exec "$CHROME" ${HEADLESS_FLAG:+$HEADLESS_FLAG} --remote-debugging-port="$CDP_PORT" \
      --no-sandbox --disable-dev-shm-usage --use-gl=swiftshader --enable-unsafe-swiftshader \
      --disable-gpu-sandbox --hide-scrollbars --window-size=414,896 \
      --user-data-dir="$PROF" about:blank ) >>"$CHROME_LOG" 2>&1 &
  CPID=$!
  UP=0
  for w in $(seq 1 25); do
    if curl -s --max-time 2 "http://127.0.0.1:$CDP_PORT/json/list" >/dev/null 2>&1; then UP=1; break; fi
    cap_log "$CHROME_LOG"          # 运行中也会轮转，防止单轮里撑大
    sleep 1
  done
  LINE=""
  if [ "$UP" -eq 1 ]; then
    LINE=$(CDP_PORT="$CDP_PORT" SHOTS_DIR="$([ "$SHOTS" -eq 1 ] && echo "$WORK/shots/run$i")" \
             timeout 120 node "$WORK/run.mjs" 2>>"$NODE_LOG" | grep -m1 '@@RUN@@' | sed 's/@@RUN@@//')
  fi
  pkill -f "user-data-dir=$PROF" 2>/dev/null || true
  kill -TERM $CPID 2>/dev/null; wait $CPID 2>/dev/null; sleep 1
  cap_log "$CHROME_LOG"
  if [ -z "$LINE" ]; then
    printf '%-4s %-4s %-10s %-6s %-5s %s\n' "$i" "NO" "-" "?" "?" "浏览器/CDP 未起来（见 chrome.err 末尾）"
    FAILS=$((FAILS+1)); continue
  fi
  echo "$LINE" >> "$NODE_LOG"
  # 解析（不依赖 jq）
  R_OK=$(sed -n 's/.*"ok":\(true\|false\).*/\1/p' <<<"$LINE")
  R_CANVAS=$(sed -n 's/.*"canvas":"\([^"]*\)".*/\1/p' <<<"$LINE" | head -1)
  R_PANIC=$(sed -n 's/.*"panicCount":\([0-9]*\).*/\1/p' <<<"$LINE")
  R_TTF=$(sed -n 's/.*"ttfCount":\([0-9]*\).*/\1/p' <<<"$LINE")
  R_ERR=$(sed -n 's/.*"err":"\([^"]*\)".*/\1/p' <<<"$LINE")
  [ "${R_OK:-false}" = "true" ] && OK=$((OK+1)) || FAILS=$((FAILS+1))
  [ "${R_PANIC:-0}" -gt 0 ] && PANICRUNS=$((PANICRUNS+1))
  TTFTOTAL=$((TTFTOTAL + ${R_TTF:-0}))
  printf '%-4s %-4s %-10s %-6s %-5s %s\n' "$i" "$([ "${R_OK:-false}" = "true" ] && echo YES || echo no)" \
    "${R_CANVAS:-?}" "${R_PANIC:-?}" "${R_TTF:-?}" "${R_ERR:-ok}"
  [ "${R_PANIC:-0}" -gt 0 ] && { say "run$i panic 摘要:"; grep -o '"panics":\[[^]]*\]' <<<"$LINE" | head -c 600; echo; }
done

printf '\n===== 汇总 =====\n'
printf '轮次         : %s\n' "$RUNS"
printf '成功进游戏   : %s / %s\n' "$OK" "$RUNS"
printf '有 panic 的轮: %s\n' "$PANICRUNS"
printf 'ttf 请求总数 : %s（修复后应为 0）\n' "$TTFTOTAL"
printf 'wasm gzip    : %s 字节  (原始 %s 字节)\n' "${GZ:-0}" "${RAW:-?}"
printf 'build        : %s\n' "${BUILD:-?}"
[ "$PANICRUNS" -gt 0 ] && { say "panic 明细（前 3 条）:"; grep -o 'PanicHookInfo[^"\\]*' "$NODE_LOG" 2>/dev/null | head -3; }
if [ "$OK" -eq "$RUNS" ] && [ "$PANICRUNS" -eq 0 ] && [ "$TTFTOTAL" -eq 0 ]; then
  say "结论: PASS — 全部轮次进游戏、无 panic、无 ttf 单独请求"
  exit 0
fi
say "结论: 需关注 — 成功 ${OK}/${RUNS}，panic 轮次 ${PANICRUNS}，ttf 请求 ${TTFTOTAL}"
exit 1
