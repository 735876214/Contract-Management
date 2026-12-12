import {
  Allow,
  IsArray,
  IsBoolean,
  IsInt,
  IsNumber,
  IsOptional,
  IsString,
  Max,
  Min,
  ValidateNested,
} from 'class-validator';
import { Type, Transform } from 'class-transformer';

/**
 * 财务台账写接口 DTO（2026-12-12 DTO 治理 · 第一批）。
 *
 * 设计取舍（为什么这样做、不会破坏前端）：
 * - 全局 `ValidationPipe` 已是 `{ whitelist: true, transform: true }`（未开 forbidNonWhitelisted），
 *   所以只要把 controller 的 `@Body() body: any` 换成 DTO 类型，就会：
 *   ① 按 DTO 声明的字段做**类型与范围**校验（金额正数/上限、枚举白名单、必填）；
 *   ② 未声明的多余字段被**静默丢弃**（与既有 pickFields「容忍前端多余字段、不报错」语义一致），
 *      不会像 forbidNonWhitelisted 那样把老请求打成 400/500。
 * - 金额字段：前端表单常把数字控件值当**字符串**回传，历史 service 用 `Number()` 宽容转换；
 *   这里用 `@Transform` 统一「空串/空值 → undefined（视作未提供，保持部分更新语义）」，其余转数字，
 *   再由 `@IsNumber/@Min/@Max` 卡上界与非负，既保留旧宽容度，又把 NaN/负数/超大数挡在入口。
 * - **update 必须带 `version`**：`assertVersion()` 缺 version 会直接 409（乐观锁），
 *   故 update DTO 显式声明 `version`，否则 whitelist 会把它丢掉导致所有编辑报「缺少 version」。
 * - 字段清单严格对照 finance.service.ts 里对应的 `FACTORING_FIELDS / PAYABLE_FIELDS / PAYMENT_FIELDS`
 *   以及各 create/update 实际读取的字段，逐个覆盖，避免漏字段被 whitelist 清理。
 *
 * 金额上限沿用业务合理量级（单笔 ≤ 1e12，约「万亿」级，远超真实合同额），
 * 只为挡住明显异常（手滑多打几个 0 / 科学计数溢出），不改变正常业务。
 */
const AMOUNT_MAX = 1_000_000_000_000; // 1e12

/** 金额/比例：空串或 null → undefined（未提供）；否则 Number()。与 service 的 finiteNumber 口径对齐。 */
const EmptyToUndefined = () =>
  Transform(({ value }) => (value === '' || value === null ? undefined : typeof value === 'string' ? Number(value) : value));

/* ---------------------------- 保理费用 ---------------------------- */

export class CreateFactoringDto {
  /** 关联合同（create 必需；由 service 再做项目归属校验） */
  @IsString()
  contractId!: string;

  @IsString()
  @IsOptional()
  seqNo?: string;

  /** 融资日期 YYYY-MM-DD；service 转 Date，非法日期转 null */
  @IsString()
  @IsOptional()
  financingDate?: string;

  @EmptyToUndefined()
  @IsNumber({}, { message: '融资金额必须是有效数字' })
  @Min(0, { message: '融资金额不能为负数' })
  @Max(AMOUNT_MAX, { message: '融资金额超出允许范围' })
  @IsOptional()
  financingAmount?: number;

  @EmptyToUndefined()
  @IsNumber({}, { message: '实际到账金额必须是有效数字' })
  @Min(0, { message: '实际到账金额不能为负数' })
  @Max(AMOUNT_MAX, { message: '实际到账金额超出允许范围' })
  @IsOptional()
  actualReceipt?: number;

  @EmptyToUndefined()
  @IsNumber({}, { message: '融资利息必须是有效数字' })
  @Min(0, { message: '融资利息不能为负数' })
  @Max(AMOUNT_MAX, { message: '融资利息超出允许范围' })
  @IsOptional()
  financingInterest?: number;

  @EmptyToUndefined()
  @IsNumber({}, { message: '手续费必须是有效数字' })
  @Min(0, { message: '手续费不能为负数' })
  @Max(AMOUNT_MAX, { message: '手续费超出允许范围' })
  @IsOptional()
  handlingFee?: number;

  /** 结算月份 YYYY-MM；service 用 assertYearMonth 校验格式 */
  @IsString()
  @IsOptional()
  settlementMonth?: string;

