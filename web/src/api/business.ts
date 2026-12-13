import { http } from './http';
import type {
  ContractArchiveCheckResult,
  ContractCodeCheck,
  ContractDetail,
  ContractListParams,
  ContractListResponse,
  ContractNextCodeResult,
  ContractNextSupplementCodeResult,
  ContractOption,
  ContractRow,
  ContractUpdatePayload,
  ContractWritePayload,
} from './types/contract';
import type {
  ProjectListParams,
  ProjectListResponse,
  ProjectMemberRow,
  ProjectRow,
  ProjectWritePayload,
} from './types/project';
import type {
  SupplierListParams,
  SupplierListResponse,
  SupplierRow,
  SupplierWritePayload,
} from './types/supplier';
import type {
  OtherProjectListParams,
  OtherProjectListResponse,
  OtherProjectRow,
  OtherProjectWritePayload,
} from './types/other-project';
import type {
  ClauseRow,
  ContractTemplateListParams,
  ContractTemplateListResponse,
  ContractTemplateRow,
  ContractTemplateWritePayload,
  TemplateGenerateResult,
  TemplateGuideCategory,
} from './types/contract-template';
import type {
  SubcontractorListParams,
  SubcontractorListResponse,
  SubcontractorOption,
  SubcontractorRow,
  SubcontractorWritePayload,
} from './types/subcontractor';

// 其余业务模块的 API 定义在 modules.ts 中，此处统一再导出，便于页面按需引入
export {
  dailyApi,
  settlementApi,
  paymentApi,
  invoiceApi,
  ledgerApi,
  repaymentApi,
  materialApi,
  notificationApi,
  dashboardApi,
  receiptOrderApi,
  laborApi,
} from './modules';

export const projectApi = {
  list: (params?: ProjectListParams) => http.get<ProjectListResponse, ProjectListResponse>('/projects', { params }),
  detail: (id: string) => http.get<ProjectRow, ProjectRow>(`/projects/${id}`),
  create: (data: ProjectWritePayload) => http.post<ProjectRow, ProjectRow>('/projects', data),
  update: (id: string, data: ProjectWritePayload) => http.put<ProjectRow, ProjectRow>(`/projects/${id}`, data),
  remove: (id: string) => http.delete<ProjectRow, ProjectRow>(`/projects/${id}`),
  members: (id: string) => http.get<ProjectMemberRow[], ProjectMemberRow[]>(`/projects/${id}/members`),
  addMember: (id: string, data: { userId: string; roleCode: string }) =>
    http.post<ProjectMemberRow, ProjectMemberRow>(`/projects/${id}/members`, data),
  removeMember: (id: string, userId: string) => http.delete<boolean, boolean>(`/projects/${id}/members/${userId}`),
  templateUrl: () => `${http.defaults.baseURL}/projects/template`,
  importUrl: () => `${http.defaults.baseURL}/projects/import`,
  validateUrl: () => `${http.defaults.baseURL}/projects/import/validate`,
  import: (file: File) => {
    const fd = new FormData();
    fd.append('file', file);
    return http.post<unknown, unknown>('/projects/import', fd);
  },
};

export const supplierApi = {
  list: (params?: SupplierListParams) => http.get<SupplierListResponse, SupplierListResponse>('/suppliers', { params }),
  options: (keyword?: string) => http.get<SupplierRow[], SupplierRow[]>('/suppliers/options', { params: { keyword } }),
  detail: (id: string) => http.get<SupplierRow, SupplierRow>(`/suppliers/${id}`),
  create: (data: SupplierWritePayload) => http.post<SupplierRow, SupplierRow>('/suppliers', data),
  update: (id: string, data: SupplierWritePayload) => http.put<SupplierRow, SupplierRow>(`/suppliers/${id}`, data),
  remove: (id: string) => http.delete<SupplierRow, SupplierRow>(`/suppliers/${id}`),
  toggle: (id: string) => http.post<SupplierRow, SupplierRow>(`/suppliers/${id}/toggle`),
  exportUrl: () => `${http.defaults.baseURL}/suppliers/export`,
  templateUrl: () => `${http.defaults.baseURL}/suppliers/template`,
  importUrl: () => `${http.defaults.baseURL}/suppliers/import`,
  validateUrl: () => `${http.defaults.baseURL}/suppliers/import/validate`,
};

