import { Allow, IsArray, IsInt, IsOptional, IsString } from 'class-validator';

/**
 * 物资模块写接口 DTO（2026-12-12 DTO 治理 · 第六批）。
 *
 * 只做入口类型/形状校验；语义（分类字典校验、单位 resolveUnit、计量单位不可改、金额 qty/price/taxRate `num()`
 * 归一、含税单价/合价服务端重算、派生/去重/跨项目校验）全部保留在 material.service。
 * 金额/数量/排序号依赖 `num()` 归一或结构不定 → @Allow / @IsArray 放行原始值。
 */

/** 物资基础信息（BASE_FIELDS：name, spec, categoryLevel1, categoryLevel2, mdmCode, dscCode, unit, isAsset, isSafetyMaterial, status, remark） */
export class CreateMaterialBaseDto {
  @IsString()
  @IsOptional()
  name?: string;

  @IsString()
  @IsOptional()
  spec?: string;

  @IsString()
  @IsOptional()
  categoryLevel1?: string;

  @IsString()
  @IsOptional()
  categoryLevel2?: string;

  @IsString()
  @IsOptional()
  mdmCode?: string;

  @IsString()
  @IsOptional()
  dscCode?: string;

  @IsString()
  @IsOptional()
  unit?: string;

  @Allow()
  isAsset?: any;

  @Allow()
  isSafetyMaterial?: any;

  @Allow()
  status?: any;

  @IsString()
  @IsOptional()
  remark?: string;
}

/** 更新物资基础信息：字段同 BASE_FIELDS + 乐观锁 version（updateBase 调 assertVersion，必须回传 version，否则 409） */
export class UpdateMaterialBaseDto extends CreateMaterialBaseDto {
  @IsInt()
  @IsOptional()
  version?: number;
}

/** 从物资基础库派生合同清单（derive：{contractId, materialIds[]}） */
export class DeriveContractMaterialsDto {
  @IsString()
  @IsOptional()
  contractId?: string;

  @IsArray()
  @IsOptional()
  materialIds?: string[];
}

/**
 * 合同物资清单行（ROW_FIELDS：contractId, materialBaseId, unit, qty, priceBeforeTax, taxRatePct, remark, sortOrder）。
 * qty/priceBeforeTax/taxRatePct/sortOrder 由 service `num()` 归一 → @Allow。
 */
export class CreateContractMaterialRowDto {
  @IsString()
  @IsOptional()
  contractId?: string;

  @IsString()
  @IsOptional()
  materialBaseId?: string;

  @IsString()
  @IsOptional()
  unit?: string;

  @Allow()
  qty?: any;

  @Allow()
  priceBeforeTax?: any;

  @Allow()
  taxRatePct?: any;

  @IsString()
  @IsOptional()
  remark?: string;

  @Allow()
  sortOrder?: any;
}

export class UpdateContractMaterialRowDto extends CreateContractMaterialRowDto {
  /** updateRow 调 assertVersion，必须回传 version，否则 409 */
  @IsInt()
  @IsOptional()
  version?: number;
}

/** 清单排序（sortRows：{ items: [{id, sortOrder}] }；逐行 map 校验归属，数组放行） */
export class SortContractMaterialsDto {
  // items 用 any（非 any[]）：controller 直接 `body?.items` 透传给 service（service 用 !Array.isArray 判空并抛 400），
  // 用 any[] 会让 `any[] | undefined` 与 service 形参 `{id,sortOrder}[]` 不兼容而 TS 报错。
  @Allow()
  items?: any;
}
