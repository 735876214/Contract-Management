use chrono::Datelike;
use cms_calc::calc_round2;
use cms_domain::{DomainError, DomainResult};
use serde_json::{json, Value};
use sqlx::Row;
use std::collections::{BTreeMap, HashSet};
use uuid::Uuid;

use super::{is_safe_storage_key, now_ms, safe_join, LocalStore};
use crate::local::ooxml::{write_xlsx, write_zip_bytes, ZipEntryInput};

pub const MAX_ARCHIVE_BYTES: usize = 500 * 1024 * 1024;

#[derive(Clone, Copy)]
pub struct ArchiveCategoryDef {
    pub key: &'static str,
    pub dir: &'static str,
    pub label: &'static str,
    pub source_module: &'static str,
    #[allow(dead_code)]
    pub contract_scoped: bool,
}

pub const ARCHIVE_CATEGORIES: &[ArchiveCategoryDef] = &[
    ArchiveCategoryDef {
        key: "contract",
        dir: "1.合同台账及扫描件",
        label: "合同台账及扫描件",
        source_module: "合同管理",
        contract_scoped: true,
    },
    ArchiveCategoryDef {
        key: "settle-ledger",
        dir: "2.结算台账",
        label: "结算台账",
        source_module: "结算台账",
        contract_scoped: false,
    },
    ArchiveCategoryDef {
        key: "daily-asset",
        dir: "3.物资进出场台账",
        label: "物资进出场台账",
        source_module: "日报管理",
        contract_scoped: false,
    },
    ArchiveCategoryDef {
        key: "receipt-scan",
        dir: "5.物资结算/收领单",
        label: "收领单（扫描件）",
        source_module: "收领单",
        contract_scoped: true,
    },
    ArchiveCategoryDef {
        key: "settle-monthly",
        dir: "5.物资结算/月度结算单",
        label: "月度结算单（按结算账期分组，Excel）",
        source_module: "结算单",
        contract_scoped: true,
    },
    ArchiveCategoryDef {
        key: "settle-final",
        dir: "5.物资结算/总结算书",
        label: "总结算书（Excel）",
        source_module: "总结算单",
        contract_scoped: true,
    },
    ArchiveCategoryDef {
        key: "sub-receiving",
        dir: "6.分包领用汇总表",
        label: "分包单位领用汇总（盘点/月度汇总/节超三表，按分包商分组）",
        source_module: "成本管理/分包单位领用汇总",
        contract_scoped: false,
    },
    ArchiveCategoryDef {
        key: "payment",
        dir: "7.付款台账",
        label: "付款台账",
        source_module: "付款管理",
        contract_scoped: false,
    },
    ArchiveCategoryDef {
        key: "invoice",
        dir: "8.发票台账",
        label: "发票台账",
        source_module: "发票管理",
        contract_scoped: true,
    },
    ArchiveCategoryDef {
        key: "profit-loss",
        dir: "9.降本创效主材盈亏分析表",
        label: "降本创效主材盈亏分析表（Excel）",
        source_module: "成本管理/盈亏分析",
        contract_scoped: false,
    },
    ArchiveCategoryDef {
        key: "finance-fund",
        dir: "10.保理与逾期利息",
        label: "保理费用与逾期利息台账",
        source_module: "资金费用台账",
        contract_scoped: false,
    },
    ArchiveCategoryDef {
        key: "labor-auth",
        dir: "11.分包授权台账",
        label: "分包授权台账（Excel 内嵌照片）",
        source_module: "分包管理",
        contract_scoped: false,
    },
    ArchiveCategoryDef {
        key: "repayment",
        dir: "13.还款协议",
        label: "还款协议",
        source_module: "还款协议",
        contract_scoped: false,
    },
];

#[derive(Clone)]
struct ArchiveEntry {
    category_key: String,
    category_dir: String,
    source_module: String,
    file_name: String,
    zip_path: String,
    storage_key: Option<String>,
    generated_kind: Option<String>,
}

fn sanitize_segment(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| match c {
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            _ => c,
        })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "未命名".to_string()
    } else {
        trimmed.to_string()
    }
}

fn contract_folder_name(code: &str, name: &str, id: &str) -> String {
    let c = sanitize_segment(code);
    let n = sanitize_segment(name);
    if !code.trim().is_empty() && !name.trim().is_empty() {
        format!("{}-{}", c, n)
    } else if !name.trim().is_empty() {
        n
    } else if !code.trim().is_empty() {
        c
    } else {
        sanitize_segment(id)
    }
}

fn contract_scoped_dir(cat: &ArchiveCategoryDef, folder: &str) -> String {
    if let Some((head, tail)) = cat.dir.split_once('/') {
        format!("{}/{}/{}", head, folder, tail)
    } else {
        format!("{}/{}", cat.dir, folder)
    }
}

fn dedupe_zip_path(used: &mut HashSet<String>, path: String) -> String {
    if used.insert(path.clone()) {
        return path;
    }
    let (dir, fname) = match path.rsplit_once('/') {
        Some((d, f)) => (Some(d), f),
        None => (None, path.as_str()),
    };
    let (stem, ext) = match fname.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, Some(e)),
        _ => (fname, None),
    };
    let mut idx = 1usize;
    loop {
        let candidate_name = match ext {
            Some(e) => format!("{}_{}.{}", stem, idx, e),
            None => format!("{}_{}", stem, idx),
        };
        let candidate = match dir {
            Some(d) => format!("{}/{}", d, candidate_name),
            None => candidate_name,
        };
        if used.insert(candidate.clone()) {
            return candidate;
        }
        idx += 1;
    }
}

fn period_dir_label(ym: &str) -> String {
    if let Some((y, m)) = ym.split_once('-') {
        if let Ok(mn) = m.parse::<u32>() {
            return format!("{}年{}月", y, mn);
        }
    }
    sanitize_segment(ym)
}

fn month_from_ms(ms: Option<i64>) -> String {
    ms.and_then(chrono::DateTime::from_timestamp_millis)
        .map(|dt| format!("{:04}-{:02}", dt.year(), dt.month()))
        .unwrap_or_else(|| "未分期".to_string())
}

