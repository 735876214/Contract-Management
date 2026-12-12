import { Allow, IsArray, IsBoolean, IsInt, IsOptional, IsString } from 'class-validator';

/**
 * 采购模块写接口 DTO（2026-12-12 DTO 治理 · 第四批）。
 *
 * 统一遵循前几批口径：
 * - 全局 `ValidationPipe({ whitelist:true, transform:true })`，未开 forbidNonWhitelisted；
 *   换成 DTO 后按字段做入口类型校验，多余字段静默丢弃（与 pickFields 同语义）。
 * - **只做入口类型/形状校验；一切业务语义校验保留在 service**：状态迁移、金额有限性
 *   (`numOf/min:0`)、枚举字典(`dict.validate`)、行数组逐行归一、日期解析(dateOf)、
 *   三方自洽、条款快照、基础库校验等全在 service。
 * - **复杂/嵌套/结构不定字段一律 @Allow() 放行原始值，或 @IsArray() 保留整个数组**
 *   （whitelist 不遍历数组元素）：表格行(inquiryRows/costRows/items 等)、附件数组、
 *   评审分数数组、供应商/候选人快照……都不强行 @IsNumber，以免抢 service 的有限性/归一报错
 *   或破坏 null/'' 语义。
 * - ⚠️ 每个端点凡 service 真正读取的字段都必须在 DTO 声明，否则会被 whitelist **静默丢弃**，
 *   导致表单某列存不进去（比报错更难查）。凡带 `body?.version` 的保存接口都必须声明 version。
 */

/* ============================================================
 * A. 采购阶段表单（procurement-stage-forms.service.ts）
 * ============================================================ */

/**
 * 框架协议事前说明（saveFrameworkExplanation）。读取：
 * frameworkIntro(text)、negotiation(text)、inquiryRows(表格)、priceCompareRows(表格)、
 * execution(text)、costRows(表格)、attachments(附件数组)、referenceSuppliers(表格)。
 * upsertStageRecord 也读取 body?.version（在 service 另行传入），见下 —— 该端点**没有**传 version。
 * 表格行/附件都由 service 逐行 numOf/textOf 归一 → @Allow 放行。
 */
export class SaveFrameworkExplanationDto {
  @IsString()
  @IsOptional()
  frameworkIntro?: string;

  @IsString()
  @IsOptional()
  negotiation?: string;

  @Allow()
  inquiryRows?: any;

  @Allow()
  priceCompareRows?: any;

  @IsString()
  @IsOptional()
  execution?: string;

  @Allow()
  costRows?: any;

  @Allow()
  attachments?: any;

  @Allow()
  referenceSuppliers?: any;
}

/**
 * 采前会会议纪要（savePreMeetingMinutes）。读取：meetingTime(date)、content/host/attendees/
 * writer/reviewer/techQuality/acceptance/paymentTerms(text)、purchaseItems(表格)、costRows(表格)、
 * inquirySheets(附件数组)。表格/附件 service 逐行归一 → @Allow。
 */
export class SavePreMeetingMinutesDto {
  @IsString()
  @IsOptional()
  meetingTime?: string;

  @IsString()
  @IsOptional()
  content?: string;

  @IsString()
  @IsOptional()
  host?: string;

  @IsString()
  @IsOptional()
  attendees?: string;

  @IsString()
  @IsOptional()
  writer?: string;

  @IsString()
  @IsOptional()
  reviewer?: string;

  @Allow()
  purchaseItems?: any;

  @IsString()
  @IsOptional()
  techQuality?: string;

  @IsString()
  @IsOptional()
  acceptance?: string;

  @IsString()
  @IsOptional()
  paymentTerms?: string;

  @Allow()
  costRows?: any;

  @Allow()
  inquirySheets?: any;
}

/**
 * 采购公告（saveNotice）。读取：procurementNo(text)、procurementTime(date)、content(text)、
 * contacts(数组)、contactPhones(数组)、**version**（upsertStageRecord 乐观锁）。
 */