/** 分包商库（主数据；劳务授权台账自动挂靠） */
export const subcontractorApi = {
  list: (params?: SubcontractorListParams) =>
    http.get<SubcontractorListResponse, SubcontractorListResponse>('/subcontractors', { params }),
  options: (keyword?: string) =>
    http.get<SubcontractorOption[], SubcontractorOption[]>('/subcontractors/options', { params: { keyword } }),
  detail: (id: string) => http.get<SubcontractorRow, SubcontractorRow>(`/subcontractors/${id}`),
  create: (data: SubcontractorWritePayload) => http.post<SubcontractorRow, SubcontractorRow>('/subcontractors', data),
  update: (id: string, data: SubcontractorWritePayload) =>
    http.put<SubcontractorRow, SubcontractorRow>(`/subcontractors/${id}`, data),
  remove: (id: string) => http.delete<SubcontractorRow, SubcontractorRow>(`/subcontractors/${id}`),
  toggle: (id: string) => http.post<SubcontractorRow, SubcontractorRow>(`/subcontractors/${id}/toggle`),
  exportUrl: () => `${http.defaults.baseURL}/subcontractors/export`,
  templateUrl: () => `${http.defaults.baseURL}/subcontractors/template`,
  importUrl: () => `${http.defaults.baseURL}/subcontractors/import`,
  validateUrl: () => `${http.defaults.baseURL}/subcontractors/import/validate`,
};

/** 其他项目库（收领单里作为供应单位/领用单位） */
export const otherProjectApi = {
  list: (params?: OtherProjectListParams) =>
    http.get<OtherProjectListResponse, OtherProjectListResponse>('/other-projects', { params }),
  options: (keyword?: string) =>
    http.get<OtherProjectRow[], OtherProjectRow[]>('/other-projects/options', { params: { keyword } }),
  detail: (id: string) => http.get<OtherProjectRow, OtherProjectRow>(`/other-projects/${id}`),
  create: (data: OtherProjectWritePayload) => http.post<OtherProjectRow, OtherProjectRow>('/other-projects', data),
  update: (id: string, data: OtherProjectWritePayload) =>
    http.put<OtherProjectRow, OtherProjectRow>(`/other-projects/${id}`, data),
  remove: (id: string) => http.delete<OtherProjectRow, OtherProjectRow>(`/other-projects/${id}`),
  toggle: (id: string) => http.post<OtherProjectRow, OtherProjectRow>(`/other-projects/${id}/toggle`),
  exportUrl: () => `${http.defaults.baseURL}/other-projects/export`,
  templateUrl: () => `${http.defaults.baseURL}/other-projects/template`,
  importUrl: () => `${http.defaults.baseURL}/other-projects/import`,
  validateUrl: () => `${http.defaults.baseURL}/other-projects/import/validate`,
};

/**
 * 合同（类型见 `./types/contract`）。
 *
 * ⚠️ 查询参数名与台账**不同**：这里是 `code` / `name` / `execStatus` / `startDate` / `endDate`，
 * 台账那边是 `contractCode` / `typeCode` / `supplierCategory`——两套名字由
 * `test-integration/api-shape-contract.int.spec.ts` 与 `api-shape-ledger.int.spec.ts` 各锁一份。
 * 金额是 Prisma Decimal 原样下发（string），做算术前先 `Number()`。
 *
 * ⚠️ 本对象尚有部分端点未类型化（`fulfillment` / `milestones` / 物料池 / 草稿明细 / `changes` 等）：
 * 其返回结构分散在多个 service 且消费方自定义，未逐一核对前保持 `unknown`，由调用方按需断言——
 * 比错的类型更安全。已类型化的是 CRUD、列表、详情、状态流转，以及高频消费的
 * `nextCode` / `nextSupplementCode` / `archiveCheck`（见 `types/contract.ts` 的 `ContractNextCodeResult` 等）。
 *
 * 尚未类型化（`<unknown,unknown>`）的端点清单（供后续按需收口，勿误以为"已全部去 any"）：
 *   changes / fulfillment / milestones(+CRUD) / archive / ext / saveExt / drafts(+remove) /
 *   namePreview / poolList(+CRUD) / draftList(+CRUD) / publish / status 变更 / reject /
 *   published / sign，以及 projectApi.import。
 * 其中"操作结果包"类（publish/sign/archive/reject/status/pool/draft 写）等真正消费时再收，
 * 别为类型而类型（见 TODO.md）。
 */