fn ext_key_of_name(name: &str) -> String {
    let base = name.rsplit('/').next().unwrap_or(name);
    if let Some(pos) = base.rfind('.') {
        if pos > 0 && pos + 1 < base.len() {
            let ext = base[pos + 1..].to_ascii_lowercase();
            if !ext.is_empty() {
                return ext;
            }
        }
    }
    "other".to_string()
}

fn cmp_natural_name(a: &str, b: &str) -> std::cmp::Ordering {
    fn split_num_prefix(s: &str) -> (Option<u64>, &str) {
        let digits: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.is_empty() {
            (None, s)
        } else {
            (digits.parse::<u64>().ok(), &s[digits.len()..])
        }
    }
    match (split_num_prefix(a), split_num_prefix(b)) {
        ((Some(na), ra), (Some(nb), rb)) if na != nb => na.cmp(&nb).then_with(|| ra.cmp(rb)),
        _ => a.cmp(b),
    }
}

struct ArchiveDirAcc {
    name: String,
    id: String,
    children: BTreeMap<String, ArchiveDirAcc>,
    files: Vec<Value>,
}

impl ArchiveDirAcc {
    fn new(name: String, id: String) -> Self {
        Self {
            name,
            id,
            children: BTreeMap::new(),
            files: Vec::new(),
        }
    }

    fn finalize(self, is_root: bool) -> (Value, usize, BTreeMap<String, usize>) {
        let mut ext_counts: BTreeMap<String, usize> = BTreeMap::new();
        let mut child_nodes: Vec<Value> = Vec::new();
        let mut total_files = 0usize;

        let mut dirs: Vec<ArchiveDirAcc> = self.children.into_values().collect();
        dirs.sort_by(|a, b| cmp_natural_name(&a.name, &b.name));
        for d in dirs {
            let (node, cnt, sub_ext) = d.finalize(false);
            total_files += cnt;
            for (k, v) in sub_ext {
                *ext_counts.entry(k).or_insert(0) += v;
            }
            child_nodes.push(node);
        }

        let mut files = self.files;
        files.sort_by(|a, b| {
            let na = a.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let nb = b.get("name").and_then(|v| v.as_str()).unwrap_or("");
            cmp_natural_name(na, nb)
        });
        for f in files {
            let k = f
                .get("ext")
                .and_then(|v| v.as_str())
                .unwrap_or("other")
                .to_string();
            *ext_counts.entry(k).or_insert(0) += 1;
            total_files += 1;
            child_nodes.push(f);
        }

        let node = json!({
            "id": self.id,
            "name": self.name,
            "kind": if is_root { "root" } else { "dir" },
            "fileCount": total_files,
            "extCounts": ext_counts,
            "children": child_nodes,
        });
        (node, total_files, ext_counts)
    }
}

fn build_archive_tree(entries: &[ArchiveEntry], root_name: &str) -> Value {
    let mut root = ArchiveDirAcc::new(
        if root_name.is_empty() {
            "项目".to_string()
        } else {
            root_name.to_string()
        },
        "root".to_string(),
    );
    let prefix = if root_name.is_empty() {
        String::new()
    } else {
        format!("{}/", root_name)
    };

    for e in entries {
        let rest = if !prefix.is_empty() && e.zip_path.starts_with(&prefix) {
            &e.zip_path[prefix.len()..]
        } else {
            e.zip_path.as_str()
        };
        let segs: Vec<&str> = rest.split('/').filter(|s| !s.is_empty()).collect();
        if segs.is_empty() {
            continue;
        }
        let file_name = segs[segs.len() - 1];
        let dir_segs = &segs[..segs.len() - 1];
        let mut acc = &mut root;
        for i in 0..dir_segs.len() {
            let seg = dir_segs[i];
            let id = dir_segs[..=i].join("/");
            acc = acc
                .children
                .entry(seg.to_string())
                .or_insert_with(|| ArchiveDirAcc::new(seg.to_string(), id));
        }
        if file_name == "_说明.txt" {
            continue;
        }
        let dir_path = dir_segs.join("/");
        let ext = ext_key_of_name(file_name);
        let file_id = if dir_path.is_empty() {
            file_name.to_string()
        } else {
            format!("{}/{}", dir_path, file_name)
        };
        let mut node = json!({
            "id": file_id,
            "name": file_name,
            "kind": "file",
            "fileCount": 1,
            "zipPath": e.zip_path,
            "ext": ext,
        });
        if let Some(ref sk) = e.storage_key {
            node.as_object_mut()
                .map(|m| m.insert("storageKey".into(), json!(sk)));
        } else {
            node.as_object_mut()
                .map(|m| m.insert("generated".into(), json!(true)));
        }
        acc.files.push(node);
    }

    root.finalize(true).0
}

impl LocalStore {
    async fn resolve_file_name_for_key(&self, key: &str, fallback: &str) -> String {
        if let Ok(Some(name)) =
            sqlx::query_scalar::<_, String>("SELECT file_name FROM files WHERE storage_key = ?")
                .bind(key)
                .fetch_optional(&self.pool)
                .await
        {
            if !name.trim().is_empty() {
                return name;
            }
        }
        key.rsplit('/')
            .next()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(fallback)
            .to_string()
    }

    async fn collect_archive_entries(
        &self,
        project_id: &str,
        only_key: Option<&str>,
    ) -> DomainResult<(String, Vec<ArchiveEntry>)> {
        let project = self
            .get_project(project_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("项目不存在".into()))?;
        let root = sanitize_segment(
            project
                .name_abbr
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&project.name),
        );

        let mut entries = Vec::new();
        let mut used_paths = HashSet::new();
        let mut push_entry = |cat: &ArchiveCategoryDef,
                              rel_dir: String,
                              file_name: String,
                              storage_key: Option<String>,
                              generated_kind: Option<String>| {
            let safe_name = sanitize_segment(&file_name);
            let raw_path = format!("{}/{}/{}", root, rel_dir, safe_name);
            let zip_path = dedupe_zip_path(&mut used_paths, raw_path);
            let actual_name = zip_path
                .rsplit('/')
                .next()
                .unwrap_or(&safe_name)
                .to_string();
            entries.push(ArchiveEntry {
                category_key: cat.key.to_string(),
                category_dir: rel_dir,
                source_module: cat.source_module.to_string(),
                file_name: actual_name,
                zip_path,
                storage_key,
                generated_kind,
            });
        };

