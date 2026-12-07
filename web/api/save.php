<?php
// POST /sj/api/save.php  {token, slot, data:{...}}  -> {ok:true, updated_at}
require __DIR__ . '/_lib.php';

$body = xsj_body();
$id   = xsj_auth($body);
$slot = xsj_slot($body);

if (!array_key_exists('data', $body)) {
    xsj_err('BAD_DATA');
}
$data = $body['data'];
if (!is_array($data)) {
    xsj_err('BAD_DATA');
}
$blob = json_encode($data, JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES);
if ($blob === false) {
    xsj_err('BAD_DATA');
}
if (strlen($blob) > XSJ_DATA_MAX) {
    xsj_err('TOO_BIG');
}

$now = time();
$db  = xsj_db();
$db->prepare('INSERT INTO saves (account_id, slot, data, updated_at) VALUES (?,?,?,?)
              ON CONFLICT(account_id, slot) DO UPDATE SET data = excluded.data, updated_at = excluded.updated_at')
   ->execute([$id, $slot, $blob, $now]);

// 该槽还没有角色概要时，若能**从存档里解出真实角色名**就补一条概要，
// 避免"有存档但没角色"的错位状态。解不出名字就什么都不写
// （宁可让选角界面显示空，也不要写一条 勇者/warrior/Lv1 的假角色骗用户）。
$has = $db->prepare('SELECT 1 FROM chars WHERE account_id = ? AND slot = ? LIMIT 1');
$has->execute([$id, $slot]);
if (!$has->fetchColumn()) {
    $p = (isset($data['player']) && is_array($data['player'])) ? $data['player'] : [];
    $name = (isset($p['name']) && is_string($p['name'])) ? trim($p['name']) : '';
    $cls  = (isset($p['cls'])  && is_string($p['cls']))  ? trim($p['cls'])  : '';
    $lv   = (isset($p['level']) && is_numeric($p['level'])) ? (int)$p['level'] : 0;
    if ($lv < 1)  { $lv = 1; }
    if ($lv > 9999) { $lv = 9999; }
    if (function_exists('mb_substr')) {
        $name = mb_substr($name, 0, 16, 'UTF-8');
        $cls  = mb_substr($cls, 0, 8, 'UTF-8');
    }
    if ($name !== '') {   // 名字是唯一硬条件；cls/level 允许空缺，不编造
        $db->prepare('INSERT OR IGNORE INTO chars (account_id, slot, name, cls, level) VALUES (?,?,?,?,?)')
           ->execute([$id, $slot, $name, $cls, $lv]);
    }
}

xsj_out(['ok' => true, 'updated_at' => $now, 'bytes' => strlen($blob)]);
