<?php
// POST /sj/api/login.php  {user, pass}  -> {ok:true, token, chars:[...]}
// 安全约定（故意如此，不要"优化"掉）：
//  1) 用户不存在与密码错误**都返回 BAD_PASS** —— 不让攻击者用错误码枚举用户名。
//  2) 用户不存在时也要跑一次 password_verify(XSJ_DUMMY_HASH) —— 等时处理，
//     否则"响应快慢"仍能把"存在/不存在"区分出来。
//  3) 账号维度限速：同一用户名每分钟失败 ≤ XSJ_RATE_ACCOUNT_FAIL(8) 次，超出 RATE。
require __DIR__ . '/_lib.php';

$body = xsj_body();
xsj_rate('login');           // IP 维度：每 IP 每分钟 ≤10

$user = $body['user'] ?? null;
$pass = $body['pass'] ?? null;
if (!is_string($user) || !is_string($pass) || $user === '' || $pass === '') {
    xsj_err('BAD_PASS');
}

xsj_rate_user_check($user);  // 账号维度：已达失败上限直接拒（只读，不增计数）

$db = xsj_db();
$st = $db->prepare('SELECT id, pass_hash FROM accounts WHERE user = ? LIMIT 1');
$st->execute([$user]);
$row = $st->fetch();

if (!$row) {
    // 等时：拿固定假 hash 走一遍同样成本的校验，再返回与"密码错"完全相同的错误。
    password_verify($pass, XSJ_DUMMY_HASH);
    xsj_rate_user_fail($user);
    xsj_err('BAD_PASS');
}

// 恒定成本比较，避免用时间差枚举账号
if (!password_verify($pass, (string)$row['pass_hash'])) {
    xsj_rate_user_fail($user);
    xsj_err('BAD_PASS');
}

$id = (int)$row['id'];
xsj_rate_user_reset($user);   // 登录成功即清零本账号失败计数（窗口仍是 1 分钟，见 _lib.php 注释）
$db->prepare('UPDATE accounts SET last_login = ? WHERE id = ?')->execute([time(), $id]);
$token = xsj_new_token($id);
xsj_out(['ok' => true, 'token' => $token, 'chars' => xsj_chars($id)]);