        for cat in ARCHIVE_CATEGORIES {
            if let Some(ok) = only_key {
                if !cat.key.eq_ignore_ascii_case(ok) {
                    continue;
                }
            }
            match cat.key {
                "contract" => {
                    push_entry(
                        cat,
                        cat.dir.to_string(),
                        "合同台账.xlsx".to_string(),
                        None,
                        Some("CONTRACT_XLSX".to_string()),
                    );
                    let contract_rows = sqlx::query(
                        "SELECT id, COALESCE(code, contract_code, '') AS code, name, signed_file_path, signed_file_name FROM contracts WHERE project_id = ? AND deleted = 0",
                    )
                    .bind(project_id)
                    .fetch_all(&self.pool)
                    .await
                    .unwrap_or_default();
                    for r in contract_rows {
                        let cid: String = r.try_get("id").unwrap_or_default();
                        let code: String = r.try_get("code").unwrap_or_default();
                        let name: String = r.try_get("name").unwrap_or_default();
                        let folder = contract_folder_name(&code, &name, &cid);
                        let dir = contract_scoped_dir(cat, &folder);
                        if let Some(sfp) = r
                            .try_get::<Option<String>, _>("signed_file_path")
                            .ok()
                            .flatten()
                            .filter(|s| !s.trim().is_empty())
                        {
                            let clean = sfp
                                .trim_start_matches("/api/files/")
                                .trim_start_matches('/')
                                .to_string();
                            let fname = match r
                                .try_get::<Option<String>, _>("signed_file_name")
                                .ok()
                                .flatten()
                                .filter(|s| !s.trim().is_empty())
                            {
                                Some(s) => s,
                                None => self.resolve_file_name_for_key(&clean, "签章合同.pdf").await,
                            };
                            push_entry(cat, dir.clone(), fname, Some(clean), None);
                        }
                        let att_rows = sqlx::query(
                            "SELECT file_name, url FROM contract_attachments WHERE contract_id = ?",
                        )
                        .bind(&cid)
                        .fetch_all(&self.pool)
                        .await
                        .unwrap_or_default();
                        for a in att_rows {
                            let url: String = a.try_get("url").unwrap_or_default();
                            if url.trim().is_empty() {
                                continue;
                            }
                            let clean = url
                                .trim_start_matches("/api/files/")
                                .trim_start_matches('/')
                                .to_string();
                            let fname = a
                                .try_get::<Option<String>, _>("file_name")
                                .ok()
                                .flatten()
                                .filter(|s| !s.trim().is_empty())
                                .unwrap_or_else(|| "合同附件".to_string());
                            push_entry(cat, dir.clone(), fname, Some(clean), None);
                        }
                    }
                }
                "settle-ledger" => {
                    push_entry(
                        cat,
                        cat.dir.to_string(),
                        "结算台账.xlsx".to_string(),
                        None,
                        Some("SETTLE_LEDGER_XLSX".to_string()),
                    );
                }
                "daily-asset" => {
                    push_entry(
                        cat,
                        cat.dir.to_string(),
                        "总日报.xlsx".to_string(),
                        None,
                        Some("DAILY_REPORT_XLSX".to_string()),
                    );
                    push_entry(
                        cat,
                        cat.dir.to_string(),
                        "资产台账.xlsx".to_string(),
                        None,
                        Some("ASSET_XLSX".to_string()),
                    );
                }
                "receipt-scan" => {
                    let rows = sqlx::query(
                        r#"SELECT ro.id, ro.order_no, ro.scan_url, ro.scan_file_name,
                                  ro.material_contract_id, ro.material_contract_no,
                                  COALESCE(c.name, '') AS contract_name
                           FROM receipt_orders ro
                           LEFT JOIN contracts c ON c.id = ro.material_contract_id
                           WHERE ro.project_id = ? AND ro.deleted = 0
                             AND ro.scan_url IS NOT NULL AND TRIM(ro.scan_url) <> ''"#,
                    )
                    .bind(project_id)
                    .fetch_all(&self.pool)
                    .await
                    .unwrap_or_default();
                    for r in rows {
                        let scan_url: String = r.try_get("scan_url").unwrap_or_default();
                        let clean = scan_url
                            .trim_start_matches("/api/files/")
                            .trim_start_matches('/')
                            .to_string();
                        let mc_id: Option<String> = r.try_get("material_contract_id").ok().flatten();
                        let mc_no: String = r
                            .try_get::<Option<String>, _>("material_contract_no")
                            .ok()
                            .flatten()
                            .unwrap_or_default();
                        let cname: String = r.try_get("contract_name").unwrap_or_default();
                        let cf = match mc_id {
                            Some(ref cid) if !cid.is_empty() => contract_folder_name(&mc_no, &cname, cid),
                            _ => "未关联合同".to_string(),
                        };
                        let dir = contract_scoped_dir(cat, &cf);
                        let fname = r
                            .try_get::<Option<String>, _>("scan_file_name")
                            .ok()
                            .flatten()
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or_else(|| format!("收领单-{}.pdf", r.try_get::<String, _>("order_no").unwrap_or_default()));
                        push_entry(cat, dir, fname, Some(clean), None);
                    }
                }
                "settle-monthly" => {
                    let rows = sqlx::query(
                        r#"SELECT s.contract_id, s.settle_date,
                                  COALESCE(c.code, c.contract_code, '') AS ccode,
                                  COALESCE(c.name, '') AS cname
                           FROM settlements s
                           LEFT JOIN contracts c ON c.id = s.contract_id
                           WHERE s.project_id = ? AND s.deleted = 0
                             AND (s.status_code IS NULL OR s.status_code <> 'DRAFT')"#,
                    )
                    .bind(project_id)
                    .fetch_all(&self.pool)
                    .await
                    .unwrap_or_default();
                    let mut seen_groups = HashSet::new();
                    for r in rows {
                        let cid: Option<String> = r.try_get("contract_id").ok().flatten();
                        let ccode: String = r.try_get("ccode").unwrap_or_default();
                        let cname: String = r.try_get("cname").unwrap_or_default();
                        let sd: Option<i64> = r.try_get("settle_date").ok().flatten();
                        let ym = month_from_ms(sd);
                        let cf = match cid {
                            Some(ref id) if !id.is_empty() => contract_folder_name(&ccode, &cname, id),
                            _ => "未关联合同".to_string(),
                        };
                        let key_pair = (cf.clone(), ym.clone());
                        if !seen_groups.insert(key_pair) {
                            continue;
                        }
                        let dir = format!("{}/{}", contract_scoped_dir(cat, &cf), period_dir_label(&ym));
                        push_entry(
                            cat,
                            dir,
                            "结算单.xlsx".to_string(),
                            None,
                            Some(format!("SETTLE_MONTHLY_XLSX:{}", cid.unwrap_or_default())),
                        );
                    }
                }
                "settle-final" => {
                    let rows = sqlx::query(
                        r#"SELECT f.id, f.contract_id, f.attachment_url, f.attachment_name,
                                  COALESCE(c.code, c.contract_code, '') AS ccode,
                                  COALESCE(c.name, '') AS cname
                           FROM final_settlements f
                           LEFT JOIN contracts c ON c.id = f.contract_id
                           WHERE f.project_id = ? AND f.deleted = 0"#,
                    )
                    .bind(project_id)
                    .fetch_all(&self.pool)
                    .await
                    .unwrap_or_default();
                    for r in rows {
                        let cid: String = r.try_get("contract_id").unwrap_or_default();
                        let ccode: String = r.try_get("ccode").unwrap_or_default();
                        let cname: String = r.try_get("cname").unwrap_or_default();
                        let cf = contract_folder_name(&ccode, &cname, &cid);
                        let dir = contract_scoped_dir(cat, &cf);
                        push_entry(
                            cat,
                            dir.clone(),
                            "总结算书.xlsx".to_string(),
                            None,
                            Some(format!("SETTLE_FINAL_XLSX:{}", cid)),
                        );
                        if let Some(att) = r
                            .try_get::<Option<String>, _>("attachment_url")
                            .ok()
                            .flatten()
                            .filter(|s| !s.trim().is_empty())
                        {
                            let clean = att
                                .trim_start_matches("/api/files/")
                                .trim_start_matches('/')
                                .to_string();
                            let fname = r
                                .try_get::<Option<String>, _>("attachment_name")
                                .ok()
                                .flatten()
                                .filter(|s| !s.trim().is_empty())
                                .unwrap_or_else(|| "总结算书附件".to_string());
                            push_entry(cat, dir, fname, Some(clean), None);
                        }
                    }
                }
                "sub-receiving" => {
                    let rows = sqlx::query(
                        r#"SELECT l.id, l.period, COALESCE(s.name, '未命名分包商') AS sub_name
                           FROM labor_receiving_docs l
                           LEFT JOIN subcontractors s ON s.id = l.subcontractor_id
                           WHERE l.project_id = ? AND l.deleted = 0"#,
                    )
                    .bind(project_id)
                    .fetch_all(&self.pool)
                    .await
                    .unwrap_or_default();
                    for r in rows {
                        let id: String = r.try_get("id").unwrap_or_default();
                        let period: String = r.try_get("period").unwrap_or_default();
                        let sub_name: String = r.try_get("sub_name").unwrap_or_default();
                        let dir = format!("{}/{}", cat.dir, sanitize_segment(&sub_name));
                        push_entry(
                            cat,
                            dir,
                            format!("盘点领用表-{}.xlsx", period_dir_label(&period)),
                            None,
                            Some(format!("LRD_XLSX:{}", id)),
                        );
                    }
                }
                "payment" => {
                    push_entry(
                        cat,
                        cat.dir.to_string(),
                        "付款台账.xlsx".to_string(),
                        None,
                        Some("PAYMENT_XLSX".to_string()),
                    );
                }
                "invoice" => {
                    push_entry(
                        cat,
                        cat.dir.to_string(),
                        "发票台账.xlsx".to_string(),
                        None,
                        Some("INVOICE_XLSX".to_string()),
                    );
                    let rows = sqlx::query(
                        r#"SELECT i.id, i.contract_id, i.image_url, i.invoice_no,
                                  COALESCE(c.code, c.contract_code, '') AS ccode,
                                  COALESCE(c.name, '') AS cname
                           FROM invoices i
                           LEFT JOIN contracts c ON c.id = i.contract_id
                           WHERE i.project_id = ? AND i.deleted = 0
                             AND i.image_url IS NOT NULL AND TRIM(i.image_url) <> ''"#,
                    )
                    .bind(project_id)
                    .fetch_all(&self.pool)
                    .await
                    .unwrap_or_default();
                    for r in rows {
                        let img: String = r.try_get("image_url").unwrap_or_default();
                        let clean = img
                            .trim_start_matches("/api/files/")
                            .trim_start_matches('/')
                            .to_string();
                        let cid: Option<String> = r.try_get("contract_id").ok().flatten();
                        let ccode: String = r.try_get("ccode").unwrap_or_default();
                        let cname: String = r.try_get("cname").unwrap_or_default();
                        let cf = match cid {
                            Some(ref id) if !id.is_empty() => contract_folder_name(&ccode, &cname, id),
                            _ => "未关联合同".to_string(),
                        };
                        let dir = contract_scoped_dir(cat, &cf);
                        let ext = clean.rsplit('.').next().unwrap_or("pdf");
                        let inv_no = r
                            .try_get::<Option<String>, _>("invoice_no")
                            .ok()
                            .flatten()
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or_else(|| "发票".to_string());
                        push_entry(
                            cat,
                            dir,
                            format!("发票汇总-{}.{}", sanitize_segment(&inv_no), ext),
                            Some(clean),
                            None,
                        );
                    }
                }
                "profit-loss" => {
                    let rows = sqlx::query(
                        "SELECT id, period FROM monthly_profit_losses WHERE project_id = ? AND deleted = 0",
                    )
                    .bind(project_id)
                    .fetch_all(&self.pool)
                    .await
                    .unwrap_or_default();
                    for r in rows {
                        let id: String = r.try_get("id").unwrap_or_default();
                        let period: String = r.try_get("period").unwrap_or_default();
                        push_entry(
                            cat,
                            cat.dir.to_string(),
                            format!("降本、创效、主材盈亏分析表-{}.xlsx", period_dir_label(&period)),
                            None,
                            Some(format!("MPL_XLSX:{}", id)),
                        );
                    }
                }
                "finance-fund" => {
                    let rows = sqlx::query(
                        r#"SELECT c.id, COALESCE(c.code, c.contract_code, '') AS code, c.name,
                                  COALESCE(s.name, '') AS supplier_name,
                                  (SELECT COUNT(*) FROM factoring_costs fc WHERE fc.contract_id = c.id AND fc.deleted = 0) AS fc_cnt,
                                  (SELECT COUNT(*) FROM overdue_payables op WHERE op.contract_id = c.id AND op.deleted = 0) AS op_cnt
                           FROM contracts c
                           LEFT JOIN suppliers s ON s.id = c.supplier_id
                           WHERE c.project_id = ? AND c.deleted = 0"#,
                    )
                    .bind(project_id)
                    .fetch_all(&self.pool)
                    .await
                    .unwrap_or_default();
                    for r in rows {
                        let cid: String = r.try_get("id").unwrap_or_default();
                        let sname: String = r.try_get("supplier_name").unwrap_or_default();
                        let cname: String = r.try_get("name").unwrap_or_default();
                        let ccode: String = r.try_get("code").unwrap_or_default();
                        let fc_cnt: i64 = r.try_get("fc_cnt").unwrap_or(0);
                        let op_cnt: i64 = r.try_get("op_cnt").unwrap_or(0);
                        let label = format!(
                            "{}-{}",
                            sanitize_segment(if sname.trim().is_empty() { "-" } else { &sname }),
                            sanitize_segment(if cname.trim().is_empty() { &ccode } else { &cname })
                        );
                        if fc_cnt > 0 {
                            push_entry(
                                cat,
                                cat.dir.to_string(),
                                format!("保理费用-{}.xlsx", label),
                                None,
                                Some(format!("FACTORING_XLSX:{}", cid)),
                            );
                        }
                        if op_cnt > 0 {
                            push_entry(
                                cat,
                                cat.dir.to_string(),
                                format!("逾期利息-{}.xlsx", label),
                                None,
                                Some(format!("OVERDUE_XLSX:{}", cid)),
                            );
                        }
                    }
                }
                "labor-auth" => {
                    push_entry(
                        cat,
                        cat.dir.to_string(),
                        "分包授权台账.xlsx".to_string(),
                        None,
                        Some("LABOR_XLSX".to_string()),
                    );
                    let rows = sqlx::query(
                        "SELECT subcontractor_name, signed_auth_file FROM labor_auth_ledgers WHERE project_id = ? AND deleted = 0 AND signed_auth_file IS NOT NULL AND TRIM(signed_auth_file) <> ''",
                    )
                    .bind(project_id)
                    .fetch_all(&self.pool)
                    .await
                    .unwrap_or_default();
                    for r in rows {
                        let sname: String = r.try_get("subcontractor_name").unwrap_or_default();
                        let saf: String = r.try_get("signed_auth_file").unwrap_or_default();
                        let clean = saf
                            .trim_start_matches("/api/files/")
                            .trim_start_matches('/')
                            .to_string();
                        let ext = clean.rsplit('.').next().unwrap_or("pdf");
                        push_entry(
                            cat,
                            cat.dir.to_string(),
                            format!("{}-授权委托书.{}", sanitize_segment(&sname), ext),
                            Some(clean),
                            None,
                        );
                    }
                }
                "repayment" => {
                    push_entry(
                        cat,
                        cat.dir.to_string(),
                        "还款协议.xlsx".to_string(),
                        None,
                        Some("REPAYMENT_XLSX".to_string()),
                    );
                }
                _ => {}
            }
        }

