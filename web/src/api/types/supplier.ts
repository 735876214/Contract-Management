/**
 * 供应商库域（`supplierApi`）。
 * 真理源：`server/src/modules/supplier/supplier.service.ts` + `schema.prisma` 的 `Supplier`。
 *
 * 无金额字段——全是字符串 / Int。列表项额外带 `contractCount`（引用该供应商的合同数）。
 */

/** 供应商行（`Supplier`；列表项另带 contractCount）。 */
export interface SupplierRow {
  id: string;
  name: string;
  legalPerson: string | null;
  legalPhone: string | null;
  contractAuthPerson: string | null;
  contractAuthPhone: string | null;
  contractAuthIdNo: string | null;
  contactName: string | null;
  contactPhone: string | null;
  contactEmail: string | null;
  bankName: string | null;
  bankAccount: string | null;
  address: string | null;
  remark: string | null;
  status: number;
  projectId: string | null;
  createdAt: string;
  version: number;
  updatedAt: string;
  /** 列表项补充：引用该供应商的合同数 */
  contractCount?: number;
}

/** 供应商行**可能的全部键**。 */
export const SUPPLIER_ROW_KEYS = [
  'id', 'name', 'legalPerson', 'legalPhone', 'contractAuthPerson', 'contractAuthPhone', 'contractAuthIdNo',
  'contactName', 'contactPhone', 'contactEmail', 'bankName', 'bankAccount', 'address', 'remark', 'status',
  'projectId', 'createdAt', 'version', 'updatedAt', 'contractCount',
] as const;

/**
 * 供应商创建/更新请求体（**仅可写字段**，全部可选）。
 * 不含 `id / createdAt / updatedAt / version / contractCount`（服务端生成/派生），见 project.ts 同名说明。
 */
export type SupplierWritePayload = Partial<
  Pick<
    SupplierRow,
    | 'name'
    | 'legalPerson'
    | 'legalPhone'
    | 'contractAuthPerson'
    | 'contractAuthPhone'
    | 'contractAuthIdNo'
    | 'contactName'
    | 'contactPhone'
    | 'contactEmail'
    | 'bankName'
    | 'bankAccount'
    | 'address'
    | 'remark'
    | 'status'
    | 'projectId'
  >
>;

/** `GET /suppliers/options` 一项。 */
export interface SupplierOption {
  id: string;
  name: string;
  legalPerson: string | null;
  contactName: string | null;
  contactPhone: string | null;
  bankName: string | null;
  bankAccount: string | null;
}

/** `GET /suppliers` 列表查询参数。 */
export interface SupplierListParams {
  page?: number;
  pageSize?: number;
  keyword?: string;
  status?: number;
}

/** `GET /suppliers` 列表响应。 */
export interface SupplierListResponse {
  list: SupplierRow[];
  total: number;
  page: number;
  pageSize: number;
}
