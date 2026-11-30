/**
 * 项目域（`projectApi`）。
 * 真理源：`server/src/modules/project/project.service.ts` + `server/prisma/schema.prisma` 的 `Project`。
 *
 * 金额 `selfContractAmount` 是 Prisma `Decimal?` 原样下发（string），做算术前先 `Number()`；
 * 「未填」是 `null` 不是 0。日期字段回 Prisma DateTime 的 ISO 串。
 */

import type { Decimalish } from './common.ts';

/** 项目列表/详情行（`Project`；行内 `members` 视查询可能包含）。 */
export interface ProjectRow {
  id: string;
  code: string;
  name: string;
  nameAbbr: string | null;
  codeAbbr: string | null;
  branchCompany: string | null;
  branchCompanyAbbr: string | null;
  undertaker: string | null;
  packageLeader: string | null;
  projectManager: string | null;
  selfContractAmount: Decimalish | null;
  industryType: string | null;
  provinceCity: string | null;
  siteLocation: string | null;
  projectAddress: string | null;
  materialOrigin: string | null;
  status: string | null;
  description: string | null;
  settlementStartDate: string | null;
  startDate: string | null;
  endDate: string | null;
  managerId: string | null;
  createdAt: string;
  version: number;
  updatedAt: string;
  /** 列表/详情 `include.members`：项目成员 */
  members?: ProjectMemberRow[];
}

/**
 * 项目创建/更新请求体（**仅可写字段**，全部可选——create/update 共用）。
 *
 * ⚠️ 用显式的可写字段集，而非 `Partial<ProjectRow>`：行类型里的 `id / createdAt / updatedAt /
 * version / members` 是服务端生成/关联字段，不该出现在请求体。后端 `pickFields` 虽会剥离多余字段，
 * 但类型层应如实表达「哪些能传」，与 `ContractWritePayload` / `SettlementCreatePayload` 同范式。
 */
export type ProjectWritePayload = Partial<
  Pick<
    ProjectRow,
    | 'code'
    | 'name'
    | 'nameAbbr'
    | 'codeAbbr'
    | 'branchCompany'
    | 'branchCompanyAbbr'
    | 'undertaker'
    | 'packageLeader'
    | 'projectManager'
    | 'selfContractAmount'
    | 'industryType'
    | 'provinceCity'
    | 'siteLocation'
    | 'projectAddress'
    | 'materialOrigin'
    | 'status'
    | 'description'
    | 'settlementStartDate'
    | 'startDate'
    | 'endDate'
    | 'managerId'
  >
>;

/** 项目行**可能的全部键**（跨端契约校验用）。 */
export const PROJECT_ROW_KEYS = [
  'id', 'code', 'name', 'nameAbbr', 'codeAbbr', 'branchCompany', 'branchCompanyAbbr', 'undertaker',
  'packageLeader', 'projectManager', 'selfContractAmount', 'industryType', 'provinceCity', 'siteLocation',
  'projectAddress', 'materialOrigin', 'status', 'description', 'settlementStartDate', 'startDate', 'endDate',
  'managerId', 'createdAt', 'version', 'updatedAt', 'members',
] as const;

/** 项目成员（`ProjectMember` + `include.user`）。 */
export interface ProjectMemberRow {
  id: string;
  projectId: string;
  userId: string;
  roleCode: string;
  createdAt: string;
  user?: {
    id: string;
    realName: string | null;
    username: string;
    phone?: string | null;
    email?: string | null;
  };
}

/** `GET /projects/options` 等下拉精简项。 */
export interface ProjectOption {
  id: string;
  name: string;
  code: string;
}

/** `GET /projects` 列表查询参数。 */
export interface ProjectListParams {
  page?: number;
  pageSize?: number;
  keyword?: string;
  status?: string;
}

/** `GET /projects` 列表响应（`Paged<ProjectRow>`）。 */
export interface ProjectListResponse {
  list: ProjectRow[];
  total: number;
  page: number;
  pageSize: number;
}
