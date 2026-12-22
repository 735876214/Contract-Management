//! Batch 1 存储无关 Repository 端口（SQLite 本地模式与 PostgreSQL 云端模式共用接口）。

use crate::entities::{
    ContractMaterial, DictItem, DictOption, DictType, LoginLog, MaterialBase, OperationLog,
    OtherProject, Permission, Role, Subcontractor, SysParam, UserView,
};
use crate::errors::DomainResult;
use serde_json::Value;
use std::future::Future;

pub trait DictRepo: Send + Sync {
    fn list_types(
        &self,
        keyword: Option<&str>,
        status: Option<i64>,
        page: u32,
        page_size: u32,
    ) -> impl Future<Output = DomainResult<(Vec<DictType>, i64)>> + Send;

    fn create_type(&self, input: &Value) -> impl Future<Output = DomainResult<DictType>> + Send;

    fn update_type(
        &self,
        id: &str,
        input: &Value,
    ) -> impl Future<Output = DomainResult<DictType>> + Send;

    fn remove_type(&self, id: &str) -> impl Future<Output = DomainResult<bool>> + Send;

    fn list_items(
        &self,
        type_code: Option<&str>,
        keyword: Option<&str>,
        status: Option<i64>,
    ) -> impl Future<Output = DomainResult<Vec<DictItem>>> + Send;

    fn options(
        &self,
        type_code: &str,
        ext_value: Option<&str>,
    ) -> impl Future<Output = DomainResult<Vec<DictOption>>> + Send;

    fn create_item(&self, input: &Value) -> impl Future<Output = DomainResult<DictItem>> + Send;

    fn update_item(
        &self,
        id: &str,
        input: &Value,
    ) -> impl Future<Output = DomainResult<DictItem>> + Send;

    fn remove_item(&self, id: &str) -> impl Future<Output = DomainResult<bool>> + Send;

    fn toggle_item(&self, id: &str) -> impl Future<Output = DomainResult<DictItem>> + Send;

    fn sort_items(
        &self,
        type_code: &str,
        ids: &[String],
    ) -> impl Future<Output = DomainResult<bool>> + Send;
}

pub trait MaterialRepo: Send + Sync {
    fn list_bases(
        &self,
        keyword: Option<&str>,
        category_level1: Option<&str>,
        category_level2: Option<&str>,
        status: Option<i64>,
        page: u32,
        page_size: u32,
    ) -> impl Future<Output = DomainResult<(Vec<MaterialBase>, i64)>> + Send;

    fn base_options(
        &self,
        keyword: Option<&str>,
    ) -> impl Future<Output = DomainResult<Vec<MaterialBase>>> + Send;

    fn create_base(&self, input: &Value) -> impl Future<Output = DomainResult<MaterialBase>> + Send;

    fn update_base(
        &self,
        id: &str,
        input: &Value,
    ) -> impl Future<Output = DomainResult<MaterialBase>> + Send;

    fn toggle_base(&self, id: &str) -> impl Future<Output = DomainResult<MaterialBase>> + Send;

    fn remove_base(&self, id: &str) -> impl Future<Output = DomainResult<bool>> + Send;

    fn list_contract_materials(
        &self,
        contract_id: &str,
        project_id: Option<&str>,
    ) -> impl Future<Output = DomainResult<Vec<ContractMaterial>>> + Send;

    fn create_contract_material(
        &self,
        input: &Value,
        project_id: Option<&str>,
    ) -> impl Future<Output = DomainResult<ContractMaterial>> + Send;

    fn update_contract_material(
        &self,
        id: &str,
        input: &Value,
        project_id: Option<&str>,
    ) -> impl Future<Output = DomainResult<ContractMaterial>> + Send;

    fn remove_contract_material(
        &self,
        id: &str,
        project_id: Option<&str>,
    ) -> impl Future<Output = DomainResult<bool>> + Send;
}

pub trait SubcontractorRepo: Send + Sync {
    fn list(
        &self,
        project_id: Option<&str>,
        keyword: Option<&str>,
        status: Option<i64>,
        page: u32,
        page_size: u32,
    ) -> impl Future<Output = DomainResult<(Vec<Subcontractor>, i64)>> + Send;

    fn options(
        &self,
        project_id: Option<&str>,
        keyword: Option<&str>,
    ) -> impl Future<Output = DomainResult<Vec<Subcontractor>>> + Send;

