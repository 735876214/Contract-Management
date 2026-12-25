import { Allow, IsInt, IsOptional, IsString } from 'class-validator';

/**
 * 单据模板 写接口 DTO（2026-12-12 DTO 治理 · 第七批）。
 * DOC_EXCEL_FIELDS = name, categoryCode, tags, status, fileUrl, fileName, createdBy。语义留 service。
 */
export class CreateDocTemplateDto {
  @IsString() @IsOptional() name?: string;
  @IsString() @IsOptional() categoryCode?: string;
  @Allow() tags?: any;
  @Allow() status?: any;
  @Allow() fileUrl?: any;
  @IsString() @IsOptional() fileName?: string;
  @Allow() createdBy?: any;
}

export class UpdateDocTemplateDto extends CreateDocTemplateDto {
  /** service.update 调 assertVersion（version 仅用于乐观锁，pickFields 白名单不含 version，不会写进 payload） */
  @IsInt()
  @IsOptional()
  version?: number;
}
