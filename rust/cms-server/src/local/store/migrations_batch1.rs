//! Batch 1 SQLite 表结构迁移与幂等种子数据（dict / material / subcontractor / other-project / system）。

use super::*;
use sqlx::Executor;

pub const CORE_AND_PLUGIN_PERMISSIONS: &[(&str, &str, &str)] = &[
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

struct SeedDictType {
    code: &'static str,
    name: &'static str,
    remark: Option<&'static str>,
    sort: i64,
}

const SEED_DICT_TYPES: &[SeedDictType] = &[
    SeedDictType { code: "yes_no", name: "是/否", remark: None, sort: 0 },
    SeedDictType { code: "contract_type", name: "合同类型", remark: None, sort: 1 },
    SeedDictType { code: "industry_type", name: "项目业态", remark: None, sort: 1 },
    SeedDictType { code: "contract_execution_status", name: "合同执行情况", remark: None, sort: 2 },
    SeedDictType { code: "contract_sub_type", name: "合同子类型", remark: None, sort: 2 },
    SeedDictType { code: "approval_status", name: "申请状态", remark: None, sort: 3 },
    SeedDictType { code: "material_category_l1", name: "物资一级分类", remark: Some("物资基础库一级分类，与字典管理共享同一份数据源"), sort: 4 },
    SeedDictType { code: "supplement_agreement_type", name: "补充协议类型", remark: None, sort: 4 },
    SeedDictType { code: "asset_status", name: "资产状态", remark: None, sort: 5 },
    SeedDictType { code: "contract_status", name: "合同起草状态", remark: None, sort: 5 },
    SeedDictType { code: "material_category_l2", name: "物资二级分类", remark: Some("物资基础库二级分类，与字典管理共享同一份数据源"), sort: 5 },
    SeedDictType { code: "material_source", name: "来源", remark: None, sort: 6 },
    SeedDictType { code: "self_project", name: "本项目", remark: Some("收领单「本项目」下拉数据源，可在字典管理中维护"), sort: 6 },
    SeedDictType { code: "material_category", name: "材料类别", remark: None, sort: 7 },
    SeedDictType { code: "other_project", name: "其他项目", remark: Some("收领单「其他项目」下拉数据源，可在字典管理中维护"), sort: 7 },
    SeedDictType { code: "asset_ledger_source", name: "资产来源", remark: None, sort: 8 },
    SeedDictType { code: "material_type", name: "物资种类（关联材料类别）", remark: Some("extField1 存储所属材料类别编码，实现与 material_category 联动"), sort: 8 },
    SeedDictType { code: "asset_category_l1", name: "资产类别（一级）", remark: None, sort: 9 },
    SeedDictType { code: "measurement_unit", name: "计量单位", remark: None, sort: 9 },
    SeedDictType { code: "asset_category_focus", name: "资产类别（重点关注）", remark: None, sort: 10 },
    SeedDictType { code: "invoice_type", name: "发票类型", remark: None, sort: 10 },
    SeedDictType { code: "invoice_status", name: "发票状态", remark: None, sort: 11 },
    SeedDictType { code: "invoice_review_status", name: "发票信息审核状态", remark: None, sort: 12 },
    SeedDictType { code: "finance_transfer_status", name: "财务移交情况", remark: None, sort: 13 },
    SeedDictType { code: "goods_category", name: "商品类别", remark: None, sort: 14 },
    SeedDictType { code: "settlement_type", name: "结算类型", remark: None, sort: 15 },
    SeedDictType { code: "settlement_status", name: "结算状态", remark: None, sort: 16 },
    SeedDictType { code: "payment_method", name: "付款方式", remark: None, sort: 17 },
    SeedDictType { code: "payment_status", name: "付款状态", remark: None, sort: 18 },
    SeedDictType { code: "payment_plan_status", name: "付款计划状态", remark: None, sort: 19 },
    SeedDictType { code: "project_status", name: "项目状态", remark: None, sort: 20 },
    SeedDictType { code: "project_member_role", name: "项目内角色", remark: None, sort: 21 },
    SeedDictType { code: "procurement_source", name: "采购来源", remark: None, sort: 22 },
    SeedDictType { code: "supplier_category", name: "分供方类别", remark: None, sort: 23 },
    SeedDictType { code: "is_direct_purchase", name: "是否厂家直采", remark: None, sort: 24 },
    SeedDictType { code: "contract_template_category", name: "合同模板分类", remark: None, sort: 25 },
    SeedDictType { code: "doc_template_category", name: "单据模板分类", remark: None, sort: 26 },
    SeedDictType { code: "site_confirm_status", name: "现场确认状态", remark: None, sort: 27 },
    SeedDictType { code: "final_settlement_status", name: "总结算状态", remark: None, sort: 28 },
    SeedDictType { code: "bidder_status", name: "投标单位状态", remark: None, sort: 29 },
    SeedDictType { code: "evaluation_conclusion", name: "评标结论", remark: None, sort: 30 },
    SeedDictType { code: "subcontractor_status", name: "分包授权状态", remark: None, sort: 31 },
];

struct SeedDictItem {
    type_code: &'static str,
    item_code: &'static str,
    item_name: &'static str,
    sort_order: i64,
    color: Option<&'static str>,
    ext_field1: Option<&'static str>,
}

const SEED_DICT_ITEMS: &[SeedDictItem] = &[
    SeedDictItem { type_code: "approval_status", item_code: "PENDING", item_name: "待处理", sort_order: 0, color: Some("processing"), ext_field1: None },
    SeedDictItem { type_code: "approval_status", item_code: "APPROVED", item_name: "已通过", sort_order: 1, color: Some("green"), ext_field1: None },
    SeedDictItem { type_code: "approval_status", item_code: "REJECTED", item_name: "已驳回", sort_order: 2, color: Some("red"), ext_field1: None },
    SeedDictItem { type_code: "asset_category_focus", item_code: "STEEL_FORM", item_name: "钢模板", sort_order: 0, color: None, ext_field1: None },
    SeedDictItem { type_code: "asset_category_focus", item_code: "POWER", item_name: "配电设施", sort_order: 1, color: None, ext_field1: None },
    SeedDictItem { type_code: "asset_category_focus", item_code: "CABLE", item_name: "电线电缆", sort_order: 2, color: None, ext_field1: None },
    SeedDictItem { type_code: "asset_category_focus", item_code: "TEMP_HOUSE", item_name: "临时用房", sort_order: 3, color: None, ext_field1: None },
    SeedDictItem { type_code: "asset_category_focus", item_code: "BOOTH", item_name: "亭棚类", sort_order: 4, color: None, ext_field1: None },
    SeedDictItem { type_code: "asset_category_focus", item_code: "WEIGHING", item_name: "称重类", sort_order: 5, color: None, ext_field1: None },
    SeedDictItem { type_code: "asset_category_focus", item_code: "SMART_SITE", item_name: "智慧工地", sort_order: 6, color: None, ext_field1: None },
    SeedDictItem { type_code: "asset_category_focus", item_code: "FENCE", item_name: "施工围挡", sort_order: 7, color: None, ext_field1: None },
    SeedDictItem { type_code: "asset_category_focus", item_code: "BRIDGE_PART", item_name: "钢便桥零件", sort_order: 8, color: None, ext_field1: None },
    SeedDictItem { type_code: "asset_category_focus", item_code: "ROAD_STEEL", item_name: "道路钢板", sort_order: 9, color: None, ext_field1: None },
    SeedDictItem { type_code: "asset_category_focus", item_code: "NONE", item_name: "非重点关注资产", sort_order: 10, color: None, ext_field1: None },
    SeedDictItem { type_code: "asset_category_l1", item_code: "LARGE_EQUIP", item_name: "大型设备", sort_order: 0, color: None, ext_field1: None },
    SeedDictItem { type_code: "asset_category_l1", item_code: "MACHINE", item_name: "机械设备", sort_order: 1, color: None, ext_field1: None },
    SeedDictItem { type_code: "asset_category_l1", item_code: "OFFICE", item_name: "办公设施", sort_order: 2, color: None, ext_field1: None },
    SeedDictItem { type_code: "asset_category_l1", item_code: "LIVING", item_name: "生活设施", sort_order: 3, color: None, ext_field1: None },
    SeedDictItem { type_code: "asset_category_l1", item_code: "SAFETY", item_name: "安全文明施工设施", sort_order: 4, color: None, ext_field1: None },
    SeedDictItem { type_code: "asset_category_l1", item_code: "TEMP_BUILD", item_name: "临建设施", sort_order: 5, color: None, ext_field1: None },
    SeedDictItem { type_code: "asset_category_l1", item_code: "TOOLS", item_name: "工具用具", sort_order: 6, color: None, ext_field1: None },
    SeedDictItem { type_code: "asset_category_l1", item_code: "TURNOVER", item_name: "周转料具", sort_order: 7, color: None, ext_field1: None },
    SeedDictItem { type_code: "asset_category_l1", item_code: "OTHER", item_name: "其他资产", sort_order: 8, color: None, ext_field1: None },
    SeedDictItem { type_code: "asset_ledger_source", item_code: "PURCHASE", item_name: "采购", sort_order: 0, color: Some("blue"), ext_field1: None },
    SeedDictItem { type_code: "asset_ledger_source", item_code: "TRANSFER_IN", item_name: "调入", sort_order: 1, color: Some("cyan"), ext_field1: None },
    SeedDictItem { type_code: "asset_ledger_source", item_code: "TRANSFER_OUT", item_name: "调出", sort_order: 2, color: Some("orange"), ext_field1: None },
    SeedDictItem { type_code: "asset_ledger_source", item_code: "TRANSFER_IN_FEE", item_name: "调入费", sort_order: 3, color: Some("default"), ext_field1: None },
    SeedDictItem { type_code: "asset_ledger_source", item_code: "MAINTENANCE", item_name: "维保费", sort_order: 4, color: Some("default"), ext_field1: None },
    SeedDictItem { type_code: "asset_ledger_source", item_code: "DISPOSE_SALE", item_name: "处置（出售）", sort_order: 5, color: Some("red"), ext_field1: None },
    SeedDictItem { type_code: "asset_ledger_source", item_code: "DISPOSE_RENT", item_name: "处置（出租）", sort_order: 6, color: Some("purple"), ext_field1: None },
    SeedDictItem { type_code: "asset_status", item_code: "IN_USE", item_name: "在用", sort_order: 0, color: Some("green"), ext_field1: None },
    SeedDictItem { type_code: "asset_status", item_code: "IDLE", item_name: "闲置", sort_order: 1, color: Some("gold"), ext_field1: None },
    SeedDictItem { type_code: "asset_status", item_code: "SCRAP", item_name: "报废", sort_order: 2, color: Some("default"), ext_field1: None },
    SeedDictItem { type_code: "asset_status", item_code: "LOST", item_name: "丢失", sort_order: 3, color: Some("red"), ext_field1: None },
    SeedDictItem { type_code: "asset_status", item_code: "DISPOSED", item_name: "处置", sort_order: 4, color: Some("orange"), ext_field1: None },
    SeedDictItem { type_code: "contract_execution_status", item_code: "DRAFT", item_name: "草稿", sort_order: 0, color: Some("default"), ext_field1: None },
    SeedDictItem { type_code: "contract_execution_status", item_code: "UNUSED", item_name: "未使用", sort_order: 1, color: Some("orange"), ext_field1: None },
    SeedDictItem { type_code: "contract_execution_status", item_code: "EXECUTING", item_name: "执行中", sort_order: 2, color: Some("processing"), ext_field1: None },
    SeedDictItem { type_code: "contract_execution_status", item_code: "DONE_UNSETTLED", item_name: "已完未结", sort_order: 3, color: Some("gold"), ext_field1: None },
    SeedDictItem { type_code: "contract_execution_status", item_code: "DONE_SETTLED", item_name: "已完已结", sort_order: 4, color: Some("green"), ext_field1: None },
    SeedDictItem { type_code: "contract_status", item_code: "DRAFT", item_name: "草稿中", sort_order: 0, color: Some("orange"), ext_field1: None },
    SeedDictItem { type_code: "contract_status", item_code: "COMPLETED", item_name: "已完成", sort_order: 1, color: Some("green"), ext_field1: None },
    SeedDictItem { type_code: "contract_sub_type", item_code: "SINGLE", item_name: "单项", sort_order: 0, color: Some("blue"), ext_field1: None },
    SeedDictItem { type_code: "contract_sub_type", item_code: "EXEC", item_name: "执行", sort_order: 1, color: Some("geekblue"), ext_field1: None },
    SeedDictItem { type_code: "contract_template_category", item_code: "FRAMEWORK", item_name: "框架协议", sort_order: 0, color: Some("blue"), ext_field1: None },
    SeedDictItem { type_code: "contract_template_category", item_code: "PURCHASE", item_name: "采购合同", sort_order: 1, color: Some("cyan"), ext_field1: None },
    SeedDictItem { type_code: "contract_template_category", item_code: "PURCHASE_EXEC", item_name: "采购执行合同", sort_order: 2, color: Some("geekblue"), ext_field1: None },
    SeedDictItem { type_code: "contract_template_category", item_code: "LEASE", item_name: "租赁合同", sort_order: 3, color: Some("purple"), ext_field1: None },
    SeedDictItem { type_code: "contract_template_category", item_code: "LEASE_EXEC", item_name: "租赁执行合同", sort_order: 4, color: Some("magenta"), ext_field1: None },
    SeedDictItem { type_code: "contract_template_category", item_code: "EMERGENCY", item_name: "紧急采购合同", sort_order: 5, color: Some("red"), ext_field1: None },
    SeedDictItem { type_code: "contract_template_category", item_code: "PRICE_UP", item_name: "涨价补充协议", sort_order: 5, color: Some("volcano"), ext_field1: None },
    SeedDictItem { type_code: "contract_template_category", item_code: "PRICE_DOWN", item_name: "降价补充协议", sort_order: 6, color: Some("green"), ext_field1: None },
    SeedDictItem { type_code: "contract_template_category", item_code: "ITEM_ADD", item_name: "增项补充协议", sort_order: 7, color: Some("blue"), ext_field1: None },
    SeedDictItem { type_code: "contract_template_category", item_code: "QTY_ADD", item_name: "增量补充协议", sort_order: 8, color: Some("geekblue"), ext_field1: None },
    SeedDictItem { type_code: "contract_template_category", item_code: "OTHER_SUPP", item_name: "其他类补充协议", sort_order: 9, color: Some("default"), ext_field1: None },
    SeedDictItem { type_code: "contract_type", item_code: "FRAMEWORK", item_name: "框架协议", sort_order: 0, color: Some("blue"), ext_field1: None },
    SeedDictItem { type_code: "contract_type", item_code: "PURCHASE", item_name: "采购合同", sort_order: 1, color: Some("cyan"), ext_field1: None },
    SeedDictItem { type_code: "contract_type", item_code: "PURCHASE_EXEC", item_name: "采购执行合同", sort_order: 2, color: Some("geekblue"), ext_field1: None },
    SeedDictItem { type_code: "contract_type", item_code: "LEASE", item_name: "租赁合同", sort_order: 3, color: Some("purple"), ext_field1: None },
    SeedDictItem { type_code: "contract_type", item_code: "LEASE_EXEC", item_name: "租赁执行合同", sort_order: 4, color: Some("magenta"), ext_field1: None },
    SeedDictItem { type_code: "contract_type", item_code: "EMERGENCY", item_name: "紧急采购合同", sort_order: 5, color: Some("red"), ext_field1: None },
    SeedDictItem { type_code: "finance_transfer_status", item_code: "NOT_TRANSFERRED", item_name: "未移交", sort_order: 0, color: Some("default"), ext_field1: None },
    SeedDictItem { type_code: "finance_transfer_status", item_code: "TRANSFERRING", item_name: "移交中", sort_order: 1, color: Some("processing"), ext_field1: None },
    SeedDictItem { type_code: "finance_transfer_status", item_code: "TRANSFERRED", item_name: "已移交", sort_order: 2, color: Some("green"), ext_field1: None },
    SeedDictItem { type_code: "goods_category", item_code: "MATERIAL", item_name: "材料", sort_order: 0, color: Some("blue"), ext_field1: None },
    SeedDictItem { type_code: "goods_category", item_code: "LEASE", item_name: "租赁", sort_order: 1, color: Some("purple"), ext_field1: None },
    SeedDictItem { type_code: "goods_category", item_code: "SERVICE", item_name: "服务", sort_order: 2, color: Some("cyan"), ext_field1: None },
    SeedDictItem { type_code: "goods_category", item_code: "OTHER", item_name: "其他", sort_order: 3, color: Some("default"), ext_field1: None },
    SeedDictItem { type_code: "industry_type", item_code: "FACTORY", item_name: "厂房", sort_order: 0, color: Some("blue"), ext_field1: None },
    SeedDictItem { type_code: "industry_type", item_code: "RESIDENCE", item_name: "住宅", sort_order: 1, color: Some("green"), ext_field1: None },
    SeedDictItem { type_code: "industry_type", item_code: "RAIL_TRANSIT", item_name: "轨道交通", sort_order: 2, color: Some("purple"), ext_field1: None },
    SeedDictItem { type_code: "industry_type", item_code: "MUNICIPAL", item_name: "市政", sort_order: 3, color: Some("cyan"), ext_field1: None },
    SeedDictItem { type_code: "industry_type", item_code: "BRIDGE", item_name: "桥梁", sort_order: 4, color: Some("orange"), ext_field1: None },
    SeedDictItem { type_code: "industry_type", item_code: "RAILWAY", item_name: "铁路", sort_order: 5, color: Some("geekblue"), ext_field1: None },
    SeedDictItem { type_code: "industry_type", item_code: "PIPE_GALLERY", item_name: "管廊", sort_order: 6, color: Some("gold"), ext_field1: None },
    SeedDictItem { type_code: "industry_type", item_code: "OTHER", item_name: "其他", sort_order: 7, color: Some("default"), ext_field1: None },
    SeedDictItem { type_code: "invoice_review_status", item_code: "PENDING", item_name: "待审核", sort_order: 0, color: Some("default"), ext_field1: None },
    SeedDictItem { type_code: "invoice_review_status", item_code: "PASSED", item_name: "审核通过", sort_order: 1, color: Some("green"), ext_field1: None },
    SeedDictItem { type_code: "invoice_review_status", item_code: "REJECTED", item_name: "审核不通过", sort_order: 2, color: Some("red"), ext_field1: None },
    SeedDictItem { type_code: "invoice_status", item_code: "WAIT_VERIFY", item_name: "待查验", sort_order: 0, color: Some("default"), ext_field1: None },
    SeedDictItem { type_code: "invoice_status", item_code: "VERIFIED", item_name: "已查验", sort_order: 1, color: Some("blue"), ext_field1: None },
    SeedDictItem { type_code: "invoice_status", item_code: "CERTIFIED", item_name: "已认证", sort_order: 2, color: Some("cyan"), ext_field1: None },
    SeedDictItem { type_code: "invoice_status", item_code: "DEDUCTED", item_name: "已抵扣", sort_order: 3, color: Some("green"), ext_field1: None },
    SeedDictItem { type_code: "invoice_status", item_code: "ABNORMAL", item_name: "异常", sort_order: 4, color: Some("red"), ext_field1: None },
    SeedDictItem { type_code: "invoice_status", item_code: "CANCELLED", item_name: "作废", sort_order: 5, color: Some("default"), ext_field1: None },
    SeedDictItem { type_code: "invoice_status", item_code: "RED", item_name: "红冲", sort_order: 6, color: Some("volcano"), ext_field1: None },
    SeedDictItem { type_code: "invoice_type", item_code: "VAT_SPECIAL", item_name: "增值税专用发票", sort_order: 0, color: Some("red"), ext_field1: None },
    SeedDictItem { type_code: "invoice_type", item_code: "VAT_NORMAL", item_name: "增值税普通发票", sort_order: 1, color: Some("orange"), ext_field1: None },
    SeedDictItem { type_code: "invoice_type", item_code: "OTHER", item_name: "其他", sort_order: 2, color: Some("default"), ext_field1: None },
    SeedDictItem { type_code: "is_direct_purchase", item_code: "Y", item_name: "是", sort_order: 0, color: Some("green"), ext_field1: None },
    SeedDictItem { type_code: "is_direct_purchase", item_code: "N", item_name: "否", sort_order: 1, color: Some("default"), ext_field1: None },
    SeedDictItem { type_code: "material_category", item_code: "ENG", item_name: "工程材料", sort_order: 0, color: Some("blue"), ext_field1: None },
    SeedDictItem { type_code: "material_category", item_code: "TURNOVER", item_name: "周转材料", sort_order: 1, color: Some("cyan"), ext_field1: None },
    SeedDictItem { type_code: "material_category", item_code: "SAFETY", item_name: "安全材料", sort_order: 2, color: Some("green"), ext_field1: None },
    SeedDictItem { type_code: "material_category", item_code: "SUNDRY", item_name: "零星材料", sort_order: 3, color: Some("gold"), ext_field1: None },
    SeedDictItem { type_code: "material_category", item_code: "CI", item_name: "CI类材料", sort_order: 4, color: Some("purple"), ext_field1: None },
    SeedDictItem { type_code: "material_category", item_code: "LEASE", item_name: "租赁物资", sort_order: 5, color: Some("magenta"), ext_field1: None },
    SeedDictItem { type_code: "material_category", item_code: "FUND", item_name: "资金费用", sort_order: 6, color: Some("red"), ext_field1: None },
    SeedDictItem { type_code: "material_category_l1", item_code: "GC", item_name: "工程材料", sort_order: 0, color: Some("blue"), ext_field1: None },
    SeedDictItem { type_code: "material_category_l1", item_code: "ZZ", item_name: "周转材料", sort_order: 1, color: Some("cyan"), ext_field1: None },
    SeedDictItem { type_code: "material_category_l1", item_code: "AQ", item_name: "安全材料", sort_order: 2, color: Some("red"), ext_field1: None },
    SeedDictItem { type_code: "material_category_l1", item_code: "LX", item_name: "零星材料", sort_order: 3, color: Some("orange"), ext_field1: None },
    SeedDictItem { type_code: "material_category_l1", item_code: "CI", item_name: "CI类材料", sort_order: 4, color: Some("purple"), ext_field1: None },
    SeedDictItem { type_code: "material_category_l1", item_code: "ZL", item_name: "租赁物资", sort_order: 5, color: Some("geekblue"), ext_field1: None },
    SeedDictItem { type_code: "material_category_l1", item_code: "ZJ", item_name: "资金费用", sort_order: 6, color: Some("gold"), ext_field1: None },
    SeedDictItem { type_code: "material_category_l2", item_code: "GC-GJ", item_name: "钢筋", sort_order: 0, color: Some("blue"), ext_field1: Some("工程材料") },
    SeedDictItem { type_code: "material_category_l2", item_code: "GC-XG", item_name: "型钢", sort_order: 1, color: Some("blue"), ext_field1: Some("工程材料") },
    SeedDictItem { type_code: "material_category_l2", item_code: "GC-DC", item_name: "地材", sort_order: 2, color: Some("blue"), ext_field1: Some("工程材料") },
    SeedDictItem { type_code: "material_category_l2", item_code: "GC-ST", item_name: "商砼", sort_order: 3, color: Some("blue"), ext_field1: Some("工程材料") },
    SeedDictItem { type_code: "material_category_l2", item_code: "GC-QTG", item_name: "其他钢材", sort_order: 4, color: Some("blue"), ext_field1: Some("工程材料") },
    SeedDictItem { type_code: "material_category_l2", item_code: "GC-QT", item_name: "其他", sort_order: 5, color: Some("blue"), ext_field1: Some("工程材料") },
    SeedDictItem { type_code: "material_category_l2", item_code: "ZZ-MB", item_name: "模板", sort_order: 6, color: Some("cyan"), ext_field1: Some("周转材料") },
    SeedDictItem { type_code: "material_category_l2", item_code: "ZZ-XF", item_name: "箱房", sort_order: 7, color: Some("cyan"), ext_field1: Some("周转材料") },
    SeedDictItem { type_code: "material_category_l2", item_code: "ZZ-BF", item_name: "板房", sort_order: 8, color: Some("cyan"), ext_field1: Some("周转材料") },
    SeedDictItem { type_code: "material_category_l2", item_code: "ZZ-DB", item_name: "地磅", sort_order: 9, color: Some("cyan"), ext_field1: Some("周转材料") },
    SeedDictItem { type_code: "material_category_l2", item_code: "ZZ-ZHGD", item_name: "智慧工地", sort_order: 10, color: Some("cyan"), ext_field1: Some("周转材料") },
    SeedDictItem { type_code: "material_category_l2", item_code: "ZZ-QT", item_name: "其他", sort_order: 11, color: Some("cyan"), ext_field1: Some("周转材料") },
    SeedDictItem { type_code: "material_category_l2", item_code: "AQ-PDX", item_name: "配电箱", sort_order: 12, color: Some("red"), ext_field1: Some("安全材料") },
    SeedDictItem { type_code: "material_category_l2", item_code: "AQ-DLX", item_name: "电缆线", sort_order: 13, color: Some("red"), ext_field1: Some("安全材料") },
    SeedDictItem { type_code: "material_category_l2", item_code: "AQ-TGCL", item_name: "土工材料", sort_order: 14, color: Some("red"), ext_field1: Some("安全材料") },
    SeedDictItem { type_code: "material_category_l2", item_code: "AQ-QT", item_name: "其他", sort_order: 15, color: Some("red"), ext_field1: Some("安全材料") },
    SeedDictItem { type_code: "material_category_l2", item_code: "LX-LX", item_name: "零星材料", sort_order: 16, color: Some("orange"), ext_field1: Some("零星材料") },
    SeedDictItem { type_code: "material_category_l2", item_code: "CI-CI", item_name: "CI类材料", sort_order: 17, color: Some("purple"), ext_field1: Some("CI类材料") },
    SeedDictItem { type_code: "material_category_l2", item_code: "ZJ-BDTX", item_name: "保底贴息", sort_order: 18, color: Some("gold"), ext_field1: Some("资金费用") },
    SeedDictItem { type_code: "material_category_l2", item_code: "ZJ-YQLX", item_name: "逾期利息", sort_order: 19, color: Some("gold"), ext_field1: Some("资金费用") },
    SeedDictItem { type_code: "material_source", item_code: "PURCHASE", item_name: "采购", sort_order: 0, color: Some("blue"), ext_field1: None },
    SeedDictItem { type_code: "material_source", item_code: "LEASE", item_name: "租赁", sort_order: 1, color: Some("purple"), ext_field1: None },
    SeedDictItem { type_code: "material_source", item_code: "PROJ_TEAM_IN", item_name: "项目内部队伍调入", sort_order: 2, color: Some("cyan"), ext_field1: None },
    SeedDictItem { type_code: "material_source", item_code: "BRANCH_IN", item_name: "分公司内部调入", sort_order: 3, color: Some("cyan"), ext_field1: None },
    SeedDictItem { type_code: "material_source", item_code: "CROSS_BRANCH_IN", item_name: "跨分公司调入", sort_order: 4, color: Some("geekblue"), ext_field1: None },
    SeedDictItem { type_code: "material_source", item_code: "PROJ_TEAM_OUT", item_name: "项目内部队伍调出", sort_order: 5, color: Some("orange"), ext_field1: None },
    SeedDictItem { type_code: "material_source", item_code: "BRANCH_OUT", item_name: "分公司内部调出", sort_order: 6, color: Some("orange"), ext_field1: None },
    SeedDictItem { type_code: "material_source", item_code: "CROSS_BRANCH_OUT", item_name: "跨分公司调出", sort_order: 7, color: Some("volcano"), ext_field1: None },
    SeedDictItem { type_code: "material_source", item_code: "RETURN", item_name: "材料退货", sort_order: 8, color: Some("red"), ext_field1: None },
    SeedDictItem { type_code: "material_source", item_code: "LABOR_RETURN", item_name: "分包退库", sort_order: 9, color: Some("magenta"), ext_field1: None },
    SeedDictItem { type_code: "material_source", item_code: "MIX_STATION", item_name: "自拌站", sort_order: 10, color: Some("lime"), ext_field1: None },
    SeedDictItem { type_code: "material_source", item_code: "WASTE", item_name: "闲废处理", sort_order: 11, color: Some("default"), ext_field1: None },
    SeedDictItem { type_code: "material_type", item_code: "STEEL", item_name: "钢材", sort_order: 0, color: Some("blue"), ext_field1: Some("ENG") },
    SeedDictItem { type_code: "material_type", item_code: "CEMENT", item_name: "水泥", sort_order: 1, color: Some("blue"), ext_field1: Some("ENG") },
    SeedDictItem { type_code: "material_type", item_code: "SAND", item_name: "砂石", sort_order: 2, color: Some("cyan"), ext_field1: Some("ENG") },
    SeedDictItem { type_code: "material_type", item_code: "CONCRETE", item_name: "商品砼", sort_order: 3, color: Some("cyan"), ext_field1: Some("ENG") },
    SeedDictItem { type_code: "material_type", item_code: "FORMWORK", item_name: "模板木方", sort_order: 4, color: Some("gold"), ext_field1: Some("TURNOVER") },
    SeedDictItem { type_code: "material_type", item_code: "SCAFFOLD", item_name: "脚手架", sort_order: 5, color: Some("gold"), ext_field1: Some("TURNOVER") },
    SeedDictItem { type_code: "material_type", item_code: "HELMET", item_name: "安全防护用品", sort_order: 6, color: Some("green"), ext_field1: Some("SAFETY") },
    SeedDictItem { type_code: "material_type", item_code: "NET", item_name: "安全网", sort_order: 7, color: Some("green"), ext_field1: Some("SAFETY") },
    SeedDictItem { type_code: "material_type", item_code: "TOOL", item_name: "小型机具", sort_order: 8, color: Some("default"), ext_field1: Some("SUNDRY") },
    SeedDictItem { type_code: "material_type", item_code: "CI_ITEM", item_name: "CI标识牌", sort_order: 9, color: Some("purple"), ext_field1: Some("CI") },
    SeedDictItem { type_code: "material_type", item_code: "LEASE_STEEL", item_name: "租赁钢管", sort_order: 10, color: Some("magenta"), ext_field1: Some("LEASE") },
    SeedDictItem { type_code: "material_type", item_code: "LEASE_MACHINE", item_name: "租赁机械", sort_order: 11, color: Some("magenta"), ext_field1: Some("LEASE") },
    SeedDictItem { type_code: "material_type", item_code: "FEE", item_name: "资金费用类", sort_order: 12, color: Some("red"), ext_field1: Some("FUND") },
    SeedDictItem { type_code: "measurement_unit", item_code: "T", item_name: "吨(t)", sort_order: 0, color: Some("blue"), ext_field1: None },
    SeedDictItem { type_code: "measurement_unit", item_code: "M3", item_name: "立方米(m³)", sort_order: 1, color: Some("blue"), ext_field1: None },
    SeedDictItem { type_code: "measurement_unit", item_code: "M2", item_name: "平方米(㎡)", sort_order: 2, color: Some("cyan"), ext_field1: None },
    SeedDictItem { type_code: "measurement_unit", item_code: "M", item_name: "米(m)", sort_order: 3, color: Some("cyan"), ext_field1: None },
    SeedDictItem { type_code: "measurement_unit", item_code: "PCS", item_name: "件", sort_order: 4, color: Some("default"), ext_field1: None },
    SeedDictItem { type_code: "measurement_unit", item_code: "SET", item_name: "套", sort_order: 5, color: Some("default"), ext_field1: None },
    SeedDictItem { type_code: "measurement_unit", item_code: "UNIT", item_name: "台", sort_order: 6, color: Some("default"), ext_field1: None },
    SeedDictItem { type_code: "measurement_unit", item_code: "KG", item_name: "千克(kg)", sort_order: 7, color: Some("default"), ext_field1: None },
    SeedDictItem { type_code: "other_project", item_code: "OTHER-001", item_name: "城东产业园项目", sort_order: 0, color: Some("cyan"), ext_field1: None },
    SeedDictItem { type_code: "other_project", item_code: "OTHER-002", item_name: "南站枢纽项目", sort_order: 1, color: Some("cyan"), ext_field1: None },
    SeedDictItem { type_code: "payment_method", item_code: "TRANSFER", item_name: "银行转账", sort_order: 0, color: Some("blue"), ext_field1: None },
    SeedDictItem { type_code: "payment_method", item_code: "ACCEPTANCE", item_name: "银行承兑", sort_order: 1, color: Some("cyan"), ext_field1: None },
    SeedDictItem { type_code: "payment_method", item_code: "COMMERCIAL", item_name: "商业承兑", sort_order: 2, color: Some("purple"), ext_field1: None },
    SeedDictItem { type_code: "payment_method", item_code: "FACTORING", item_name: "保理", sort_order: 3, color: Some("orange"), ext_field1: None },
    SeedDictItem { type_code: "payment_method", item_code: "CASH", item_name: "现金", sort_order: 4, color: Some("default"), ext_field1: None },
    SeedDictItem { type_code: "payment_method", item_code: "OFFSET", item_name: "抵账", sort_order: 5, color: Some("gold"), ext_field1: None },
    SeedDictItem { type_code: "payment_plan_status", item_code: "WAIT", item_name: "待付款", sort_order: 0, color: Some("default"), ext_field1: None },
    SeedDictItem { type_code: "payment_plan_status", item_code: "PARTIAL", item_name: "部分付款", sort_order: 1, color: Some("orange"), ext_field1: None },
    SeedDictItem { type_code: "payment_plan_status", item_code: "PAID", item_name: "已付款", sort_order: 2, color: Some("green"), ext_field1: None },
    SeedDictItem { type_code: "payment_plan_status", item_code: "OVERDUE", item_name: "已逾期", sort_order: 3, color: Some("red"), ext_field1: None },
    SeedDictItem { type_code: "payment_status", item_code: "PENDING", item_name: "待付款", sort_order: 0, color: Some("default"), ext_field1: None },
    SeedDictItem { type_code: "payment_status", item_code: "PARTIAL", item_name: "部分付款", sort_order: 1, color: Some("orange"), ext_field1: None },
    SeedDictItem { type_code: "payment_status", item_code: "PAID", item_name: "已付款", sort_order: 2, color: Some("green"), ext_field1: None },
    SeedDictItem { type_code: "payment_status", item_code: "FAILED", item_name: "付款失败", sort_order: 3, color: Some("red"), ext_field1: None },
    SeedDictItem { type_code: "payment_status", item_code: "REFUNDED", item_name: "已退款", sort_order: 4, color: Some("volcano"), ext_field1: None },
    SeedDictItem { type_code: "procurement_source", item_code: "BID", item_name: "招标采购", sort_order: 0, color: Some("blue"), ext_field1: None },
    SeedDictItem { type_code: "procurement_source", item_code: "INQUIRY", item_name: "询价采购", sort_order: 1, color: Some("cyan"), ext_field1: None },
    SeedDictItem { type_code: "procurement_source", item_code: "NEGOTIATE", item_name: "谈判采购", sort_order: 2, color: Some("purple"), ext_field1: None },
    SeedDictItem { type_code: "procurement_source", item_code: "DIRECT", item_name: "直接采购", sort_order: 3, color: Some("orange"), ext_field1: None },
    SeedDictItem { type_code: "procurement_source", item_code: "FRAMEWORK", item_name: "框架协议", sort_order: 4, color: Some("geekblue"), ext_field1: None },
    SeedDictItem { type_code: "project_member_role", item_code: "ADMIN", item_name: "项目管理员", sort_order: 0, color: Some("blue"), ext_field1: None },
    SeedDictItem { type_code: "project_member_role", item_code: "MEMBER", item_name: "项目成员", sort_order: 1, color: Some("cyan"), ext_field1: None },
    SeedDictItem { type_code: "project_member_role", item_code: "READONLY", item_name: "只读用户", sort_order: 2, color: Some("default"), ext_field1: None },
    SeedDictItem { type_code: "project_status", item_code: "ONGOING", item_name: "进行中", sort_order: 0, color: Some("processing"), ext_field1: None },
    SeedDictItem { type_code: "project_status", item_code: "COMPLETED", item_name: "已完工", sort_order: 1, color: Some("green"), ext_field1: None },
    SeedDictItem { type_code: "project_status", item_code: "ARCHIVED", item_name: "已归档", sort_order: 2, color: Some("default"), ext_field1: None },
    SeedDictItem { type_code: "self_project", item_code: "SELF-001", item_name: "滨江商务中心项目", sort_order: 0, color: Some("blue"), ext_field1: None },
    SeedDictItem { type_code: "settlement_status", item_code: "DRAFT", item_name: "草稿", sort_order: 0, color: Some("default"), ext_field1: None },
    SeedDictItem { type_code: "settlement_status", item_code: "PENDING", item_name: "待确认", sort_order: 1, color: Some("processing"), ext_field1: None },
    SeedDictItem { type_code: "settlement_status", item_code: "CONFIRMED", item_name: "已确认", sort_order: 2, color: Some("blue"), ext_field1: None },
    SeedDictItem { type_code: "settlement_status", item_code: "INVOICED", item_name: "已开票", sort_order: 3, color: Some("cyan"), ext_field1: None },
    SeedDictItem { type_code: "settlement_status", item_code: "PAID", item_name: "已付款", sort_order: 4, color: Some("green"), ext_field1: None },
    SeedDictItem { type_code: "settlement_status", item_code: "DONE", item_name: "已完成", sort_order: 5, color: Some("green"), ext_field1: None },
    SeedDictItem { type_code: "settlement_type", item_code: "ADVANCE", item_name: "预付款", sort_order: 0, color: Some("orange"), ext_field1: None },
    SeedDictItem { type_code: "settlement_type", item_code: "PROGRESS", item_name: "进度款", sort_order: 1, color: Some("blue"), ext_field1: None },
    SeedDictItem { type_code: "settlement_type", item_code: "FINAL", item_name: "尾款", sort_order: 2, color: Some("cyan"), ext_field1: None },
    SeedDictItem { type_code: "settlement_type", item_code: "WARRANTY", item_name: "质保金", sort_order: 3, color: Some("gold"), ext_field1: None },
    SeedDictItem { type_code: "supplement_agreement_type", item_code: "PRICE_UP", item_name: "涨价补充协议", sort_order: 0, color: Some("volcano"), ext_field1: None },
    SeedDictItem { type_code: "supplement_agreement_type", item_code: "PRICE_DOWN", item_name: "降价补充协议", sort_order: 1, color: Some("green"), ext_field1: None },
    SeedDictItem { type_code: "supplement_agreement_type", item_code: "ITEM_ADD", item_name: "增项补充协议", sort_order: 2, color: Some("blue"), ext_field1: None },
    SeedDictItem { type_code: "supplement_agreement_type", item_code: "QTY_ADD", item_name: "增量补充协议", sort_order: 3, color: Some("geekblue"), ext_field1: None },
    SeedDictItem { type_code: "supplement_agreement_type", item_code: "OTHER", item_name: "其他类补充协议", sort_order: 4, color: Some("default"), ext_field1: None },
    SeedDictItem { type_code: "supplier_category", item_code: "MATERIAL", item_name: "材料供应商", sort_order: 0, color: Some("blue"), ext_field1: None },
    SeedDictItem { type_code: "supplier_category", item_code: "LEASE", item_name: "租赁商", sort_order: 1, color: Some("purple"), ext_field1: None },
    SeedDictItem { type_code: "supplier_category", item_code: "LABOR", item_name: "劳务分包", sort_order: 2, color: Some("orange"), ext_field1: None },
    SeedDictItem { type_code: "supplier_category", item_code: "PROFESSIONAL", item_name: "专业分包", sort_order: 3, color: Some("cyan"), ext_field1: None },
    SeedDictItem { type_code: "supplier_category", item_code: "OTHER", item_name: "其他", sort_order: 4, color: Some("default"), ext_field1: None },
    SeedDictItem { type_code: "yes_no", item_code: "Y", item_name: "是", sort_order: 0, color: Some("green"), ext_field1: None },
    SeedDictItem { type_code: "yes_no", item_code: "N", item_name: "否", sort_order: 1, color: Some("default"), ext_field1: None },
    SeedDictItem { type_code: "site_confirm_status", item_code: "PENDING", item_name: "待确认", sort_order: 0, color: Some("default"), ext_field1: None },
    SeedDictItem { type_code: "site_confirm_status", item_code: "CONFIRMED", item_name: "已确认", sort_order: 1, color: Some("green"), ext_field1: None },
    SeedDictItem { type_code: "site_confirm_status", item_code: "REJECTED", item_name: "已驳回", sort_order: 2, color: Some("red"), ext_field1: None },
    SeedDictItem { type_code: "final_settlement_status", item_code: "PENDING_ATTACHMENT", item_name: "待上传附件", sort_order: 0, color: Some("orange"), ext_field1: None },
    SeedDictItem { type_code: "final_settlement_status", item_code: "SETTLED", item_name: "已结算", sort_order: 1, color: Some("green"), ext_field1: None },
    SeedDictItem { type_code: "bidder_status", item_code: "SIGNED_UP", item_name: "已报名", sort_order: 0, color: Some("default"), ext_field1: None },
    SeedDictItem { type_code: "bidder_status", item_code: "SUBMITTED", item_name: "已递交", sort_order: 1, color: Some("blue"), ext_field1: None },
    SeedDictItem { type_code: "bidder_status", item_code: "ABSTAINED", item_name: "已弃权", sort_order: 2, color: Some("default"), ext_field1: None },
    SeedDictItem { type_code: "bidder_status", item_code: "SHORTLISTED", item_name: "入围", sort_order: 3, color: Some("cyan"), ext_field1: None },
    SeedDictItem { type_code: "bidder_status", item_code: "WON", item_name: "中标", sort_order: 4, color: Some("green"), ext_field1: None },
    SeedDictItem { type_code: "bidder_status", item_code: "LOST", item_name: "未中标", sort_order: 5, color: Some("red"), ext_field1: None },
    SeedDictItem { type_code: "evaluation_conclusion", item_code: "RECOMMEND", item_name: "推荐", sort_order: 0, color: Some("green"), ext_field1: None },
    SeedDictItem { type_code: "evaluation_conclusion", item_code: "NOT_RECOMMEND", item_name: "不推荐", sort_order: 1, color: Some("red"), ext_field1: None },
    SeedDictItem { type_code: "subcontractor_status", item_code: "EDITING", item_name: "编辑中", sort_order: 0, color: Some("orange"), ext_field1: None },
    SeedDictItem { type_code: "subcontractor_status", item_code: "COMPLETED", item_name: "已完成", sort_order: 1, color: Some("green"), ext_field1: None },
];

const SEED_SYS_PARAMS: &[(&str, &str, &str)] = &[
    ("multi.project.enabled", "true", "是否启用多项目"),
    ("supplier.share.scope", "GLOBAL", "供应商库共享范围：GLOBAL 全局共享 / PROJECT 项目隔离"),
    ("dict.share.scope", "GLOBAL", "字典共享范围：GLOBAL 全局共享 / PROJECT 项目隔离"),
    ("settlement.over_amount_policy", "WARN", "超结算金额控制策略：WARN 警告 / BLOCK 阻断"),
    ("payment.over_amount_policy", "WARN", "超付款金额控制策略：WARN 警告 / BLOCK 阻断"),
    ("finance.overdue.days360_method", "true", "资金费用-是否使用 DAYS360 计算逾期天数"),
    ("finance.overdue.default_grace_days", "7", "资金费用-默认逾期宽限天数（合同可覆盖）"),
    ("finance.overdue.default_monthly_rate", "0.006", "资金费用-默认延期月利率（合同可覆盖）"),
    ("finance.overdue.interest_cap_ratio", "0.05", "资金费用-逾期利息上限比例（合同可覆盖）"),
    ("finance.payment.mode_100_description", "次月25日前支付100%（逾期宽限7天）", "资金费用-100%付款模式描述"),
    ("finance.payment.mode_3382_description", "第3个月内支付当月结算价款的80%，在第6个月支付第一个月的100%（逾期宽限7天）", "资金费用-3382付款模式描述"),
    ("contract.code.fixed_prefix", "CSCEC", "合同编号固定前缀（第1段，只读）"),
    ("contract.code.prefix", "HT", "合同编号前缀"),
    ("contract.code.seq_digits", "3", "合同编号顺序码位数"),
    ("contract.code.year_reset", "true", "顺序码是否按年重置"),
    ("repayment.code.prefix", "HK", "还款协议编号前缀"),
    ("supplier.name.sync.history", "KEEP", "供应商名称变更时历史合同处理：KEEP 保留原值 / SYNC 同步更新"),
];

impl LocalStore {
    pub async fn ensure_column(&self, table: &str, column: &str, col_def: &str) -> DomainResult<()> {
        let pragma = format!("PRAGMA table_info({})", table);
        let rows = sqlx::query(&pragma).fetch_all(&self.pool).await.map_err(db_err)?;
        let exists = rows
            .iter()
            .any(|r| r.try_get::<String, _>("name").map(|n| n == column).unwrap_or(false));
        if !exists {
            let alter = format!("ALTER TABLE {} ADD COLUMN {} {}", table, column, col_def);
            self.pool.execute(alter.as_str()).await.map_err(db_err)?;
        }
        Ok(())
    }

    pub async fn migrate_batch1(&self) -> DomainResult<()> {
        self.pool
            .execute(
                r#"
                CREATE TABLE IF NOT EXISTS dict_types (
                    id TEXT PRIMARY KEY,
                    code TEXT NOT NULL,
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
                CREATE UNIQUE INDEX IF NOT EXISTS idx_dict_types_code ON dict_types(code) WHERE deleted = 0;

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
                    updated_at INTEGER NOT NULL
                );
                CREATE UNIQUE INDEX IF NOT EXISTS idx_dict_items_type_item ON dict_items(type_code, item_code) WHERE deleted = 0;
                CREATE INDEX IF NOT EXISTS idx_dict_items_type ON dict_items(type_code);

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
                CREATE UNIQUE INDEX IF NOT EXISTS idx_material_bases_name_spec ON material_bases(name, spec) WHERE deleted = 0;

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
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE UNIQUE INDEX IF NOT EXISTS idx_contract_materials_unique ON contract_materials(contract_id, material_base_id) WHERE deleted = 0;
                CREATE INDEX IF NOT EXISTS idx_contract_materials_contract ON contract_materials(contract_id);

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
                CREATE UNIQUE INDEX IF NOT EXISTS idx_subcontractors_scope_name ON subcontractors(COALESCE(project_id, ''), name) WHERE deleted = 0;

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
                CREATE UNIQUE INDEX IF NOT EXISTS idx_other_projects_scope_name ON other_projects(COALESCE(project_id, ''), name) WHERE deleted = 0;

                CREATE TABLE IF NOT EXISTS project_members (
                    id TEXT PRIMARY KEY,
                    project_id TEXT NOT NULL,
                    user_id TEXT NOT NULL,
                    role_code TEXT NOT NULL DEFAULT 'MEMBER',
                    created_at INTEGER NOT NULL,
                    UNIQUE(project_id, user_id)
                );

                CREATE TABLE IF NOT EXISTS roles (
                    id TEXT PRIMARY KEY,
                    code TEXT NOT NULL,
                    name TEXT NOT NULL,
                    remark TEXT,
                    status INTEGER NOT NULL DEFAULT 1,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE UNIQUE INDEX IF NOT EXISTS idx_roles_code ON roles(code) WHERE deleted = 0;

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
                    key TEXT NOT NULL,
                    value TEXT,
                    remark TEXT,
                    version INTEGER NOT NULL DEFAULT 0,
                    synced INTEGER NOT NULL DEFAULT 0,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE UNIQUE INDEX IF NOT EXISTS idx_sys_params_key ON sys_params(key) WHERE deleted = 0;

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
                CREATE INDEX IF NOT EXISTS idx_op_logs_created ON operation_logs(created_at);
                CREATE INDEX IF NOT EXISTS idx_op_logs_actor_tool ON operation_logs(actor_tool);

                CREATE TABLE IF NOT EXISTS login_logs (
                    id TEXT PRIMARY KEY,
                    user_id TEXT,
                    username TEXT,
                    ip TEXT,
                    user_agent TEXT,
                    result TEXT,
                    created_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_login_logs_created ON login_logs(created_at);
                "#,
            )
            .await
            .map_err(|e| DomainError::Storage(format!("初始化 Batch 1 表结构失败: {}", e)))?;

        self.ensure_column("users", "phone", "TEXT").await?;
        self.ensure_column("users", "email", "TEXT").await?;
        self.ensure_column("users", "last_login_at", "INTEGER").await?;
        self.ensure_column("users", "version", "INTEGER NOT NULL DEFAULT 0").await?;
        self.ensure_column("users", "synced", "INTEGER NOT NULL DEFAULT 0").await?;
        self.ensure_column("users", "deleted", "INTEGER NOT NULL DEFAULT 0").await?;

        // 如果历史库 users.username 带无条件 UNIQUE 约束，重建为无约束列 + 部分唯一索引（允许软删除后复用用户名）
        let users_ddl: Option<String> = sqlx::query_scalar(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'users' LIMIT 1",
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        .flatten();
        if let Some(ddl) = users_ddl {
            if ddl.to_ascii_uppercase().contains("UNIQUE") {
                let mut tx = self.pool.begin().await.map_err(db_err)?;
                sqlx::query(
                    r#"CREATE TABLE users_new (
                        id TEXT PRIMARY KEY,
                        username TEXT NOT NULL,
                        password_hash TEXT NOT NULL,
                        real_name TEXT NOT NULL,
                        phone TEXT,
                        email TEXT,
                        is_super_admin INTEGER NOT NULL DEFAULT 0,
                        status INTEGER NOT NULL DEFAULT 1,
                        token_version INTEGER NOT NULL DEFAULT 0,
                        last_login_at INTEGER,
                        version INTEGER NOT NULL DEFAULT 0,
                        synced INTEGER NOT NULL DEFAULT 0,
                        deleted INTEGER NOT NULL DEFAULT 0,
                        created_at INTEGER NOT NULL,
                        updated_at INTEGER NOT NULL
                    )"#,
                )
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
                sqlx::query(
                    r#"INSERT INTO users_new (id, username, password_hash, real_name, phone, email, is_super_admin, status, token_version, last_login_at, version, synced, deleted, created_at, updated_at)
                       SELECT id, username, password_hash, real_name, phone, email, is_super_admin, status, token_version, last_login_at, version, synced, deleted, created_at, updated_at FROM users"#,
                )
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
                sqlx::query("DROP TABLE users")
                    .execute(&mut *tx)
                    .await
                    .map_err(db_err)?;
                sqlx::query("ALTER TABLE users_new RENAME TO users")
                    .execute(&mut *tx)
                    .await
                    .map_err(db_err)?;
                tx.commit().await.map_err(db_err)?;
            }
        }
        self.pool
            .execute("CREATE UNIQUE INDEX IF NOT EXISTS idx_users_username_active ON users(username) WHERE COALESCE(deleted, 0) = 0")
            .await
            .map_err(db_err)?;
        Ok(())
    }

    pub async fn seed_batch1(&self) -> DomainResult<()> {
        let now = now_ms();

        // 1. 权限目录幂等写入
        for (code, name, module) in CORE_AND_PLUGIN_PERMISSIONS {
            let pid = format!("perm-{}", code.replace(':', "-"));
            sqlx::query(
                "INSERT INTO permissions (id, code, name, module, created_at)
                 VALUES (?, ?, ?, ?, ?)
                 ON CONFLICT(code) DO UPDATE SET name = excluded.name, module = excluded.module",
            )
            .bind(&pid)
            .bind(code)
            .bind(name)
            .bind(module)
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        }

        // 2. 默认角色（SUPER_ADMIN / PROJECT_MANAGER / STAFF）
        let default_roles = [
            ("role-super-admin", "SUPER_ADMIN", "超级管理员", "拥有全部权限"),
            ("role-project-manager", "PROJECT_MANAGER", "项目管理员", "项目管理"),
            ("role-staff", "STAFF", "普通员工", "基础录入与查看"),
        ];
        for (rid, code, name, remark) in default_roles {
            let exists: Option<String> =
                sqlx::query_scalar("SELECT id FROM roles WHERE code = ? AND deleted = 0 LIMIT 1")
                    .bind(code)
                    .fetch_optional(&self.pool)
                    .await
                    .map_err(db_err)?;
            if exists.is_none() {
                sqlx::query(
                    "INSERT INTO roles (id, code, name, remark, status, version, synced, deleted, created_at, updated_at)
                     VALUES (?, ?, ?, ?, 1, 0, 1, 0, ?, ?)",
                )
                .bind(rid)
                .bind(code)
                .bind(name)
                .bind(remark)
                .bind(now)
                .bind(now)
                .execute(&self.pool)
                .await
                .map_err(db_err)?;
            }
        }

        // 关联默认角色权限（仅在该角色尚未关联任何权限时初始化，避免覆盖用户手工配置）
        let perm_rows = sqlx::query("SELECT id, code FROM permissions")
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;

        let link_role_perms = |role_code: &str, pred: fn(&str) -> bool| {
            let pool = self.pool.clone();
            let role_code = role_code.to_string();
            let pairs: Vec<(String, String)> = perm_rows
                .iter()
                .filter_map(|r| {
                    let id: String = r.try_get("id").ok()?;
                    let code: String = r.try_get("code").ok()?;
                    if pred(&code) { Some((id, code)) } else { None }
                })
                .collect();
            async move {
                let Some(role_id): Option<String> =
                    sqlx::query_scalar("SELECT id FROM roles WHERE code = ? AND deleted = 0 LIMIT 1")
                        .bind(&role_code)
                        .fetch_optional(&pool)
                        .await
                        .map_err(db_err)?
                else {
                    return Ok::<(), DomainError>(());
                };
                let existing_cnt: i64 =
                    sqlx::query_scalar("SELECT COUNT(*) FROM role_permissions WHERE role_id = ?")
                        .bind(&role_id)
                        .fetch_one(&pool)
                        .await
                        .map_err(db_err)?;
                if existing_cnt == 0 {
                    for (perm_id, _) in pairs {
                        sqlx::query(
                            "INSERT OR IGNORE INTO role_permissions (id, role_id, permission_id) VALUES (?, ?, ?)",
                        )
                        .bind(Uuid::new_v4().simple().to_string())
                        .bind(&role_id)
                        .bind(&perm_id)
                        .execute(&pool)
                        .await
                        .map_err(db_err)?;
                    }
                }
                Ok(())
            }
        };

        link_role_perms("SUPER_ADMIN", |_| true).await?;
        link_role_perms("PROJECT_MANAGER", |c| !c.starts_with("system:")).await?;
        link_role_perms("STAFF", |c| c.ends_with(":view") || c == "ai:use").await?;

        // 将 local-admin 关联到 SUPER_ADMIN 角色 & 默认项目成员，且标记初始管理员 synced = 1
        sqlx::query("UPDATE users SET synced = 1 WHERE id = 'local-admin' AND version = 0")
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        if let Some(sa_role_id) = sqlx::query_scalar::<_, String>(
            "SELECT id FROM roles WHERE code = 'SUPER_ADMIN' AND deleted = 0 LIMIT 1",
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        {
            sqlx::query("INSERT OR IGNORE INTO user_roles (id, user_id, role_id) VALUES (?, 'local-admin', ?)")
                .bind(Uuid::new_v4().simple().to_string())
                .bind(sa_role_id)
                .execute(&self.pool)
                .await
                .map_err(db_err)?;
        }
        sqlx::query(
            "INSERT OR IGNORE INTO project_members (id, project_id, user_id, role_code, created_at)
             VALUES ('pm-local-admin', 'local-default-project', 'local-admin', 'ADMIN', ?)",
        )
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        // 3. 默认字典类型与字典项（仅 dict_types 为空时写入）
        let dict_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM dict_types WHERE deleted = 0")
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;
        if dict_count == 0 {
            for dt in SEED_DICT_TYPES {
                sqlx::query(
                    "INSERT OR IGNORE INTO dict_types (id, code, name, remark, sort, status, is_system, scope, version, synced, deleted, created_at, updated_at)
                     VALUES (?, ?, ?, ?, ?, 1, 1, 'GLOBAL', 0, 1, 0, ?, ?)",
                )
                .bind(format!("dt-{}", dt.code))
                .bind(dt.code)
                .bind(dt.name)
                .bind(dt.remark)
                .bind(dt.sort)
                .bind(now)
                .bind(now)
                .execute(&self.pool)
                .await
                .map_err(db_err)?;
            }
            for (idx, di) in SEED_DICT_ITEMS.iter().enumerate() {
                sqlx::query(
                    "INSERT OR IGNORE INTO dict_items (id, type_code, item_code, item_name, sort_order, status, color, remark, ext_field1, version, synced, deleted, created_at, updated_at)
                     VALUES (?, ?, ?, ?, ?, 1, ?, NULL, ?, 0, 1, 0, ?, ?)",
                )
                .bind(format!("di-{}-{}", di.type_code, idx))
                .bind(di.type_code)
                .bind(di.item_code)
                .bind(di.item_name)
                .bind(di.sort_order)
                .bind(di.color)
                .bind(di.ext_field1)
                .bind(now)
                .bind(now)
                .execute(&self.pool)
                .await
                .map_err(db_err)?;
            }
        }

        // 4. 默认系统参数
        for (key, value, remark) in SEED_SYS_PARAMS {
            let exists: Option<String> =
                sqlx::query_scalar("SELECT id FROM sys_params WHERE key = ? AND deleted = 0 LIMIT 1")
                    .bind(key)
                    .fetch_optional(&self.pool)
                    .await
                    .map_err(db_err)?;
            if exists.is_none() {
                sqlx::query(
                    "INSERT INTO sys_params (id, key, value, remark, version, synced, deleted, created_at, updated_at)
                     VALUES (?, ?, ?, ?, 0, 1, 0, ?, ?)",
                )
                .bind(format!("param-{}", key.replace('.', "-")))
                .bind(key)
                .bind(value)
                .bind(remark)
                .bind(now)
                .bind(now)
                .execute(&self.pool)
                .await
                .map_err(db_err)?;
            }
        }

        Ok(())
    }
}
