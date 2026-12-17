// 真浏览器触摸端到端测试（Playwright + 软件 WebGL）。
//
// 为什么需要它：Rust 单测测不到「手机上点按钮到底有没有反应」。
// 2026-12-13 真机反馈的三类问题（点不到 / 点错 / 关不掉）全部发生在这一层，
// 而当时 cargo test / verify-page / stress 都是绿的。
//
// 用法：
//   node scripts/e2e-touch.mjs                       # 默认打本地 :8099（需先 python3 -m http.server -d web 8099）
//   node scripts/e2e-touch.mjs --url=https://iqiv.cn/sj/
//
// 判据：每步的像素差（在面板区域）必须超过阈值才 PASS。
// playwright 不一定装在本仓库（ESM 不认 NODE_PATH）→ 按顺序试几个位置
const PW_CANDIDATES = [
  'playwright',
  process.env.E2E_PLAYWRIGHT || '',
  '/root/.npm/_npx/e41f203b7505f1fb/node_modules/playwright/index.js',
].filter(Boolean);
let chromium = null;
for (const c of PW_CANDIDATES) {
  try {
    const m = await import(c);
    chromium = m.chromium || (m.default && m.default.chromium);
    if (chromium) { console.log('[e2e] playwright:', c); break; }
  } catch { /* 换下一个 */ }
}
if (!chromium) {
  console.log('[e2e] 找不到 playwright；装一个或设 E2E_PLAYWRIGHT=/path/to/playwright/index.js');
  process.exit(1);
}

const argUrl = process.argv.find((a) => a.startsWith('--url='));
const URL_ = argUrl ? argUrl.slice(6) : 'http://127.0.0.1:8099/index.html?autostart=1';
const W = 414, H = 896;

const ok = (m) => console.log(`  ok   ${m}`);
const bad = (m) => { console.log(`  FAIL ${m}`); process.exitCode = 1; };

// 读一张截图的灰度数组，算「区域内平均绝对差」
// 截整页（合成结果）。**不要**用元素截图截 WebGL canvas：那拿到的是空白。
// 同时页面不能再带 `?diag=1`，诊断面板会盖住画面。
async function shot(page) {
  return page.screenshot({ type: 'png' });
}
async function diffPct(a, b, box) {
  const { PNG } = await import('pngjs').catch(() => ({ PNG: null }));
  // 没有 pngjs 时退回粗略比较：比较字节长度差异（够用：面板开关会让 PNG 体积明显变化）
  if (!PNG) {
    const ra = Math.abs(a.length - b.length) / Math.max(a.length, b.length, 1);
    return ra * 100;
  }
  const A = PNG.sync.read(a), B = PNG.sync.read(b);
  let acc = 0, n = 0;
  for (let y = box.y; y < box.y + box.h; y += 2) {
    for (let x = box.x; x < box.x + box.w; x += 2) {
      const i = (y * A.width + x) * 4;
      acc += Math.abs(A.data[i] - B.data[i]) + Math.abs(A.data[i + 1] - B.data[i + 1]) + Math.abs(A.data[i + 2] - B.data[i + 2]);
      n += 3;
    }
  }
  return (acc / Math.max(n, 1) / 255) * 100;
}

const b = await chromium.launch({ args: ['--use-gl=swiftshader', '--no-sandbox'], headless: true });
const ctx = await b.newContext({
  viewport: { width: W, height: H }, deviceScaleFactor: 2, hasTouch: true, isMobile: true,
});
const page = await ctx.newPage();
const errs = [];
page.on('pageerror', (e) => errs.push(e.message.slice(0, 120)));

