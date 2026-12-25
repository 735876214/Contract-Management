import { Allow, ArrayNotEmpty, IsArray, IsNotEmpty, IsOptional, IsString } from 'class-validator';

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

/**
 * 字典项排序（2026-12-16 登录/数据录入审计）：
 * 以前 sortItems 的入参是内联对象类型（{ typeCode: string; ids: string[] }）——TS 类型在运行时被擦除，
 * ValidationPipe 拿不到元数据（无 class-validator 校验）→ 传 ids='x' 会 payload.ids.map 抛 TypeError 500；
 * 也不校验 ids 属于 typeCode（能否改别的字典类型的 sortOrder 只靠调用方自觉）。
 * 这里用 DTO 做入口类型闸门 + service 里校验「ids 全是该 typeCode 的项」。
 */
export class SortDictItemsDto {
  @IsString()
  @IsNotEmpty({ message: 'typeCode 不能为空' })
  typeCode!: string;

  @IsArray()
  @ArrayNotEmpty({ message: 'ids 不能为空数组' })
  @IsString({ each: true })
  ids!: string[];
}
