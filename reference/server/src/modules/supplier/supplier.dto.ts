import { Allow, IsInt, IsOptional, IsString } from 'class-validator';

/**
 * 供应商 写接口 DTO（2026-12-12 DTO 治理 · 第七批）。
 * SUPPLIER_FIELDS = name, legalPerson, legalPhone, contractAuthPerson, contractAuthPhone, contractAuthIdNo,
 * contactName, contactPhone, contactEmail, bankName, bankAccount, address, remark, status, projectId。
 * 语义（共享范围、状态归一、唯一性）留 service。
 */
export class CreateSupplierDto {
  @IsString() @IsOptional() name?: string;
  @IsString() @IsOptional() legalPerson?: string;
  @IsString() @IsOptional() legalPhone?: string;
  @IsString() @IsOptional() contractAuthPerson?: string;
  @IsString() @IsOptional() contractAuthPhone?: string;
  @IsString() @IsOptional() contractAuthIdNo?: string;
  @IsString() @IsOptional() contactName?: string;
  @IsString() @IsOptional() contactPhone?: string;
  @IsString() @IsOptional() contactEmail?: string;
  @IsString() @IsOptional() bankName?: string;
  @IsString() @IsOptional() bankAccount?: string;
  @IsString() @IsOptional() address?: string;
  @IsString() @IsOptional() remark?: string;
  @Allow() status?: any;
  @IsString() @IsOptional() projectId?: string;
}

export class UpdateSupplierDto extends CreateSupplierDto {
  /** service.update 调 assertVersion，必须回传 version，否则 409 */
  @IsInt()
  @IsOptional()
  version?: number;
}
