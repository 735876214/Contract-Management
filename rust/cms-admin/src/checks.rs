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
    for sub in ["server/src", "web/src", "mcp/src", "packages/calc/src"] {
        let dir = root.join(sub);
        for ext in ["ts", "tsx", "mts", "js", "mjs"] {
            walk_files(&dir, ext, &mut files);
        }
    }
    let mut missing = Vec::new();
    for f in files {
        if let Some(tracked) = git_tracked {
            let rel = f.strip_prefix(root).unwrap_or(&f).to_string_lossy().replace('\\', "/");
            if !tracked.contains(&rel) {
                continue; // 未入库文件不纳入提交自洽检查（与 check-import-integrity.mjs 一致）
            }
        }
        let src = fs::read_to_string(&f).map_err(|e| e.to_string())?;
        for line in src.lines() {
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
            let candidates = [
                base.clone(),
                base.with_extension("ts"),
                base.with_extension("tsx"),
                base.with_extension("mts"),
                base.with_extension("js"),
                base.with_extension("mjs"),
                base.join("index.ts"),
                base.join("index.tsx"),
                base.join("index.mts"),
                base.join("index.js"),
            ];
            if !candidates.iter().any(|p| p.exists()) {
                missing.push(format!("{} 引用了不存在的相对模块 `{}`", f.display(), spec));
            }
        }
    }
    Ok(missing)
}
