<?php
// 小雨世界 · 账号系统共用库 (account-api)
// 只依赖 pdo_sqlite。所有错误输出统一 {ok:false,err:"CODE"}，绝不回显 SQL/堆栈/路径。
declare(strict_types=1);

const XSJ_DB_DIR    = '/www/wwwroot/xsj_private';
const XSJ_DB_PATH   = XSJ_DB_DIR . '/xsj.db';
const XSJ_RATE_DIR  = XSJ_DB_DIR . '/rate';
const XSJ_TOKEN_TTL = 2592000;      // 30 天
const XSJ_BODY_MAX  = 65536;        // 请求体 64KB 上限
const XSJ_DATA_MAX  = 49152;        // 存档 data 48KB 上限
const XSJ_RATE_MAX  = ['reg' => 3, 'login' => 10];   // 每 IP 每分钟
const XSJ_RATE_ACCOUNT_FAIL = 8;                     // 同一账号每分钟登录失败上限
// 用户不存在时也要跑一次 password_verify，用这个固定假 hash 保持耗时一致（防时序枚举）。
// 它对应一个**不存在**的密码，任何输入都验不过；只用于等时，不涉及任何真实账号。
const XSJ_DUMMY_HASH = '$2y$10$sLqevZTSCBwZ2rWFMTZ6Zuv8KoiZto/.Kdllka9Fyu9meyOjAoO2y';

ini_set('display_errors', '0');
ini_set('html_errors', '0');
ini_set('log_errors', '1');
error_reporting(E_ALL);

/** 统一 JSON 输出并终止 */
function xsj_out(array $payload, int $code = 200): void
{
    if (!headers_sent()) {
        http_response_code($code);
        header('Content-Type: application/json; charset=utf-8');
        header('Cache-Control: no-store');
        header('X-Content-Type-Options: nosniff');
    }
    echo json_encode($payload, JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES);
    exit;
}

/** 业务错误：一律 HTTP 200 + ok:false（前端只看 json.ok） */
function xsj_err(string $code): void
{
    xsj_out(['ok' => false, 'err' => $code], 200);
}

// 兜底：任何未捕获异常都只吐 SERVER，不带任何内部信息
set_exception_handler(static function ($e): void {
    xsj_out(['ok' => false, 'err' => 'SERVER'], 500);
});
set_error_handler(static function (): bool {
    return true; // 吞掉 warning/notice，避免污染 JSON
});

function xsj_client_ip(): string
{
    $ip = $_SERVER['REMOTE_ADDR'] ?? '';
    return (is_string($ip) && $ip !== '') ? $ip : '0.0.0.0';
}

/**
 * 自愈（**兜底，不是主路径**）：宝塔站点根的 .user.ini 把 open_basedir 锁在
 * /www/wwwroot/ascv.cn/:/tmp/，PHP 写不到 /www/wwwroot/xsj_private（SQLite 直接打不开）。
 * 本目录的 .user.ini 比站点根更近、优先级更高，追加第三路径即可。
 *
 * 正常路径是 deploy.sh 显式把 web/api/.user.ini 打进部署包（并 tar tzf 自检）。
 * 这里之所以还要重建，是因为 `for f in "$WEB"/*` 这种 glob 天然跳过点开头文件，
 * 历史上该文件曾因此漏包 —— 留着当第二道保险，别误以为设计上就该由 PHP 生成。
 * 写入后需等 user_ini.cache_ttl(300s) 才生效，冷启动首个请求仍会报 DB_DIR。
 */
function xsj_ensure_userini(): void
{
    static $done = false;
    if ($done) {
        return;
    }
    $done = true;
    // 注意：不能拿 ini_get('open_basedir') 判断是否已生效 —— user_ini 有 300s 缓存，
    // 文件被删后缓存仍会返回旧（正确的）值；若据此跳过重建，缓存过期后就会真的失效。
    // 所以只认磁盘上的文件内容，缺失或不一致就重建。
    $f    = __DIR__ . '/.user.ini';
    $want = 'open_basedir=/www/wwwroot/ascv.cn/:/tmp/:' . XSJ_DB_DIR . "/\n";
    $cur  = is_file($f) ? (string)@file_get_contents($f) : '';
    if ($cur === $want) {
        return;
    }
    if (@file_put_contents($f, $want) !== false) {
        @chmod($f, 0644);
    }
}

