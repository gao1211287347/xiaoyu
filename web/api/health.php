<?php
// GET /sj/api/health.php
//   正常 -> {ok:true, db:"ok", sqlite:"yes", dbpath:"ok", ob_private:true, ttl:"300",
//            journal:"wal", wal:"ok"}
//   异常 -> {ok:false, err:"DB_EXT|DB_DIR|DB_OPEN", ...诊断字段}
// 运维探活用。唯一不走 POST + JSON 的接口：**只读**，不写业务数据、不落盘、不回显版本号。
// wal 字段：热备份与并发读写都依赖 -wal，wal:"err" 时备份脚本必须停手。
require __DIR__ . '/_lib.php';

$sqlite = extension_loaded('pdo_sqlite') ? 'yes' : 'no';
$ob     = (string)ini_get('open_basedir');
$ttl    = (string)ini_get('user_ini.cache_ttl');
$obPrivate = ($ob === '') ? true : (strpos($ob, XSJ_DB_DIR) !== false);

if ($sqlite !== 'yes') {
    xsj_out(['ok' => false, 'err' => 'DB_EXT', 'db' => 'fail',
             'sqlite' => 'no', 'dbpath' => 'unknown', 'ob_private' => $obPrivate, 'ttl' => $ttl]);
}

$writable = false;
try {
    xsj_ensure_dirs();
    $writable = is_dir(XSJ_DB_DIR) && is_writable(XSJ_DB_DIR);
} catch (Throwable $e) {
    $writable = false;
}
if (!$writable) {
    // 典型原因：api/.user.ini 未生效（open_basedir 未含 XSJ_DB_DIR）或目录权限不对
    xsj_out(['ok' => false, 'err' => 'DB_DIR', 'db' => 'fail',
             'sqlite' => $sqlite, 'dbpath' => 'unwritable',
             'ob_private' => $obPrivate, 'open_basedir' => $ob, 'ttl' => $ttl]);
}

$journal = '?';
$wal     = 'err';
try {
    $pdo = xsj_db();
    $pdo->query('SELECT count(*) FROM accounts')->fetchColumn();
} catch (Throwable $e) {
    xsj_out(['ok' => false, 'err' => 'DB_OPEN', 'db' => 'fail',
             'sqlite' => $sqlite, 'dbpath' => 'ok',
             'ob_private' => $obPrivate, 'open_basedir' => $ob, 'ttl' => $ttl]);
}

// WAL 探测全程只读：查一下 journal_mode，再看 -wal 是否可写。
// 这里**故意不制造写事务**（原先用 PRAGMA user_version 回写来逼出 -wal 文件，那是一次落盘）。
// 代价：没有并发连接时 -wal 文件本来就不存在，此时退化为"目录可写即可写"的判断。
try {
    $journal = strtolower((string)$pdo->query('PRAGMA journal_mode')->fetchColumn());
    if ($journal === 'wal') {
        $wf = XSJ_DB_PATH . '-wal';
        if (is_file($wf) ? is_writable($wf) : is_writable(XSJ_DB_DIR)) {
            $wal = 'ok';
        }
    }
} catch (Throwable $e) {
    $wal = 'err';
}

xsj_out(['ok' => true, 'db' => 'ok', 'sqlite' => $sqlite,
         'dbpath' => 'ok', 'ob_private' => $obPrivate, 'ttl' => $ttl,
         'journal' => $journal, 'wal' => $wal]);
