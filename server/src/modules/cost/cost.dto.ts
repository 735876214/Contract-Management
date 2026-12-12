import { Allow, IsArray, IsInt, IsOptional, IsString } from 'class-validator';

/**
 * 成本模块（分包领用单据 / 月度盈亏分析）写接口 DTO（2026-12-12 DTO 治理 · 第六批）。
 *
 * 只做入口类型/形状校验；语义（分包单位存在/启用、期间唯一、状态合法、明细逐行归一与快照只读校验、
 * 金额 num() 归一、快照派生）全部保留在 service。
 */

/* ---------------- 分包领用单据 ---------------- */

/**
 * 新建领用单据（labor-receiving.createDoc）：读取 subcontractorId（必填）、period（YYYY-MM，必填）、contractName。
 * period/存在性等语义校验留 service。
 */
export class CreateLaborReceivingDocDto {
  @IsString()
  @IsOptional()
  subcontractorId?: string;

  @IsString()
  @IsOptional()
  period?: string;

  @IsString()
  @IsOptional()
  contractName?: string;
}

/**
 * 更新领用单据（labor-receiving.updateDoc）：头字段 {contractName, status, remark} + details 明细数组
 * （DETAIL_FIELDS: materialName, spec, unit, designQtyCum, lossRate, returnQty, stockTakeQty, remark）+ version。
 * 明细逐行 upsert（按 name+spec+unit 唯一键、数量 num() 归一、单位不可改）→ @IsArray 保留整数组。
 */
export class UpdateLaborReceivingDocDto {
  @IsString()
  @IsOptional()
  contractName?: string;

  @IsString()
  @IsOptional()
  status?: string;

  @IsString()
  @IsOptional()
  remark?: string;

  @IsArray()
  @IsOptional()
  details?: any[];

  @IsInt()
  @IsOptional()
  version?: number;
}

/* ---------------- 月度盈亏分析 ---------------- */

/**
 * 新建月度盈亏分析（monthly-profit-loss.create）：HEADER_FIELDS = period, sixSavingsAmount,
 * totalDeductAmount, remark。period 必填 YYYY-MM（语义留 service）；金额 num() 归一 → @Allow。
 */
export class CreateMonthlyProfitLossDto {
  @IsString()
  @IsOptional()
  period?: string;

  @Allow()
  sixSavingsAmount?: any;

  @Allow()
  totalDeductAmount?: any;

  @IsString()
  @IsOptional()
  remark?: string;
}

/**
 * 更新月度盈亏分析（monthly-profit-loss.update）：HEADER_FIELDS 去 period（period 不可改）+
 * details 明细手改数组（每项含 id；快照列只读校验在 service）+ version。
 */
export class UpdateMonthlyProfitLossDto {
  @Allow()
  sixSavingsAmount?: any;

  @Allow()
  totalDeductAmount?: any;

  @IsString()
  @IsOptional()
  remark?: string;

  @IsArray()
  @IsOptional()
  details?: any[];

  @IsInt()
  @IsOptional()
  version?: number;
}
