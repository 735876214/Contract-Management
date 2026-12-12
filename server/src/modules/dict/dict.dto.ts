import { Allow, IsOptional, IsString } from 'class-validator';

/**
 * 字典类型 / 字典项 写接口 DTO（2026-12-12 DTO 治理 · 第七批）。
 * 只做入口类型/形状；语义（编码唯一、引用校验、缓存刷新、字典项编码规则）留 dict.service。
 */

/** 字典类型（DICT_TYPE_FIELDS = code, name, remark, sort, status, scope） */
export class CreateDictTypeDto {
  @IsString() @IsOptional() code?: string;
  @IsString() @IsOptional() name?: string;
  @IsString() @IsOptional() remark?: string;
  @Allow() sort?: any;
  @Allow() status?: any;
  @IsString() @IsOptional() scope?: string;
}

export class UpdateDictTypeDto extends CreateDictTypeDto {}

/** 字典项（DICT_ITEM_FIELDS = typeCode, itemCode, itemName, sortOrder, status, color, remark, extField1） */
export class CreateDictItemDto {
  @IsString() @IsOptional() typeCode?: string;
  @IsString() @IsOptional() itemCode?: string;
  @IsString() @IsOptional() itemName?: string;
  @Allow() sortOrder?: any;
  @Allow() status?: any;
  @IsString() @IsOptional() color?: string;
  @IsString() @IsOptional() remark?: string;
  @IsString() @IsOptional() extField1?: string;
}

export class UpdateDictItemDto extends CreateDictItemDto {}
