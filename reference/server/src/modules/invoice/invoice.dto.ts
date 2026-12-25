import { Allow, IsArray, IsInt, IsOptional, IsString, ValidateNested } from 'class-validator';
import { Type } from 'class-transformer';

/**
 * 发票写接口 DTO（2026-12-12 DTO 治理 · 第二批）。
 *
 * 设计原则（照第一批 finance.dto.ts，并尊重发票服务对「三态』的强依赖）：
 * - 全局 ValidationPipe 已 `{ whitelist:true, transform:true }`：换 DTO 后按字段做类型校验，
 *   多余字段静默丢弃（与 pickFields 同语义）。
 * - **不抢 service 语义校验**：金额三件套自洽（容差 1 分）、税前必填、负金额拦截、
 *   红冲关联不可改、状态迁移（assertStatusTransition）等全部保留在 service。
 * - **statusCode / redOfInvoiceId / 金额三件套用 `@Allow()` 放行原始值**（不加 @IsNumber/@IsString）：
 *   · statusCode：update 里 `data.statusCode !== undefined ? data.statusCode ?? null : before`——
 *     `undefined`=不改、`null`=显式置空，必须原样透传到 service；
 *   · redOfInvoiceId：`''`=清空→归一 null，必须让 '' 通过（@IsString 会把 '' 之外的 null 卡掉，
 *     且不能把 '' 提前归一，否则与 service「空串转 null」重复/冲突）；
 *   · 金额：service 用 `num()`（''/NaN→null）且 create 有负金额/税前必填/自洽校验，
 *     放行原始值交 service 是唯一不改变语义的做法。
 * - 其余纯文本字段 @IsString 宽松校验；update 带 version（乐观锁 assertVersion 强制）。
 */

/* ---------------------------- 单条发票 ---------------------------- */

export class CreateInvoiceDto {
  @IsString()
  @IsOptional()
  contractId?: string;

  @IsString()
  @IsOptional()
  settlementId?: string;

  @IsString()
  @IsOptional()
  goodsCategory?: string;

  @IsString()
  @IsOptional()
  settlePeriod?: string;

  @IsString()
  @IsOptional()
  invoiceCode?: string;

  @IsString()
  @IsOptional()
  invoiceNo?: string;

  @IsString()
  @IsOptional()
  typeCode?: string;

  @IsString()
  @IsOptional()
  invoiceDate?: string;

  @IsString()
  @IsOptional()
  issuer?: string;

  @IsString()
  @IsOptional()
  receiver?: string;

  /** 金额三件套（税前/税率%/含税）：放行原始值，交 service num() + 自洽/负值/必填校验 */
  @Allow()
  amountBeforeTax?: unknown;

  @Allow()
  taxRatePct?: unknown;

  @Allow()
  amountWithTax?: unknown;

  @IsString()
  @IsOptional()
  receiveDate?: string;

  @IsString()
  @IsOptional()
  reviewStatus?: string;

  @IsString()
  @IsOptional()
  responsiblePerson?: string;

  @IsString()
  @IsOptional()
  financeTransferStatus?: string;

  @IsString()
  @IsOptional()
  imageUrl?: string;

  @IsString()
  @IsOptional()
  statusCode?: string;

  /** 原票外键：空串 '' 需放行（service 归一为 null），故用 @Allow 而非 @IsString */
  @Allow()
  redOfInvoiceId?: unknown;

  @IsString()
  @IsOptional()
  remark?: string;
}

export class UpdateInvoiceDto {
  @IsString()
  @IsOptional()
  contractId?: string;

  @IsString()
  @IsOptional()
  settlementId?: string;

  @IsString()
  @IsOptional()
  goodsCategory?: string;

  @IsString()
  @IsOptional()
  settlePeriod?: string;

  @IsString()
  @IsOptional()
  invoiceCode?: string;

  @IsString()
  @IsOptional()
  invoiceNo?: string;

  @IsString()
  @IsOptional()
  typeCode?: string;

  @IsString()
  @IsOptional()
  invoiceDate?: string;

  @IsString()
  @IsOptional()
  issuer?: string;

  @IsString()
  @IsOptional()
  receiver?: string;

  @Allow()
  amountBeforeTax?: unknown;

  @Allow()
  taxRatePct?: unknown;

  @Allow()
  amountWithTax?: unknown;

  @IsString()
  @IsOptional()
  receiveDate?: string;

  @IsString()
  @IsOptional()
  reviewStatus?: string;

  @IsString()
  @IsOptional()
  responsiblePerson?: string;

  @IsString()
  @IsOptional()
  financeTransferStatus?: string;

  @IsString()
  @IsOptional()
  imageUrl?: string;

  /** ⚠️ undefined=不改、null=显式置空：必须允许 null（@Allow 放行任意值） */
  @Allow()
  statusCode?: unknown;

  @Allow()
  redOfInvoiceId?: unknown;

  @IsString()
  @IsOptional()
  remark?: string;

  /** 乐观锁版本号（assertVersion 强制要求，勿删） */
  @IsInt()
  @IsOptional()
  version?: number;
}

/* ---------------------------- 批量识别导入 ---------------------------- */

/**
 * 批量导入的单条：字段对照 `batchCreate` 实际读取的 `it.*`。
 * invoiceNo 是业务必填（service 里 `if (!invoiceNo) throw 发票号码为空`），DTO 只要求字符串；
 * 金额用 @Allow 放行，交 service `num()`（税前必填、含税按税率重算都在 service）。
 */
export class InvoiceBatchItemDto {
  @IsString()
  invoiceNo!: string;

  @IsString()
  @IsOptional()
  contractId?: string;

  @IsString()
  @IsOptional()
  goodsCategory?: string;

  @IsString()
  @IsOptional()
  invoiceCode?: string;

  @IsString()
  @IsOptional()
  typeCode?: string;

  @IsString()
  @IsOptional()
  invoiceDate?: string;

  @IsString()
  @IsOptional()
  issuer?: string;

  @Allow()
  amountBeforeTax?: unknown;

  @Allow()
  taxRatePct?: unknown;

  @Allow()
  amountWithTax?: unknown;

  @IsString()
  @IsOptional()
  remark?: string;
}

export class InvoiceBatchDto {
  @IsArray()
  @ValidateNested({ each: true })
  @Type(() => InvoiceBatchItemDto)
  items!: InvoiceBatchItemDto[];
}
