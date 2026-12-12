<?php
// 小雨世界 · 全区排行榜 (board-api)
// 约定完全照 `_lib.php`：错误一律 {ok:false,err:"CODE"}，不回显 SQL/堆栈/路径。
// 鉴权：可选 token（登录态）。带 token 且有效 → 记到该账号名下（显示角色名）；
//       没带/过期 → 仍然记录，但名字叫「无名旅人」（避免匿名挡掉正常玩家）。
declare(strict_types=1);
require __DIR__ . '/_lib.php';

const XSJ_BOARD_MAX_ROWS  = 12;      // 每人每关最多保留几条（只留最好的）
const XSJ_BOARD_PAGE_MAX  = 50;      // 一次最多取多少行
const XSJ_BOARD_NAME_MAX  = 12;      // 角色名最大长度（字符）
const XSJ_BOARD_RATE      = 20;      // 每 IP 每分钟提交上限

/** 建表（幂等）：唯一键 (account_key, level) —— 同一人同一关只留最好的一条 */
function xsj_board_ensure(PDO $db): void
{
    $db->exec(
        'CREATE TABLE IF NOT EXISTS board (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            account_key TEXT NOT NULL,
            name TEXT NOT NULL,
            level INTEGER NOT NULL,
            stars INTEGER NOT NULL,
            run_t REAL NOT NULL,
            kills INTEGER NOT NULL,
            combo INTEGER NOT NULL,
            at INTEGER NOT NULL,
            ip TEXT
        )'
    );
    $db->exec('CREATE UNIQUE INDEX IF NOT EXISTS board_acc_level ON board(account_key, level)');
    $db->exec('CREATE INDEX IF NOT EXISTS board_rank ON board(level, stars DESC, run_t ASC)');
}

/** 从请求里拿 token（Authorization: Bearer / X-Token / 表单 token 三种都认） */
function xsj_board_token(): string
{
    $h = $_SERVER['HTTP_AUTHORIZATION'] ?? '';
    if (is_string($h) && preg_match('/^Bearer\s+([A-Za-z0-9._-]{8,128})$/', $h, $m)) {
        return $m[1];
    }
    $t = $_SERVER['HTTP_X_TOKEN'] ?? '';
    if (is_string($t) && preg_match('/^[A-Za-z0-9._-]{8,128}$/', $t)) {
        return $t;
    }
    $p = $_POST['token'] ?? '';
    return is_string($p) && preg_match('/^[A-Za-z0-9._-]{8,128}$/', $p) ? $p : '';
}

/** token → (account_key, 显示名)。无效 token 给匿名身份。 */
function xsj_board_who(PDO $db, string $token): array
{
    if ($token === '') {
        // **匿名也必须按人分开**：早先直接用 'anon' 当 key，结果同一关只有一条匿名记录、
        // 谁后提交谁覆盖谁（一测就发现：第二次提交把第一条顶掉了）。用 IP 当身份。
        return ['anon:' . xsj_client_ip(), '无名旅人'];
    }
    $st = $db->prepare('SELECT account_id FROM tokens WHERE token = ? AND expires_at > ?');
    $st->execute([$token, time()]);
    $aid = $st->fetchColumn();
    if ($aid === false) {
        return ['anon:' . xsj_client_ip(), '无名旅人'];   // 过期 token 也退回 IP 身份
    }
    $name = '无名旅人';
    $st2 = $db->prepare('SELECT name FROM chars WHERE account_id = ? ORDER BY slot ASC LIMIT 1');
    $st2->execute([(int)$aid]);
    $n = $st2->fetchColumn();
    if (is_string($n) && $n !== '') {
        $name = $n;
    }
    return ['acc:' . (int)$aid, $name];
}

/** 角色名清洗：去控制字符/HTML 尖括号，按字符截断（mb_* 不在时退回字节截断） */
function xsj_board_clean_name(string $n): string
{
    $n = preg_replace('/[\x00-\x1F\x7F<>]/u', '', $n) ?? '';
    $n = trim($n);
    if ($n === '') {
        return '无名旅人';
    }
    if (function_exists('mb_substr')) {
        return mb_substr($n, 0, XSJ_BOARD_NAME_MAX, 'UTF-8');
    }
    return substr($n, 0, XSJ_BOARD_NAME_MAX * 4);
}

$db = xsj_db();
xsj_board_ensure($db);

$method = $_SERVER['REQUEST_METHOD'] ?? 'GET';

