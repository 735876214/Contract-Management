import { Allow, IsInt, IsOptional, IsString } from 'class-validator';

/**
 * 付款手续写接口 DTO（2026-12-12 DTO 治理 · 第五批）。
 * 字段对齐 payment-procedure.service 的 FIELDS = projectId, supplierId, contractId, code, payDate, statusCode, remark。
 * projectId 由 create 路径参数决定（白名单含但它会被 path 覆盖），此处仍声明以便 update/内部调用不丢；
 * payDate 用 toDate → @Allow 放行。
 */

export class CreatePaymentProcedureDto {
  @IsString()
  @IsOptional()
  supplierId?: string;

  @IsString()
  @IsOptional()
  contractId?: string;

  @IsString()
  @IsOptional()
  code?: string;

  @Allow()
  payDate?: any;

  @IsString()
  @IsOptional()
  statusCode?: string;

  @IsString()
  @IsOptional()
  remark?: string;
}

export class UpdatePaymentProcedureDto {
  @IsString()
  @IsOptional()
  supplierId?: string;

  @IsString()
  @IsOptional()
  contractId?: string;

  @IsString()
  @IsOptional()
  code?: string;

  @Allow()
  payDate?: any;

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
