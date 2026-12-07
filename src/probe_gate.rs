//! 探针开关门禁（**只有测试，不改任何运行时行为**）。
//!
//! 背景：`XSJ_*` 是本项目的调试/验收开关（env 变量）。它们**只该存在 native**——
//! 线上 wasm 一个都不该读：既有「无用代码进 wasm」的体积/热路径问题，更严重的是
//! 「native-only 字段被 wasm 分支引用」直接编译失败（曾发生过：删掉 `hz_pending`
//! 字段但 wasm 分支还在读它 → wasm 编译 4 个 error；以及探针开关漏进 wasm 分支）。
//!
//! 线上探针旋钮走的是 wasm 桥，不是 env：
//!   `?diag= ?gpu= ?scale=` → `main::diag_flags()` → `xsj_diag_flags`
//!   `?phys= ?comp= ?fx= ?lvl=` → `main::url_num()` → `xsj_url_num`
//! 所以「白名单」现在是空的：没有任何 `XSJ_*` 开关是**故意**要在 wasm 读 `env::var` 的。
//!
//! 判据（简化但真的能抓漏点）：扫 `src/**.rs` 源码文本，对每个
//! `env::var("XSJ_X")` / `env::var_os("XSJ_X")` 调用点，看它是否落在
//!   * 语句自带的 `#[cfg(...)]` 下，或
//!   * 某个**外层块**（fn / if / {} 块）的 `#[cfg(...)]` 下，或
//!   * `#[cfg(test)]` 块里（测试代码本来就不进 wasm），或
//!   * 整文件是 `#[cfg(not(wasm32))] mod x;` 声明的 native-only 模块
//! 的保护范围内。不满足且不在白名单/已知漏点台账里 → 失败并打印 `文件:行 + 开关名`。
#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};

/// 故意要**在线（wasm）也生效**的开关名白名单。
///
/// 现在为空，见文件头：线上旋钮全部走 `xsj_diag_flags` / `xsj_url_num` 桥，不经 env。
/// 真需要线上开关，请加桥，**不要**往这里塞名字。
const WHITELIST: &[&str] = &[];

/// 已知漏点台账（技术债）：`(src 相对路径, 开关名)`。
///
/// 这些 `env::var` 在 wasm 侧也会被编译进去。但在 wasm32 上 `std::env::var` 恒返回
/// `Err(NotPresent)`，所以行为上等于「恒关」，只是死代码，**不是**线上功能差异。
/// 台账作用：不许再涨（新增漏点 → 测试红）；修一条就删一条（台账过期 → 测试红）。
const KNOWN_LEAKS: &[(&str, &str)] = &[
    ("src/gfx/mod.rs", "XSJ_PHYS"),
    ("src/gfx/mod.rs", "XSJ_DPR_CAP"),
    ("src/gfx/mod.rs", "XSJ_DPR"),
    ("src/gfx/mod.rs", "XSJ_COMP_SCALE"),
    ("src/gfx/mod.rs", "XSJ_RT_BUDGET"),
    ("src/gfx/mod.rs", "XSJ_RT_LVL"),
    ("src/gfx/mod.rs", "XSJ_PROBE"),
    ("src/gfx/mod.rs", "XSJ_FX_LEVEL"),
    ("src/gfx/mod.rs", "XSJ_DYN"),
    ("src/gfx/mod.rs", "XSJ_RT_POOL"),
    ("src/gfx/mod.rs", "XSJ_NO_COMPOSITE"),
    ("src/gfx/mod.rs", "XSJ_NO_LIGHT"),
    ("src/gfx/mod.rs", "XSJ_COMPOSITE_BLIT"),
    ("src/gfx/mod.rs", "XSJ_SCENE_SCALE"),
    ("src/gfx/mod.rs", "XSJ_NO_DYN"),
    ("src/gfx/mod.rs", "XSJ_COMP_LOD"),
    ("src/gfx/mod.rs", "XSJ_WEATHER_FORCE"),
    ("src/main.rs", "XSJ_ASSET_TIMING"),
    ("src/main.rs", "XSJ_NO_HD"),
    ("src/main.rs", "XSJ_GPU_PROBE"),
    ("src/main.rs", "XSJ_NO_HITSTOP"),
    ("src/main.rs", "XSJ_WEATHER"),
    ("src/main.rs", "XSJ_FAKE_HZ"),
    ("src/main.rs", "XSJ_FAKE_FPS"),
    ("src/main.rs", "XSJ_HITSTOP_TEST"),
    ("src/main.rs", "XSJ_CAM_OFF"),
    ("src/render2d.rs", "XSJ_MESH_BUDGET"),
    ("src/render2d.rs", "XSJ_CAM_PIN"),
    ("src/ui/mod.rs", "XSJ_UI_BATCH"),
    ("src/world/gen.rs", "XSJ_NO_RIVER"),
    ("src/world/gen.rs", "XSJ_RIVER"),
];

