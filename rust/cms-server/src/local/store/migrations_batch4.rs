//! Batch 4 SQLite 表结构迁移与升级脚本：
//! - 升级 `projects` / `suppliers` / `users` / `contracts` 列（`ensure_column` 幂等追加）
//! - 迁移 `suppliers.status` 历史文本（"ACTIVE"/"DISABLED" → 1/0）
//! - 创建 Batch 4 全部 30+ 张业务表及关联读取所需基表（`IF NOT EXISTS`）
//! - 初始化默认项目成员与基础字典/权限种子（幂等 `INSERT OR IGNORE`）

use super::*;

impl LocalStore {
    pub async fn migrate_batch4(&self) -> DomainResult<()> {
        // 1. 升级 projects（全量 21+ 字段）
        for (col, def) in [
            ("code_abbr", "TEXT"),
            ("branch_company", "TEXT"),
            ("branch_company_abbr", "TEXT"),
            ("undertaker", "TEXT"),
            ("package_leader", "TEXT"),
            ("project_manager", "TEXT"),
            ("industry_type", "TEXT"),
            ("province_city", "TEXT"),
            ("site_location", "TEXT"),
            ("project_address", "TEXT"),
            ("material_origin", "TEXT"),
            ("settlement_start_date", "INTEGER"),
            ("start_date", "INTEGER"),
            ("end_date", "INTEGER"),
            ("manager_id", "TEXT"),
        ] {
            self.ensure_column("projects", col, def).await?;
        }
        let _ = sqlx::query(
            "CREATE UNIQUE INDEX IF NOT EXISTS idx_projects_code_abbr ON projects(code_abbr) WHERE code_abbr IS NOT NULL AND code_abbr <> ''",
        )
        .execute(&self.pool)
        .await;

        // 2. 升级 suppliers（17 字段 + 历史 status 文本回填）
        for (col, def) in [
            ("legal_phone", "TEXT"),
            ("contract_auth_person", "TEXT"),
            ("contract_auth_phone", "TEXT"),
            ("contract_auth_id_no", "TEXT"),
            ("contact_email", "TEXT"),
            ("bank_name", "TEXT"),
            ("bank_account", "TEXT"),
            ("address", "TEXT"),
            ("remark", "TEXT"),
            ("project_id", "TEXT"),
        ] {
            self.ensure_column("suppliers", col, def).await?;
        }
        sqlx::query(
            "UPDATE suppliers SET status = CASE WHEN status IN ('DISABLED', '0') THEN 0 ELSE 1 END WHERE typeof(status) = 'text'",
        )
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        // 3. 升级 users
        for (col, def) in [
            ("phone", "TEXT"),
            ("email", "TEXT"),
            ("last_login_at", "INTEGER"),
        ] {
            self.ensure_column("users", col, def).await?;
        }

        // 4. 升级 contracts（兼容 Batch 2 字段，确保采购/看板/归档/离线/文件归属查询可用）
        for (col, def) in [
            ("code", "TEXT"),
            ("type_code", "TEXT"),
            ("sub_type_code", "TEXT"),
            ("amount", "REAL"),
            ("tax_rate_pct", "REAL"),
            ("payment_method_code", "TEXT"),
            ("is_framework", "TEXT"),
            ("is_supplement", "TEXT"),
            ("parent_contract_id", "TEXT"),
            ("year_seq", "TEXT"),
            ("code_abbr_used", "TEXT"),
            ("supplement_seq", "INTEGER"),
            ("supplement_type_code", "TEXT"),
            ("change_amount", "REAL"),
            ("change_qty", "REAL"),
            ("exec_status", "TEXT"),
            ("template_id", "TEXT"),
            ("form_data", "TEXT"),
            ("material_description", "TEXT"),
            ("technical_clause_id", "TEXT"),
            ("quality_clause_id", "TEXT"),
            ("payment_clause_id", "TEXT"),
            ("acceptance_clause_id", "TEXT"),
            ("signed_file_path", "TEXT"),
            ("signed_file_name", "TEXT"),
            ("signed_date", "INTEGER"),
            ("signed_remark", "TEXT"),
            ("signed_at", "INTEGER"),
            ("supplier_snapshot", "TEXT"),
            ("task_id", "TEXT"),
            ("archived_at", "INTEGER"),
            ("archived_by", "TEXT"),
            ("created_by", "TEXT"),
        ] {
            self.ensure_column("contracts", col, def).await?;
        }

        // 4b. 升级 labor_auth_ledgers（兼容 Batch 2 预先创建的精简表）
        for (col, def) in [
            ("id_card_front", "TEXT"),
            ("id_card_back", "TEXT"),
            ("signature_screenshot", "TEXT"),
            ("signed_auth_file", "TEXT"),
            ("auth_start_date", "INTEGER"),
            ("auth_end_date", "INTEGER"),
            ("created_by", "TEXT"),
        ] {
            self.ensure_column("labor_auth_ledgers", col, def).await?;
        }

        // 5. 创建 Batch 4 全部表及跨模块依赖基表
        self.pool
            .execute(
                r#"
                CREATE TABLE IF NOT EXISTS project_members (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    user_id TEXT NOT NULL,
                    role_code TEXT NOT NULL DEFAULT 'MEMBER',
                    created_at INTEGER NOT NULL,
                    UNIQUE(project_id, user_id)
                );
                CREATE INDEX IF NOT EXISTS idx_project_members_user ON project_members(user_id);

                CREATE TABLE IF NOT EXISTS roles (
                    id TEXT PRIMARY KEY,
                    code TEXT NOT NULL UNIQUE,
                    name TEXT NOT NULL,
                    remark TEXT,
                    status INTEGER NOT NULL DEFAULT 1,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS permissions (
                    id TEXT PRIMARY KEY,
                    code TEXT NOT NULL UNIQUE,
                    name TEXT NOT NULL,
                    module TEXT NOT NULL,
                    created_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS user_roles (
                    id TEXT PRIMARY KEY,
                    user_id TEXT NOT NULL,
                    role_id TEXT NOT NULL,
                    UNIQUE(user_id, role_id)
                );
                CREATE TABLE IF NOT EXISTS role_permissions (
                    id TEXT PRIMARY KEY,
                    role_id TEXT NOT NULL,
                    permission_id TEXT NOT NULL,
                    UNIQUE(role_id, permission_id)
                );
                CREATE TABLE IF NOT EXISTS sys_params (
                    id TEXT PRIMARY KEY,
                    key TEXT NOT NULL UNIQUE,
                    value TEXT,
                    remark TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS dict_types (
                    id TEXT PRIMARY KEY,
                    code TEXT NOT NULL UNIQUE,
                    name TEXT NOT NULL,
                    remark TEXT,
                    sort INTEGER NOT NULL DEFAULT 0,
                    status INTEGER NOT NULL DEFAULT 1,
                    is_system INTEGER NOT NULL DEFAULT 0,
                    scope TEXT NOT NULL DEFAULT 'GLOBAL',
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS dict_items (
                    id TEXT PRIMARY KEY,
                    type_code TEXT NOT NULL,
                    item_code TEXT NOT NULL,
                    item_name TEXT NOT NULL,
                    sort_order INTEGER NOT NULL DEFAULT 0,
                    status INTEGER NOT NULL DEFAULT 1,
                    color TEXT,
                    remark TEXT,
                    ext_field1 TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL,
                    UNIQUE(type_code, item_code)
                );
                CREATE TABLE IF NOT EXISTS operation_logs (
                    id TEXT PRIMARY KEY,
                    user_id TEXT,
                    username TEXT,
                    module TEXT,
                    action TEXT,
                    method TEXT,
                    url TEXT,
                    params TEXT,
                    ip TEXT,
                    before_data TEXT,
                    after_data TEXT,
                    result TEXT,
                    message TEXT,
                    duration INTEGER,
                    biz_type TEXT,
                    biz_id TEXT,
                    actor_tool TEXT,
                    request_id TEXT,
                    project_id TEXT,
                    import_file TEXT,
                    import_rows INTEGER,
                    success_count INTEGER,
                    fail_count INTEGER,
                    error_file_url TEXT,
                    created_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS login_logs (
                    id TEXT PRIMARY KEY,
                    user_id TEXT,
                    username TEXT,
                    ip TEXT,
                    user_agent TEXT,
                    result TEXT,
                    created_at INTEGER NOT NULL
                );

                -- 采购模板与版本
                CREATE TABLE IF NOT EXISTS procurement_templates (
                    id TEXT PRIMARY KEY,
                    project_id TEXT,
                    module_type TEXT NOT NULL UNIQUE,
                    template_name TEXT NOT NULL,
                    content TEXT NOT NULL,
                    variables TEXT,
                    tags TEXT,
                    status INTEGER NOT NULL DEFAULT 1,
                    version INTEGER NOT NULL DEFAULT 1,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS procurement_template_versions (
                    id TEXT PRIMARY KEY,
                    template_id TEXT NOT NULL,
                    template_name TEXT NOT NULL,
                    content TEXT NOT NULL,
                    variables TEXT,
                    tags TEXT,
                    version INTEGER NOT NULL,
                    operator TEXT,
                    created_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_ptv_tpl ON procurement_template_versions(template_id);

                -- 采购任务及各阶段表
                CREATE TABLE IF NOT EXISTS procurement_tasks (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    task_no TEXT NOT NULL,
                    type TEXT NOT NULL,
                    content TEXT NOT NULL DEFAULT '',
                    purpose TEXT,
                    status TEXT NOT NULL DEFAULT 'NOT_STARTED',
                    stage INTEGER NOT NULL DEFAULT 0,
                    pre_meeting_required INTEGER NOT NULL DEFAULT 0,
                    total_list_id TEXT,
                    procurement_category TEXT,
                    tech_quality TEXT,
                    acceptance_method TEXT,
                    payment_method TEXT,
                    technical_clause_id TEXT,
                    quality_clause_id TEXT,
                    payment_clause_id TEXT,
                    acceptance_clause_id TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL DEFAULT 0,
                    updated_at INTEGER NOT NULL DEFAULT 0,
                    UNIQUE(project_id, task_no)
                );
                CREATE INDEX IF NOT EXISTS idx_proc_tasks_proj ON procurement_tasks(project_id, deleted);

                CREATE TABLE IF NOT EXISTS procurement_total_items (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    task_id TEXT NOT NULL,
                    material_base_id TEXT NOT NULL,
                    material_name TEXT NOT NULL,
                    spec TEXT NOT NULL,
                    unit TEXT NOT NULL,
                    qty REAL,
                    income_price REAL,
                    std_cost REAL,
                    market_price REAL,
                    info_price REAL,
                    plan_price REAL,
                    sort_order INTEGER NOT NULL DEFAULT 0,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_pti_task ON procurement_total_items(task_id);

                CREATE TABLE IF NOT EXISTS framework_explanations (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    task_id TEXT NOT NULL UNIQUE,
                    framework_intro TEXT,
                    negotiation TEXT,
                    inquiry_rows TEXT,
                    price_compare_rows TEXT,
                    execution TEXT,
                    cost_rows TEXT,
                    attachments TEXT,
                    reference_suppliers TEXT,
                    published_at INTEGER,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );

                CREATE TABLE IF NOT EXISTS pre_meeting_minutes (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    task_id TEXT NOT NULL UNIQUE,
                    meeting_time INTEGER,
                    content TEXT,
                    host TEXT,
                    attendees TEXT,
                    writer TEXT,
                    reviewer TEXT,
                    purchase_items TEXT,
                    tech_quality TEXT,
                    acceptance TEXT,
                    payment_terms TEXT,
                    cost_rows TEXT,
                    inquiry_sheets TEXT,
                    published_at INTEGER,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );

                CREATE TABLE IF NOT EXISTS procurement_notices (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    task_id TEXT NOT NULL UNIQUE,
                    procurement_no TEXT,
                    procurement_time INTEGER,
                    content TEXT,
                    tech_quality TEXT,
                    acceptance_method TEXT,
                    payment_method TEXT,
                    contacts TEXT,
                    contact_phones TEXT,
                    published_at INTEGER,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );

                CREATE TABLE IF NOT EXISTS procurement_documents (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    task_id TEXT NOT NULL UNIQUE,
                    procurement_time INTEGER,
                    response_deposit REAL,
                    quote_description TEXT,
                    published_at INTEGER,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );

                CREATE TABLE IF NOT EXISTS procurement_result_reports (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    task_id TEXT NOT NULL UNIQUE,
                    unit_count INTEGER,
                    open_time INTEGER,
                    open_place TEXT,
                    review_members TEXT,
                    approved_count INTEGER,
                    participant_count INTEGER,
                    abstain_count INTEGER,
                    valid_file_count INTEGER,
                    suppliers TEXT,
                    candidates TEXT,
                    published_at INTEGER,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );

                CREATE TABLE IF NOT EXISTS procurement_price_compares (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    task_id TEXT NOT NULL UNIQUE,
                    pricing_method TEXT,
                    benefit_analysis TEXT,
                    items TEXT,
                    published_at INTEGER,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );

                CREATE TABLE IF NOT EXISTS inspection_reports (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    unit_name TEXT NOT NULL,
                    inspection_time INTEGER,
                    inspection_place TEXT,
                    inspectors TEXT,
                    content TEXT,
                    conclusion TEXT,
                    photos TEXT,
                    published_at INTEGER,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );

                CREATE TABLE IF NOT EXISTS procurement_bidders (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    task_id TEXT NOT NULL,
                    supplier_id TEXT,
                    bidder_name TEXT NOT NULL,
                    seq INTEGER,
                    deposit_paid TEXT,
                    sealed TEXT,
                    passed_first TEXT,
                    first_pre_tax_total REAL,
                    first_tax REAL,
                    second_pre_tax_total REAL,
                    second_tax REAL,
                    final_pre_tax_total REAL,
                    status TEXT NOT NULL DEFAULT 'SUBMITTED',
                    bid_file_url TEXT,
                    remark TEXT,
                    created_by TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL,
                    UNIQUE(task_id, bidder_name)
                );

                CREATE TABLE IF NOT EXISTS procurement_evaluations (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    task_id TEXT NOT NULL,
                    bidder_id TEXT NOT NULL,
                    evaluator TEXT NOT NULL,
                    score REAL,
                    rank INTEGER,
                    conclusion TEXT,
                    comment TEXT,
                    evaluated_at INTEGER,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );

                -- 合同模板 / 单据模板 / 条款
                CREATE TABLE IF NOT EXISTS contract_templates (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    category_code TEXT,
                    tags TEXT,
                    status INTEGER NOT NULL DEFAULT 1,
                    version INTEGER NOT NULL DEFAULT 1,
                    content TEXT,
                    file_url TEXT,
                    file_name TEXT,
                    page_setup TEXT,
                    project_id TEXT,
                    parent_id TEXT,
                    created_by TEXT,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS template_variables (
                    id TEXT PRIMARY KEY,
                    template_id TEXT NOT NULL,
                    var_key TEXT NOT NULL,
                    var_label TEXT,
                    source_type TEXT NOT NULL DEFAULT 'MANUAL',
                    default_value TEXT,
                    created_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS clauses (
                    id TEXT PRIMARY KEY,
                    title TEXT NOT NULL,
                    content TEXT NOT NULL,
                    category_code TEXT,
                    type TEXT,
                    sort_order INTEGER NOT NULL DEFAULT 0,
                    status INTEGER NOT NULL DEFAULT 1,
                    created_by TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );

                -- 资产管理台账
                CREATE TABLE IF NOT EXISTS asset_ledgers (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    date INTEGER,
                    source_code TEXT,
                    category_l1_code TEXT,
                    category_focus_code TEXT,
                    name TEXT,
                    spec TEXT,
                    unit TEXT,
                    qty REAL,
                    price REAL,
                    total_amount REAL,
                    supplier_id TEXT,
                    receive_unit TEXT,
                    responsible TEXT,
                    in_use_qty REAL,
                    idle_qty REAL,
                    scrap_qty REAL,
                    lost_qty REAL,
                    in_use_amount REAL,
                    idle_amount REAL,
                    scrap_amount REAL,
                    lost_amount REAL,
                    remark TEXT,
                    turnover_count INTEGER,
                    original_price REAL,
                    original_total REAL,
                    transfer_out_price REAL,
                    transfer_out_amount REAL,
                    receipt_order_id TEXT,
                    receipt_detail_id TEXT UNIQUE,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_asset_ledgers_proj ON asset_ledgers(project_id, deleted);

                -- 分包授权台账
                CREATE TABLE IF NOT EXISTS labor_auth_ledgers (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    subcontractor_id TEXT,
                    subcontractor_name TEXT NOT NULL,
                    subcontract_content TEXT,
                    subcontract_id TEXT,
                    legal_person TEXT,
                    authorized_person TEXT,
                    authorized_person_id_no TEXT,
                    project_name TEXT,
                    id_card_front TEXT,
                    id_card_back TEXT,
                    signature_screenshot TEXT,
                    signed_auth_file TEXT,
                    auth_start_date INTEGER,
                    auth_end_date INTEGER,
                    status TEXT NOT NULL DEFAULT 'EDITING',
                    remark TEXT,
                    created_by TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_labor_auth_proj ON labor_auth_ledgers(project_id, deleted);

                -- 成本管理：分包领用单据 & 明细
                CREATE TABLE IF NOT EXISTS labor_receiving_docs (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    doc_no TEXT NOT NULL,
                    subcontractor_id TEXT NOT NULL,
                    subcontractor_name TEXT NOT NULL,
                    period TEXT NOT NULL,
                    contract_name TEXT,
                    status TEXT NOT NULL DEFAULT 'DRAFT',
                    remark TEXT,
                    created_by TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL,
                    UNIQUE(project_id, subcontractor_id, period),
                    UNIQUE(project_id, doc_no)
                );
                CREATE TABLE IF NOT EXISTS labor_receiving_summaries (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    doc_id TEXT NOT NULL,
                    subcontractor_id TEXT NOT NULL,
                    subcontractor_name TEXT NOT NULL,
                    period TEXT NOT NULL,
                    material_name TEXT NOT NULL,
                    spec TEXT NOT NULL DEFAULT '',
                    unit TEXT NOT NULL DEFAULT '',
                    unit_price REAL,
                    price_overridden INTEGER NOT NULL DEFAULT 0,
                    design_qty_cum REAL,
                    loss_rate REAL,
                    return_qty REAL,
                    stock_take_qty REAL,
                    remark TEXT,
                    created_by TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL,
                    UNIQUE(doc_id, material_name, spec, unit)
                );

                -- 成本管理：月度盈亏分析 & 明细
                CREATE TABLE IF NOT EXISTS monthly_profit_losses (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    period TEXT NOT NULL,
                    six_savings_amount REAL,
                    total_deduct_amount REAL,
                    remark TEXT,
                    created_by TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL,
                    UNIQUE(project_id, period)
                );
                CREATE TABLE IF NOT EXISTS monthly_profit_loss_details (
                    id TEXT PRIMARY KEY,
                    profit_loss_id TEXT NOT NULL,
                    sort_order INTEGER NOT NULL DEFAULT 0,
                    subcontractor_id TEXT,
                    labor_team_name TEXT NOT NULL,
                    owner TEXT,
                    material_name TEXT NOT NULL,
                    spec TEXT,
                    unit TEXT,
                    unit_price REAL,
                    entry_qty REAL,
                    design_qty REAL,
                    loss_rate REAL,
                    theory_use_qty REAL,
                    actual_use_qty REAL,
                    stock_qty REAL,
                    save_over_qty REAL,
                    save_over_amount REAL,
                    save_rate REAL,
                    deduct_amount REAL,
                    remark TEXT,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );

                -- 通知 / 导入任务 / 归档日志
                CREATE TABLE IF NOT EXISTS notifications (
                    id TEXT PRIMARY KEY,
                    user_id TEXT,
                    title TEXT NOT NULL,
                    content TEXT,
                    type TEXT NOT NULL DEFAULT 'SYSTEM',
                    biz_type TEXT,
                    biz_id TEXT,
                    project_id TEXT,
                    is_read INTEGER NOT NULL DEFAULT 0,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL DEFAULT 0
                );
                CREATE INDEX IF NOT EXISTS idx_notif_user_read ON notifications(user_id, is_read, created_at);

                CREATE TABLE IF NOT EXISTS import_tasks (
                    id TEXT PRIMARY KEY,
                    module TEXT NOT NULL,
                    module_name TEXT,
                    file_name TEXT,
                    total_rows INTEGER NOT NULL DEFAULT 0,
                    processed_rows INTEGER NOT NULL DEFAULT 0,
                    success_count INTEGER NOT NULL DEFAULT 0,
                    fail_count INTEGER NOT NULL DEFAULT 0,
                    status TEXT NOT NULL DEFAULT 'PENDING',
                    error_file_url TEXT,
                    message TEXT,
                    project_id TEXT,
                    user_id TEXT,
                    username TEXT,
                    started_at INTEGER,
                    finished_at INTEGER,
                    locked_at INTEGER,
                    dedupe_key TEXT,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );

                CREATE TABLE IF NOT EXISTS archive_logs (
                    id TEXT PRIMARY KEY,
                    table_name TEXT NOT NULL,
                    from_date INTEGER,
                    to_date INTEGER,
                    rows INTEGER NOT NULL DEFAULT 0,
                    file_path TEXT,
                    created_by TEXT,
                    created_at INTEGER NOT NULL
                );

                -- 离线同步：变更单 / 冲突链 / 冲突轮 / 占位锁
                CREATE TABLE IF NOT EXISTS change_intents (
                    id TEXT PRIMARY KEY,
                    device_id TEXT NOT NULL,
                    user_id TEXT NOT NULL,
                    username TEXT,
                    project_id TEXT NOT NULL,
                    entity_type TEXT NOT NULL,
                    entity_id TEXT NOT NULL,
                    op TEXT NOT NULL,
                    base_version INTEGER,
                    payload TEXT NOT NULL,
                    client_at INTEGER NOT NULL,
                    clock_offset_ms INTEGER NOT NULL DEFAULT 0,
                    clock_skew_known INTEGER NOT NULL DEFAULT 0,
                    received_at INTEGER NOT NULL,
                    idempotency_key TEXT NOT NULL UNIQUE,
                    status TEXT NOT NULL DEFAULT 'PENDING',
                    conflict_id TEXT,
                    result_version INTEGER,
                    group_id TEXT,
                    depends_on TEXT,
                    clock_suspicious INTEGER NOT NULL DEFAULT 0,
                    error_code TEXT,
                    message TEXT,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_ci_proj_status ON change_intents(project_id, status);
                CREATE INDEX IF NOT EXISTS idx_ci_device ON change_intents(device_id, client_at);

                CREATE TABLE IF NOT EXISTS conflict_chains (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    entity_type TEXT NOT NULL,
                    entity_id TEXT NOT NULL,
                    status TEXT NOT NULL DEFAULT 'OPEN',
                    conflict_type TEXT NOT NULL,
                    current_round INTEGER NOT NULL DEFAULT 1,
                    server_snapshot TEXT NOT NULL,
                    server_version INTEGER,
                    default_pick INTEGER,
                    resolved_by TEXT,
                    resolved_at INTEGER,
                    resolution TEXT,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_cc_proj_status ON conflict_chains(project_id, status);

                CREATE TABLE IF NOT EXISTS conflict_entries (
                    id TEXT PRIMARY KEY,
                    chain_id TEXT NOT NULL,
                    round INTEGER NOT NULL,
                    intent_id TEXT,
                    mine TEXT NOT NULL,
                    mine_user_id TEXT,
                    mine_username TEXT,
                    mine_client_at INTEGER NOT NULL,
                    theirs TEXT,
                    created_at INTEGER NOT NULL,
                    UNIQUE(chain_id, round)
                );

                CREATE TABLE IF NOT EXISTS edit_claims (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    entity_type TEXT NOT NULL,
                    entity_id TEXT NOT NULL,
                    holder_user_id TEXT NOT NULL,
                    holder_username TEXT,
                    holder_device_id TEXT,
                    claimed_at INTEGER NOT NULL,
                    last_heartbeat_at INTEGER NOT NULL,
                    expires_at INTEGER NOT NULL,
                    release_reason TEXT,
                    UNIQUE(entity_type, entity_id)
                );

                -- 跨模块只读/引用基表（确保独立分支运行时看板/归档/删除检查/成本/文件校验表均存在）
                CREATE TABLE IF NOT EXISTS material_bases (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    spec TEXT NOT NULL,
                    category_level1 TEXT,
                    category_level2 TEXT,
                    mdm_code TEXT,
                    dsc_code TEXT,
                    unit TEXT,
                    is_asset INTEGER NOT NULL DEFAULT 0,
                    is_safety_material INTEGER NOT NULL DEFAULT 0,
                    status INTEGER NOT NULL DEFAULT 1,
                    remark TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS subcontractors (
                    id TEXT PRIMARY KEY,
                    project_id TEXT,
                    name TEXT NOT NULL,
                    credit_code TEXT,
                    legal_person TEXT,
                    contact_name TEXT,
                    contact_phone TEXT,
                    remark TEXT,
                    status INTEGER NOT NULL DEFAULT 1,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS other_projects (
                    id TEXT PRIMARY KEY,
                    project_id TEXT,
                    code TEXT,
                    name TEXT NOT NULL,
                    remark TEXT,
                    status INTEGER NOT NULL DEFAULT 1,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS contract_exts (
                    id TEXT PRIMARY KEY,
                    contract_id TEXT NOT NULL UNIQUE,
                    finance_code TEXT,
                    procurement_src TEXT,
                    is_direct_purchase TEXT,
                    bid_name TEXT,
                    current_pay_ratio REAL,
                    settlement_pay_ratio REAL,
                    supplier_category TEXT,
                    bid_start_date INTEGER,
                    bid_win_date INTEGER,
                    disclosure_date INTEGER,
                    complaint TEXT,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS contract_attachments (
                    id TEXT PRIMARY KEY,
                    contract_id TEXT NOT NULL,
                    file_name TEXT NOT NULL,
                    url TEXT NOT NULL,
                    size INTEGER,
                    created_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS contract_fulfillments (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    contract_id TEXT NOT NULL,
                    name TEXT NOT NULL,
                    plan_date INTEGER,
                    actual_date INTEGER,
                    owner TEXT,
                    status_code TEXT,
                    remark TEXT,
                    created_by TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS contract_materials (
                    id TEXT PRIMARY KEY,
                    contract_id TEXT NOT NULL,
                    material_base_id TEXT NOT NULL,
                    unit TEXT NOT NULL,
                    qty REAL,
                    price_before_tax REAL,
                    tax_rate_pct REAL,
                    price_with_tax REAL,
                    total_with_tax REAL,
                    remark TEXT,
                    income_price REAL,
                    income_total REAL,
                    std_price REAL,
                    std_total REAL,
                    sort_order INTEGER NOT NULL DEFAULT 0,
                    version INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS contract_draft_materials (
                    id TEXT PRIMARY KEY,
                    contract_id TEXT NOT NULL,
                    material_base_id TEXT NOT NULL,
                    seq_no INTEGER,
                    unit TEXT,
                    qty REAL,
                    price_before_tax REAL,
                    tax_rate_pct REAL,
                    price_with_tax REAL,
                    total_with_tax REAL,
                    remark TEXT,
                    sort_order INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL DEFAULT 0,
                    updated_at INTEGER NOT NULL DEFAULT 0
                );
                CREATE TABLE IF NOT EXISTS daily_reports (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    material_base_id TEXT,
                    contract_id TEXT,
                    supplier_id TEXT,
                    material_name TEXT,
                    spec TEXT,
                    unit TEXT,
                    settle_qty REAL,
                    amount_after_tax REAL,
                    entry_date INTEGER,
                    confirm_status_code TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS receipt_orders (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    order_no TEXT NOT NULL DEFAULT '',
                    supplier_id TEXT,
                    supplier_name TEXT,
                    supplier_type TEXT,
                    supply_unit_id TEXT,
                    receiving_unit_id TEXT,
                    receiving_unit_name TEXT,
                    receiving_unit_type TEXT,
                    subcontract_id TEXT,
                    subcontract_name TEXT,
                    supply_subcontract_id TEXT,
                    supply_subcontract_name TEXT,
                    subcontractor_id TEXT,
                    is_asset_flag TEXT,
                    order_date INTEGER,
                    receiver TEXT,
                    material_contract_id TEXT,
                    material_contract_no TEXT,
                    settlement_id TEXT,
                    status TEXT NOT NULL DEFAULT 'DRAFT',
                    scan_url TEXT,
                    scan_file_name TEXT,
                    pushed_at INTEGER,
                    remark TEXT,
                    created_by TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS receipt_order_details (
                    id TEXT PRIMARY KEY,
                    order_id TEXT NOT NULL,
                    material_id TEXT,
                    category_level1 TEXT,
                    category_level2 TEXT,
                    material_name TEXT,
                    spec_model TEXT,
                    unit TEXT,
                    contract_qty REAL,
                    delivery_qty REAL,
                    received_qty REAL,
                    price_before_tax REAL,
                    tax_rate_pct REAL,
                    price_with_tax REAL,
                    total_price REAL,
                    usage_part TEXT,
                    custodian TEXT,
                    brand TEXT,
                    remark TEXT,
                    is_agent_purchase TEXT,
                    sort_order INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL DEFAULT 0,
                    updated_at INTEGER NOT NULL DEFAULT 0
                );
                CREATE TABLE IF NOT EXISTS settlements (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    contract_id TEXT,
                    code TEXT,
                    type_code TEXT,
                    amount REAL,
                    deduct_amount REAL,
                    actual_amount REAL,
                    settle_date INTEGER,
                    status_code TEXT,
                    remark TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS settlement_items (
                    id TEXT PRIMARY KEY,
                    settlement_id TEXT NOT NULL,
                    material_base_id TEXT NOT NULL,
                    qty REAL,
                    price_before_tax REAL,
                    tax_rate_pct REAL,
                    price_with_tax REAL,
                    total_with_tax REAL,
                    remark TEXT,
                    sort_order INTEGER NOT NULL DEFAULT 0,
                    version INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS settlement_ledgers (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    contract_id TEXT,
                    settlement_id TEXT UNIQUE,
                    settle_month TEXT,
                    month_settle_amount REAL,
                    month_invoice_amount REAL,
                    settle_count INTEGER,
                    year_settle_amount REAL,
                    cum_purchase_amount REAL,
                    start_settle_amount REAL,
                    month_actual_purchase REAL,
                    factoring_discount REAL,
                    overdue_interest REAL,
                    year_settle_income REAL,
                    cum_settle_income REAL,
                    is_on_account TEXT,
                    remark TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS payment_records (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    contract_id TEXT,
                    pay_month TEXT,
                    amount REAL,
                    method_code TEXT,
                    pay_date INTEGER,
                    receipt_url TEXT,
                    status_code TEXT,
                    remark TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS payment_procedures (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    supplier_id TEXT,
                    contract_id TEXT,
                    code TEXT,
                    settle_cum_amount REAL,
                    paid_cum_amount REAL,
                    unpaid_amount REAL,
                    pay_date INTEGER,
                    status_code TEXT,
                    remark TEXT,
                    created_by TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS final_settlements (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    contract_id TEXT NOT NULL,
                    code TEXT,
                    status_code TEXT NOT NULL DEFAULT 'PENDING_ATTACHMENT',
                    settled_at INTEGER,
                    total_amount REAL,
                    reduce_amount REAL DEFAULT 0,
                    doc_number TEXT,
                    attachment_url TEXT,
                    attachment_name TEXT,
                    remark TEXT,
                    created_by TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS final_settlement_items (
                    id TEXT PRIMARY KEY,
                    final_settlement_id TEXT NOT NULL,
                    settle_month TEXT NOT NULL,
                    amount REAL,
                    settlement_id TEXT,
                    sort_order INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS invoices (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    contract_id TEXT,
                    settlement_id TEXT,
                    goods_category TEXT,
                    settle_period TEXT,
                    invoice_code TEXT,
                    invoice_no TEXT,
                    type_code TEXT,
                    invoice_date INTEGER,
                    issuer TEXT,
                    receiver TEXT,
                    amount_before_tax REAL,
                    tax_rate_pct REAL,
                    amount_with_tax REAL,
                    receive_date INTEGER,
                    review_status TEXT,
                    responsible_person TEXT,
                    finance_transfer_status TEXT,
                    image_url TEXT,
                    status_code TEXT,
                    red_of_invoice_id TEXT,
                    remark TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS repayment_agreements (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    code TEXT NOT NULL,
                    supplier_id TEXT,
                    contract_id TEXT,
                    material TEXT,
                    sign_date INTEGER,
                    settle_amount REAL,
                    agreed_debt_amount REAL,
                    paid_before_sign REAL,
                    paid_after_sign REAL,
                    overdue_unpaid REAL,
                    remark TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS repayment_details (
                    id TEXT PRIMARY KEY,
                    agreement_id TEXT NOT NULL,
                    period INTEGER,
                    amount REAL,
                    due_date INTEGER,
                    remark TEXT,
                    created_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS factoring_costs (
                    id TEXT PRIMARY KEY,
                    contract_id TEXT NOT NULL,
                    seq_no INTEGER NOT NULL DEFAULT 0,
                    financing_date INTEGER,
                    financing_amount REAL,
                    actual_receipt REAL,
                    financing_interest REAL,
                    handling_fee REAL,
                    total_cost REAL,
                    settlement_month TEXT,
                    remark TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS overdue_payables (
                    id TEXT PRIMARY KEY,
                    contract_id TEXT NOT NULL,
                    settlement_month TEXT NOT NULL,
                    period_seq INTEGER NOT NULL DEFAULT 1,
                    material_amount REAL,
                    payment_ratio REAL,
                    payable_amount REAL,
                    payable_date INTEGER,
                    overdue_start_date INTEGER,
                    interest_amount REAL,
                    overdue_days INTEGER,
                    monthly_rate REAL,
                    overdue_interest REAL,
                    waived INTEGER NOT NULL DEFAULT 0,
                    prev_cumulative REAL,
                    remark TEXT,
                    is_settlement_period INTEGER NOT NULL DEFAULT 1,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS overdue_payments (
                    id TEXT PRIMARY KEY,
                    contract_id TEXT NOT NULL,
                    payment_date INTEGER NOT NULL,
                    payment_amount REAL NOT NULL,
                    remark TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_pn_task ON procurement_notices(task_id);
                CREATE INDEX IF NOT EXISTS idx_prr_task ON procurement_result_reports(task_id);
                CREATE INDEX IF NOT EXISTS idx_ppc_task ON procurement_price_compares(task_id);
                CREATE INDEX IF NOT EXISTS idx_pd_task ON procurement_documents(task_id);
                CREATE INDEX IF NOT EXISTS idx_pb_task ON procurement_bidders(task_id);
                CREATE INDEX IF NOT EXISTS idx_pe_task ON procurement_evaluations(task_id);
                CREATE INDEX IF NOT EXISTS idx_fe_task ON framework_explanations(task_id);
                CREATE INDEX IF NOT EXISTS idx_pmm_task ON pre_meeting_minutes(task_id);
                CREATE INDEX IF NOT EXISTS idx_dr_proj ON daily_reports(project_id, deleted);
                CREATE INDEX IF NOT EXISTS idx_dr_contract ON daily_reports(contract_id);
                CREATE INDEX IF NOT EXISTS idx_ro_proj ON receipt_orders(project_id, deleted);
                CREATE INDEX IF NOT EXISTS idx_ro_mat_contract ON receipt_orders(material_contract_id);
                CREATE INDEX IF NOT EXISTS idx_sett_proj ON settlements(project_id, deleted);
                CREATE INDEX IF NOT EXISTS idx_sett_contract ON settlements(contract_id);
                CREATE INDEX IF NOT EXISTS idx_pay_proj ON payment_records(project_id, deleted);
                CREATE INDEX IF NOT EXISTS idx_pay_contract ON payment_records(contract_id);
                CREATE INDEX IF NOT EXISTS idx_inv_proj ON invoices(project_id, deleted);
                CREATE INDEX IF NOT EXISTS idx_inv_contract ON invoices(contract_id);
                "#,
            )
            .await
            .map_err(|e| DomainError::Storage(format!("Batch 4 SQLite 迁移失败: {}", e)))?;

        Ok(())
    }

    pub(crate) async fn seed_batch4_defaults(&self) -> DomainResult<()> {
        let now = now_ms();
        // 默认项目成员关联 local-admin
        let _ = sqlx::query(
            "INSERT OR IGNORE INTO project_members (id, project_id, user_id, role_code, created_at)
             VALUES ('pm-local-default', 'local-default-project', 'local-admin', 'ADMIN', ?)",
        )
        .bind(now)
        .execute(&self.pool)
        .await;

        // 默认权限目录（幂等补齐）
        let perms: &[(&str, &str, &str)] = &[
            ("dashboard:view", "查看看板", "看板"),
            ("dict:view", "查看字典", "字典管理"),
            ("dict:edit", "维护字典", "字典管理"),
            ("project:view", "查看项目", "项目管理"),
            ("project:edit", "维护项目", "项目管理"),
            ("supplier:view", "查看供应商", "供应商库"),
            ("supplier:edit", "维护供应商", "供应商库"),
            ("subcontractor:view", "查看分包商库", "基础信息管理"),
            ("subcontractor:edit", "维护分包商与授权委托书", "基础信息管理"),
            ("other-project:view", "查看其他项目库", "基础信息管理"),
            ("other-project:edit", "维护其他项目库", "基础信息管理"),
            ("contract:view", "查看合同", "合同管理"),
            ("contract:edit", "维护合同", "合同管理"),
            ("template:view", "查看模板", "合同模板"),
            ("template:edit", "维护模板", "合同模板"),
            ("procurement:view", "查看采购工作流", "采购管理"),
            ("procurement:edit", "维护采购工作流", "采购管理"),
            ("procurement-template:view", "查看采购模板", "采购管理"),
            ("procurement-template:edit", "维护采购模板", "采购管理"),
            ("daily:view", "查看日报", "日报管理"),
            ("daily:edit", "维护日报", "日报管理"),
            ("receipt:view", "查看收领单", "日报管理"),
            ("receipt:edit", "维护收领单", "日报管理"),
            ("material:view", "查看物资基础库", "物资管理"),
            ("material:edit", "维护物资与合同物资清单", "物资管理"),
            ("settlement:view", "查看结算", "结算管理"),
            ("settlement:edit", "维护结算", "结算管理"),
            ("payment:view", "查看付款", "付款管理"),
            ("payment:edit", "维护付款", "付款管理"),
            ("invoice:view", "查看发票", "发票管理"),
            ("invoice:edit", "维护发票", "发票管理"),
            ("ledger:view", "查看合同台账", "合同台账"),
            ("repayment:view", "查看还款协议", "还款协议"),
            ("repayment:edit", "维护还款协议", "还款协议"),
            ("finance:view", "查看资金费用台账", "资金费用台账"),
            ("finance:edit", "维护资金费用台账", "资金费用台账"),
            ("asset:view", "查看资产管理台账", "资产管理台账"),
            ("asset:edit", "维护资产管理台账", "资产管理台账"),
            ("labor:view", "查看分包授权台账", "分包管理"),
            ("labor:edit", "维护分包授权台账", "分包管理"),
            ("cost:view", "查看成本台账", "成本管理"),
            ("cost:edit", "维护成本台账", "成本管理"),
            ("archive:view", "查看项目资料归档", "项目资料归档"),
            ("system:user", "用户与角色管理", "系统管理"),
            ("system:role", "角色管理", "系统管理"),
            ("system:config", "系统参数配置", "系统管理"),
            ("system:log", "日志查看", "系统管理"),
            ("ai:view", "查看 AI 助手", "AI 助手"),
            ("ai:use", "使用 AI 助手", "AI 助手"),
            ("offline:view", "查看离线同步冲突", "离线同步"),
            ("dev-example:view", "查看插件开发示例", "插件"),
        ];
        for (code, name, module) in perms {
            let id = format!("perm-{}", code.replace(':', "-"));
            let _ = sqlx::query(
                "INSERT OR IGNORE INTO permissions (id, code, name, module, created_at) VALUES (?, ?, ?, ?, ?)",
            )
            .bind(id)
            .bind(code)
            .bind(name)
            .bind(module)
            .bind(now)
            .execute(&self.pool)
            .await;
        }

        // 基础字典默认项（project_member_role, doc_template_category, contract_template_category, bidder_status, evaluation_conclusion）
        let dict_items: &[(&str, &str, &str, i64)] = &[
            ("project_member_role", "ADMIN", "项目管理员", 1),
            ("project_member_role", "MEMBER", "项目成员", 2),
            ("project_member_role", "READONLY", "只读成员", 3),
            ("doc_template_category", "PAYMENT", "付款单", 1),
            ("doc_template_category", "SETTLEMENT", "结算单", 2),
            ("doc_template_category", "FINAL_SETTLEMENT", "总结算单", 3),
            ("doc_template_category", "FACTORING", "保理单", 4),
            ("doc_template_category", "OVERDUE", "逾期利息", 5),
            ("contract_template_category", "PURCHASE", "采购合同", 1),
            ("contract_template_category", "LEASE", "租赁合同", 2),
            ("contract_template_category", "PURCHASE_EXEC", "采购执行合同", 3),
            ("contract_template_category", "LEASE_EXEC", "租赁执行合同", 4),
            ("contract_template_category", "EMERGENCY", "紧急采购合同", 5),
            ("contract_template_category", "FRAMEWORK", "框架协议", 6),
            ("contract_template_category", "PRICE_UP", "涨价补充协议", 7),
            ("contract_template_category", "PRICE_DOWN", "降价补充协议", 8),
            ("contract_template_category", "ITEM_ADD", "增项补充协议", 9),
            ("contract_template_category", "QTY_ADD", "增量补充协议", 10),
            ("contract_template_category", "OTHER_SUPP", "其他补充协议", 11),
            ("bidder_status", "SIGNED_UP", "已报名", 1),
            ("bidder_status", "SUBMITTED", "已递交", 2),
            ("bidder_status", "ABSTAINED", "弃权", 3),
            ("bidder_status", "SHORTLISTED", "入围", 4),
            ("bidder_status", "WON", "中标", 5),
            ("bidder_status", "LOST", "未中标", 6),
            ("evaluation_conclusion", "RECOMMEND", "推荐", 1),
            ("evaluation_conclusion", "NOT_RECOMMEND", "不推荐", 2),
            ("measurement_unit", "吨", "吨", 1),
            ("measurement_unit", "米", "米", 2),
            ("measurement_unit", "根", "根", 3),
            ("measurement_unit", "台", "台", 4),
            ("measurement_unit", "套", "套", 5),
            ("measurement_unit", "件", "件", 6),
            ("measurement_unit", "立方米", "立方米", 7),
            ("asset_ledger_source", "PURCHASE", "采购", 1),
            ("asset_ledger_source", "TRANSFER_IN", "调入", 2),
            ("asset_ledger_source", "TRANSFER_OUT", "调出", 3),
            ("asset_ledger_source", "TRANSFER_IN_FEE", "调入费", 4),
            ("asset_ledger_source", "MAINTENANCE", "维保费", 5),
            ("asset_ledger_source", "DISPOSE_SALE", "处置出售", 6),
            ("asset_ledger_source", "DISPOSE_RENT", "处置出租", 7),
            ("asset_category_l1", "LARGE_EQUIP", "大型设备", 1),
            ("asset_category_l1", "TURNOVER_MAT", "周转材料", 2),
            ("project_status", "IN_PROGRESS", "在建", 1),
            ("project_status", "ACTIVE", "在建", 2),
            ("project_status", "COMPLETED", "竣工", 3),
            ("industry_type", "HOUSING", "房建", 1),
            ("industry_type", "INFRA", "基建", 2),
        ];
        for (tc, ic, iname, sort) in dict_items {
            let tid = format!("dt-{}", tc);
            let _ = sqlx::query(
                "INSERT OR IGNORE INTO dict_types (id, code, name, sort, status, is_system, scope, version, synced, deleted, created_at, updated_at)
                 VALUES (?, ?, ?, ?, 1, 1, 'GLOBAL', 0, 0, 0, ?, ?)",
            )
            .bind(&tid)
            .bind(tc)
            .bind(tc)
            .bind(sort)
            .bind(now)
            .bind(now)
            .execute(&self.pool)
            .await;

            let iid = format!("di-{}-{}", tc, ic);
            let _ = sqlx::query(
                "INSERT OR IGNORE INTO dict_items (id, type_code, item_code, item_name, sort_order, status, version, synced, deleted, created_at, updated_at)
                 VALUES (?, ?, ?, ?, ?, 1, 0, 0, 0, ?, ?)",
            )
            .bind(&iid)
            .bind(tc)
            .bind(ic)
            .bind(iname)
            .bind(sort)
            .bind(now)
            .bind(now)
            .execute(&self.pool)
            .await;
        }

        Ok(())
    }
}
