<?php
// POST /sj/api/chars.php
//   {token}               -> {ok:true, chars:[{slot,name,cls,level},...]}  只读：拉角色列表
//   {token, chars:[...]}  -> {ok:true, chars:[...]}                        写入：全量替换
// chars 是角色概要（选角界面用），完整存档在 saves.data 里。
require __DIR__ . '/_lib.php';

$body = xsj_body();
$id   = xsj_auth($body);

// 只读分支：请求里没带 chars 字段就只查询。换设备/清缓存后靠它拉回角色列表，
// 避免前端拿到空列表后诱导用户新建角色、覆盖云端已有角色。
// 没有角色时返回空数组（不是 null、不是错误码）。
if (!array_key_exists('chars', $body)) {
    xsj_out(['ok' => true, 'chars' => xsj_chars($id)]);
}

$list = $body['chars'];
if (!is_array($list)) {
    xsj_err('BAD_CHARS');
}

$rows = [];
foreach ($list as $c) {
    if (!is_array($c)) {
        xsj_err('BAD_CHARS');
    }
    $slot = $c['slot'] ?? null;
    if (!is_int($slot) || $slot < 0 || $slot > 2) {
        xsj_err('BAD_SLOT');
    }
    $name = $c['name'] ?? '';
    $cls  = $c['cls'] ?? '';
    $lv   = $c['level'] ?? 1;
    if (!is_string($name) || !is_string($cls) || !is_int($lv) && !is_numeric($lv)) {
        xsj_err('BAD_CHARS');
    }
    $name = trim($name);
    $cls  = trim($cls);
    if (function_exists('mb_substr')) {
        $name = mb_substr($name, 0, 16, 'UTF-8');
        $cls  = mb_substr($cls, 0, 8, 'UTF-8');
    }
    if ($name === '' || $cls === '') {
        xsj_err('BAD_CHARS');
    }
    $lv = (int)$lv;
    if ($lv < 0) {
        $lv = 0;
    }
    if ($lv > 9999) {
        $lv = 9999;
    }
    $rows[] = [$id, $slot, $name, trim($cls), $lv];
}

$db = xsj_db();
$db->beginTransaction();
try {
    $db->prepare('DELETE FROM chars WHERE account_id = ?')->execute([$id]);
    $ins = $db->prepare('INSERT INTO chars (account_id, slot, name, cls, level) VALUES (?,?,?,?,?)');
    foreach ($rows as $r) {
        $ins->execute($r);
    }
    $db->commit();
} catch (Throwable $e) {
    $db->rollBack();
    xsj_err('SERVER');
}

xsj_out(['ok' => true, 'chars' => xsj_chars($id)]);
