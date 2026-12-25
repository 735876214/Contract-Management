import { Allow, IsInt, IsOptional, IsString } from 'class-validator';

/**
 * 付款记录写接口 DTO（2026-12-12 DTO 治理 · 第五批）。
 * 字段严格对齐 payment.service 的 RECORD_FIELDS（create）/ RECORD_UPDATE_FIELDS（= RECORD_FIELDS 去 projectId）。
 * 金额 amount 用 finiteAmount()（'1e999' 抛 400）→ @Allow 放行原始值，语义校验留 service。
 * payDate 用 toDate、payMonth 由 resolvePayMonth 派生 → @Allow/@IsString 放行。
 */

export class CreatePaymentRecordDto {
  @IsString()
  @IsOptional()
  contractId?: string;

  /** 付款月份 YYYY-MM，可缺省（由付款日期推导），service resolvePayMonth */
  @IsString()
  @IsOptional()
  payMonth?: string;

  @Allow()
  amount?: any;

  @IsString()
  @IsOptional()
  methodCode?: string;

  @Allow()
  payDate?: any;

  @IsString()
  @IsOptional()
  receiptUrl?: string;

  @IsString()
  @IsOptional()
  statusCode?: string;

  @IsString()
  @IsOptional()
  remark?: string;
}

export class UpdatePaymentRecordDto {
  @IsString()
  @IsOptional()
  contractId?: string;

  @IsString()
  @IsOptional()
  payMonth?: string;

  @Allow()
  amount?: any;

  @IsString()
  @IsOptional()
  methodCode?: string;

  @Allow()
  payDate?: any;

  @IsString()
  @IsOptional()
  receiptUrl?: string;

  @IsString()
  @IsOptional()
  statusCode?: string;

  @IsString()
  @IsOptional()
  remark?: string;

  @IsInt()
  @IsOptional()
  version?: number;
}
