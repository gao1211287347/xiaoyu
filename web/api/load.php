<?php
// POST /sj/api/load.php  {token, slot}  -> {ok:true, data:{...}|null}
require __DIR__ . '/_lib.php';

$body = xsj_body();
$id   = xsj_auth($body);
$slot = xsj_slot($body);

$st = xsj_db()->prepare('SELECT data, updated_at FROM saves WHERE account_id = ? AND slot = ? LIMIT 1');
$st->execute([$id, $slot]);
$row = $st->fetch();

if (!$row) {
    xsj_out(['ok' => true, 'data' => null, 'updated_at' => null]);
}
$decoded = json_decode((string)$row['data'], true);
if (!is_array($decoded)) {
    // 库里内容坏了：当作没有存档，不让前端拿到半截数据
    xsj_out(['ok' => true, 'data' => null, 'updated_at' => null]);
}
xsj_out(['ok' => true, 'data' => $decoded, 'updated_at' => (int)$row['updated_at']]);