// ---------------------------------------------------------------- 读榜
if ($method === 'GET') {
    $level = isset($_GET['level']) ? (int)$_GET['level'] : 0;
    if ($level < 1 || $level > 8) {
        xsj_err('BAD_LEVEL');
    }
    $n = isset($_GET['n']) ? (int)$_GET['n'] : 20;
    $n = max(1, min(XSJ_BOARD_PAGE_MAX, $n));
    // 排序口径与客户端 `board::rank` 完全一致：星级降序 → 用时升序 → 击杀降序 → 连杀降序
    $st = $db->prepare(
        'SELECT name, stars, run_t, kills, combo, at FROM board
          WHERE level = ?
          ORDER BY stars DESC, run_t ASC, kills DESC, combo DESC, at ASC
          LIMIT ?'
    );
    $st->execute([$level, $n]);
    $rows = [];
    foreach ($st as $r) {
        $rows[] = [
            'name'  => (string)$r['name'],
            'stars' => (int)$r['stars'],
            'run_t' => (float)$r['run_t'],
            'kills' => (int)$r['kills'],
            'combo' => (int)$r['combo'],
            'at'    => (int)$r['at'],
        ];
    }
    // `fmt=tsv`：一行一条 `名字\t星级\t用时\t击杀\t连杀`。
    // 为什么给这个：客户端是 Rust，**没有 serde**，为一张榜引 JSON 解析不值得；
    // 名字里的 \t / 控制字符在写入时已被清掉（见 `xsj_board_clean_name`），所以切分是安全的。
    if (($_GET['fmt'] ?? '') === 'tsv') {
        $out = '';
        foreach ($rows as $r) {
            $out .= $r['name'] . "\t" . $r['stars'] . "\t" . $r['run_t'] . "\t"
                  . $r['kills'] . "\t" . $r['combo'] . "\n";
        }
        if (!headers_sent()) {
            http_response_code(200);
            header('Content-Type: text/plain; charset=utf-8');
            header('Cache-Control: no-store');
        }
        echo $out;
        exit;
    }
    xsj_out(['ok' => true, 'level' => $level, 'rows' => $rows]);
}

// ---------------------------------------------------------------- 提交
if ($method !== 'POST') {
    xsj_err('BAD_METHOD');
}

xsj_rate('board');

$body = file_get_contents('php://input');
if (!is_string($body) || strlen($body) > 4096) {
    xsj_err('BAD_BODY');
}
$in = json_decode($body, true);
if (!is_array($in)) {
    xsj_err('BAD_JSON');
}

$level = (int)($in['level'] ?? 0);
$stars = (int)($in['stars'] ?? 0);
$run_t = (float)($in['run_t'] ?? 0.0);
$kills = (int)($in['kills'] ?? 0);
$combo = (int)($in['combo'] ?? 0);

// 字段校验：**范围都按游戏真值卡**，任何一项离谱就整条拒（不做"修正后再存"）
if ($level < 1 || $level > 8) {
    xsj_err('BAD_LEVEL');
}
if ($stars < 1 || $stars > 3) {           // 0 星 = 没通关，不该上榜
    xsj_err('BAD_STARS');
}
if (!is_finite($run_t) || $run_t <= 5.0 || $run_t > 3600.0) {
    xsj_err('BAD_TIME');
}
if ($kills < 1 || $kills > 100000) {
    xsj_err('BAD_KILLS');
}
if ($combo < 0 || $combo > 100000) {
    xsj_err('BAD_COMBO');
}

[$key, $name] = xsj_board_who($db, xsj_board_token());
if (isset($in['name']) && is_string($in['name'])) {
    $name = xsj_board_clean_name($in['name']);
}

// 同一人同一关：只有"更好"才覆盖（星级高 / 同星用时短 / 都同时击杀多）
$st = $db->prepare('SELECT stars, run_t, kills FROM board WHERE account_key = ? AND level = ?');
$st->execute([$key, $level]);
$old = $st->fetch(PDO::FETCH_ASSOC);
$better = true;
if ($old) {
    $o_s = (int)$old['stars'];
    $o_t = (float)$old['run_t'];
    $o_k = (int)$old['kills'];
    $better = ($stars > $o_s) || ($stars === $o_s && $run_t < $o_t) || ($stars === $o_s && $run_t === $o_t && $kills > $o_k);
}
if ($better) {
    $db->prepare(
        'INSERT INTO board (account_key, name, level, stars, run_t, kills, combo, at, ip)
         VALUES (?,?,?,?,?,?,?,?,?)
         ON CONFLICT(account_key, level) DO UPDATE SET
            name=excluded.name, stars=excluded.stars, run_t=excluded.run_t,
            kills=excluded.kills, combo=excluded.combo, at=excluded.at, ip=excluded.ip'
    )->execute([$key, $name, $level, $stars, $run_t, $kills, $combo, time(), xsj_client_ip()]);
}

// 回"你这条排第几"，前端可以直接显示
$st = $db->prepare(
    'SELECT COUNT(*) FROM board WHERE level = ? AND (
        stars > ? OR (stars = ? AND run_t < ?) OR (stars = ? AND run_t = ? AND kills > ?) OR (stars = ? AND run_t = ? AND kills = ? AND combo > ?)
    )'
);
$st->execute([$level, $stars, $stars, $run_t, $stars, $run_t, $kills, $stars, $run_t, $kills, $combo]);
$rank = (int)$st->fetchColumn() + 1;

xsj_out(['ok' => true, 'saved' => $better, 'rank' => $rank, 'name' => $name]);