  @IsString()
  @IsOptional()
  remark?: string;
}

/** 更新：字段全部可选（部分更新）+ 必须带乐观锁 version */
export class UpdateFactoringDto {
  @IsString()
  @IsOptional()
  seqNo?: string;

  @IsString()
  @IsOptional()
  financingDate?: string;

  @EmptyToUndefined()
  @IsNumber({}, { message: '融资金额必须是有效数字' })
  @Min(0, { message: '融资金额不能为负数' })
  @Max(AMOUNT_MAX, { message: '融资金额超出允许范围' })
  @IsOptional()
  financingAmount?: number;

  @EmptyToUndefined()
  @IsNumber({}, { message: '实际到账金额必须是有效数字' })
  @Min(0, { message: '实际到账金额不能为负数' })
  @Max(AMOUNT_MAX, { message: '实际到账金额超出允许范围' })
  @IsOptional()
  actualReceipt?: number;

  @EmptyToUndefined()
  @IsNumber({}, { message: '融资利息必须是有效数字' })
  @Min(0, { message: '融资利息不能为负数' })
  @Max(AMOUNT_MAX, { message: '融资利息超出允许范围' })
  @IsOptional()
  financingInterest?: number;

  @EmptyToUndefined()
  @IsNumber({}, { message: '手续费必须是有效数字' })
  @Min(0, { message: '手续费不能为负数' })
  @Max(AMOUNT_MAX, { message: '手续费超出允许范围' })
  @IsOptional()
  handlingFee?: number;

  @IsString()
  @IsOptional()
  settlementMonth?: string;

  @IsString()
  @IsOptional()
  remark?: string;

  /** 乐观锁版本号（assertVersion 强制要求，勿删） */
  @IsInt()
  @IsOptional()
  version?: number;
}

/* ---------------------------- 应付款项（逾期利息主表） ---------------------------- */

/** 分期：normalizeTranches 读取 tranches[].ratio / .payableDate */
export class OverdueTrancheDto {
  @EmptyToUndefined()
  @IsNumber({}, { message: '分期比例必须是有效数字' })
  @Min(0, { message: '分期比例不能为负数' })
  @Max(1, { message: '分期比例不能超过 1（即 100%）' })
  @IsOptional()
  ratio?: number;

  @IsString()
  @IsOptional()
  payableDate?: string;
}

export class CreateOverdueDto {
  @IsString()
  contractId!: string;

  /** 结算月份 YYYY-MM（service 必填校验 + assertYearMonth） */
  @IsString()
  settlementMonth!: string;

  /** 材料款金额：service 要求 > 0 */
  @EmptyToUndefined()
  @IsNumber({}, { message: '材料款金额必须是有效数字' })
  @Min(0, { message: '材料款金额不能为负数' })
  @Max(AMOUNT_MAX, { message: '材料款金额超出允许范围' })
  materialAmount!: number;

  @EmptyToUndefined()
  @IsNumber({}, { message: '付款比例必须是有效数字' })
  @Min(0, { message: '付款比例不能为负数' })
  @Max(1, { message: '付款比例不能超过 1（即 100%）' })
  @IsOptional()
  paymentRatio?: number;

  @IsBoolean()
  @IsOptional()
  waived?: boolean;

  @EmptyToUndefined()
  @IsNumber({}, { message: '期初开累必须是有效数字' })
  @Min(0, { message: '期初开累不能为负数' })
  @Max(AMOUNT_MAX, { message: '期初开累超出允许范围' })
  @IsOptional()
  prevCumulative?: number;

  @IsString()
  @IsOptional()
  remark?: string;

  /** 分期方案（可选；不传则由 paymentRatio 推导） */
  @IsArray()
  @ValidateNested({ each: true })
  @Type(() => OverdueTrancheDto)
  @IsOptional()
  tranches?: OverdueTrancheDto[];
}

export class UpdateOverdueDto {
  @IsString()
  @IsOptional()
  settlementMonth?: string;

  @EmptyToUndefined()
  @IsNumber({}, { message: '材料款金额必须是有效数字' })
  @Min(0, { message: '材料款金额不能为负数' })
  @Max(AMOUNT_MAX, { message: '材料款金额超出允许范围' })
  @IsOptional()
  materialAmount?: number;

