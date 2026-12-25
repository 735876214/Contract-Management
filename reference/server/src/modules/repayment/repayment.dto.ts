import { Allow, IsArray, IsInt, IsOptional, IsString } from 'class-validator';

/**
 * 还款协议写接口 DTO（2026-12-12 DTO 治理 · 第五批）。
 * 字段对齐 repayment.service.normalize()：code, supplierId, contractId, material,
 * settleAmount, agreedDebtAmount, paidBeforeSign, paidAfterSign, overdueUnpaid, remark, signDate；
 * 明细 details[]（normalizeDetail 读 period/amount/dueDate(别名 date)/remark）；update 带 version。
 * 金额用 num()（''/null 三态）+ signDate 用 toDate → @Allow 放行原始值；details 结构复杂逐行归一 → @IsArray 保留。
 */
export class CreateRepaymentDto {
  @IsString()
  @IsOptional()
  code?: string;

  @IsString()
  @IsOptional()
  supplierId?: string;

  @IsString()
  @IsOptional()
  contractId?: string;

  @IsString()
  @IsOptional()
  material?: string;

  @Allow()
  settleAmount?: any;

  @Allow()
  agreedDebtAmount?: any;

  @Allow()
  paidBeforeSign?: any;

  @Allow()
  paidAfterSign?: any;

  @Allow()
  overdueUnpaid?: any;

  @IsString()
  @IsOptional()
  remark?: string;

  @Allow()
  signDate?: any;

  /** 约定还款明细（每项 {period, amount, dueDate|date, remark}，service 逐行归一） */
  @IsArray()
  @IsOptional()
  details?: any[];
}

export class UpdateRepaymentDto {
  @IsString()
  @IsOptional()
  code?: string;

  @IsString()
  @IsOptional()
  supplierId?: string;

  @IsString()
  @IsOptional()
  contractId?: string;

  @IsString()
  @IsOptional()
  material?: string;

  @Allow()
  settleAmount?: any;

  @Allow()
  agreedDebtAmount?: any;

  @Allow()
  paidBeforeSign?: any;

  @Allow()
  paidAfterSign?: any;

  @Allow()
  overdueUnpaid?: any;

  @IsString()
  @IsOptional()
  remark?: string;

  @Allow()
  signDate?: any;

  @IsArray()
  @IsOptional()
  details?: any[];

  @IsInt()
  @IsOptional()
  version?: number;
}