    fn get(
        &self,
        id: &str,
        project_id: Option<&str>,
    ) -> impl Future<Output = DomainResult<Option<Subcontractor>>> + Send;

    fn create(
        &self,
        input: &Value,
        project_id: Option<&str>,
    ) -> impl Future<Output = DomainResult<Subcontractor>> + Send;

    fn update(
        &self,
        id: &str,
        input: &Value,
        project_id: Option<&str>,
    ) -> impl Future<Output = DomainResult<Subcontractor>> + Send;

    fn toggle(
        &self,
        id: &str,
        project_id: Option<&str>,
    ) -> impl Future<Output = DomainResult<Subcontractor>> + Send;

    fn remove(
        &self,
        id: &str,
        project_id: Option<&str>,
    ) -> impl Future<Output = DomainResult<bool>> + Send;
}

pub trait OtherProjectRepo: Send + Sync {
    fn list(
        &self,
        project_id: Option<&str>,
        keyword: Option<&str>,
        status: Option<i64>,
        page: u32,
        page_size: u32,
    ) -> impl Future<Output = DomainResult<(Vec<OtherProject>, i64)>> + Send;

    fn options(
        &self,
        project_id: Option<&str>,
        keyword: Option<&str>,
    ) -> impl Future<Output = DomainResult<Vec<OtherProject>>> + Send;

    fn get(
        &self,
        id: &str,
        project_id: Option<&str>,
    ) -> impl Future<Output = DomainResult<Option<OtherProject>>> + Send;

    fn create(
        &self,
        input: &Value,
        project_id: Option<&str>,
    ) -> impl Future<Output = DomainResult<OtherProject>> + Send;

    fn update(
        &self,
        id: &str,
        input: &Value,
        project_id: Option<&str>,
    ) -> impl Future<Output = DomainResult<OtherProject>> + Send;

    fn toggle(
        &self,
        id: &str,
        project_id: Option<&str>,
    ) -> impl Future<Output = DomainResult<OtherProject>> + Send;

    fn remove(
        &self,
        id: &str,
        project_id: Option<&str>,
    ) -> impl Future<Output = DomainResult<bool>> + Send;
}

pub trait SystemRepo: Send + Sync {
    fn list_users(
        &self,
        keyword: Option<&str>,
        status: Option<i64>,
        page: u32,
        page_size: u32,
    ) -> impl Future<Output = DomainResult<(Vec<UserView>, i64)>> + Send;

    fn create_user(&self, input: &Value, operator_is_super_admin: bool) -> impl Future<Output = DomainResult<UserView>> + Send;

    fn update_user(
        &self,
        id: &str,
        input: &Value,
        operator_is_super_admin: bool,
    ) -> impl Future<Output = DomainResult<UserView>> + Send;

    fn remove_user(
        &self,
        id: &str,
        operator_is_super_admin: bool,
    ) -> impl Future<Output = DomainResult<bool>> + Send;

    fn reset_password(
        &self,
        id: &str,
        password: &str,
        operator_is_super_admin: bool,
    ) -> impl Future<Output = DomainResult<UserView>> + Send;

    fn list_roles(&self) -> impl Future<Output = DomainResult<Vec<Role>>> + Send;

    fn create_role(&self, input: &Value) -> impl Future<Output = DomainResult<Role>> + Send;

    fn update_role(&self, id: &str, input: &Value) -> impl Future<Output = DomainResult<Role>> + Send;

    fn remove_role(&self, id: &str) -> impl Future<Output = DomainResult<bool>> + Send;

    fn list_permissions(&self) -> impl Future<Output = DomainResult<Vec<Permission>>> + Send;

    fn list_params(&self) -> impl Future<Output = DomainResult<Vec<SysParam>>> + Send;

    fn save_params(&self, items: &[Value]) -> impl Future<Output = DomainResult<Vec<SysParam>>> + Send;

    fn list_operation_logs(
        &self,
        filters: &Value,
        page: u32,
        page_size: u32,
    ) -> impl Future<Output = DomainResult<(Vec<OperationLog>, i64)>> + Send;

    fn list_login_logs(
        &self,
        keyword: Option<&str>,
        page: u32,
        page_size: u32,
    ) -> impl Future<Output = DomainResult<(Vec<LoginLog>, i64)>> + Send;
}
