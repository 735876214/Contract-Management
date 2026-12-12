import { Allow, IsInt, IsOptional, IsString } from 'class-validator';

/**
 * 分包商 写接口 DTO（2026-12-12 DTO 治理 · 第七批）。
 * SUBCONTRACTOR_FIELDS = name, creditCode, legalPerson, contactName, contactPhone, remark, status。语义留 service。
 */
export class CreateSubcontractorDto {
  @IsString() @IsOptional() name?: string;
  @IsString() @IsOptional() creditCode?: string;
  @IsString() @IsOptional() legalPerson?: string;
  @IsString() @IsOptional() contactName?: string;
  @IsString() @IsOptional() contactPhone?: string;
  @IsString() @IsOptional() remark?: string;
  @Allow() status?: any;
}

export class UpdateSubcontractorDto extends CreateSubcontractorDto {
  /** service.update 调 assertVersion，必须回传 version，否则 409 */
  @IsInt()
  @IsOptional()
  version?: number;
}
