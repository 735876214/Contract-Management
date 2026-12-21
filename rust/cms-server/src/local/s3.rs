//! 兼容层：S3 客户端已抽离到跨平台 crate `cms-s3`（供 Windows/macOS/HarmonyOS 复用）。
pub use cms_s3::*;