xsj_ensure_userini();

/** 首次调用自动建目录（幂等，权限 0700） */
function xsj_ensure_dirs(): void
{
    foreach ([XSJ_DB_DIR, XSJ_RATE_DIR] as $d) {
        if (!is_dir($d)) {
            @mkdir($d, 0700, true);
            @chmod($d, 0700);
        }
    }
}

/**
 * 强校验：只接受 POST + application/json，返回已解码的关联数组。
 * 非 POST → 405 / 非 JSON → 415 / 超 64KB → 413，均不进入业务逻辑。
 */
function xsj_body(): array
{
    $method = $_SERVER['REQUEST_METHOD'] ?? '';
    if ($method !== 'POST') {
        xsj_out(['ok' => false, 'err' => 'METHOD_NOT_ALLOWED'], 405);
    }
    $ct = (string)($_SERVER['CONTENT_TYPE'] ?? '');
    if (stripos($ct, 'application/json') !== 0) {
        xsj_out(['ok' => false, 'err' => 'BAD_CONTENT_TYPE'], 415);
    }
    $len = (int)($_SERVER['CONTENT_LENGTH'] ?? 0);
    if ($len > XSJ_BODY_MAX) {
        xsj_out(['ok' => false, 'err' => 'TOO_BIG'], 413);
    }
    $raw = '';
    $fh = @fopen('php://input', 'rb');
    if ($fh !== false) {
        $raw = (string)stream_get_contents($fh, XSJ_BODY_MAX + 1);
        fclose($fh);
    }
    if (strlen($raw) > XSJ_BODY_MAX) {
        xsj_out(['ok' => false, 'err' => 'TOO_BIG'], 413);
    }
    $j = json_decode($raw, true);
    if (!is_array($j)) {
        xsj_err('BAD_JSON');
    }
    return $j;
}

/** SQLite 连接（进程内复用）+ 自动建表 */
function xsj_db(): PDO
{
    static $pdo = null;
    if ($pdo instanceof PDO) {
        return $pdo;
    }
    xsj_ensure_dirs();
    $pdo = new PDO('sqlite:' . XSJ_DB_PATH, null, null, [
        PDO::ATTR_ERRMODE            => PDO::ERRMODE_EXCEPTION,
        PDO::ATTR_DEFAULT_FETCH_MODE => PDO::FETCH_ASSOC,
        PDO::ATTR_TIMEOUT            => 5,
    ]);
    $pdo->exec('PRAGMA busy_timeout = 5000');
    // 只在当前不是 WAL 时才切：`PRAGMA journal_mode = WAL` 会改写 DB 头（=一次写事务），
    // 已经开着的库上重复执行是白写，health.php 这种无鉴权探活不该每次触发落盘。
    $jm = strtolower((string)$pdo->query('PRAGMA journal_mode')->fetchColumn());
    if ($jm !== 'wal') {
        $pdo->exec('PRAGMA journal_mode = WAL');
    }
    $pdo->exec('CREATE TABLE IF NOT EXISTS accounts (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        user TEXT UNIQUE NOT NULL,
        pass_hash TEXT NOT NULL,
        created_at INTEGER,
        last_login INTEGER
    )');
    $pdo->exec('CREATE TABLE IF NOT EXISTS tokens (
        token TEXT PRIMARY KEY,
        account_id INTEGER,
        created_at INTEGER,
        expires_at INTEGER,
        ip TEXT
    )');
    $pdo->exec('CREATE TABLE IF NOT EXISTS saves (
        account_id INTEGER,
        slot INTEGER,
        data TEXT,
        updated_at INTEGER,
        PRIMARY KEY (account_id, slot)
    )');
    // chars：角色概要（选角界面用），chars.php 写入、reg/login 读出
    $pdo->exec('CREATE TABLE IF NOT EXISTS chars (
        account_id INTEGER,
        slot INTEGER,
        name TEXT,
        cls TEXT,
        level INTEGER,
        PRIMARY KEY (account_id, slot)
    )');
    $pdo->exec('CREATE INDEX IF NOT EXISTS idx_tokens_account ON tokens(account_id)');
    $pdo->exec('CREATE INDEX IF NOT EXISTS idx_tokens_exp ON tokens(expires_at)');
    return $pdo;
}

