import {
  Allow,
  IsArray,
  IsInt,
  IsNumber,
  IsOptional,
  IsString,
  Max,
  Min,
  ValidateNested,
} from 'class-validator';
import { Type } from 'class-transformer';
import { AMOUNT_MAX, EmptyToUndefined } from '../../common/dto';

/**
 * 结算单 + 结算台账写接口 DTO（2026-12-12 DTO 治理 · 第二批）。
 *
 * 设计原则（照第一批 finance.dto.ts，并针对结算域的特殊语义做取舍）：
 * - 全局 `ValidationPipe({ whitelist:true, transform:true })`，未开 forbidNonWhitelisted：
 *   换成 DTO 后按字段做类型/范围校验，多余字段静默丢弃（与 pickFields 同语义）。
 * - **不抢 service 的语义校验**：数量 qty 非有限（如 "1e999"）抛 400、金额三值自洽、
 *   税前必填、状态迁移、只读派生列（assertLedgerWritable）等**全部保留在 service**。
 *   DTO 只做入口的类型/范围闸门。
 * - **statusCode 允许 null / 缺省**：`update` 里「显式 null = 不改状态」是核心语义
 *   （见 settlement.service.update 的开头）；用 `@Allow()` 放行任意值，绝不能用 @IsString
 *   把它卡掉，否则「不改状态」变成 400。
 * - **金额三件套 amount/deductAmount/actualAmount**：service 用 `num()`（空串/NaN→null）且
 *   update 依赖 `undefined`（不改）与 `''`（清空→null）的区别；这里用 `@Allow()` 放行原始值，
 *   不套 EmptyToUndefined（否则 '' 被改成 undefined，清空失效）。入口仍不许「明显越界」的
 *   ——服务端 num() 会把坏值归一为 null，不会 500。
 * - 台账只读派生列（factoringDiscount 等）**必须列入 DTO**：否则接口收到它们会被 whitelist
 *   静默清掉，service 的 assertLedgerWritable 友好报错就永远触发不到（且导入路径字段会丢）。
 *   只读拦截仍交 service。
 */

/* ---------------------------- 结算明细（嵌套数组） ---------------------------- */

/**
 * 结算明细行（SETTLEMENT_ITEM_FIELDS = materialBaseId, qty, priceBeforeTax, taxRatePct, remark, sortOrder）。
 * ⚠️ qty / priceBeforeTax / taxRatePct 用 `@Allow()` 放行原始值：
 *    - qty 的「非有限抛 400」是 service normalizeItem 的语义（要把 '1e999' 明确拒掉而不是静默 round4 成 0）；
 *    - priceBeforeTax / taxRatePct 由 service `num()` 归一。
 *    若这里用 @IsNumber，会在 service 之前把 '1e999' 之类挡成另一种 400，丢失原本的错误文案与语义。
 */
export class SettlementItemDto {
  @IsString()
  @IsOptional()
  materialBaseId?: string;

  @Allow()
  qty?: unknown;

  @Allow()
  priceBeforeTax?: unknown;

  @Allow()
  taxRatePct?: unknown;

  @IsString()
  @IsOptional()
  remark?: string;

  @IsInt()
  @IsOptional()
  sortOrder?: number;
}

/* ---------------------------- 结算单 ---------------------------- */

export class CreateSettlementDto {
  @IsString()
  @IsOptional()
  contractId?: string;

  @IsString()
  @IsOptional()
  code?: string;

  @IsString()
  @IsOptional()
  typeCode?: string;

  /** 金额三件套：放行原始值，交 service num()（见文件头说明） */
  @Allow()
  amount?: unknown;

  @Allow()
  deductAmount?: unknown;

  @Allow()
  actualAmount?: unknown;

  @IsString()
  @IsOptional()
  settleDate?: string;

  /** create 里 statusCode 缺省 DRAFT（`?? DRAFT`），允许缺省或 null */
  @Allow()
  statusCode?: unknown;

  @IsString()
  @IsOptional()
  remark?: string;

  /** 清单项级明细（可选；create 里 replace 全部明细） */
  @IsArray()
  @ValidateNested({ each: true })
  @Type(() => SettlementItemDto)
  @IsOptional()
  items?: SettlementItemDto[];
}

export class UpdateSettlementDto {
  @IsString()
  @IsOptional()
  contractId?: string;

  @IsString()
  @IsOptional()
  code?: string;

  @IsString()
  @IsOptional()
  typeCode?: string;

  @Allow()
  amount?: unknown;

  @Allow()
  deductAmount?: unknown;

  @Allow()
  actualAmount?: unknown;

  @IsString()
  @IsOptional()
  settleDate?: string;

  /** ⚠️ 显式 null = 不改状态：必须允许 null 通过（@Allow 放行任意值） */
  @Allow()
  statusCode?: unknown;

  @IsString()
  @IsOptional()
  remark?: string;

  /** 传了才 replace-all 明细（service: if (data.items) ...） */
  @IsArray()
  @ValidateNested({ each: true })
  @Type(() => SettlementItemDto)
  @IsOptional()
  items?: SettlementItemDto[];

  /** 乐观锁版本号（assertVersion 强制要求，勿删） */
  @IsInt()
  @IsOptional()
  version?: number;
}

/* ---------------------------- 结算台账 ---------------------------- */

/**
 * 台账金额字段较多，统一用「可选金额」口径：EmptyToUndefined + IsNumber + [0, AMOUNT_MAX]。
 * 与 service `num()` 的差别：非数字串（如 'abc'）这里会 400，service 会静默 null——是对入口更严的
 * 合理收紧；空串/缺省仍视作未提供（`num('')===null` 同义）。settleCount 是整数、isOnAccount 是 yes_no code。
 */
