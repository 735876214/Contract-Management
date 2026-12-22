//! 存储无关的 Repository 端口：SQLite（桌面本地）与 PostgreSQL（云端）各自实现。

pub mod batch1;
pub use batch1::*;
pub mod batch2;
pub use batch2::*;
pub mod batch3;
pub use batch3::*;
pub mod batch4;
pub use batch4::*;
pub mod batch5;
pub use batch5::*;

use crate::entities::{Contract, FileAsset, Project, Supplier};
use crate::errors::DomainResult;
use std::future::Future;

pub trait ProjectRepo: Send + Sync {
    fn list(&self, keyword: Option<&str>, page: u32, page_size: u32)
        -> impl Future<Output = DomainResult<(Vec<Project>, i64)>> + Send;
    fn get(&self, id: &str) -> impl Future<Output = DomainResult<Option<Project>>> + Send;
}

pub trait SupplierRepo: Send + Sync {
    fn list(&self, keyword: Option<&str>, page: u32, page_size: u32)
        -> impl Future<Output = DomainResult<(Vec<Supplier>, i64)>> + Send;
    fn get(&self, id: &str) -> impl Future<Output = DomainResult<Option<Supplier>>> + Send;
}

pub trait ContractRepo: Send + Sync {
    fn list(&self, project_id: &str, keyword: Option<&str>, page: u32, page_size: u32)
        -> impl Future<Output = DomainResult<(Vec<Contract>, i64)>> + Send;
    fn get(&self, project_id: &str, id: &str) -> impl Future<Output = DomainResult<Option<Contract>>> + Send;
}

pub trait FileRepo: Send + Sync {
    fn get(&self, storage_key: &str) -> impl Future<Output = DomainResult<Option<FileAsset>>> + Send;
}