function xsj_user_ok(string $u): bool
{
    if (!preg_match('/^[A-Za-z0-9_\x{4e00}-\x{9fa5}]{2,16}$/u', $u)) {
        return false;
    }
    $n = function_exists('mb_strlen') ? mb_strlen($u, 'UTF-8') : strlen($u);
    return $n >= 2 && $n <= 16;
}

function xsj_pass_ok(string $p): bool
{
    $n = function_exists('mb_strlen') ? mb_strlen($p, 'UTF-8') : strlen($p);
    return $n >= 6 && $n <= 64;
}

/**
 * 概率性 GC：限速文件按"分钟"计数，超过 10 分钟的一律无用。
 * 没有这条的话，攻击者用随机用户名喷洒会让 rate/ 每个名字留一个文件、无限膨胀
 * （最终 inode 耗尽）。1/200 概率触发，均摊成本可忽略。
 */
function xsj_rate_gc(): void
{
    if (mt_rand(1, 200) !== 1) {
        return;
    }
    $now = time();
    foreach ((array)@glob(XSJ_RATE_DIR . '/*') as $f) {
        if (is_file($f) && ($now - (int)@filemtime($f)) > 600) {
            @unlink($f);
        }
    }
}

/**
 * 通用固定窗口计数器（rate/ 下一个文件、JSON 里按 kind 分桶、按分钟自动归零）。
 * $fileKey 一律传 md5(...)，**文件名里不出现任何明文用户名/IP**。
 * $bump=false 时只读不改（用于"进门前查一下"，不会因为被拒也把计数顶高）。
 * 返回该桶当前次数（设施不可用时返回 0，即不阻断业务）。
 */
function xsj_counter(string $fileKey, string $kind, bool $bump = true): int
{
    xsj_ensure_dirs();
    xsj_rate_gc();
    $minute = intdiv(time(), 60);
    $path = XSJ_RATE_DIR . '/' . $fileKey;
    $fh = @fopen($path, 'c+');
    if ($fh === false) {
        return 0;
    }
    if (!flock($fh, LOCK_EX)) {
        fclose($fh);
        return 0;
    }
    $raw = (string)stream_get_contents($fh);
    $st = json_decode($raw, true);
    if (!is_array($st) || (int)($st['m'] ?? 0) !== $minute) {
        $st = ['m' => $minute];
    }
    $n = (int)($st[$kind] ?? 0);
    if ($bump) {
        $n++;
        $st[$kind] = $n;
        rewind($fh);
        ftruncate($fh, 0);
        fwrite($fh, (string)json_encode($st));
        fflush($fh);
    }
    flock($fh, LOCK_UN);
    fclose($fh);
    return $n;
}

/** IP 维度限速：每 IP 每分钟 reg≤3 / login≤10（先计数后比较，口径与历史一致） */
function xsj_rate(string $kind): void
{
    $limit = XSJ_RATE_MAX[$kind] ?? 10;
    $n = xsj_counter(md5(xsj_client_ip()), $kind, true);
    if ($n > $limit) {
        xsj_err('RATE');
    }
}