export class CreateLedgerDto {
  @IsString()
  @IsOptional()
  contractId?: string;

  /** 结算月份 YYYY-MM（service assertYearMonth 校验格式） */
  @IsString()
  @IsOptional()
  settleMonth?: string;

  @EmptyToUndefined()
  @IsNumber({}, { message: '本月结算额必须是有效数字' })
  @Min(0)
  @Max(AMOUNT_MAX)
  @IsOptional()
  monthSettleAmount?: number;

  @EmptyToUndefined()
  @IsNumber({}, { message: '本月开票额必须是有效数字' })
  @Min(0)
  @Max(AMOUNT_MAX)
  @IsOptional()
  monthInvoiceAmount?: number;

  @IsInt()
  @IsOptional()
  settleCount?: number;

  @EmptyToUndefined()
  @IsNumber({}, { message: '本年结算额必须是有效数字' })
  @Min(0)
  @Max(AMOUNT_MAX)
  @IsOptional()
  yearSettleAmount?: number;

  @EmptyToUndefined()
  @IsNumber({}, { message: '开累采购额必须是有效数字' })
  @Min(0)
  @Max(AMOUNT_MAX)
  @IsOptional()
  cumPurchaseAmount?: number;

  @EmptyToUndefined()
  @IsNumber({}, { message: '开工结算额必须是有效数字' })
  @Min(0)
  @Max(AMOUNT_MAX)
  @IsOptional()
  startSettleAmount?: number;

  @EmptyToUndefined()
  @IsNumber({}, { message: '当月实际采购额必须是有效数字' })
  @Min(0)
  @Max(AMOUNT_MAX)
  @IsOptional()
  monthActualPurchase?: number;

  /** 只读派生列：允许存在（交 service assertLedgerWritable 拦），不可从 DTO 清理 */
  @EmptyToUndefined()
  @IsNumber({}, { message: '保理贴息必须是有效数字' })
  @Min(0)
  @Max(AMOUNT_MAX)
  @IsOptional()
  factoringDiscount?: number;

  @EmptyToUndefined()
  @IsNumber({}, { message: '逾期利息必须是有效数字' })
  @Min(0)
  @Max(AMOUNT_MAX)
  @IsOptional()
  overdueInterest?: number;

  @EmptyToUndefined()
  @IsNumber({}, { message: '本年结算收入必须是有效数字' })
  @Min(0)
  @Max(AMOUNT_MAX)
  @IsOptional()
  yearSettleIncome?: number;

  @EmptyToUndefined()
  @IsNumber({}, { message: '开累结算收入必须是有效数字' })
  @Min(0)
  @Max(AMOUNT_MAX)
  @IsOptional()
  cumSettleIncome?: number;

  /** 是否挂账：yes_no 字典 code（service dict.validate 校验）；空/缺省放行 */
  @IsString()
  @IsOptional()
  isOnAccount?: string;

  @IsString()
  @IsOptional()
  remark?: string;
}

export class UpdateLedgerDto {
  @IsString()
  @IsOptional()
  contractId?: string;

  @IsString()
  @IsOptional()
  settleMonth?: string;

  @EmptyToUndefined()
  @IsNumber({}, { message: '本月结算额必须是有效数字' })
  @Min(0)
  @Max(AMOUNT_MAX)
  @IsOptional()
  monthSettleAmount?: number;

  @EmptyToUndefined()
  @IsNumber({}, { message: '本月开票额必须是有效数字' })
  @Min(0)
  @Max(AMOUNT_MAX)
  @IsOptional()
  monthInvoiceAmount?: number;

  @IsInt()
  @IsOptional()
  settleCount?: number;

  @EmptyToUndefined()
  @IsNumber({}, { message: '本年结算额必须是有效数字' })
  @Min(0)
  @Max(AMOUNT_MAX)
  @IsOptional()
  yearSettleAmount?: number;

  @EmptyToUndefined()
  @IsNumber({}, { message: '开累采购额必须是有效数字' })
  @Min(0)
  @Max(AMOUNT_MAX)
  @IsOptional()
  cumPurchaseAmount?: number;

  @EmptyToUndefined()
  @IsNumber({}, { message: '开工结算额必须是有效数字' })
  @Min(0)
  @Max(AMOUNT_MAX)
  @IsOptional()
  startSettleAmount?: number;

  @EmptyToUndefined()
  @IsNumber({}, { message: '当月实际采购额必须是有效数字' })
  @Min(0)
  @Max(AMOUNT_MAX)
  @IsOptional()
  monthActualPurchase?: number;

  @EmptyToUndefined()
  @IsNumber({}, { message: '保理贴息必须是有效数字' })
  @Min(0)
  @Max(AMOUNT_MAX)
  @IsOptional()
  factoringDiscount?: number;

  @EmptyToUndefined()
  @IsNumber({}, { message: '逾期利息必须是有效数字' })
  @Min(0)
  @Max(AMOUNT_MAX)
  @IsOptional()
  overdueInterest?: number;

  @EmptyToUndefined()
  @IsNumber({}, { message: '本年结算收入必须是有效数字' })
  @Min(0)
  @Max(AMOUNT_MAX)
  @IsOptional()
  yearSettleIncome?: number;

  @EmptyToUndefined()
  @IsNumber({}, { message: '开累结算收入必须是有效数字' })
  @Min(0)
  @Max(AMOUNT_MAX)
  @IsOptional()
  cumSettleIncome?: number;

  @IsString()
  @IsOptional()
  isOnAccount?: string;

  @IsString()
  @IsOptional()
  remark?: string;

  @IsInt()
  @IsOptional()
  version?: number;
}
