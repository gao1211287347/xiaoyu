# mq_js_bundle.js 本地补丁（owner: ops-deploy）

来源：`macroquad 0.4.16` crate 内置 `js/mq_js_bundle.js`（与 miniquad 0.4.11 的 `crate_version()==2` 匹配，
与 GitHub master 上的版本字节完全一致，md5 `cc216984279ca05e9ba330e3343d5293`）。

## 补丁内容（唯一一处，+4 字节：37407 → 37411）

quad_net 插件那一段 IIFE 里用了**隐式全局赋值**：

```js
(function(){function i(){} register_plugin=function(e){...}, miniquad_add_plugin({register_plugin,...}) })()
```

而整个 bundle 首行是 `"use strict";`，所以这行在严格模式下抛
`Uncaught ReferenceError: register_plugin is not defined`，并中断该脚本后续顶层语句
（同时导致 quad_net 的 `http_make_request`/`ws_*` 未注册）。

改法：加 `var`

```js
(function(){function i(){} var register_plugin=function(e){...}, miniquad_add_plugin({register_plugin,...}) })()
```

复现补丁：

```bash
sed -i 's/register_plugin=function(e){e.env.ws_connect=r/var register_plugin=function(e){e.env.ws_connect=r/' web/mq_js_bundle.js
```

回滚：重新从 `~/.cargo/registry/src/*/macroquad-0.4.16/js/mq_js_bundle.js` 复制即可。
