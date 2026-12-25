use std::fs;
use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());

    // 1. 内嵌 Prisma 迁移目录（已随 cms-storage 一起入库，脱离原 TS server/ 目录独立存在）：
    // cms-storage/prisma-migrations/<name>/migration.sql
    let local_vendor = manifest.join("prisma-migrations");
    let fallback_ts = manifest.join("../../server/prisma/migrations");
    let prisma_dir = if local_vendor.exists() { local_vendor } else { fallback_ts };
    println!("cargo:rerun-if-changed={}", prisma_dir.display());
    let mut prisma_files: Vec<(String, PathBuf)> = Vec::new();
    if prisma_dir.exists() {
        for entry in fs::read_dir(&prisma_dir).unwrap().flatten() {
            let dir = entry.path();
            if dir.is_dir() {
                let sql = dir.join("migration.sql");
                if sql.exists() {
                    let name = dir.file_name().unwrap().to_string_lossy().to_string();
                    prisma_files.push((name, sql));
                }
            }
        }
    }
    prisma_files.sort_by(|a, b| a.0.cmp(&b.0));

    // 2. CMS 自有增量迁移目录：cms-storage/migrations/<name>.sql
    let own_dir = manifest.join("migrations");
    println!("cargo:rerun-if-changed={}", own_dir.display());
    let mut own_files: Vec<(String, PathBuf)> = Vec::new();
    if own_dir.exists() {
        for entry in fs::read_dir(&own_dir).unwrap().flatten() {
            let p = entry.path();
            if p.extension().and_then(|s| s.to_str()) == Some("sql") {
                let name = p.file_stem().unwrap().to_string_lossy().to_string();
                own_files.push((name, p));
            }
        }
    }
    own_files.sort_by(|a, b| a.0.cmp(&b.0));

    let mut code = String::from("pub static PRISMA_MIGRATIONS: &[(&str, &str)] = &[\n");
    for (name, path) in &prisma_files {
        let path_lit = format!("{:?}", path.to_string_lossy().replace('\\', "/"));
        code.push_str(&format!("    ({:?}, include_str!({})),\n", name, path_lit));
    }
    code.push_str("];\n\npub static CMS_MIGRATIONS: &[(&str, &str)] = &[\n");
    for (name, path) in &own_files {
        let path_lit = format!("{:?}", path.to_string_lossy().replace('\\', "/"));
        code.push_str(&format!("    ({:?}, include_str!({})),\n", name, path_lit));
    }
    code.push_str("];\n");

    fs::write(out_dir.join("embedded_migrations.rs"), code).unwrap();
}
