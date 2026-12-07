<?php
// POST /sj/api/reg.php  {user, pass}  -> {ok:true, token, chars:[]}
require __DIR__ . '/_lib.php';

$body = xsj_body();
xsj_rate('reg');

$user = $body['user'] ?? null;
$pass = $body['pass'] ?? null;
if (!is_string($user) || !xsj_user_ok($user)) {
    xsj_err('BAD_USER');
}
if (!is_string($pass) || !xsj_pass_ok($pass)) {
    xsj_err('BAD_PASS');
}

$db  = xsj_db();
$now = time();
$hash = password_hash($pass, PASSWORD_BCRYPT);

try {
    $db->prepare('INSERT INTO accounts (user, pass_hash, created_at, last_login) VALUES (?,?,?,?)')
       ->execute([$user, $hash, $now, $now]);
} catch (PDOException $e) {
    // UNIQUE 冲突 -> USER_EXISTS；其它一律 SERVER（不泄漏 SQL 信息）
    if (stripos($e->getMessage(), 'UNIQUE') !== false || strpos($e->getMessage(), 'constraint') !== false) {
        xsj_err('USER_EXISTS');
    }
    xsj_err('SERVER');
}

$id = (int)$db->lastInsertId();
if ($id <= 0) {
    xsj_err('SERVER');
}
$token = xsj_new_token($id);
xsj_out(['ok' => true, 'token' => $token, 'chars' => xsj_chars($id)]);
