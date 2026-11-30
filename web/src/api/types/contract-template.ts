/**
 * 合同模板域（`templateApi`，`/templates` 及其 `/templates/clauses` 子资源）。
 * 真理源：`server/src/modules/template/template.service.ts` + `schema.prisma` 的
 * `ContractTemplate` / `TemplateVariable` / `Clause`。
 *
 * ⚠️ 与 `doc-template.ts`（`/doc-templates`，五类单据 Excel 模板）区分：那个是裸数组、单据目录。
 * 这里是**合同模板**（分页）与**条款库**（裸数组）。
 *
 * 无金额字段。`content` 是模板正文 HTML；`pageSetup` 是 JSON 字符串（可能为 null）。
 */

/** 模板变量（`TemplateVariable`）。 */
export interface TemplateVariableRow {
  id: string;
  templateId: string;
  varKey: string;
  varLabel: string | null;
  sourceType: string;
  defaultValue: string | null;
  createdAt: string;
}

/** 合同模板行（`ContractTemplate`；详情/列表 `include.variables`）。 */
export interface ContractTemplateRow {
  id: string;
  name: string;
  categoryCode: string | null;
  tags: string | null;
  status: number;
  version: number;
  content: string | null;
  fileUrl: string | null;
  fileName: string | null;
  pageSetup: string | null;
  projectId: string | null;
  parentId: string | null;
  createdBy: string | null;
  createdAt: string;
  updatedAt: string;
  /** 详情/列表 `include.variables` */
  variables?: TemplateVariableRow[];
}

/** 合同模板行**可能的全部键**。 */
export const CONTRACT_TEMPLATE_ROW_KEYS = [
  'id', 'name', 'categoryCode', 'tags', 'status', 'version', 'content', 'fileUrl', 'fileName', 'pageSetup',
  'projectId', 'parentId', 'createdBy', 'createdAt', 'updatedAt', 'variables',
] as const;

/**
 * 合同模板创建/更新请求体（**仅可写字段**，全部可选）。
 * 不含 `id / version / createdBy / createdAt / updatedAt / variables`（服务端生成/关联），
 * 见 project.ts 同名说明。
 */
export type ContractTemplateWritePayload = Partial<
  Pick<
    ContractTemplateRow,
    'name' | 'categoryCode' | 'tags' | 'status' | 'content' | 'fileUrl' | 'fileName' | 'pageSetup' | 'projectId' | 'parentId'
  >
>;

/** `GET /templates` 列表查询参数。 */
export interface ContractTemplateListParams {
  page?: number;
  pageSize?: number;
  keyword?: string;
  categoryCode?: string;
  status?: number | string;
  includeHistory?: boolean | string;
}

/** `GET /templates` 列表响应。 */
export interface ContractTemplateListResponse {
  list: ContractTemplateRow[];
  total: number;
  page: number;
  pageSize: number;
}

/** `GET /templates/guide/categories` 一项（字典选项精简）。 */
export interface TemplateGuideCategory {
  itemCode: string;
  itemName: string;
  [key: string]: unknown;
}

/** `POST /templates/guide/generate` 返回（正文渲染结果）。 */
export interface TemplateGenerateResult {
  html: string;
  values: Record<string, unknown>;
  tables: { codeTable: string; itemTable: string; materialTotal?: number };
  templateName: string;
  variables?: TemplateVariableRow[];
  pageSetup: string | null;
}

/** 合同条款行（`Clause`）。 */
export interface ClauseRow {
  id: string;
  title: string;
  content: string;
  categoryCode: string | null;
  type: string | null;
  sortOrder: number;
  status: number;
  createdBy: string | null;
  createdAt: string;
  updatedAt: string;
}

/** 条款行**可能的全部键**。 */
export const CLAUSE_ROW_KEYS = [
  'id', 'title', 'content', 'categoryCode', 'type', 'sortOrder', 'status', 'createdBy', 'createdAt', 'updatedAt',
] as const;