  @EmptyToUndefined()
  @IsNumber({}, { message: '付款比例必须是有效数字' })
  @Min(0, { message: '付款比例不能为负数' })
  @Max(1, { message: '付款比例不能超过 1（即 100%）' })
  @IsOptional()
  paymentRatio?: number;

  @IsString()
  @IsOptional()
  payableDate?: string;

  @IsBoolean()
  @IsOptional()
  waived?: boolean;

  @EmptyToUndefined()
  @IsNumber({}, { message: '期初开累必须是有效数字' })
  @Min(0, { message: '期初开累不能为负数' })
  @Max(AMOUNT_MAX, { message: '期初开累超出允许范围' })
  @IsOptional()
  prevCumulative?: number;

  @IsString()
  @IsOptional()
  remark?: string;

  @IsBoolean()
  @IsOptional()
  isSettlementPeriod?: boolean;

  @IsInt()
  @IsOptional()
  periodSeq?: number;

  @IsInt()
  @IsOptional()
  version?: number;
}

/* ---------------------------- 付款流水（子表） ---------------------------- */

export class CreateOverduePaymentDto {
  @IsString()
  contractId!: string;

  /** 付款金额：service 要求 > 0 */
  @EmptyToUndefined()
  @IsNumber({}, { message: '付款金额必须是有效数字' })
  @Min(0, { message: '付款金额不能为负数' })
  @Max(AMOUNT_MAX, { message: '付款金额超出允许范围' })
  paymentAmount!: number;

  /** 付款日期 YYYY-MM-DD（service 必填校验） */
  @IsString()
  paymentDate!: string;

  @IsString()
  @IsOptional()
  remark?: string;
}

export class UpdateOverduePaymentDto {
  @IsString()
  @IsOptional()
  paymentDate?: string;

  @EmptyToUndefined()
  @IsNumber({}, { message: '付款金额必须是有效数字' })
  @Min(0, { message: '付款金额不能为负数' })
  @Max(AMOUNT_MAX, { message: '付款金额超出允许范围' })
  @IsOptional()
  paymentAmount?: number;

  @IsString()
  @IsOptional()
  remark?: string;

  @IsInt()
  @IsOptional()
  version?: number;
}

/* ============================================================
 * 第三批补充（2026-12-12）：合同资金参数 / 逾期预览 / 逾期生成
 * 这三个端点 service 对「null=清空、''、Number() 报错、逐字段 finiteNumber」有强语义依赖，
 * 故都用 @Allow() 放行原始值，DTO 只做最外层形状（必填 contractId、数组形状），
 * 绝不用 @IsNumber 抢在 service 之前报另一种错 / 把 '' 提前归一。
 * ============================================================ */

/**
 * 合同资金参数（updateContractParams）。
 * service 读 paymentMode（null=清空）、monthlyRate（>0）、graceDays（非负整数）、interestCapRatio（非负），
 * 各自判 null/''/Number 并给出专属报错文案 —— 全部放行原始值交 service。
 */
export class UpdateContractParamsDto {
  /** 付款安排：字符串枚举（100/3382/M65_1/M65_3/CUSTOM），null 表示清空，交 service assertPaymentMode */
  @Allow()
  paymentMode?: unknown;

  @Allow()
  monthlyRate?: unknown;

  @Allow()
  graceDays?: unknown;

  @Allow()
  interestCapRatio?: unknown;
}

/**
 * 逾期利息预览（previewOverdue）：body 读 contractId 与 drafts 数组，drafts 每项
 * {id?, settlementMonth, periodSeq?, materialAmount, paymentRatio?, payableDate?, waived?}。
 * drafts 结构复杂且 service 逐字段 finiteNumber 归一 → 用 @IsArray() 保留原数组、不逐个校验（whitelist 不遍历数组元素）。
 */
export class PreviewOverdueDto {
  /** 合同 ID（service 里 String(body.contractId).trim() 后判空，必填） */
  @IsString()
  contractId!: string;

  @IsArray()
  @IsOptional()
  drafts?: any[];
}

/**
 * 生成逾期应付款项（generateOverdue）：controller 读 body.contractId / body.settlementMonth /
 * Number(body.materialAmount)。materialAmount 用 @Allow 保留原值（Number() 与后续 finiteNumber 在 service）。
 */
export class GenerateOverdueDto {
  @IsString()
  contractId!: string;

  @IsString()
  settlementMonth!: string;

  @Allow()
  materialAmount?: unknown;
}