export const contractApi = {
  list: (params?: ContractListParams) => http.get<ContractListResponse, ContractListResponse>('/contracts', { params }),
  options: (keyword?: string) => http.get<ContractOption[], ContractOption[]>('/contracts/options', { params: { keyword } }),
  detail: (id: string) => http.get<ContractDetail, ContractDetail>(`/contracts/${id}`),
  create: (data: ContractWritePayload) => http.post<ContractRow, ContractRow>('/contracts', data),
  update: (id: string, data: ContractUpdatePayload) => http.put<ContractRow, ContractRow>(`/contracts/${id}`, data),
  remove: (id: string) => http.delete<boolean, boolean>(`/contracts/${id}`),
  checkCode: (code: string, excludeId?: string) =>
    http.get<ContractCodeCheck, ContractCodeCheck>('/contracts/check-code', { params: { code, excludeId } }),
  nextCode: (params: { typeCode?: string; subTypeCode?: string; projectId?: string; codeAbbr?: string }) =>
    http.get<ContractNextCodeResult, ContractNextCodeResult>('/contracts/next-code', { params }),
  nextSupplementCode: (id: string) =>
    http.get<ContractNextSupplementCodeResult, ContractNextSupplementCodeResult>(`/contracts/${id}/next-supplement-code`),
  templateUrl: () => `${http.defaults.baseURL}/contracts/template`,
  changes: (id: string) => http.get<unknown, unknown>(`/contracts/${id}/changes`),
  /** 履约派生进度（零表）：合同链 + 总日报/结算/付款/发票汇总（业务 2026-10-18） */
  fulfillment: (id: string) => http.get<unknown, unknown>(`/contracts/${id}/fulfillment`),
  /** 履约节点 CRUD（四域扩展按需项 2026-10-18；逾期为派生字段 overdue） */
  milestones: (id: string) => http.get<unknown, unknown>(`/contracts/${id}/milestones`),
  createMilestone: (id: string, data: unknown) => http.post<unknown, unknown>(`/contracts/${id}/milestones`, data),
  updateMilestone: (id: string, milestoneId: string, data: unknown) =>
    http.put<unknown, unknown>(`/contracts/${id}/milestones/${milestoneId}`, data),
  removeMilestone: (id: string, milestoneId: string) =>
    http.delete<unknown, unknown>(`/contracts/${id}/milestones/${milestoneId}`),
  /** 归档前检查与归档（单向，业务 2026-10-18） */
  archiveCheck: (id: string) =>
    http.get<ContractArchiveCheckResult, ContractArchiveCheckResult>(`/contracts/${id}/archive-check`),
  archive: (id: string) => http.post<unknown, unknown>(`/contracts/${id}/archive`),
  ext: (id: string) => http.get<unknown, unknown>(`/contracts/${id}/ext`),
  saveExt: (id: string, data: unknown) => http.put<unknown, unknown>(`/contracts/${id}/ext`, data),
  importUrl: () => `${http.defaults.baseURL}/contracts/import`,
  validateUrl: () => `${http.defaults.baseURL}/contracts/import/validate`,
  // 合同起草（需求 2.1）
  drafts: () => http.get<unknown, unknown>('/contracts/drafts'),
  removeDraft: (id: string) => http.delete<unknown, unknown>(`/contracts/drafts/${id}`),
  // 名称预览（TMHB-CG-项目-物资-类型-供应商）
  namePreview: (params: unknown) => http.get<unknown, unknown>('/contracts/name-preview', { params }),
  // Tab1 物料编码清单（合同专属物资池）
  poolList: (id: string) => http.get<unknown, unknown>(`/contracts/${id}/material-pool`),
  poolAdd: (id: string, materialIds: string[]) =>
    http.post<unknown, unknown>(`/contracts/${id}/material-pool`, { materialIds }),
  poolRemove: (id: string, poolId: string) =>
    http.delete<unknown, unknown>(`/contracts/${id}/material-pool/${poolId}`),
  // Tab2 合同清单（草稿明细，从物料池派生）
  draftList: (id: string) => http.get<unknown, unknown>(`/contracts/${id}/draft-materials`),
  draftDerive: (id: string, materialBaseIds: string[]) =>
    http.post<unknown, unknown>(`/contracts/${id}/draft-materials`, { materialBaseIds }),
  draftSave: (id: string, rows: unknown[]) =>
    http.put<unknown, unknown>(`/contracts/${id}/draft-materials`, { rows }),
  draftRemove: (id: string, rowId: string) =>
    http.delete<unknown, unknown>(`/contracts/${id}/draft-materials/${rowId}`),
  // 状态流转：保存草稿 / 发布完成
  publish: (id: string) => http.post<unknown, unknown>(`/contracts/${id}/publish`),
  setStatus: (id: string, status: string) =>
    http.put<unknown, unknown>(`/contracts/${id}/status`, { status }),
  // 任务 7：合同签章驳回 → 回退到「合同起草」
  rejectToDraft: (id: string) =>
    http.post<unknown, unknown>(`/contracts/${id}/reject`),
  // 合同查询（需求 2.2）：已发布/正式合同
  published: (params?: unknown) => http.get<unknown, unknown>('/contracts/published', { params }),
  exportWordUrl: (id: string) => `${http.defaults.baseURL}/contracts/${id}/export-word`,
  // 合同签章（需求修正4）：上传签章文件+签订日期，状态置已签章
  sign: (id: string, fd: FormData) => http.post<unknown, unknown>(`/contracts/${id}/sign`, fd),
  signedFileUrl: (id: string) => `${http.defaults.baseURL}/contracts/${id}/signed-file`,
};