/// 一个调用点
#[derive(Debug, Clone)]
struct Hit {
    file: String, // 相对 CARGO_MANIFEST_DIR，形如 src/gfx/mod.rs
    line: usize,  // 1 起
    name: String, // XSJ_XXX
}

fn rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut ents: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
    ents.sort();
    for p in ents {
        if p.is_dir() {
            rs_files(&p, out);
        } else if p.extension().map(|e| e == "rs").unwrap_or(false) {
            out.push(p);
        }
    }
}

/// 去掉行内字符串与 `//` 注释，只留结构（花括号计数用）
fn strip(line: &str) -> String {
    let mut out = String::new();
    let mut it = line.chars().peekable();
    let mut in_str = false;
    while let Some(c) = it.next() {
        if in_str {
            match c {
                '\\' => {
                    it.next();
                }
                '"' => in_str = false,
                _ => {}
            }
            out.push(' ');
        } else if c == '"' {
            in_str = true;
            out.push(' ');
        } else if c == '/' && it.peek() == Some(&'/') {
            break;
        } else {
            out.push(c);
        }
    }
    out
}

fn norm(attr: &str) -> String {
    attr.chars().filter(|c| !c.is_whitespace()).collect()
}

/// 属性是否 = 「native only」门禁
fn cfg_native(attr: &str) -> bool {
    let a = norm(attr);
    a.contains("cfg(not(target_arch=\"wasm32\"))")
        || a.contains("cfg(all(not(target_arch=\"wasm32\")")
}

/// 属性是否 = `#[cfg(test)]`（测试代码不进 wasm）
fn cfg_test(attr: &str) -> bool {
    let a = norm(attr);
    a.contains("cfg(test)") || a.contains("cfg(all(test")
}

fn any_gated(attrs: &[String]) -> bool {
    attrs.iter().any(|a| cfg_native(a) || cfg_test(a))
}

/// `#[cfg(not(wasm32))] mod x;` 声明的整文件 native-only 模块
fn native_only_modules(files: &[PathBuf], root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for f in files {
        let Ok(txt) = fs::read_to_string(f) else { continue };
        let lines: Vec<&str> = txt.lines().collect();
        for i in 0..lines.len() {
            let t = lines[i].trim_start();
            let rest = if let Some(r) = t.strip_prefix("pub ") { r } else { t };
            let Some(rest) = rest.strip_prefix("mod ") else { continue };
            let name: String = rest
                .trim_end_matches(';')
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            if name.is_empty() || !rest.contains(';') {
                continue;
            }
            // 向上跳过属性行，看有没有门禁
            let mut j = i;
            let mut gated = false;
            while j > 0 {
                j -= 1;
                let a = lines[j].trim_start();
                if a.starts_with("#[") || a.starts_with("#![") {
                    if cfg_native(a) {
                        gated = true;
                    }
                } else if !a.is_empty() && !a.starts_with("//") {
                    break;
                }
            }
            if !gated {
                continue;
            }
            let dir = f.parent().unwrap_or(root);
            for cand in [dir.join(format!("{}.rs", name)), dir.join(&name).join("mod.rs")] {
                if cand.exists() {
                    if let Ok(rel) = cand.strip_prefix(root) {
                        out.push(rel.display().to_string());
                    }
                }
            }
        }
    }
    out
}

