import { Allow, IsArray, IsInt, IsOptional, IsString } from 'class-validator';

/**
 * 合同模板 / 条款 写接口 DTO（2026-12-12 DTO 治理 · 第七批）。
 * 只做入口类型/形状；语义（分类字典校验、状态 statusOf 归一、版本派生、变量快照、乐观锁）留 service。
 */

/**
 * 新建合同模板（create）：TPL_FIELDS = name, categoryCode, tags, status, content, fileUrl, fileName,
 * pageSetup, projectId, parentId, createdBy, version + 非白名单字段 variables（模板变量数组，逐项 varKey/varLabel/...）。
 * projectId 归属只认请求上下文（service 覆盖），这里仍声明避免被 whitelist 丢弃其存在性判断；status/version 由 service 处理。
 */
export class CreateTemplateDto {
  @IsString() @IsOptional() name?: string;
  @IsString() @IsOptional() categoryCode?: string;
  @Allow() tags?: any;
  @Allow() status?: any;
  @IsString() @IsOptional() content?: string;
  @Allow() fileUrl?: any;
  @IsString() @IsOptional() fileName?: string;
  @Allow() pageSetup?: any;
  @IsString() @IsOptional() projectId?: string;
  @IsString() @IsOptional() parentId?: string;
  @Allow() createdBy?: any;
  @Allow() version?: any;
  /** 模板变量数组（service 转成 variables.create；结构不定 → @IsArray 保留） */
  @IsArray() @IsOptional() variables?: any[];
}

/** 更新合同模板（update）：同上 + 乐观锁 version（assertVersion 强制） */
export class UpdateTemplateDto extends CreateTemplateDto {
  @IsInt() @IsOptional() version?: number;
}

/** 新建条款（createClause）：CLAUSE_FIELDS = title, content, categoryCode, type, sortOrder, status, createdBy */
export class CreateClauseDto {
  @IsString() @IsOptional() title?: string;
  @IsString() @IsOptional() content?: string;
  @IsString() @IsOptional() categoryCode?: string;
  @IsString() @IsOptional() type?: string;
  @Allow() sortOrder?: any;
  @Allow() status?: any;
  @Allow() createdBy?: any;
}

/** 更新条款（updateClause）：字段同 CLAUSE_FIELDS */
export class UpdateClauseDto extends CreateClauseDto {}
