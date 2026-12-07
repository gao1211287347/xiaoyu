#!/usr/bin/env node
// 幂等修补 macroquad 官方 mq_js_bundle.js：
// 该 bundle 顶层是 "use strict"，而 quad_net 段里有未声明的 `register_plugin = ...` 赋值，
// 会在运行时抛 Uncaught ReferenceError（虽不致命，但会被页面错误处理当成致命错误而挡住整个游戏）。
// 补一行 var 声明即可彻底消除。这个文件会在每次部署前自动执行。
import { readFileSync, writeFileSync } from 'node:fs';

const p = 'web/mq_js_bundle.js';
let s = readFileSync(p, 'utf8');
if (s.startsWith('var register_plugin;')) {
  console.log('[patch-bundle] already patched');
} else {
  writeFileSync(p, 'var register_plugin;\n' + s);
  console.log('[patch-bundle] patched: declared register_plugin');
}