export const templateApi = {
  list: (params?: ContractTemplateListParams) =>
    http.get<ContractTemplateListResponse, ContractTemplateListResponse>('/templates', { params }),
  detail: (id: string) => http.get<ContractTemplateRow, ContractTemplateRow>(`/templates/${id}`),
  create: (data: ContractTemplateWritePayload) => http.post<ContractTemplateRow, ContractTemplateRow>('/templates', data),
  update: (id: string, data: ContractTemplateWritePayload) =>
    http.put<ContractTemplateRow, ContractTemplateRow>(`/templates/${id}`, data),
  remove: (id: string) => http.delete<boolean, boolean>(`/templates/${id}`),
  toggle: (id: string) => http.post<ContractTemplateRow, ContractTemplateRow>(`/templates/${id}/toggle`),
  versions: (id: string) => http.get<ContractTemplateRow[], ContractTemplateRow[]>(`/templates/${id}/versions`),
  rollback: (id: string, targetId: string) =>
    http.post<ContractTemplateRow, ContractTemplateRow>(`/templates/${id}/rollback`, { targetId }),
  guideCategories: (params: unknown) =>
    http.get<TemplateGuideCategory[], TemplateGuideCategory[]>('/templates/guide/categories', { params }),
  generate: (data: { templateId: string; contractId: string; manual?: unknown }) =>
    http.post<TemplateGenerateResult, TemplateGenerateResult>('/templates/guide/generate', data),
  clauses: (params?: unknown) => http.get<ClauseRow[], ClauseRow[]>('/templates/clauses', { params }),
  createClause: (data: unknown) => http.post<ClauseRow, ClauseRow>('/templates/clauses', data),
  updateClause: (id: string, data: unknown) => http.put<ClauseRow, ClauseRow>(`/templates/clauses/${id}`, data),
  removeClause: (id: string) => http.delete<boolean, boolean>(`/templates/clauses/${id}`),
};
