//! Rust 质量门禁检查器（替代 scripts/*.mjs 核心检查）。

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

fn walk_files(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk_files(&p, ext, out);
        } else if p.extension().and_then(|s| s.to_str()) == Some(ext) {
            out.push(p);
        }
    }
}

/// 抹掉注释与字符串字面量（保留换行），使事务边界检查只看代码形态。
pub fn mask_comments_and_strings(source: &str) -> String {
    let chars: Vec<char> = source.chars().collect();
    let mut out = chars.clone();
    let n = chars.len();
    let mut i = 0;
    while i < n {
        let c = chars[i];
        let d = if i + 1 < n { chars[i + 1] } else { '\0' };
        if c == '/' && d == '/' {
            while i < n && chars[i] != '\n' {
                out[i] = ' ';
                i += 1;
            }
            continue;
        }
        if c == '/' && d == '*' {
            out[i] = ' ';
            out[i + 1] = ' ';
            i += 2;
            while i < n && !(chars[i] == '*' && i + 1 < n && chars[i + 1] == '/') {
                if chars[i] != '\n' { out[i] = ' '; }
                i += 1;
            }
            if i < n {
                out[i] = ' ';
                if i + 1 < n { out[i + 1] = ' '; }
                i += 2;
            }
            continue;
        }
        if c == '\'' || c == '"' || c == '`' {
            let q = c;
            out[i] = ' ';
            i += 1;
            while i < n && chars[i] != q {
                if chars[i] == '\\' {
                    out[i] = ' ';
                    if i + 1 < n { out[i + 1] = ' '; i += 1; }
                } else if chars[i] != '\n' {
                    out[i] = ' ';
                }
                i += 1;
            }
            if i < n { out[i] = ' '; }
            i += 1;
            continue;
        }
        i += 1;
    }
    out.into_iter().collect()
}

pub fn check_tx_boundaries(src_dir: &Path) -> Result<Vec<String>, String> {
    let mut files = Vec::new();
    walk_files(src_dir, "ts", &mut files);
    let mut violations = Vec::new();
    for f in files {
        if f.to_string_lossy().ends_with(".d.ts") { continue; }
        let src = fs::read_to_string(&f).map_err(|e| e.to_string())?;
        let masked = mask_comments_and_strings(&src);
        let bytes = masked.as_bytes();
        let mut pos = 0;
        while let Some(idx) = masked[pos..].find("$transaction") {
            let abs = pos + idx;
            let after = &masked[abs + "$transaction".len()..];
            let trimmed = after.trim_start();
            if !trimmed.starts_with('(') {
                pos = abs + "$transaction".len();
                continue;
            }
            let open_rel = after.len() - trimmed.len();
            let start = abs + "$transaction".len() + open_rel + 1;
            let mut i = start;
            let mut depth = 1usize;
            while i < masked.len() && depth > 0 {
                match masked.as_bytes()[i] {
                    b'(' => depth += 1,
                    b')' => depth -= 1,
                    _ => {}
                }
                i += 1;
            }
            let body = &masked[start..i.saturating_sub(1)];
            let line = src[..abs].matches('\n').count() + 1;
            // 检测跨域 service 调用与外部 IO 关键词
            for bad in ["Service.", "HttpService", "fetch(", "readFile", "writeFile", "fs.", "axios."] {
                if body.contains(bad) {
                    violations.push(format!("{}:{}: $transaction 回调体内包含外部调用/IO 模式 `{}`", f.display(), line, bad));
                }
            }
            let _ = bytes;
            pos = i.max(abs + 1);
        }
    }
    Ok(violations)
}