/// 扫出所有**未被门禁包住**的 `env::var("XSJ_*")` 调用点
fn scan_ungated() -> Vec<Hit> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    rs_files(&root.join("src"), &mut files);
    let nat = native_only_modules(&files, root);

    let mut hits = Vec::new();
    for f in &files {
        let Ok(rel) = f.strip_prefix(root) else { continue };
        let rel = rel.display().to_string();
        let Ok(txt) = fs::read_to_string(f) else { continue };
        let lines: Vec<&str> = txt.lines().collect();

        // pass 1：每行的「外层块属性」与「本语句属性」
        let mut stack: Vec<Vec<String>> = vec![Vec::new()];
        let mut pending: Vec<String> = Vec::new();
        let mut encl: Vec<Vec<String>> = Vec::with_capacity(lines.len());
        let mut own: Vec<Vec<String>> = Vec::with_capacity(lines.len());
        for line in lines.iter() {
            let t = line.trim_start();
            encl.push(stack.iter().flatten().cloned().collect());
            if t.starts_with("#[") || t.starts_with("#![") {
                pending.push((*line).to_string());
                own.push(Vec::new());
                continue;
            }
            if t.is_empty() || t.starts_with("//") {
                own.push(Vec::new());
                continue;
            }
            let mine = std::mem::take(&mut pending);
            own.push(mine.clone());
            let s = strip(line);
            for ch in s.chars() {
                if ch == '{' {
                    stack.push(if mine.is_empty() { Vec::new() } else { mine.clone() });
                } else if ch == '}' && stack.len() > 1 {
                    stack.pop();
                }
            }
        }

        // pass 2：找 XSJ_* env 调用点
        if nat.iter().any(|m| m == &rel) {
            continue; // 整模块 native-only
        }
        for (i, line) in lines.iter().enumerate() {
            let t = line.trim_start();
            if t.starts_with("//") || t.starts_with('*') || t.starts_with("/*") {
                continue; // 注释里的示例不是调用点
            }
            for pat in ["env::var(\"", "env::var_os(\""] {
                let mut from = 0usize;
                while let Some(pos) = line[from..].find(pat) {
                    let start = from + pos + pat.len();
                    let rest = &line[start..];
                    if rest.starts_with("XSJ_") {
                        let name: String = rest
                            .chars()
                            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                            .collect();
                        if rest[name.len()..].starts_with('"') && !any_gated(&own[i]) && !any_gated(&encl[i]) {
                            hits.push(Hit {
                                file: rel.clone(),
                                line: i + 1,
                                name,
                            });
                        }
                    }
                    from = start;
                }
            }
        }
    }
    hits
}

/// 主门禁：每个 `XSJ_*` env 调用点要么被 `cfg(not(wasm32))` / `cfg(test)` / native 模块包住，
/// 要么在白名单里，要么在已知漏点台账里。否则红。
#[test]
fn xsj_probes_are_native_only() {
    let ungated = scan_ungated();
    // 自检：扫描器必须真的扫到东西（源码被挪走 / 正则坏了要立刻发现，不能假绿）
    assert!(
        ungated.len() >= 20,
        "扫描器疑似失效：只找到 {} 个未门禁的 XSJ 调用点，请先确认 src/**.rs 的扫描逻辑（文件数/路径）",
        ungated.len()
    );
    let mut bad = Vec::new();
    for h in &ungated {
        if WHITELIST.iter().any(|w| *w == h.name) {
            continue;
        }
        if KNOWN_LEAKS.iter().any(|(f, n)| *f == h.file && *n == h.name) {
            continue;
        }
        bad.push(format!("{}:{}  {}", h.file, h.line, h.name));
    }
    assert!(
        bad.is_empty(),
        "以下 XSJ_* 调试开关在 wasm 侧也会被读（缺 #[cfg(not(target_arch = \"wasm32\"))]）：\n  {}\n\
         处理方式：① 加 `#[cfg(not(target_arch = \"wasm32\"))]`（native 专用，线上旋钮改走 xsj_url_num / xsj_diag_flags 桥）；\
         ② 若确属故意在线生效，加进本文件 WHITELIST 并说明理由；③ 一时改不动的登记到 KNOWN_LEAKS。",
        bad.join("\n  ")
    );
}

/// 台账防腐：修掉的漏点必须从 KNOWN_LEAKS 里删掉，避免台账变成谎话。
#[test]
fn known_leaks_are_still_real() {
    let ungated = scan_ungated();
    let mut stale = Vec::new();
    for (f, n) in KNOWN_LEAKS {
        if !ungated.iter().any(|h| h.file == *f && h.name == *n) {
            stale.push(format!("{}  {}", f, n));
        }
    }
    assert!(
        stale.is_empty(),
        "KNOWN_LEAKS 里这些条目已经不再漏了（已加 cfg / 已删除 / 改名），请从 src/probe_gate.rs 的台账里删掉：\n  {}",
        stale.join("\n  ")
    );
}
