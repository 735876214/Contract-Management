/**
 * 其他项目库域（`otherProjectApi`）。
 * 真理源：`server/src/modules/other-project/other-project.service.ts` + `schema.prisma` 的 `OtherProject`。
 *
 * 无金额字段——全是字符串 / Int。列表项**不**附带额外计数（与服务端 findAll 返回一致）。
 */

/** 其他项目行（`OtherProject`）。 */
export interface OtherProjectRow {
  id: string;
  projectId: string | null;
  code: string | null;
  name: string;
  remark: string | null;
  status: number;
  version: number;
  createdAt: string;
  updatedAt: string;
}

/** 其他项目行**可能的全部键**。 */
export const OTHER_PROJECT_ROW_KEYS = [
  'id', 'projectId', 'code', 'name', 'remark', 'status', 'version', 'createdAt', 'updatedAt',
] as const;

/**
 * 其他项目创建/更新请求体（**仅可写字段**，全部可选）。
 * 不含 `id / version / createdAt / updatedAt`（服务端生成），见 project.ts 同名说明。
 */
export type OtherProjectWritePayload = Partial<
  Pick<OtherProjectRow, 'projectId' | 'code' | 'name' | 'remark' | 'status'>
>;

/** `GET /other-projects/options` 一项。 */
export interface OtherProjectOption {
  id: string;
  code: string | null;
  name: string;
}

/** `GET /other-projects` 列表查询参数。 */
export interface OtherProjectListParams {
  page?: number;
  pageSize?: number;
  keyword?: string;
  status?: number;
}

/** `GET /other-projects` 列表响应。 */
export interface OtherProjectListResponse {
  list: OtherProjectRow[];
  total: number;
  page: number;
  pageSize: number;
}
