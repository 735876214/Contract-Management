import { Allow, IsInt, IsOptional, IsString } from 'class-validator';

/**
 * 资产台账写接口 DTO（2026-12-12 DTO 治理 · 第六批）。
 * 字段对齐 asset.service 的 ASSET_FIELDS：
 * date, sourceCode, categoryL1Code, categoryFocusCode, name, spec, unit, qty, price, supplierId,
 * receiveUnit, responsible, inUseQty, idleQty, scrapQty, lostQty, remark, turnoverCount,
 * originalPrice, transferOutPrice。
 * qty/price/各数量/金额用 `num()` 归一、turnoverCount 用 intField、date 用 new Date() → 均 @Allow 放行，
 * 派生金额（totalAmount 等）由 service `derived()` 重算；update 需 version（versionedUpdate）。
 */
export class CreateAssetDto {
  @Allow()
  date?: any;

  @IsString()
  @IsOptional()
  sourceCode?: string;

  @IsString()
  @IsOptional()
  categoryL1Code?: string;

  @IsString()
  @IsOptional()
  categoryFocusCode?: string;

  @IsString()
  @IsOptional()
  name?: string;

  @IsString()
  @IsOptional()
  spec?: string;

  @IsString()
  @IsOptional()
  unit?: string;

  @Allow()
  qty?: any;

  @Allow()
  price?: any;

  @IsString()
  @IsOptional()
  supplierId?: string;

  @IsString()
  @IsOptional()
  receiveUnit?: string;

  @IsString()
  @IsOptional()
  responsible?: string;

  @Allow()
  inUseQty?: any;

  @Allow()
  idleQty?: any;

  @Allow()
  scrapQty?: any;

  @Allow()
  lostQty?: any;

  @IsString()
  @IsOptional()
  remark?: string;

  @Allow()
  turnoverCount?: any;

  @Allow()
  originalPrice?: any;

  @Allow()
  transferOutPrice?: any;
}

export class UpdateAssetDto extends CreateAssetDto {
  /** 乐观锁版本号（versionedUpdate 需要，assertVersion 强制） */
  @IsInt()
  @IsOptional()
  version?: number;
}