export class SaveNoticeDto {
  @IsString()
  @IsOptional()
  procurementNo?: string;

  @IsString()
  @IsOptional()
  procurementTime?: string;

  @IsString()
  @IsOptional()
  content?: string;

  @Allow()
  contacts?: any;

  @Allow()
  contactPhones?: any;

  @IsInt()
  @IsOptional()
  version?: number;
}

/**
 * 采购文件（saveDocument）。读取：procurementTime(date)、responseDeposit(num)、
 * quoteDescription(text)、**version**。
 */
export class SaveDocumentDto {
  @IsString()
  @IsOptional()
  procurementTime?: string;

  /** 响应保证金：service numOf(min:0) 归一 → @Allow 保留原始值 */
  @Allow()
  responseDeposit?: any;

  @IsString()
  @IsOptional()
  quoteDescription?: string;

  @IsInt()
  @IsOptional()
  version?: number;
}

/**
 * 成交报告（saveResultReport）。读取：unitCount/approvedCount/participantCount/abstainCount/
 * validFileCount(intOf)、openTime(date)、openPlace/reviewMembers(text)、suppliers(数组)、
 * candidates(数组，逐项校验 name/finalPreTaxPrice)、**version**。
 */
export class SaveResultReportDto {
  @Allow()
  unitCount?: any;

  @IsString()
  @IsOptional()
  openTime?: string;

  @IsString()
  @IsOptional()
  openPlace?: string;

  @IsString()
  @IsOptional()
  reviewMembers?: string;

  @Allow()
  approvedCount?: any;

  @Allow()
  participantCount?: any;

  @Allow()
  abstainCount?: any;

  @Allow()
  validFileCount?: any;

  /** 响应单位明细（导入生成，快照数组）→ @Allow 保留 */
  @Allow()
  suppliers?: any;

  /** 拟推荐成交候选人（快照数组，service 逐项校验 name/finalPreTaxPrice）→ @Allow 保留 */
  @Allow()
  candidates?: any;

  @IsInt()
  @IsOptional()
  version?: number;
}

/**
 * 结构化投标单位（saveBidders）。读取：bidders 数组，每项 {id, status, bidFileUrl,
 * finalPreTaxTotal, remark}（service 逐行 dict.validate + numOf 归一 + 越权校验）→ 用 @IsArray 保留整数组。
 */
export class SaveBiddersDto {
  @IsArray()
  @IsOptional()
  bidders?: any[];
}

/**
 * 评标记录（saveEvaluations，全量替换）。读取：evaluations 数组，每项
 * {bidderId, evaluator, score, rank, conclusion, comment, evaluatedAt}（service 逐行校验+归一）→ @IsArray 保留。
 */
export class SaveEvaluationsDto {
  @IsArray()
  @IsOptional()
  evaluations?: any[];
}

/**
 * 采购价格对比表（savePriceCompare）。读取：pricingMethod(text，枚举 FIXED/FLOATING 由 service 校验)、
 * benefitAnalysis(text)、items 数组（每项 {materialBaseId, dealPrice, remark}，dealPrice numOf 归一）、**version**。
 */
export class SavePriceCompareDto {
  @IsString()
  @IsOptional()
  pricingMethod?: string;

  @IsString()
  @IsOptional()
  benefitAnalysis?: string;

  @Allow()
  items?: any;

  @IsInt()
  @IsOptional()
  version?: number;
}

/** 总采购清单单行（saveTotalList 每项读取：materialBaseId/unit/materialName/spec/qty/incomePrice/stdCost/marketPrice/infoPrice/planPrice） */
export class TotalListItemDto {
  @IsString()
  @IsOptional()
  materialBaseId?: string;

  @IsString()
  @IsOptional()
  materialName?: string;

  @IsString()
  @IsOptional()
  spec?: string;

