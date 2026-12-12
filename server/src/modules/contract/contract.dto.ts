import { Allow, IsArray, IsBoolean, IsInt, IsOptional, IsString, IsIn } from 'class-validator';
import { Type } from 'class-transformer';
import { CONTRACT_STATUS } from '../../constants/statuses';

/**
 * 合同状态 DTO（2026-12-12 DTO 治理 · 第一批）。
 *
 * `setStatus` 是「改变合同生命周期状态」的高风险写接口：status 由字符串驱动状态机
 * （DRAFT/APPROVING/SIGNED），必须限定在枚举白名单内。取值单一事实源是
 * `constants/statuses.ts` 的 `CONTRACT_STATUS`——这里引用它而不是裸写字符串，
 * 避免与 service 内部的 `CONTRACT_STATUSES`（同一组值）漂移。
 *
 * service 仍会做更细的迁移守卫（如「置为已签章请用签章功能」），DTO 只做入口的
 * 类型/枚举校验，二者互补、不冲突。
 */
const CONTRACT_STATUS_VALUES = Object.values(CONTRACT_STATUS);

export class SetContractStatusDto {
  @IsIn(CONTRACT_STATUS_VALUES as string[], {
    message: `状态取值非法（只允许 ${CONTRACT_STATUS_VALUES.join(' / ')}）`,
  })
  status!: string;
}

/* ============================================================
 * 合同 create / update DTO（2026-12-12 DTO 治理 · 第三批）
 *
 * 只做入口的类型/形状校验；一切业务语义校验（编号唯一、字典校验、付款方式枚举、
 * 跨项目/改状态/改编号守卫、金额税率校验、补充协议派生、名称自动生成、formData 序列化、
 * 附件白名单清洗、物资派生……）全部保留在 contract.service。
 *
 * ⚠️ 关键：**非 pickFields 字段必须在 DTO 里声明**，否则 whitelist 会把它静默清掉，
 * 导致 attachments（附件）不落库、ext（扩展信息）不保存、materialIds（物资派生）不生效、
 * autoName（自动命名）失效、formData（模板变量）丢失、version（乐观锁）缺失 → 全 409。
 * 这些字段用 @Allow() 放行原始形状，语义交 service。
 * ============================================================ */

/** 合同附件（create/update 传了即 replace-all；service.safeAttachments 会做白名单清洗） */
export class ContractAttachmentDto {
  @IsString()
  @IsOptional()
  fileName?: string;

  @IsString()
  @IsOptional()
  url?: string;

  @Allow()
  size?: unknown;
}

/**
 * 新建合同（@body: pickFields=CONTRACT_FIELDS 的 30 个字段 + attachments/ext/materialIds/autoName/formData/version）。
 * 全部可选（service 自己判 code 必填、status 强制 DRAFT 等），只对字符串/布尔做宽松类型校验。
 */
export class CreateContractDto {
  /** 归属项目（service 用 projectId 参数决定归属，body.projectId 会被 pickFields=CONTRACT_FIELDS 收录，保留放行） */
  @Allow()
  projectId?: unknown;

  @IsString()
  @IsOptional()
  code?: string;

  @IsString()
  @IsOptional()
  name?: string;

  @IsString()
  @IsOptional()
  typeCode?: string;

  @IsString()
  @IsOptional()
  subTypeCode?: string;

  @IsString()
  @IsOptional()
  codeAbbrUsed?: string;

  @Allow()
  yearSeq?: unknown;

  @IsString()
  @IsOptional()
  parentContractId?: string;

  @Allow()
  supplementSeq?: unknown;

  @IsString()
  @IsOptional()
  supplierId?: string;

  @IsString()
  @IsOptional()
  signDate?: string;

  /** 金额/税率：service num() 处理，放行原始值（不要 @IsString/@IsNumber 抢报错） */
  @Allow()
  amount?: unknown;

  @Allow()
  taxRatePct?: unknown;

  @IsString()
  @IsOptional()
  paymentMethodCode?: string;

  @IsBoolean()
  @IsOptional()
  isFramework?: boolean;

  @IsBoolean()
  @IsOptional()
  isSupplement?: boolean;

  @IsString()
  @IsOptional()
  supplementTypeCode?: string;

  @Allow()
  execStatus?: unknown;

  /** 付款安排：100/3382/M65_1/M65_3/CUSTOM，service assertPaymentMode 校验 */
  @IsString()
  @IsOptional()
  paymentMode?: string;

  @IsString()
  @IsOptional()
  technicalClauseId?: string;

  @IsString()
  @IsOptional()
  qualityClauseId?: string;

  @IsString()
  @IsOptional()
  paymentClauseId?: string;

  @IsString()
  @IsOptional()
  acceptanceClauseId?: string;

  @IsString()
  @IsOptional()
  remark?: string;

  @Allow()
  createdBy?: unknown;

  @IsString()
  @IsOptional()
  taskId?: string;

  /** create 里强制 DRAFT、忽略前端值；仍声明以免 whitelist 丢弃（update 会比对 before 拒绝改状态） */
  @IsString()
  @IsOptional()
  status?: string;

  @IsString()
  @IsOptional()
  templateId?: string;

  @IsString()
  @IsOptional()
  materialDescription?: string;

  /** 模板变量值：可 string 或对象，service 对对象 JSON.stringify → @Allow 放行 */
  @Allow()
  formData?: unknown;

  /** 附件数组（replace-all）；@Allow 保留整个数组，元素结构交 service.safeAttachments 清洗 */
  @Allow()
  attachments?: unknown;

  /** 扩展信息（交 saveExt，结构不定）→ @Allow 放行整个对象 */
  @Allow()
  ext?: unknown;

