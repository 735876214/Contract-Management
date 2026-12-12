import { Allow, IsInt, IsOptional, IsString } from 'class-validator';

/**
 * 其他项目 写接口 DTO（2026-12-12 DTO 治理 · 第七批）。
 * OTHER_PROJECT_FIELDS = code, name, remark, status。语义（编码唯一等）留 service。
 */
export class CreateOtherProjectDto {
  @IsString() @IsOptional() code?: string;
  @IsString() @IsOptional() name?: string;
  @IsString() @IsOptional() remark?: string;
  @Allow() status?: any;
}

export class UpdateOtherProjectDto extends CreateOtherProjectDto {
  /** service.update 调 assertVersion，必须回传 version，否则 409 */
  @IsInt()
  @IsOptional()
  version?: number;
}