/** 账号维度限速（进门查）：同一用户名本分钟失败已达上限就拒，只读不增 */
function xsj_rate_user_check(string $user): void
{
    $u = function_exists('mb_strtolower') ? mb_strtolower($user, 'UTF-8') : strtolower($user);
    // md5('u:' . lower(user))：同一账号大小写变体共用一个桶，文件里也拿不到明文用户名
    $n = xsj_counter(md5('u:' . $u), 'ufail', false);
    if ($n >= XSJ_RATE_ACCOUNT_FAIL) {
        xsj_err('RATE');
    }
}

/** 记一次登录失败（只有真失败才 +1，成功与格式错误都不算） */
function xsj_rate_user_fail(string $user): void
{
    $u = function_exists('mb_strtolower') ? mb_strtolower($user, 'UTF-8') : strtolower($user);
    xsj_counter(md5('u:' . $u), 'ufail', true);
}

/**
 * 登录成功 → 立刻清掉该账号的失败计数。
 * 不削弱防护：攻击者拿不到正确密码，永远进不到这个分支。
 * 只为不把"记错几次又想起来"的正常用户按在 1 分钟锁定里白等。
 * 只清账号桶，**不动 IP 桶** —— IP 桶记的是来源的滥用行为，不该被某次成功登录洗白。
 */
function xsj_rate_user_reset(string $user): void
{
    $u = function_exists('mb_strtolower') ? mb_strtolower($user, 'UTF-8') : strtolower($user);
    $path = XSJ_RATE_DIR . '/' . md5('u:' . $u);
    if (is_file($path)) {
        @unlink($path);
    }
}

/** 校验 token，返回 account_id；失败直接 BAD_TOKEN */
function xsj_auth(array $body): int
{
    $tk = $body['token'] ?? null;
    if (!is_string($tk) || !preg_match('/^[0-9a-f]{32}$/', $tk)) {
        xsj_err('BAD_TOKEN');
    }
    $st = xsj_db()->prepare('SELECT account_id, expires_at FROM tokens WHERE token = ? LIMIT 1');
    $st->execute([$tk]);
    $row = $st->fetch();
    if (!$row) {
        xsj_err('BAD_TOKEN');
    }
    if ((int)$row['expires_at'] <= time()) {
        xsj_err('BAD_TOKEN');
    }
    return (int)$row['account_id'];
}

/**
 * 发新 token（30 天）。
 * 说明：token 以明文存库 —— 当前单实例、DB 在 docroot 外且 0600，可接受；
 * 若将来做多实例/只读副本/异地备份，token 必须改成存哈希（如 sha256(token)），
 * 否则任何一份库副本都等于可直接接管全部在线会话。
 */
function xsj_new_token(int $accountId): string
{
    $tk = bin2hex(random_bytes(16));
    $now = time();
    $db = xsj_db();
    // 顺手清理过期 token（不删旧的仍有效的，多端并存）
    $db->prepare('DELETE FROM tokens WHERE expires_at <= ?')->execute([$now]);
    $db->prepare('INSERT INTO tokens (token, account_id, created_at, expires_at, ip) VALUES (?,?,?,?,?)')
       ->execute([$tk, $accountId, $now, $now + XSJ_TOKEN_TTL, xsj_client_ip()]);
    return $tk;
}

/** 角色概要列表 */
function xsj_chars(int $accountId): array
{
    $st = xsj_db()->prepare('SELECT slot, name, cls, level FROM chars WHERE account_id = ? ORDER BY slot');
    $st->execute([$accountId]);
    $out = [];
    foreach ($st->fetchAll() as $r) {
        $out[] = [
            'slot'  => (int)$r['slot'],
            'name'  => (string)$r['name'],
            'cls'   => (string)$r['cls'],
            'level' => (int)$r['level'],
        ];
    }
    return $out;
}

function xsj_slot(array $body): int
{
    $s = $body['slot'] ?? null;
    if (is_string($s) && preg_match('/^\d$/', $s)) {
        $s = (int)$s;
    }
    if (!is_int($s) || $s < 0 || $s > 2) {
        xsj_err('BAD_SLOT');
    }
    return $s;
}
