import { Allow, IsInt, IsOptional, IsString } from 'class-validator';

/**
 * 日报写接口 DTO（2026-12-12 DTO 治理 · 第五批）。
 *
 * 设计取舍：
 * - 全局 ValidationPipe 已 `{ whitelist:true, transform:true }`：换 DTO 后按字段做入口类型校验，
 *   多余字段静默丢弃（与 pickFields/normalize 同语义）。
 * - `daily-report.service` 的 normalize() 以 `{...data}` 直接铺进 Prisma `create/update`——
 *   只要字段进了 Prisma 模型就会被写入。因此 DTO **必须覆盖 DailyReport 所有可写标量字段**，
 *   否则 whitelist 会把前端提交的列静默丢掉（表单某列存不进去，比报错更难查）。
 * - 只做入口类型/形状；语义（金额/数量 `num()` 归一、金额派生重算、枚举字典、日期 toDate、
 *   steelCount 截断、confirm* 由服务端维护）全部保留在 service —— 金额/数量/日期用 @Allow 放行原始值。
 * - confirmStatusCode/confirmedBy/confirmedAt/confirmRemark 由 confirm() 维护、service 会主动删除，
 *   故不在 DTO 声明（即便前端误传也会被 whitelist 清掉，与 service 意图一致）。
 */

export class CreateDailyReportDto {
  @IsString()
  @IsOptional()
  materialBaseId?: string;

  @Allow()
  periodYear?: any;

  @Allow()
  periodMonth?: any;

  @Allow()
  entryDate?: any;

  @Allow()
  exitDate?: any;

  @IsString()
  @IsOptional()
  contractId?: string;

  @IsString()
  @IsOptional()
  isAsset?: string;

  @IsString()
  @IsOptional()
  isSafetyMaterial?: string;

  @IsString()
  @IsOptional()
  assetSupervision?: string;

  @IsString()
  @IsOptional()
  department?: string;

  @IsString()
  @IsOptional()
  personnel?: string;

  @IsString()
  @IsOptional()
  assetStatus?: string;

  @IsString()
  @IsOptional()
  sourceCode?: string;

  @IsString()
  @IsOptional()
  materialCategory?: string;

  @IsString()
  @IsOptional()
  materialType?: string;

  @IsString()
  @IsOptional()
  materialName?: string;

  @IsString()
  @IsOptional()
  steelBrand?: string;

  @Allow()
  steelCount?: any;

  @IsString()
  @IsOptional()
  spec?: string;

  @IsString()
  @IsOptional()
  unit?: string;

  @Allow()
  weighQty?: any;

  @Allow()
  deductQty?: any;

  @Allow()
  settleQty?: any;

  @IsString()
  @IsOptional()
  isWeighed?: string;

  @IsString()
  @IsOptional()
  noAcceptReason?: string;

  @Allow()
  priceBeforeTax?: any;

  @Allow()
  taxRatePct?: any;

  @Allow()
  priceAfterTax?: any;

  @Allow()
  amountBeforeTax?: any;

  @Allow()
  amountAfterTax?: any;

  @IsString()
  @IsOptional()
  supplierId?: string;

  @IsString()
  @IsOptional()
  receiveUnit?: string;

  @IsString()
  @IsOptional()
  receiver?: string;

  @IsString()
  @IsOptional()
  laborContract?: string;

  @IsString()
  @IsOptional()
  usePosition?: string;

  @IsString()
  @IsOptional()
  isProxy?: string;

  @IsString()
  @IsOptional()
  plateNo?: string;

  @IsString()
  @IsOptional()
  receiptNo?: string;

  @IsString()
  @IsOptional()
  receiptOrderId?: string;

  @IsString()
  @IsOptional()
  remark?: string;

  @IsString()
  @IsOptional()
  subcontractPeriod?: string;

  @Allow()
  incomePrice?: any;

  @Allow()
  incomeAmount?: any;

  @Allow()
  stdPrice?: any;

  @Allow()
  stdAmount?: any;
}

export class UpdateDailyReportDto extends CreateDailyReportDto {
  /** 乐观锁版本号（assertVersion 强制要求，勿删） */
  @IsInt()
  @IsOptional()
  version?: number;
}