try {
  await page.goto(URL_, { waitUntil: 'load', timeout: 40000 });
  await page.waitForTimeout(3500);          // 等 wasm 实例化
  console.log('[e2e] 页面', URL_);

  // ① 先点一下让引擎的标题页过去（Rust 侧 `started` 由第一次触摸置位）
  await page.touchscreen.tap(W / 2, H / 2);
  await page.waitForTimeout(1500);

  const st = await page.evaluate(() => ({
    screen: window.__xsj && window.__xsj.screen,
    seq: window.__xsj && window.__xsj.tapseq,
    cls: document.getElementById('touch').className,
    canvas: [document.getElementById('glcanvas').width, document.getElementById('glcanvas').height],
  }));
  console.log('[e2e] 引擎状态', JSON.stringify(st));
  st.screen ? ok(`引擎上报屏幕 ${st.screen.w}×${st.screen.h}`) : bad('引擎没有上报屏幕尺寸（xsj_screen 桥没跑）');
  st.seq > 0 ? ok(`坐标桥收到点击（seq=${st.seq}）`) : bad('坐标桥没收到点击');
  st.cls.includes('ui-block') ? ok('大厅打开时热区让位（ui-block）') : bad('大厅打开却没让位热区');

  // ② 状态断言：引擎每帧推 `lobby=… bag=…`，比像素可靠（headless 截不到 WebGL 画面）
  const state = () => page.evaluate(() => (window.__xsj && window.__xsj.state) || '');
  const s0 = await state();
  console.log('[e2e] 初始状态', s0 || '(空)');
  s0.includes('lobby=1') ? ok('开局在大厅') : bad(`开局状态不对：${s0}`);

  // 按钮中心从引擎上报的 `lb=` 里取（`x,y;x,y;…` = 6 个大厅按钮的中心，顺序同标签）：
  // 写死坐标在 2026-12-17 改 6 按钮时踩过坑（277 从「排行榜」变成了「技能」）。
  const lb = ((s0.match(/lb=([^ ]+)/) || [])[1] || '')
    .split(';').map((p) => p.split(',').map(Number)).filter((p) => p.length === 2 && p.every(Number.isFinite));
  const tapBtn = async (i) => {
    if (!lb[i]) { bad(`状态里拿不到第 ${i} 个大厅按钮中心（lb=${s0.match(/lb=[^ ]*/)}）`); return; }
    await page.touchscreen.tap(lb[i][0], lb[i][1]);
  };
  await tapBtn(1);                               // 大厅「背包」
  await page.waitForTimeout(700);
  const s1 = await state();
  console.log('[e2e] 点背包后', s1);
  s1.includes('bag=1') && s1.includes('lobby=0') ? ok('点「背包」打开背包面板') : bad(`点「背包」没有打开：${s1}`);
  s1.includes('paused=1') ? ok('面板打开时世界时停') : bad(`面板打开却没时停：${s1}`);

  await page.touchscreen.tap(8, 120);            // 面板外
  await page.waitForTimeout(700);
  const s2 = await state();
  console.log('[e2e] 点面板外', s2);
  s2.includes('bag=0') ? ok('点面板外关掉背包') : bad(`背包关不掉：${s2}`);

  // 第 5 颗「技能」（2026-12-17 新加大厅入口）：点开 → 面板开；点外面 → 回大厅
  await tapBtn(4);
  await page.waitForTimeout(700);
  const s4 = await state();
  console.log('[e2e] 点技能后', s4);
  s4.includes('skills=1') ? ok('点「技能」打开技能面板') : bad(`技能没打开：${s4}`);
  await page.touchscreen.tap(8, 120);            // 面板外
  await page.waitForTimeout(700);
  const s5 = await state();
  console.log('[e2e] 关技能后', s5);
  s5.includes('lobby=1') && s5.includes('skills=0') ? ok('关掉技能面板回大厅') : bad(`技能面板关不掉：${s5}`);

  await tapBtn(3);                               // 大厅「排行榜」（6 按钮里的第 4 个）
  await page.waitForTimeout(700);
  const s3 = await state();
  console.log('[e2e] 点排行榜后', s3);
  s3.includes('board=1') ? ok('点「排行榜」打开榜单') : bad(`排行榜没打开：${s3}`);

  if (errs.length) bad(`页面有 JS 错误：${errs.slice(0, 2).join(' | ')}`);
  else ok('页面无 JS 错误');
} catch (e) {
  bad(`异常：${e.message.slice(0, 200)}`);
} finally {
  await b.close();
}

console.log(process.exitCode ? '[e2e] FAIL' : '[e2e] PASS');
