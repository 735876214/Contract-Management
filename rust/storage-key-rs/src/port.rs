//! Port of `storageKeyFromUrl` (`reference/server/src/common/utils/storage-url.ts:21`).

#![forbid(unsafe_code)]

const FILES_URL_PREFIX: &str = "/api/files/";

fn object_to_string_tag() -> String {
    let mut s = String::with_capacity(15);
    for ch in [
        '[', 'o', 'b', 'j', 'e', 'c', 't', ' ', 'O', 'b', 'j', 'e', 'c', 't', ']',
    ] {
        s.push(ch);
    }
    s
}

pub fn storage_key_from_url(raw: serde_json::Value) -> Result<String, String> {
    let mut s = match &raw {
        serde_json::Value::Null => String::new(),
        serde_json::Value::String(v) => v.clone(),
        serde_json::Value::Bool(b) => {
            if *b {
                "true".into()
            } else {
                "false".into()
            }
        }
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::Array(items) => items
            .iter()
            .map(|x| match x {
                serde_json::Value::Null => String::new(),
                serde_json::Value::String(v) => v.clone(),
                other => other.to_string(),
            })
            .collect::<Vec<_>>()
            .join(","),
        serde_json::Value::Object(_) => object_to_string_tag(),
    };
    s = s.trim().to_string();
    if s.is_empty() {
        return Ok(String::new());
    }

    s = s.replace('\\', "/");

    let lower = s.to_ascii_lowercase();
    if (lower.starts_with("http://") || lower.starts_with("https://"))
        && s.parse::<u32>().is_err()
        && let Ok(u) = url::Url::parse(&s)
    {
        s = u.path().to_string();
    }

    while let Some(i) = s.find(FILES_URL_PREFIX) {
        s = s[i + FILES_URL_PREFIX.len()..].to_string();
    }

    if let Some(idx) = s.find('?') {
        s.truncate(idx);
    }
    if let Some(idx) = s.find('#') {
        s.truncate(idx);
    }

    let leading_slash = s.starts_with('/');
    let cleaned: Vec<&str> = s
        .split('/')
        .filter(|seg| !seg.is_empty() && *seg != ".")
        .collect();
    let joined = cleaned.join("/");
    Ok(if leading_slash {
        format!("/{}", joined)
    } else {
        joined
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_storage_urls_and_keys() {
        assert_eq!(
            storage_key_from_url(serde_json::json!(
                "https://example.com:8080/api/files/p/prj1/2026-12/a.pdf?x=1#h"
            ))
            .unwrap(),
            "p/prj1/2026-12/a.pdf"
        );
        assert_eq!(
            storage_key_from_url(serde_json::json!("/api/files/api/files/2026-01/./b.docx"))
                .unwrap(),
            "api/files/2026-01/b.docx"
        );
        assert_eq!(storage_key_from_url(serde_json::json!("  ")).unwrap(), "");
        assert_eq!(
            storage_key_from_url(serde_json::json!("/etc/passwd")).unwrap(),
            "/etc/passwd"
        );
        assert_eq!(
            storage_key_from_url(serde_json::json!("signed/./x.pdf?a=1")).unwrap(),
            "signed/x.pdf"
        );
    }
}