pub fn check_import_integrity(root: &Path, git_tracked: Option<&HashSet<String>>) -> Result<Vec<String>, String> {
    let mut files = Vec::new();
    // 归档后 TS 源码位于 reference/server/src 与 reference/mcp-ts/src；前端位于 web/src；共享计算位于 packages/calc
    for sub in ["reference/server/src", "reference/mcp-ts/src", "web/src", "packages/calc"] {
        let dir = root.join(sub);
        for ext in ["ts", "tsx", "mts", "js", "mjs"] {
            walk_files(&dir, ext, &mut files);
        }
    }
    // 自动从 cwd 或父目录查找 git 仓库根（CI 中 CWD 常为 rust/）
    let git_root = find_git_root(root);
    let tracked_set: Option<HashSet<String>> = if git_tracked.is_none() { load_git_tracked_files(&git_root) } else { None };
    let effective_tracked = git_tracked.or(tracked_set.as_ref());

    let mut missing = Vec::new();
    for f in files {
        // 跳过 node_modules 内的文件
        if f.components().any(|c| c.as_os_str() == "node_modules") {
            continue;
        }
        // 外部依赖声明（如 @cms/calc）不在相对路径检查范围内
        for line in fs::read_to_string(&f).map_err(|e| e.to_string())?.lines() {
            let t = line.trim();
            if !(t.starts_with("import ") || t.starts_with("export ") || t.starts_with("const ") || t.starts_with("await import(")) {
                continue;
            }
            let quote = if let Some(q) = t.find('\'') { Some((q, '\'')) } else { t.find('"').map(|q| (q, '"')) };
            let Some((start_q, qchar)) = quote else { continue };
            if !t.contains("from") && !t.contains("import(") { continue; }
            let rest = &t[start_q + 1..];
            let Some(end_q) = rest.find(qchar) else { continue };
            let spec = &rest[..end_q];
            if !spec.starts_with('.') { continue; }
            let base = f.parent().unwrap_or(Path::new(".")).join(spec);
            let mut candidates = vec![base.clone(), base.join("index.ts"), base.join("index.tsx"), base.join("index.mts"), base.join("index.js")];
            for ext in [".ts", ".tsx", ".mts", ".js", ".mjs"] {
                let mut os = base.clone().into_os_string();
                os.push(ext);
                candidates.push(PathBuf::from(os));
            }
            // ESM TypeScript（moduleResolution=NodeNext）源码常以 .js/.mjs 结尾引用同目录的 .ts/.mts 源文件
            for js_ext in [".js", ".mjs"] {
                let bstr = base.to_string_lossy().into_owned();
                if bstr.ends_with(js_ext) {
                    let stem = &bstr[..bstr.len() - js_ext.len()];
                    for src_ext in [".ts", ".tsx", ".mts"] {
                        candidates.push(PathBuf::from(format!("{}{}", stem, src_ext)));
                    }
                }
            }
            if !candidates.iter().any(|p| p.exists()) {
                missing.push(format!("{} 引用了不存在的相对模块 `{}`", f.display(), spec));
            }
        }

        // 检查 git 追踪自洽（当前文件本身已入库，却引用了未入库的新文件才报错）
        if let (Some(tracked), Some(groot)) = (effective_tracked, git_root.as_ref()) {
            let self_rel = f.strip_prefix(groot).ok().map(|p| p.to_string_lossy().replace('\\', "/"));
            if let Some(sr) = &self_rel {
                if !tracked.contains(sr) {
                    continue;
                }
            }
            for line in fs::read_to_string(&f).map_err(|e| e.to_string())?.lines() {
                if let Some((start_q, qchar)) = line.find('\'').map(|q| (q, '\'')).or_else(|| line.find('"').map(|q| (q, '"'))) {
                    let rest = &line[start_q + 1..];
                    if let Some(end_q) = rest.find(qchar) {
                        let spec = &rest[..end_q];
                        if !spec.starts_with('.') { continue; }
                        let base = f.parent().unwrap_or(Path::new(".")).join(spec);
                        let mut candidates = vec![base.clone(), base.join("index.ts"), base.join("index.tsx")];
                        for ext in [".ts", ".tsx", ".mts", ".js"] {
                            let mut os = base.clone().into_os_string();
                            os.push(ext);
                            candidates.push(PathBuf::from(os));
                        }
                        for c in candidates {
                            if c.is_file() && !c.components().any(|seg| seg.as_os_str() == "node_modules") {
                                if let Ok(rel) = c.strip_prefix(groot) {
                                    let key = rel.to_string_lossy().replace('\\', "/");
                                    // 跳过 tsconfig 路径映射生成的别名或不强制要求提交的构建生成物（如 reference/server/src/generated）
                                    if !tracked.contains(&key) && !key.contains("/generated/") {
                                        missing.push(format!("{} 引用了未 git 入库的文件 `{}`", f.display(), key));
                                    }
                                }
                                break;
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(missing)
}

fn find_git_root(start: &Path) -> Option<PathBuf> {
    let abs = if start.is_absolute() { start.to_path_buf() } else { std::env::current_dir().ok()?.join(start) };
    for p in abs.ancestors() {
        if p.join(".git").exists() {
            return Some(p.to_path_buf());
        }
    }
    None
}

fn load_git_tracked_files(root: &Option<PathBuf>) -> Option<HashSet<String>> {
    let r = root.as_ref()?;
    let out = std::process::Command::new("git").arg("-C").arg(r).arg("ls-files").output().ok()?;
    if !out.status.success() { return None; }
    Some(String::from_utf8_lossy(&out.stdout).lines().map(str::to_owned).collect())
}
