import { Allow, IsInt, IsOptional, IsString } from 'class-validator';

/**
 * 劳务授权台账（分包授权委托书）写接口 DTO（2026-12-12 DTO 治理 · 第六批）。
 *
 * 字段对齐 labor.service 的 EDITABLE_FIELDS（pick() 读取）：
 * subcontractorName, subcontractContent, subcontractId, legalPerson, authorizedPerson,
 * authorizedPersonIdNo, projectName, idCardFront, idCardBack, signatureScreenshot, signedAuthFile,
 * authStartDate, authEndDate, remark。
 * pick() 对日期两列 toDate、空串归 null，附件 URL 过 checkFileUrl 白名单 → 均 @Allow/字符串放行，语义留 service。
 */

export class CreateLaborDto {
  @IsString()
  @IsOptional()
  subcontractorName?: string;

  @IsString()
  @IsOptional()
  subcontractContent?: string;

  @IsString()
  @IsOptional()
  subcontractId?: string;

  @IsString()
  @IsOptional()
  legalPerson?: string;

  @IsString()
  @IsOptional()
  authorizedPerson?: string;

  @IsString()
  @IsOptional()
  authorizedPersonIdNo?: string;

  @IsString()
  @IsOptional()
  projectName?: string;

  @Allow()
  idCardFront?: any;

  @Allow()
  idCardBack?: any;

  @Allow()
  signatureScreenshot?: any;

  @Allow()
  signedAuthFile?: any;

  @Allow()
  authStartDate?: any;

  @Allow()
  authEndDate?: any;

  @IsString()
  @IsOptional()
  remark?: string;
}

/**
 * 更新劳务台账（update：pick 字段 + status（仅编辑中/已完成可设）+ version 乐观锁）。
 * status 若传非法值 service 只忽略（不报错），故用 @IsString 宽松。
 */
export class UpdateLaborDto extends CreateLaborDto {
  @IsString()
  @IsOptional()
  status?: string;

  @IsInt()
  @IsOptional()
  version?: number;
}

/** 导出 PDF 触发落库（exportMark：pick 字段 + 可选 id 用于按 id 去重复核） */
export class ExportMarkLaborDto extends CreateLaborDto {
  @IsString()
  @IsOptional()
  id?: string;
}

/** 完成（complete：上传承办两附件；service 读 signedAuthFile/signatureScreenshot，其余走 pick） */
export class CompleteLaborDto extends CreateLaborDto {
  @IsInt()
  @IsOptional()
  version?: number;
}

/**
 * 委托书预览（render=renderSubcontractorLetter，纯只读渲染，不写库）：
 * SubcontractorLetterData = subcontractorName, subcontractContent, subcontractId, legalPerson,
 * authorizedPerson, authorizedPersonIdNo, projectName, remark。
 */
export class PreviewLaborLetterDto {
  @IsString()
  @IsOptional()
  subcontractorName?: string;

  @IsString()
  @IsOptional()
  subcontractContent?: string;

  @IsString()
  @IsOptional()
  subcontractId?: string;

  @IsString()
  @IsOptional()
  legalPerson?: string;

  @IsString()
  @IsOptional()
  authorizedPerson?: string;

  @IsString()
  @IsOptional()
  authorizedPersonIdNo?: string;

  @IsString()
  @IsOptional()
  projectName?: string;

  @IsString()
  @IsOptional()
  remark?: string;
}