  /** 物资基础库 id 数组（service derive 派生合同清单） */
  @IsArray()
  @IsOptional()
  materialIds?: string[];

  /** 是否按规则自动生成名称（布尔；prepareCreateFields 读取） */
  @IsBoolean()
  @IsOptional()
  autoName?: boolean;
}

/**
 * 更新合同（@body: pickFields=CONTRACT_UPDATE_FIELDS = CONTRACT_FIELDS 去掉
 * projectId/status/yearSeq/createdBy/execStatus）。
 * - **projectId / status / code 仍要声明**：update 开头会读它们与 before 比对，用来给出
 *   「不允许跨项目迁移 / 状态请走流程 / 编号不可变更」的明确报错；若被 whitelist 清掉，
 *   这些守卫就形同虚设（虽然 pickFields 白名单也挡了落库，但会丢失可读错误）。
 * - amount/taxRatePct 是「undefined=不改、null=清空」三态 → @Allow 放行，绝不能用 EmptyToUndefined。
 * - 必带 version（乐观锁 assertVersion）。
 */
export class UpdateContractDto {
  @Allow()
  projectId?: unknown;

  @IsString()
  @IsOptional()
  name?: string;

  @IsString()
  @IsOptional()
  typeCode?: string;

  @IsString()
  @IsOptional()
  subTypeCode?: string;

  @IsString()
  @IsOptional()
  codeAbbrUsed?: string;

  @IsString()
  @IsOptional()
  parentContractId?: string;

  @Allow()
  supplementSeq?: unknown;

  @IsString()
  @IsOptional()
  supplierId?: string;

  @IsString()
  @IsOptional()
  signDate?: string;

  @Allow()
  amount?: unknown;

  @Allow()
  taxRatePct?: unknown;

  @IsString()
  @IsOptional()
  paymentMethodCode?: string;

  @IsBoolean()
  @IsOptional()
  isFramework?: boolean;

  @IsBoolean()
  @IsOptional()
  isSupplement?: boolean;

  @IsString()
  @IsOptional()
  supplementTypeCode?: string;

  @IsString()
  @IsOptional()
  paymentMode?: string;

  @IsString()
  @IsOptional()
  technicalClauseId?: string;

  @IsString()
  @IsOptional()
  qualityClauseId?: string;

  @IsString()
  @IsOptional()
  paymentClauseId?: string;

  @IsString()
  @IsOptional()
  acceptanceClauseId?: string;

  @IsString()
  @IsOptional()
  remark?: string;

  @IsString()
  @IsOptional()
  taskId?: string;

  /** 仅用于 update 内的「改状态请走流程」比对，不落库（update 白名单不含 status） */
  @IsString()
  @IsOptional()
  status?: string;

  @IsString()
  @IsOptional()
  templateId?: string;

  @IsString()
  @IsOptional()
  materialDescription?: string;

  @Allow()
  formData?: unknown;

  @Allow()
  attachments?: unknown;

  @Allow()
  ext?: unknown;

  @IsArray()
  @IsOptional()
  materialIds?: string[];

  @IsBoolean()
  @IsOptional()
  autoName?: boolean;

  /** 乐观锁版本号（assertVersion 强制要求，勿删） */
  @IsInt()
  @IsOptional()
  version?: number;
}

/* ============================================================
 * 履约节点（里程碑）+ 合同扩展信息（2026-12-12 DTO 治理 · 第七批）
 * ============================================================ */

/**
 * 履约节点 create（milestone.service.create → normalize）。
 * 字段对齐 MILESTONE_FIELDS = name, planDate, actualDate, owner, statusCode, remark, createdBy。
 * ⚠️ 控制器标记原写 pickFields=CONTRACT_FIELDS，但里程碑行实际读的是 MILESTONE_FIELDS（合同主表字段不适用）；
 * 这里以 service 为准。planDate/actualDate 用 toDate、statusCode 走枚举 → @Allow/字符串放行，语义留 service。
 */
export class CreateMilestoneDto {
  @IsString() @IsOptional() name?: string;
  @Allow() planDate?: any;
  @Allow() actualDate?: any;
  @IsString() @IsOptional() owner?: string;
  @IsString() @IsOptional() statusCode?: string;
  @IsString() @IsOptional() remark?: string;
  @Allow() createdBy?: any;
}

/** 履约节点 update：同上 + version（assertVersion 强制，updateMilestone 用乐观锁） */
export class UpdateMilestoneDto extends CreateMilestoneDto {
  @IsInt() @IsOptional() version?: number;
}

/**
 * 合同扩展信息（saveExt）：service 读取以下具体字段写入 ContractExt ——
 * financeCode, procurementSrc, isDirectPurchase, bidName, currentPayRatio(num), settlementPayRatio(num),
 * supplierCategory, bidStartDate, bidWinDate, disclosureDate, complaint。
 * 全部声明，避免 whitelist 把扩展信息字段静默丢弃（否则保存扩展信息形同失效）。
 * 比例用 num()、日期用 new Date()、枚举走 dict → @Allow/字符串放行，语义留 service。
 */
export class SaveContractExtDto {
  @IsString() @IsOptional() financeCode?: string;
  @IsString() @IsOptional() procurementSrc?: string;
  @IsString() @IsOptional() isDirectPurchase?: string;
  @IsString() @IsOptional() bidName?: string;
  @Allow() currentPayRatio?: any;
  @Allow() settlementPayRatio?: any;
  @IsString() @IsOptional() supplierCategory?: string;
  @Allow() bidStartDate?: any;
  @Allow() bidWinDate?: any;
  @Allow() disclosureDate?: any;
  @IsString() @IsOptional() complaint?: string;
}