  @IsString()
  @IsOptional()
  unit?: string;

  @Allow()
  qty?: any;

  @Allow()
  incomePrice?: any;

  @Allow()
  stdCost?: any;

  @Allow()
  marketPrice?: any;

  @Allow()
  infoPrice?: any;

  @Allow()
  planPrice?: any;
}

/**
 * 保存总采购清单（saveTotalList）：controller 传 `body?.items ?? []`。
 * service 对每行做 numOf(min:0) + 基础库/计量单位字典校验 + 控制价≤市场价 门禁 → 行数值 @Allow。
 */
export class SaveTotalListDto {
  @Allow()
  items?: any;
}

/**
 * 新建采购任务（procurement-task.service.create）：读取
 * type(必填，isTaskType 校验)、content(必填)、purpose、preMeetingRequired(布尔)、procurementCategory。
 * type/content 的"必填"语义校验留 service（给出中文报错），这里只做类型。
 */
export class CreateProcurementTaskDto {
  @IsString()
  @IsOptional()
  type?: string;

  @IsString()
  @IsOptional()
  content?: string;

  @IsString()
  @IsOptional()
  purpose?: string;

  @IsBoolean()
  @IsOptional()
  preMeetingRequired?: boolean;

  @IsString()
  @IsOptional()
  procurementCategory?: string;
}

/**
 * 编辑采购任务基本信息（procurement-task.service.update）：读取
 * content/purpose/procurementCategory/techQuality/acceptanceMethod/paymentMethod、
 * preMeetingRequired(布尔)、四个条款 id（technicalClauseId/qualityClauseId/paymentClauseId/
 * acceptanceClauseId，service 里 null 或 '' → null 三态）、**version**。
 * 条款 id 依赖「null/''→null」语义 → @Allow 放行原始值。
 */
export class UpdateProcurementTaskDto {
  @IsString()
  @IsOptional()
  content?: string;

  @IsString()
  @IsOptional()
  purpose?: string;

  @IsString()
  @IsOptional()
  procurementCategory?: string;

  @IsString()
  @IsOptional()
  techQuality?: string;

  @IsString()
  @IsOptional()
  acceptanceMethod?: string;

  @IsString()
  @IsOptional()
  paymentMethod?: string;

  @Allow()
  technicalClauseId?: any;

  @Allow()
  qualityClauseId?: any;

  @Allow()
  paymentClauseId?: any;

  @Allow()
  acceptanceClauseId?: any;

  @IsBoolean()
  @IsOptional()
  preMeetingRequired?: boolean;

  @IsInt()
  @IsOptional()
  version?: number;
}

/* ============================================================
 * B. 采购模板（procurement-template.service.ts）
 * ============================================================ */

/**
 * 新建采购模板（procurement-template.service.create）：读取
 * moduleType(必填，isModuleType 校验)、templateName(必填)、content(必填)、variables(string[])、
 * tags、status(数字，normalizeStatus 归一)。必填语义留 service。
 */
export class CreateProcurementTemplateDto {
  @IsString()
  @IsOptional()
  moduleType?: string;

  @IsString()
  @IsOptional()
  templateName?: string;

  @IsString()
  @IsOptional()
  content?: string;

  @IsArray()
  @IsOptional()
  variables?: string[];

  @Allow()
  tags?: any;

  @Allow()
  status?: any;
}

/**
 * 更新采购模板（procurement-template.service.update）：读取
 * moduleType/templateName/content/variables(string[])/tags/status + **version**。
 */
export class UpdateProcurementTemplateDto {
  @IsString()
  @IsOptional()
  moduleType?: string;

  @IsString()
  @IsOptional()
  templateName?: string;

  @IsString()
  @IsOptional()
  content?: string;

  @IsArray()
  @IsOptional()
  variables?: string[];

  @Allow()
  tags?: any;

  @Allow()
  status?: any;

  @IsInt()
  @IsOptional()
  version?: number;
}