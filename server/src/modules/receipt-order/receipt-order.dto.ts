import { Allow, IsArray, IsInt, IsOptional, IsString } from 'class-validator';

/**
 * 收领单写接口 DTO（2026-12-12 DTO 治理 · 第五批）。
 *
 * 字段对齐 receipt-order.service.normalizeHeader()（以及 create/update 里 resolveSettlementId /
 * assertPartySelection / assertPartiesInProject / validateDynamic 读取的字段）：
 *   supplierType, supplierId, supplyUnitId, supplierName, receivingUnitId, receivingUnitName,
 *   receivingUnitType, subcontractId, subcontractName, supplySubcontractId, supplySubcontractName,
 *   subcontractorId, isAssetFlag, receiver, materialContractId, materialContractNo, remark,
 *   scanUrl, scanFileName, orderDate, settlementId；
 * 明细 details[]（DETAIL_ALLOWED_FIELDS）；update 带 version。
 *
 * 只做入口类型/形状；语义（单位类型必填、合同归属、字典、明细综合单价/总价服务端重算、
 * 结算单自动匹配、资产台账）全部保留在 service。
 * - 明细行结构复杂且逐行归一（num/公式重算/sortOrder 覆盖）→ @IsArray 保留整个数组。
 * - scanUrl/orderDate/settlementId 依赖「undefined=不改 vs null=解绑/清空」三态 → @Allow 放行原始值。
 */

export class CreateReceiptOrderDto {
  @IsString()
  @IsOptional()
  supplierType?: string;

  @IsString()
  @IsOptional()
  supplierId?: string;

  @IsString()
  @IsOptional()
  supplyUnitId?: string;

  @IsString()
  @IsOptional()
  supplierName?: string;

  @IsString()
  @IsOptional()
  receivingUnitId?: string;

  @IsString()
  @IsOptional()
  receivingUnitName?: string;

  @IsString()
  @IsOptional()
  receivingUnitType?: string;

  @IsString()
  @IsOptional()
  subcontractId?: string;

  @IsString()
  @IsOptional()
  subcontractName?: string;

  @IsString()
  @IsOptional()
  supplySubcontractId?: string;

  @IsString()
  @IsOptional()
  supplySubcontractName?: string;

  @IsString()
  @IsOptional()
  subcontractorId?: string;

  @IsString()
  @IsOptional()
  isAssetFlag?: string;

  @IsString()
  @IsOptional()
  receiver?: string;

  @IsString()
  @IsOptional()
  materialContractId?: string;

  @IsString()
  @IsOptional()
  materialContractNo?: string;

  @IsString()
  @IsOptional()
  remark?: string;

  /** 扫描件 URL/键：undefined=不改、null/''=清空 → @Allow 放行原始值 */
  @Allow()
  scanUrl?: any;

  @IsString()
  @IsOptional()
  scanFileName?: string;

  /** 单据日期 YYYY-MM-DD，service toDate；undefined=不改 → @Allow */
  @Allow()
  orderDate?: any;

  /** 手工指定/解绑结算单：undefined=自动匹配、null=解绑 → @Allow */
  @Allow()
  settlementId?: any;

  /** 明细行数组（逐行归一：综合单价/总价服务端算） */
  @IsArray()
  @IsOptional()
  details?: any[];
}

export class UpdateReceiptOrderDto {
  @IsString()
  @IsOptional()
  supplierType?: string;

  @IsString()
  @IsOptional()
  supplierId?: string;

  @IsString()
  @IsOptional()
  supplyUnitId?: string;

  @IsString()
  @IsOptional()
  supplierName?: string;

  @IsString()
  @IsOptional()
  receivingUnitId?: string;

  @IsString()
  @IsOptional()
  receivingUnitName?: string;

  @IsString()
  @IsOptional()
  receivingUnitType?: string;

  @IsString()
  @IsOptional()
  subcontractId?: string;

  @IsString()
  @IsOptional()
  subcontractName?: string;

  @IsString()
  @IsOptional()
  supplySubcontractId?: string;

  @IsString()
  @IsOptional()
  supplySubcontractName?: string;

  @IsString()
  @IsOptional()
  subcontractorId?: string;

  @IsString()
  @IsOptional()
  isAssetFlag?: string;

  @IsString()
  @IsOptional()
  receiver?: string;

  @IsString()
  @IsOptional()
  materialContractId?: string;

  @IsString()
  @IsOptional()
  materialContractNo?: string;

  @IsString()
  @IsOptional()
  remark?: string;

  @Allow()
  scanUrl?: any;

  @IsString()
  @IsOptional()
  scanFileName?: string;

  @Allow()
  orderDate?: any;

  @Allow()
  settlementId?: any;

  @IsArray()
  @IsOptional()
  details?: any[];

  @IsInt()
  @IsOptional()
  version?: number;
}
