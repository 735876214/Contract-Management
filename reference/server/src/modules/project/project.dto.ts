import { Allow, IsInt, IsOptional, IsString } from 'class-validator';

/**
 * 项目写接口 DTO（2026-12-12 DTO 治理 · 第五批）。
 * 字段严格对齐 project.service 的 PROJECT_FIELDS：
 * code, name, nameAbbr, codeAbbr, branchCompany, branchCompanyAbbr, undertaker, packageLeader,
 * projectManager, selfContractAmount, industryType, provinceCity, siteLocation, projectAddress,
 * materialOrigin, status, description, startDate, endDate, managerId, settlementStartDate。
 * selfContractAmount 用 num()（Decimal? 脏值归一）、日期字段用 toDate、枚举走 dict → 均 @Allow/字符串放行，
 * 语义校验留 service；update 需 version。
 */

export class CreateProjectDto {
  @IsString()
  @IsOptional()
  code?: string;

  @IsString()
  @IsOptional()
  name?: string;

  @IsString()
  @IsOptional()
  nameAbbr?: string;

  @IsString()
  @IsOptional()
  codeAbbr?: string;

  @IsString()
  @IsOptional()
  branchCompany?: string;

  @IsString()
  @IsOptional()
  branchCompanyAbbr?: string;

  @IsString()
  @IsOptional()
  undertaker?: string;

  @IsString()
  @IsOptional()
  packageLeader?: string;

  @IsString()
  @IsOptional()
  projectManager?: string;

  @Allow()
  selfContractAmount?: any;

  @IsString()
  @IsOptional()
  industryType?: string;

  @IsString()
  @IsOptional()
  provinceCity?: string;

  @IsString()
  @IsOptional()
  siteLocation?: string;

  @IsString()
  @IsOptional()
  projectAddress?: string;

  @IsString()
  @IsOptional()
  materialOrigin?: string;

  @IsString()
  @IsOptional()
  status?: string;

  @IsString()
  @IsOptional()
  description?: string;

  @Allow()
  startDate?: any;

  @Allow()
  endDate?: any;

  @IsString()
  @IsOptional()
  managerId?: string;

  @Allow()
  settlementStartDate?: any;
}

export class UpdateProjectDto extends CreateProjectDto {
  @IsInt()
  @IsOptional()
  version?: number;
}