        Ok((root, entries))
    }

    async fn render_generated_archive_xlsx(
        &self,
        project_id: &str,
        kind: &str,
    ) -> DomainResult<Vec<u8>> {
        if let Some(lrd_id) = kind.strip_prefix("LRD_XLSX:") {
            return self
                .export_receiving_doc_xlsx(project_id, lrd_id)
                .await
                .map(|(b, _)| b);
        }
        if let Some(mpl_id) = kind.strip_prefix("MPL_XLSX:") {
            return self
                .export_profit_loss_xlsx(project_id, mpl_id)
                .await
                .map(|(b, _)| b);
        }
        if let Some(cid) = kind.strip_prefix("SETTLE_MONTHLY_XLSX:") {
            let rows = if cid.is_empty() {
                sqlx::query(
                    "SELECT settle_month, month_settle_amount, month_invoice_amount, remark FROM settlement_ledgers WHERE project_id = ? AND deleted = 0",
                )
                .bind(project_id)
                .fetch_all(&self.pool)
                .await
                .unwrap_or_default()
            } else {
                sqlx::query(
                    "SELECT settle_month, month_settle_amount, month_invoice_amount, remark FROM settlement_ledgers WHERE project_id = ? AND contract_id = ? AND deleted = 0",
                )
                .bind(project_id)
                .bind(cid)
                .fetch_all(&self.pool)
                .await
                .unwrap_or_default()
            };
            let data: Vec<Vec<String>> = rows
                .into_iter()
                .map(|r| {
                    vec![
                        r.try_get::<Option<String>, _>("settle_month").ok().flatten().unwrap_or_default(),
                        calc_round2(r.try_get::<Option<f64>, _>("month_settle_amount").ok().flatten()).to_string(),
                        calc_round2(r.try_get::<Option<f64>, _>("month_invoice_amount").ok().flatten()).to_string(),
                        r.try_get::<Option<String>, _>("remark").ok().flatten().unwrap_or_default(),
                    ]
                })
                .collect();
            return write_xlsx("月度结算单", &["账期", "本月结算金额", "本月收票金额", "备注"], &data)
                .map_err(DomainError::Storage);
        }
        if let Some(cid) = kind.strip_prefix("SETTLE_FINAL_XLSX:") {
            let rows = sqlx::query(
                "SELECT code, status_code, total_amount, reduce_amount, doc_number, remark FROM final_settlements WHERE project_id = ? AND contract_id = ? AND deleted = 0",
            )
            .bind(project_id)
            .bind(cid)
            .fetch_all(&self.pool)
            .await
            .unwrap_or_default();
            let data: Vec<Vec<String>> = rows
                .into_iter()
                .map(|r| {
                    vec![
                        r.try_get::<Option<String>, _>("code").ok().flatten().unwrap_or_default(),
                        r.try_get::<Option<String>, _>("status_code").ok().flatten().unwrap_or_default(),
                        calc_round2(r.try_get::<Option<f64>, _>("total_amount").ok().flatten()).to_string(),
                        calc_round2(r.try_get::<Option<f64>, _>("reduce_amount").ok().flatten()).to_string(),
                        r.try_get::<Option<String>, _>("doc_number").ok().flatten().unwrap_or_default(),
                        r.try_get::<Option<String>, _>("remark").ok().flatten().unwrap_or_default(),
                    ]
                })
                .collect();
            return write_xlsx("总结算书", &["单号", "状态", "总金额", "核减金额", "文号", "备注"], &data)
                .map_err(DomainError::Storage);
        }
        if let Some(cid) = kind.strip_prefix("FACTORING_XLSX:") {
            let rows = sqlx::query(
                "SELECT seq_no, settlement_month, financing_amount, actual_receipt, financing_interest, handling_fee, total_cost, remark FROM factoring_costs WHERE contract_id = ? AND deleted = 0 ORDER BY seq_no ASC",
            )
            .bind(cid)
            .fetch_all(&self.pool)
            .await
            .unwrap_or_default();
            let data: Vec<Vec<String>> = rows
                .into_iter()
                .map(|r| {
                    vec![
                        r.try_get::<i64, _>("seq_no").unwrap_or(0).to_string(),
                        r.try_get::<Option<String>, _>("settlement_month").ok().flatten().unwrap_or_default(),
                        calc_round2(r.try_get::<Option<f64>, _>("financing_amount").ok().flatten()).to_string(),
                        calc_round2(r.try_get::<Option<f64>, _>("actual_receipt").ok().flatten()).to_string(),
                        calc_round2(r.try_get::<Option<f64>, _>("financing_interest").ok().flatten()).to_string(),
                        calc_round2(r.try_get::<Option<f64>, _>("handling_fee").ok().flatten()).to_string(),
                        calc_round2(r.try_get::<Option<f64>, _>("total_cost").ok().flatten()).to_string(),
                        r.try_get::<Option<String>, _>("remark").ok().flatten().unwrap_or_default(),
                    ]
                })
                .collect();
            return write_xlsx(
                "保理费用",
                &["序号", "账期", "融资金额", "实收金额", "融资利息", "手续费", "总费用", "备注"],
                &data,
            )
            .map_err(DomainError::Storage);
        }
        if let Some(cid) = kind.strip_prefix("OVERDUE_XLSX:") {
            let rows = sqlx::query(
                "SELECT settlement_month, period_seq, payable_amount, overdue_days, overdue_interest, waived, remark FROM overdue_payables WHERE contract_id = ? AND deleted = 0 ORDER BY settlement_month ASC, period_seq ASC",
            )
            .bind(cid)
            .fetch_all(&self.pool)
            .await
            .unwrap_or_default();
            let data: Vec<Vec<String>> = rows
                .into_iter()
                .map(|r| {
                    vec![
                        r.try_get::<String, _>("settlement_month").unwrap_or_default(),
                        r.try_get::<i64, _>("period_seq").unwrap_or(1).to_string(),
                        calc_round2(r.try_get::<Option<f64>, _>("payable_amount").ok().flatten()).to_string(),
                        r.try_get::<Option<i64>, _>("overdue_days").ok().flatten().unwrap_or(0).to_string(),
                        calc_round2(r.try_get::<Option<f64>, _>("overdue_interest").ok().flatten()).to_string(),
                        if r.try_get::<i64, _>("waived").unwrap_or(0) != 0 { "已减免".into() } else { "未减免".into() },
                        r.try_get::<Option<String>, _>("remark").ok().flatten().unwrap_or_default(),
                    ]
                })
                .collect();
            return write_xlsx(
                "逾期利息",
                &["账期", "期数", "应付金额", "逾期天数", "逾期利息", "减免状态", "备注"],
                &data,
            )
            .map_err(DomainError::Storage);
        }

        match kind {
            "CONTRACT_XLSX" => {
                let rows = sqlx::query(
                    "SELECT COALESCE(code, contract_code, '') AS code, name, status, COALESCE(amount, contract_amount, 0) AS amount FROM contracts WHERE project_id = ? AND deleted = 0",
                )
                .bind(project_id)
                .fetch_all(&self.pool)
                .await
                .unwrap_or_default();
                let data: Vec<Vec<String>> = rows
                    .into_iter()
                    .map(|r| {
                        vec![
                            r.try_get::<String, _>("code").unwrap_or_default(),
                            r.try_get::<String, _>("name").unwrap_or_default(),
                            r.try_get::<Option<String>, _>("status").ok().flatten().unwrap_or_default(),
                            calc_round2(Some(r.try_get::<f64, _>("amount").unwrap_or(0.0))).to_string(),
                        ]
                    })
                    .collect();
                write_xlsx("合同台账", &["合同编号", "合同名称", "状态", "合同金额"], &data)
                    .map_err(DomainError::Storage)
            }
            "SETTLE_LEDGER_XLSX" => {
                let rows = sqlx::query(
                    "SELECT settle_month, month_settle_amount, month_invoice_amount, cum_purchase_amount, remark FROM settlement_ledgers WHERE project_id = ? AND deleted = 0",
                )
                .bind(project_id)
                .fetch_all(&self.pool)
                .await
                .unwrap_or_default();
                let data: Vec<Vec<String>> = rows
                    .into_iter()
                    .map(|r| {
                        vec![
                            r.try_get::<Option<String>, _>("settle_month").ok().flatten().unwrap_or_default(),
                            calc_round2(r.try_get::<Option<f64>, _>("month_settle_amount").ok().flatten()).to_string(),
                            calc_round2(r.try_get::<Option<f64>, _>("month_invoice_amount").ok().flatten()).to_string(),
                            calc_round2(r.try_get::<Option<f64>, _>("cum_purchase_amount").ok().flatten()).to_string(),
                            r.try_get::<Option<String>, _>("remark").ok().flatten().unwrap_or_default(),
                        ]
                    })
                    .collect();
                write_xlsx("结算台账", &["结算月份", "本月结算金额", "本月开票金额", "累计采购金额", "备注"], &data)
                    .map_err(DomainError::Storage)
            }
            "DAILY_REPORT_XLSX" => {
                let rows = sqlx::query(
                    "SELECT material_name, spec, unit, settle_qty, amount_after_tax, confirm_status_code FROM daily_reports WHERE project_id = ? AND deleted = 0",
                )
                .bind(project_id)
                .fetch_all(&self.pool)
                .await
                .unwrap_or_default();
                let data: Vec<Vec<String>> = rows
                    .into_iter()
                    .map(|r| {
                        vec![
                            r.try_get::<Option<String>, _>("material_name").ok().flatten().unwrap_or_default(),
                            r.try_get::<Option<String>, _>("spec").ok().flatten().unwrap_or_default(),
                            r.try_get::<Option<String>, _>("unit").ok().flatten().unwrap_or_default(),
                            calc_round2(r.try_get::<Option<f64>, _>("settle_qty").ok().flatten()).to_string(),
                            calc_round2(r.try_get::<Option<f64>, _>("amount_after_tax").ok().flatten()).to_string(),
                            r.try_get::<Option<String>, _>("confirm_status_code").ok().flatten().unwrap_or_default(),
                        ]
                    })
                    .collect();
                write_xlsx("总日报", &["物资名称", "规格型号", "单位", "数量", "含税金额", "确认状态"], &data)
                    .map_err(DomainError::Storage)
            }
            "ASSET_XLSX" => self.export_assets_xlsx(project_id).await,
            "PAYMENT_XLSX" => {
                let rows = sqlx::query(
                    "SELECT pay_month, amount, method_code, status_code, remark FROM payment_records WHERE project_id = ? AND deleted = 0",
                )
                .bind(project_id)
                .fetch_all(&self.pool)
                .await
                .unwrap_or_default();
                let data: Vec<Vec<String>> = rows
                    .into_iter()
                    .map(|r| {
                        vec![
                            r.try_get::<Option<String>, _>("pay_month").ok().flatten().unwrap_or_default(),
                            calc_round2(r.try_get::<Option<f64>, _>("amount").ok().flatten()).to_string(),
                            r.try_get::<Option<String>, _>("method_code").ok().flatten().unwrap_or_default(),
                            r.try_get::<Option<String>, _>("status_code").ok().flatten().unwrap_or_default(),
                            r.try_get::<Option<String>, _>("remark").ok().flatten().unwrap_or_default(),
                        ]
                    })
                    .collect();
                write_xlsx("付款台账", &["付款月份", "付款金额", "付款方式", "状态", "备注"], &data)
                    .map_err(DomainError::Storage)
            }
            "INVOICE_XLSX" => {
                let rows = sqlx::query(
                    "SELECT invoice_code, invoice_no, type_code, issuer, amount_before_tax, amount_with_tax, status_code FROM invoices WHERE project_id = ? AND deleted = 0",
                )
                .bind(project_id)
                .fetch_all(&self.pool)
                .await
                .unwrap_or_default();
                let data: Vec<Vec<String>> = rows
                    .into_iter()
                    .map(|r| {
                        vec![
                            r.try_get::<Option<String>, _>("invoice_code").ok().flatten().unwrap_or_default(),
                            r.try_get::<Option<String>, _>("invoice_no").ok().flatten().unwrap_or_default(),
                            r.try_get::<Option<String>, _>("type_code").ok().flatten().unwrap_or_default(),
                            r.try_get::<Option<String>, _>("issuer").ok().flatten().unwrap_or_default(),
                            calc_round2(r.try_get::<Option<f64>, _>("amount_before_tax").ok().flatten()).to_string(),
                            calc_round2(r.try_get::<Option<f64>, _>("amount_with_tax").ok().flatten()).to_string(),
                            r.try_get::<Option<String>, _>("status_code").ok().flatten().unwrap_or_default(),
                        ]
                    })
                    .collect();
                write_xlsx("发票台账", &["发票代码", "发票号码", "发票类型", "开票方", "不含税金额", "含税金额", "状态"], &data)
                    .map_err(DomainError::Storage)
            }
            "LABOR_XLSX" => self.export_labor_xlsx(project_id).await,
            "REPAYMENT_XLSX" => {
                let rows = sqlx::query(
                    "SELECT code, material, settle_amount, agreed_debt_amount, paid_before_sign, paid_after_sign, overdue_unpaid, remark FROM repayment_agreements WHERE project_id = ? AND deleted = 0",
                )
                .bind(project_id)
                .fetch_all(&self.pool)
                .await
                .unwrap_or_default();
                let data: Vec<Vec<String>> = rows
                    .into_iter()
                    .map(|r| {
                        vec![
                            r.try_get::<String, _>("code").unwrap_or_default(),
                            r.try_get::<Option<String>, _>("material").ok().flatten().unwrap_or_default(),
                            calc_round2(r.try_get::<Option<f64>, _>("settle_amount").ok().flatten()).to_string(),
                            calc_round2(r.try_get::<Option<f64>, _>("agreed_debt_amount").ok().flatten()).to_string(),
                            calc_round2(r.try_get::<Option<f64>, _>("paid_before_sign").ok().flatten()).to_string(),
                            calc_round2(r.try_get::<Option<f64>, _>("paid_after_sign").ok().flatten()).to_string(),
                            calc_round2(r.try_get::<Option<f64>, _>("overdue_unpaid").ok().flatten()).to_string(),
                            r.try_get::<Option<String>, _>("remark").ok().flatten().unwrap_or_default(),
                        ]
                    })
                    .collect();
                write_xlsx(
                    "还款协议",
                    &["协议编号", "物资名称", "结算金额", "协议债务金额", "签前已付", "签后已付", "逾期未付", "备注"],
                    &data,
                )
                .map_err(DomainError::Storage)
            }
            _ => Err(DomainError::NotFound("未知归档文件类型".into())),
        }
    }

    pub async fn archive_entries(&self, project_id: &str) -> DomainResult<Value> {
        let (root, entries) = self.collect_archive_entries(project_id, None).await?;
        let mut by_key: BTreeMap<&str, Vec<&ArchiveEntry>> = BTreeMap::new();
        for e in &entries {
            by_key.entry(e.category_key.as_str()).or_default().push(e);
        }
        let groups: Vec<Value> = ARCHIVE_CATEGORIES
            .iter()
            .map(|cat| {
                let items = by_key.get(cat.key).map(|v| v.as_slice()).unwrap_or(&[]);
                json!({
                    "key": cat.key,
                    "dir": cat.dir,
                    "label": cat.label,
                    "sourceModule": cat.source_module,
                    "count": items.len(),
                    "items": items.iter().map(|i| json!({
                        "fileName": i.file_name,
                        "zipPath": i.zip_path,
                    })).collect::<Vec<_>>(),
                })
            })
            .collect();

        Ok(json!({
            "projectRoot": root,
            "total": entries.len(),
            "groups": groups,
            "manifest": {
                "name": "_归档清单.xlsx",
                "note": "包根附带，列出每个文件的目录/名称/来源模块/大小",
            },
        }))
    }

    pub async fn archive_map(&self, project_id: &str) -> DomainResult<Value> {
        let (root, entries) = self.collect_archive_entries(project_id, None).await?;
        let tree = build_archive_tree(&entries, &root);
        Ok(json!({
            "projectRoot": root,
            "total": entries.len(),
            "root": tree,
        }))
    }

    pub async fn archive_read_file(
        &self,
        project_id: &str,
        zip_path: &str,
    ) -> DomainResult<(Vec<u8>, String, String)> {
        let (_root, entries) = self.collect_archive_entries(project_id, None).await?;
        let hit = entries
            .into_iter()
            .find(|e| e.zip_path == zip_path || e.file_name == zip_path)
            .ok_or_else(|| DomainError::NotFound("文件不存在".into()))?;
        if let Some(kind) = hit.generated_kind {
            let bytes = self.render_generated_archive_xlsx(project_id, &kind).await?;
            return Ok((
                bytes,
                hit.file_name,
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet".into(),
            ));
        }
        let sk = hit
            .storage_key
            .ok_or_else(|| DomainError::NotFound("文件不存在".into()))?;
        if !is_safe_storage_key(&sk) {
            return Err(DomainError::BadRequest("非法存储键".into()));
        }
        let abs = safe_join(&self.files_dir, &sk)
            .ok_or_else(|| DomainError::BadRequest("非法存储键".into()))?;
        let data = tokio::fs::read(&abs)
            .await
            .map_err(|_| DomainError::NotFound("文件不存在或已被清理".into()))?;
        let ct = super::content_type_for_key(&sk).to_string();
        Ok((data, hit.file_name, ct))
    }

    pub async fn archive_download_zip(
        &self,
        project_id: &str,
        scope: Option<&str>,
        user_id: &str,
    ) -> DomainResult<(Vec<u8>, String)> {
        let scope_norm = scope.map(|s| s.trim()).filter(|s| !s.is_empty());
        let only_key = match scope_norm {
            None => None,
            Some(s) if s.eq_ignore_ascii_case("all") => None,
            Some(s) => {
                let cat = ARCHIVE_CATEGORIES
                    .iter()
                    .find(|c| c.key.eq_ignore_ascii_case(s))
                    .ok_or_else(|| DomainError::NotFound(format!("未知的归档目录：{}", s)))?;
                Some(cat.key)
            }
        };

        let (root, entries) = self.collect_archive_entries(project_id, only_key).await?;

        let mut zip_entries: Vec<ZipEntryInput> = Vec::new();
        let mut manifest_rows: Vec<Vec<String>> = Vec::new();
        let mut total_bytes = 0usize;

        for e in entries {
            let bytes_opt = if let Some(ref kind) = e.generated_kind {
                self.render_generated_archive_xlsx(project_id, kind).await.ok()
            } else if let Some(ref sk) = e.storage_key {
                if let Some(p) = safe_join(&self.files_dir, sk) {
                    tokio::fs::read(p).await.ok()
                } else {
                    None
                }
            } else {
                None
            };
            if let Some(bytes) = bytes_opt {
                if total_bytes + bytes.len() > MAX_ARCHIVE_BYTES {
                    return Err(DomainError::BadRequest(
                        "归档包超过 500MB 上限，请按分类分批导出".into(),
                    ));
                }
                total_bytes += bytes.len();
                manifest_rows.push(vec![
                    e.category_dir.clone(),
                    e.file_name.clone(),
                    e.source_module.clone(),
                    bytes.len().to_string(),
                ]);
                zip_entries.push(ZipEntryInput {
                    path: e.zip_path,
                    data: bytes,
                });
            }
        }

        let manifest_xlsx = write_xlsx(
            "归档清单",
            &["目录", "文件名", "来源模块", "大小(字节)"],
            &manifest_rows,
        )
        .map_err(DomainError::Storage)?;
        zip_entries.push(ZipEntryInput {
            path: format!("{}/_归档清单.xlsx", root),
            data: manifest_xlsx,
        });

        let zip_bytes = write_zip_bytes(&zip_entries).map_err(DomainError::Storage)?;
        let log_id = Uuid::new_v4().simple().to_string();
        let _ = sqlx::query(
            "INSERT INTO archive_logs (id, table_name, from_date, to_date, rows, file_path, created_by, created_at) VALUES (?, 'project_archive', NULL, NULL, ?, ?, ?, ?)",
        )
        .bind(&log_id)
        .bind(zip_entries.len() as i64)
        .bind(format!("{}_项目归档.zip", root))
        .bind(user_id)
        .bind(now_ms())
        .execute(&self.pool)
        .await;

        Ok((zip_bytes, format!("{}_项目归档.zip", root)))
    }
}
