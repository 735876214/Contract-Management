import { BadRequestException, Injectable, NotFoundException } from '@nestjs/common';
import { PrismaClient, Prisma } from '@prisma/client';
type JsonValue = Prisma.JsonValue;
import { num } from '../../common/calc/numeric';
import { localDayKey } from '../../common/calc/time';
import { round2 } from '../../common/calc/money';
import { mulDecimal, sumRounded } from '../../common/calc/amounts';
import { paginate, buildResult, assertVersion } from '../../common/utils/helpers';
import { ExcelService } from '../../common/services/excel.service';
import {
  ImportTemplateService,
  TemplateColumn,
} from '../../common/services/import-template.service';
import { ContractService, deleteContractsOfTask } from '../contract';
import { updateMaterialBaseUnit } from '../material';
import {
  TOTAL_LIST,
  PRE_MEETING,
  NOTICE,
  DOCUMENT,
  RESULT_REPORT,
  PRICE_COMPARE,
  FRAMEWORK_EXPLAIN,
  STAGE_KEYS,
  TASK_STATUS,
  TASK_STATUS_LABELS,
  CONTRACT_TYPE_LABELS,
  stageChain,
  stageView,
  contractStageState,
  contractStageTaskStatus,
  moduleStageBranches,
  resolveContractUnits,
  candidatesFromBidders,
  bidderStatusWhenNotWon,
  TaskType,
  isTaskType,
  deriveContractType,
  ContractCategory,
} from '../../constants/procurementFlow';
import { assertResultReportRejectable } from '../../constants/workflowGuards';
import { BIDDER_STATUS, CONTRACT_STATUS, DICT_TYPES, MODULE_RECORD_STATUS } from '../../constants/statuses';
import { DictService } from '../dict';
import { requestContext } from '../../common/services/request-context';
import { projectWhere } from '../../common/utils/project-scope';
import { resolveClauseSnapshot, CLAUSE_TYPE_LABELS, type ClauseSnapshot } from './clause-snapshot';

/** 文本归一化：trim 后空串转 null（各阶段表单共用，避免重复定义） */
const textOf = (v: any): string | null => {
  const s = String(v ?? '').trim();
  return s || null;
};

/** 数值解析：空值返回 null，非数字或低于下限时按业务标签抛错（各阶段表单共用） */
const numOf =
  (label: string, opts: { min?: number } = {}) =>
  (v: any): number | null => {
    if (v === '' || v == null) return null;
    const n = Number(v);
    if (!Number.isFinite(n)) throw new BadRequestException(`${label}必须为数字`);
    if (opts.min != null && n < opts.min) throw new BadRequestException(`${label}不能为负数`);
    return n;
  };

/** 整数解析：空值返回 null，非整数或低于下限时按业务标签抛错（各阶段表单共用） */
const intOf =
  (label: string, opts: { min?: number } = {}) =>
  (v: any): number | null => {
    if (v === '' || v == null) return null;
    const n = Number(v);
    if (!Number.isInteger(n)) throw new BadRequestException(`${label}必须为整数`);
    if (opts.min != null && n < opts.min) throw new BadRequestException(`${label}不能为负数`);
    return n;
  };

/** 日期解析：空值返回 null，非法格式按业务标签抛错（各阶段表单共用） */
const dateOf = (label: string) => (v: any): Date | null => {
  if (v === '' || v == null) return null;
  const d = new Date(v);
  if (Number.isNaN(d.getTime())) throw new BadRequestException(`${label}格式无效`);
  return d;
};

/**
 * 采购任务工作流（批次二 · 任务 2.1）
 *
 * 采购类型 → 子任务阶段链（顺序执行，前一阶段未发布时后续阶段锁定）：
 * - FRAMEWORK 引用框架协议：总采购清单 → 框架协议事前说明 → 生成合同
 * - SINGLE 单项采购：总采购清单 → [采前会会议纪要(≥100万)] → 采购公告 → 采购文件
 *            → 成交报告 → 采购价格对比表 → 生成合同
 *
 * stage = 已发布阶段数。子任务 i 可编辑/可发布 ⇔ i ≤ stage。
 * 状态由 stage 推导并持久化（见 deriveStatus）。
 */

/**
 * 任务 3.2：采前会会议纪要生成阈值（预计采购金额，单位：元）。
 * 单项采购预计采购金额 ≥ 100 万元时生成采前会会议纪要模块，< 100 万不生成。
 */
export const PRE_MEETING_THRESHOLD_YUAN = 1_000_000;

/**
 * 任务 3.3：采购公告阶段在阶段链中的下标。
 * 单项采购：无采前会 → 1（总清单之后）；有采前会 → 2（采前会纪要之后）。
 * 「采购公告编制中」⇔ status=NOTICE_EDITING ⇔ stage === noticeStageIndex(task)。
 */
export function noticeStageIndex(task: { type: string; preMeetingRequired: boolean }): number {
  return stageChain(task.type, task.preMeetingRequired).findIndex((s) => s.key === NOTICE.key);
}

/**
 * 任务 3.4：采购文件阶段在阶段链中的下标。
 * 单项采购：无采前会 → 2（采购公告之后）；有采前会 → 3。
 * 「采购文件编制中」⇔ status=DOCUMENT_EDITING ⇔ stage === documentStageIndex(task)，
 * 即入口条件为「采购公告已完成」。
 */
export function documentStageIndex(task: { type: string; preMeetingRequired: boolean }): number {
  return stageChain(task.type, task.preMeetingRequired).findIndex((s) => s.key === DOCUMENT.key);
}

/**
 * 任务 3.5：成交报告阶段在阶段链中的下标。
 * 单项采购：无采前会 → 3（采购文件之后）；有采前会 → 4。
 * 「成交报告编制中」⇔ status=RESULT_EDITING ⇔ stage === resultReportStageIndex(task)，
 * 即入口条件为「采购文件已完成」。
 */
export function resultReportStageIndex(task: { type: string; preMeetingRequired: boolean }): number {
  return stageChain(task.type, task.preMeetingRequired).findIndex((s) => s.key === RESULT_REPORT.key);
}

/**
 * 任务 3.6：采购价格对比表阶段在阶段链中的下标。
 * 单项采购：无采前会 → 4（成交报告之后）；有采前会 → 5。
 * 「价格对比表编制中」⇔ status=PRICE_COMPARE_EDITING ⇔ stage === priceCompareStageIndex(task)，
 * 即入口条件为「成交报告已完成」。
 */
export function priceCompareStageIndex(task: { type: string; preMeetingRequired: boolean }): number {
  return stageChain(task.type, task.preMeetingRequired).findIndex((s) => s.key === PRICE_COMPARE.key);
}

/** 元 → 万元（保留 2 位小数，统一舍入原语） */
const toWan = (yuan: number): number => round2((yuan || 0) / 10000);

// 状态码的单一事实源：任务状态见 `constants/procurementFlow.ts` 的 TASK_STATUS、
// 模块记录状态见 `constants/statuses.ts` 的 MODULE_RECORD_STATUS（此前本文件自造 STATUS_* 两份，已去除）。
// 任务状态 ↔ 合同阶段的映射见 `contractStageTaskStatus()`。

/** 状态 → 中文展示（已收敛至单一事实源 procurementFlow，此处透传导出以兼容既有引用） */
export { TASK_STATUS_LABELS };

interface TaskRow {
  id: string;
  projectId: string;
  taskNo: string;
  type: string;
  content: string;
  purpose: string | null;
  status: string;
  stage: number;
  /** 乐观锁（2026-11-13）：列表/详情都回传，前端更新时必须带回 */
  version: number;
  preMeetingRequired: boolean;
  totalListId: string | null;
  procurementCategory: string | null;
  techQuality: string | null;
  acceptanceMethod: string | null;
  paymentMethod: string | null;
  /** 条款选择（业务口径 2026-10-16）：仅用于回显，正文快照在三个文本列里 */
  technicalClauseId?: string | null;
  qualityClauseId?: string | null;
  paymentClauseId?: string | null;
  acceptanceClauseId?: string | null;
  createdAt: Date;
  updatedAt: Date;
}

@Injectable()
export class ProcurementTaskService {
  constructor(
    private prisma: PrismaClient,
    private excel: ExcelService,
    private tpl: ImportTemplateService,
    private contractService: ContractService,
    private dict: DictService,
  ) {}

  /**
   * 列表页联表配置（六模块列表化）：module 参数 → Prisma 关联名 + 列表需要返回的字段。
   * 模块状态由前端按 module 记录推导：无记录=未填写、有记录未发布=编辑中、已发布=已完成。
   */
  private static readonly MODULE_LIST_RELATIONS: Record<
    string,
    { rel: string; select: Record<string, boolean> }
  > = {
    FRAMEWORK_EXPLANATION: {
      rel: 'frameworkExplanation',
      select: { publishedAt: true, referenceSuppliers: true },
    },
    PRE_MEETING: {
      rel: 'preMeetingMinutes',
      select: { meetingTime: true, host: true, writer: true, publishedAt: true },
    },
    NOTICE: {
      rel: 'procurementNotice',
      select: { procurementNo: true, procurementTime: true, contacts: true, publishedAt: true },
    },
    DOCUMENT: {
      rel: 'procurementDocument',
      select: { procurementTime: true, responseDeposit: true, publishedAt: true },
    },
    RESULT_REPORT: {
      rel: 'procurementResultReport',
      select: { openTime: true, unitCount: true, approvedCount: true, candidates: true, publishedAt: true },
    },
    PRICE_COMPARE: {
      rel: 'procurementPriceCompare',
      select: { pricingMethod: true, publishedAt: true },
    },
  };

  /** 日期区间（from/to 均可选；to 由前端传当日 23:59:59） */
  private dateRange(from: any, to: any): any | null {
    const r: any = {};
    if (from) r.gte = new Date(from);
    if (to) r.lte = new Date(to);
    return Object.keys(r).length ? r : null;
  }

  /** 分页列表（筛选：状态 / 采购类型 / 编号与内容关键词 / 模块联表字段） */
  async findAll(query: any = {}, projectId: string) {
    const { skip, take } = paginate(query);
    const where: any = { projectId };
    if (query.status) where.status = query.status;
    if (query.type) where.type = query.type;
    if (query.keyword) {
      where.OR = [{ taskNo: { contains: query.keyword } }, { content: { contains: query.keyword } }];
    }
    // 采前会列表：仅显示需要采前会的单项采购任务（保存总清单后按金额 ≥ 100 万自动判定）
    if (query.preMeetingRequired === 'true') where.preMeetingRequired = true;
    if (query.taskNo) where.taskNo = { contains: query.taskNo };
    if (query.content) where.content = { contains: query.content };

    // 模块联表（批次五 · 六模块列表化）
    const moduleDef = ProcurementTaskService.MODULE_LIST_RELATIONS[String(query.module ?? '')];
    if (moduleDef) {
      const rf: any = {};
      // 模块发布时间区间
      const pub = this.dateRange(query.publishedFrom, query.publishedTo);
      if (pub) rf.publishedAt = pub;
      // 模块状态筛选：PUBLISHED=已完成 / EDITING=编辑中（有记录未发布）/ UNFILLED=未填写（无记录）
      if (query.moduleStatus === 'PUBLISHED') {
        rf.publishedAt = { ...(rf.publishedAt ?? {}), not: null };
      } else if (query.moduleStatus === 'EDITING') {
        // 有记录但未发布（注意：Prisma 对一关系 publishedAt=null 也会命中无记录任务，需叠加 isNot null）
        where.AND = [...(where.AND ?? []), { [moduleDef.rel]: { isNot: null } }];
        if (!Object.keys(rf.publishedAt ?? {}).length) rf.publishedAt = null;
      } else if (query.moduleStatus === 'UNFILLED') {
        where.AND = [...(where.AND ?? []), { [moduleDef.rel]: { is: null } }];
      }
      // 各模块特有筛选
      switch (String(query.module)) {
        case 'PRE_MEETING': {
          const mt = this.dateRange(query.meetingFrom, query.meetingTo);
          if (mt) rf.meetingTime = mt;
          if (query.host) rf.host = { contains: query.host };
          break;
        }
        case 'NOTICE': {
          const nt = this.dateRange(query.procTimeFrom, query.procTimeTo);
          if (nt) rf.procurementTime = nt;
          if (query.contact) rf.contacts = { contains: query.contact };
          break;
        }
        case 'DOCUMENT': {
          const dt = this.dateRange(query.procTimeFrom, query.procTimeTo);
          if (dt) rf.procurementTime = dt;
          break;
        }
        case 'RESULT_REPORT': {
          const ot = this.dateRange(query.openFrom, query.openTo);
          if (ot) rf.openTime = ot;
          break;
        }
        case 'PRICE_COMPARE': {
          if (query.pricingMethod) rf.pricingMethod = query.pricingMethod;
          break;
        }
        default:
          break;
      }
      if (Object.keys(rf).length) where[moduleDef.rel] = rf;

      // 阶段门槛：模块列表仅返回「已到达该模块阶段」的任务（上一步未完成的任务不提前体现）。
      // 阶段推进语义：编辑模块 m 时 stage=m，发布后 stage=m+1，因此 stage >= 模块序号 ⇔ 前序阶段已完成。
      // 采前会为条件阶段：不在任务阶段链中（preMeetingRequired=false）时该分支直接排除。
      // 模块 → 采购类型/条件链/最小 stage 由 moduleStageBranches（单一事实源）推导。
      // 价格对比表（任务 3.6）同时属于「单项采购」与「引用框架协议」链，故按类型分支取 OR。
      const stageKey = ProcurementTaskService.MODULE_DELETE_MODELS[String(query.module)]?.stageKey;
      if (stageKey) {
        const all = moduleStageBranches(String(query.module), stageKey);
        const branches = query.type ? all.filter((b) => b.type === query.type) : all;
        if (!query.type) where.type = { in: Array.from(new Set(branches.map((b) => b.type))) };
        const or = branches.map((b) => ({
          AND: [
            { type: b.type },
            ...(b.preMeetingRequired == null ? [] : [{ preMeetingRequired: b.preMeetingRequired }]),
            { stage: { gte: b.stageGte } },
          ],
        }));
        // 无匹配分支（如把不存在的模块类型组合传入）→ 返回空集
        if (or.length) where.AND = [...(where.AND ?? []), { OR: or }];
        else where.id = { in: [] };
      }
    }

    const include: any = moduleDef ? { [moduleDef.rel]: { select: moduleDef.select } } : undefined;
    const [rows, total] = await Promise.all([
      this.prisma.procurementTask.findMany({ where, include, orderBy: [{ createdAt: 'desc' }, { id: 'desc' }], skip, take }),
      this.prisma.procurementTask.count({ where }),
    ]);
    // 任务 3.2：列表带出预计采购金额（万元），供「是否需要采前会会议纪要」判定与展示
    const amountMap = await this.estimatedAmountMap(rows.map((r) => r.id));
    return buildResult(
      rows.map((r: any) => {
        let module: any = null;
        if (moduleDef) {
          const rec = r[moduleDef.rel];
          if (rec) {
            module = { ...rec };
            // 采购公告联系人 / 联系电话为 JSON 字符串，解析后返回
            if (String(query.module) === 'NOTICE') {
              module.contacts = this.parseJsonArray<string>(rec.contacts);
              module.contactPhones = this.parseJsonArray<string>((rec as any).contactPhones);
            }
            // 问题五：框架事前说明「引用供应商及金额」/ 成交报告「拟推荐成交候选人」JSON 解析
            if (String(query.module) === 'FRAMEWORK_EXPLANATION') {
              module.referenceSuppliers = this.parseJsonArray<Record<string, any>>(rec.referenceSuppliers);
            }
            if (String(query.module) === 'RESULT_REPORT') {
              module.candidates = this.parseJsonArray<Record<string, any>>(rec.candidates);
            }
          }
        }
        return {
          ...this.serialize(r),
          estimatedAmountWan: toWan(amountMap.get(r.id) ?? 0),
          module,
        };
      }),
      total,
      query,
    );
  }

  /**
   * 按 id 取采购任务，并**按请求上下文限定项目**（2026-10-20 第 3 轮审计）。
   *
   * 原来 30 处都是 indUnique({ where: { id } })：守卫只校验"你能不能进 x-project-id
   * 那个项目"，不会校验 URL 里的 id 是否属于它，于是换个 id 就能读写别人项目的采购任务
   * （含报价、评标、定标、合同生成）。这里统一收口成 findFirst + projectId。
   *
   * 上下文没有 projectId 时不追加过滤：启动期任务/脚本/单测没有请求上下文，
   * 行为与改造前一致（这类调用方自己知道在操作哪个任务）。
   */
  private async taskOf(taskId: string) {
    // ⚠️ 走 projectWhere：请求内缺项目头一律 400（fail-closed），不再"没上下文就不过滤"
    const task = await this.prisma.procurementTask.findFirst({
      where: projectWhere(taskId),
    });
    if (!task) throw new NotFoundException('采购任务不存在');
    return task;
  }

  async findOne(id: string) {
    const r = await this.taskOf(id);
    if (!r) throw new NotFoundException('采购任务不存在');
    const amountYuan = await this.estimatedAmountYuan(id);
    return {
      ...this.serialize(r, (await this.mainContract(id))?.id ?? null),
      estimatedAmountWan: toWan(amountYuan),
      stages: this.buildStages(r),
    };
  }

  /** 新建任务：自动编号，状态「未发起」，stage=0 */
  async create(
    data: { type?: string; content?: string; purpose?: string; preMeetingRequired?: boolean; procurementCategory?: string },
    projectId: string,
  ) {
    if (!isTaskType(data?.type)) throw new BadRequestException('请选择采购类型（引用框架协议/单项采购/紧急采购）');
    const content = String(data?.content ?? '').trim();
    if (!content) throw new BadRequestException('请填写采购内容');
    const purpose = data?.purpose != null ? String(data.purpose).trim() : '';
    const preMeetingRequired = data?.preMeetingRequired === true;
    const procurementCategory = data?.procurementCategory != null ? String(data.procurementCategory).trim() || null : null;

    // 并发新建（两个人同时点「新建」）仍可能取到同一号：撞 P2002 时重取一次，别让用户看到 500
    let created: any = null;
    for (let attempt = 0; attempt < 3; attempt++) {
      const taskNo = await this.nextTaskNo(projectId);
      try {
        created = await this.prisma.procurementTask.create({
          data: {
            projectId, taskNo, type: data.type as TaskType,
            content, purpose: purpose || null,
            status: TASK_STATUS.NOT_STARTED, stage: 0, preMeetingRequired,
            procurementCategory,
          },
        });
        break;
      } catch (err: any) {
        if (err?.code !== 'P2002' || attempt === 2) throw err;
      }
    }
    return this.serialize(created);
  }

  /**
   * 编辑基本信息（采购内容/用途）。
   * 约束：进入合同阶段前且当前阶段为总清单之前（未发起/总清单编制中）才允许修改，
   * 避免清单/公告等已按内容发布后再变更造成不一致。
   */
  async update(
    id: string,
    data: {
      content?: string;
      purpose?: string;
      preMeetingRequired?: boolean;
      procurementCategory?: string;
      techQuality?: string;
      acceptanceMethod?: string;
      paymentMethod?: string;
      /** 条款选择（业务口径 2026-10-16）：条款只在「合同条款」维护，这里只存 id */
      technicalClauseId?: string | null;
      qualityClauseId?: string | null;
      paymentClauseId?: string | null;
      acceptanceClauseId?: string | null;
      /** 乐观锁：列表/详情带回的版本号（缺失或过期一律 409） */
      version?: number;
    },
  ) {
    const current = await this.taskOf(id);
    if (!current) throw new NotFoundException('采购任务不存在');
    // 乐观锁（2026-11-13）：表有 version 列但更新不校验 —— 两人同时编辑会静默覆盖。
    // `assertVersion` 强制要求回传 version（缺失 409），与其它业务表同一套语义。
    assertVersion(current, data);
    const editableStatuses: readonly string[] = [TASK_STATUS.NOT_STARTED, TASK_STATUS.LIST_EDITING];
    if (!editableStatuses.includes(current.status)) {
      throw new BadRequestException('任务已进入后续流程，基本信息不可修改');
    }
    const patch: {
      content?: string;
      purpose?: string | null;
      preMeetingRequired?: boolean;
      procurementCategory?: string | null;
      techQuality?: string | null;
      acceptanceMethod?: string | null;
      paymentMethod?: string | null;
      technicalClauseId?: string | null;
      qualityClauseId?: string | null;
      paymentClauseId?: string | null;
      acceptanceClauseId?: string | null;
    } = {};
    if (data?.content != null) {
      const c = String(data.content).trim();
      if (!c) throw new BadRequestException('采购内容不能为空');
      patch.content = c;
    }
    if (data?.purpose != null) patch.purpose = String(data.purpose).trim() || null;
    if (data?.procurementCategory != null) {
      patch.procurementCategory = String(data.procurementCategory).trim() || null;
    }
    if (data?.techQuality != null) patch.techQuality = String(data.techQuality) || null;
    if (data?.acceptanceMethod != null) patch.acceptanceMethod = String(data.acceptanceMethod) || null;
    if (data?.paymentMethod != null) patch.paymentMethod = String(data.paymentMethod) || null;
    if (data?.preMeetingRequired != null) {
      if (current.type !== 'SINGLE') throw new BadRequestException('仅单项采购可设置采前会要求');
      // 采前会为条件阶段：只能在未发布总清单前调整
      if (current.stage >= 1) throw new BadRequestException('总采购清单已发布，不可调整采前会要求');
      patch.preMeetingRequired = data.preMeetingRequired === true;
    }

    // ==================== 条款选择（业务口径 2026-10-16） ====================
    // 四个 id 可空（新项目条款库可能为空）；传了就校验"存在 + 类型匹配"，然后**把条款正文
    // 快照进既有文本列** —— 下游 20+ 处消费点（采前会/公告/文件/成交报告/Word 导出）零改动。
    const clauseInput: {
      technicalClauseId?: string | null;
      qualityClauseId?: string | null;
      paymentClauseId?: string | null;
      acceptanceClauseId?: string | null;
    } = {};
    let hasClauseInput = false;
    for (const k of ['technicalClauseId', 'qualityClauseId', 'paymentClauseId', 'acceptanceClauseId'] as const) {
      if (data?.[k] === undefined) continue;
      hasClauseInput = true;
      clauseInput[k] = data[k] === null || data[k] === '' ? null : String(data[k]);
    }
    if (hasClauseInput) {
      const snapshots = await this.resolveClauseSnapshots(clauseInput);
      Object.assign(patch, clauseInput, snapshots);
    }

    const updated = await this.prisma.procurementTask.update({
      where: { id },
      data: { ...patch, version: { increment: 1 } },
    });
    return { ...this.serialize(updated), stages: this.buildStages(updated) };
  }

  /**
   * 校验条款选择并产出**正文快照**（业务口径 2026-10-16）。
   *
   * 规则（纯逻辑在 `clause-snapshot.ts`，由 `clauseSelection.spec.mts` 锁定；本方法只做查库与报错）：
   * - id 必须存在于 `Clause` 且 `type` 与槽位匹配（写错类型会让模板变量拿到奇怪内容，从界面看不出来）；
   * - `techQuality` = 技术条款正文 +（选了质量条款时）质量条款正文（两段拼接）；
   *   `acceptanceMethod` = 验收方式正文；`paymentMethod` = 付款条件正文；
   * - 某槽位传 `null` = 清除该选择 → 对应文本列**一并清空**（否则界面看着没选、变量却还有值）。
   *
   * 快照语义：条款库后续被改，**不影响已保存的采购任务**（下游采前会/公告/文件/成交报告读的都是
   * 文本列，跟着快照走）。
   */
  private async resolveClauseSnapshots(input: {
    technicalClauseId?: string | null;
    qualityClauseId?: string | null;
    paymentClauseId?: string | null;
    acceptanceClauseId?: string | null;
  }): Promise<ClauseSnapshot> {
    const ids = Object.values(input).filter((v): v is string => !!v);
    const fetched = ids.length
      ? await this.prisma.clause.findMany({ where: { id: { in: ids } } })
      : [];
    const byId = new Map(fetched.map((c) => [c.id, c]));
    return resolveClauseSnapshot(
      input,
      (id) => byId.get(id),
      () => new BadRequestException('所选条款不存在，请刷新后重试'),
      (slot, expected, actual) =>
        new BadRequestException(
          `条款类型与所选槽位不匹配（${slot} 需要 ${CLAUSE_TYPE_LABELS[expected]}，实际为 ${
            (actual as string) ?? '未分类'
          }）`,
        ),
    );
  }

  /**
   * 发布当前阶段的子任务（前置约束：前面的阶段必须全部已发布）。
   * 发布后 stage+1，状态流转到下一阶段的「编制中」；若全部阶段发布完毕则进入合同阶段状态。
   */
  async publish(id: string, user?: any) {
    const current = await this.taskOf(id);
    if (!current) throw new NotFoundException('采购任务不存在');

    // 任务 3.2：发布总采购清单（阶段 0 → 1）时，按预计采购金额自动判定是否需要采前会会议纪要。
    // 规则：仅「单项采购」类型；预计采购金额 ≥ 100 万元 → 生成该模块，< 100 万不生成。
    let preMeetingRequired = current.preMeetingRequired;
    if (current.stage === 0 && current.type === 'SINGLE') {
      const amountYuan = await this.estimatedAmountYuan(current.id);
      preMeetingRequired = amountYuan >= PRE_MEETING_THRESHOLD_YUAN;
    }

    const chain = stageChain(current.type, preMeetingRequired);
    if (current.stage >= chain.length) {
      throw new BadRequestException('各阶段均已发布，任务处于合同阶段');
    }
    // 任务 2.2：发布总采购清单前必须已编制至少一条明细
    if (current.stage === 0) {
      const count = await this.prisma.procurementTotalItem.count({ where: { taskId: current.id } });
      if (count === 0) throw new BadRequestException('请先编制总采购清单（至少一条明细）后再发布');
    }
    // 任务 3.1：发布「框架协议事前说明」前必须已保存内容（框架简介为必填主内容）
    // 注意：引用框架协议链已插入「价格对比表」（stage 1），框架说明相应后移到 stage 2
    const frameworkExplainIdx =
      current.type === 'FRAMEWORK'
        ? stageChain('FRAMEWORK', false).findIndex((s) => s.key === 'FRAMEWORK_EXPLAIN')
        : -1;
    if (current.stage === frameworkExplainIdx && frameworkExplainIdx >= 0) {
      const expl = await this.prisma.frameworkExplanation.findUnique({ where: { taskId: current.id } });
      if (!expl || !String(expl.frameworkIntro ?? '').trim()) {
        throw new BadRequestException('请先编辑并保存框架协议事前说明（至少填写框架简介）后再发布');
      }
      // 需求：框架协议事前说明未勾选单位则无法发起（后端兜底，与前端 openPublishPreview 校验一致）
      const refSuppliers = this.parseJsonArray<{ supplier?: string }>(expl.referenceSuppliers).filter((r) =>
        String(r?.supplier ?? '').trim(),
      );
      if (!refSuppliers.length) {
        throw new BadRequestException('请先在「引用供应商及金额」中勾选至少一家单位后再发布框架协议事前说明');
      }
    }
    // 任务 3.2：发布「采前会会议纪要」前必须已保存内容（会议时间与采购内容为必填）
    if (current.stage === 1 && current.type === 'SINGLE' && preMeetingRequired) {
      const minutes = await this.prisma.preMeetingMinutes.findUnique({ where: { taskId: current.id } });
      if (!minutes?.meetingTime || !String(minutes.content ?? '').trim()) {
        throw new BadRequestException('请先编辑并保存采前会会议纪要（至少填写会议时间与采购内容）后再发布');
      }
    }
    // 任务 3.3：发布「采购公告」前必须已保存内容（采购编号、采购时间与采购内容为必填）
    const noticeIndex = current.type === 'SINGLE' ? noticeStageIndex(current) : -1;
    if (noticeIndex >= 0 && current.stage === noticeIndex) {
      const notice = await this.prisma.procurementNotice.findUnique({ where: { taskId: current.id } });
      if (
        !String(notice?.procurementNo ?? '').trim() ||
        !notice?.procurementTime ||
        !String(notice?.content ?? '').trim()
      ) {
        throw new BadRequestException(
          '请先编辑并保存采购公告（至少填写采购编号、采购时间与采购内容）后再发布',
        );
      }
    }
    // 任务 3.4：发布「采购文件」前必须已保存内容（采购时间与响应保证金为必填）
    const documentIndex = current.type === 'SINGLE' ? documentStageIndex(current) : -1;
    if (documentIndex >= 0 && current.stage === documentIndex) {
      const doc = await this.prisma.procurementDocument.findUnique({ where: { taskId: current.id } });
      if (!doc?.procurementTime || doc?.responseDeposit == null) {
        throw new BadRequestException(
          '请先编辑并保存采购文件（至少填写采购时间与响应保证金）后再发布',
        );
      }
    }
    // 任务 3.5：发布「成交报告」前必须已保存内容（采购开启时间必填，且已导入响应单位明细）
    const reportIndex = current.type === 'SINGLE' ? resultReportStageIndex(current) : -1;
    if (reportIndex >= 0 && current.stage === reportIndex) {
      const report = await this.prisma.procurementResultReport.findUnique({
        where: { taskId: current.id },
      });
      if (!report?.openTime) {
        throw new BadRequestException('请先编辑并保存成交报告（至少填写采购开启时间）后再发布');
      }
      const supplierCount = this.parseJsonArray(report.suppliers).length;
      if (supplierCount === 0) {
        throw new BadRequestException(
          '请先导入「响应单位情况汇总表」（至少一条响应单位）后再发布',
        );
      }
    }
    // 任务 3.6：发布「采购价格对比表」前必须已保存内容（计价方式与采购效益分析说明为必填）
    // 单项采购与引用框架协议均有此阶段，统一按阶段链取下标
    const priceIndex = priceCompareStageIndex(current);
    if (priceIndex >= 0 && current.stage === priceIndex) {
      const pc = await this.prisma.procurementPriceCompare.findUnique({
        where: { taskId: current.id },
      });
      if (!String(pc?.pricingMethod ?? '').trim() || !String(pc?.benefitAnalysis ?? '').trim()) {
        throw new BadRequestException(
          '请先编辑并保存采购价格对比表（至少填写计价方式与采购效益分析说明）后再发布',
        );
      }
    }

    const nextStage = current.stage + 1;
    // 合同阶段的状态细分依赖关联合同状态；此查询同时充当「是否已生成合同」的幂等判据
    const linked = nextStage >= chain.length ? await this.mainContract(id) : null;
    const nextStatus = this.deriveStatus(current.type, preMeetingRequired, nextStage, linked?.status);
    /**
     * 「推进阶段 + 回填本阶段发布时间」是**一次逻辑写入**（2026-11-22 审计）：
     * 改造前是 1 次 task.update + 最多 6 次 xxx.updateMany 裸写，中途抛错就留下
     * 「阶段已推进、模块仍显示编辑中」或 `publishedAt` 只写了一半。
     * 事务只包"状态类"写入；自动生成合同 / 价格对比表回填是**可失败的附属动作**，
     * 留在事务外（失败不阻断发布，与改造前口径一致）。
     */
    const updated = await this.prisma.$transaction(async (tx) => {
      const next = await tx.procurementTask.update({
        where: { id },
        data: {
          stage: nextStage,
          status: nextStatus,
          // 采前会要求随预计采购金额自动落库（仅单项采购在总清单发布时判定）
          ...(preMeetingRequired !== current.preMeetingRequired ? { preMeetingRequired } : {}),
          version: { increment: 1 },
        },
      });
      // 事前说明阶段发布 → 回填发布时间（状态由 stage 推导：已发布即「已完成」）
      // ⚠️ 阶段下标必须用上面按阶段链算出的 frameworkExplainIdx（框架链里事前说明是 stage 2），
      // 不能硬写 1——1 是「价格对比表」，会导致刚发布价格对比表就把事前说明标成已发布、
      // 前端 ModuleListPage 据此提前显示「已完成」。
      if (frameworkExplainIdx >= 0 && current.stage === frameworkExplainIdx) {
        await tx.frameworkExplanation.updateMany({
          where: { taskId: id, publishedAt: null },
          data: { publishedAt: new Date() },
        });
      }
      // 采前会阶段发布 → 回填发布时间
      if (current.stage === 1 && current.type === 'SINGLE' && preMeetingRequired) {
        await tx.preMeetingMinutes.updateMany({
          where: { taskId: id, publishedAt: null },
          data: { publishedAt: new Date() },
        });
      }
      // 任务 3.3：采购公告阶段发布 → 回填发布时间（状态 编辑中 → 已完成）
      if (noticeIndex >= 0 && current.stage === noticeIndex) {
        await tx.procurementNotice.updateMany({
          where: { taskId: id, publishedAt: null },
          data: { publishedAt: new Date() },
        });
      }
      // 任务 3.4：采购文件阶段发布 → 回填发布时间（状态 编辑中 → 已完成）
      if (documentIndex >= 0 && current.stage === documentIndex) {
        await tx.procurementDocument.updateMany({
          where: { taskId: id, publishedAt: null },
          data: { publishedAt: new Date() },
        });
      }
      // 任务 3.5：成交报告阶段发布 → 回填发布时间（状态 编辑中 → 已完成）
      if (reportIndex >= 0 && current.stage === reportIndex) {
        await tx.procurementResultReport.updateMany({
          where: { taskId: id, publishedAt: null },
          data: { publishedAt: new Date() },
        });
      }
      // 任务 3.6：采购价格对比表阶段发布 → 回填发布时间（状态 编辑中 → 已完成）
      if (priceIndex >= 0 && current.stage === priceIndex) {
        await tx.procurementPriceCompare.updateMany({
          where: { taskId: id, publishedAt: null },
          data: { publishedAt: new Date() },
        });
      }
      return next;
    });

    // 补充一：全部阶段发布完毕（单项采购=采购价格对比表 / 引用框架协议=框架协议事前说明）后，
    // 自动在「合同起草」生成关联合同（草稿）并关联本任务。
    // 幂等判据：本任务是否已有关联合同——关联只由 Contract.taskId 一条表达，故直接查合同表。
    if (nextStage >= chain.length && !linked) {
      try {
        await this.generateLinkedContract(current, current.projectId, user);
      } catch (err) {
        // 自动生成失败不阻断任务发布流转（合同可由用户在起草页手动新建）
        console.error('[采购任务] 自动生成关联合同失败：', err);
      }
    }

    // 框架协议类型：价格对比表明细自动写入事前说明「价格对比表」。
    // 注意框架链中价格对比表在事前说明之前，此刻说明记录往往尚未创建（!existing）——
    // 由 importPriceCompare 的 upsert 创建；用户已手动填写（priceCompareRows 非空）时不覆盖。
    if (priceIndex >= 0 && current.stage === priceIndex && current.type === 'FRAMEWORK') {
      const existing = await this.prisma.frameworkExplanation.findUnique({ where: { taskId: id } });
      if (!existing || !String(existing.priceCompareRows ?? '').trim()) {
        try {
          await this.importPriceCompare(id);
        } catch {
          /* 价格对比表无明细时静默跳过 */
        }
      }
    }
    return { ...this.serialize(updated), stages: this.buildStages(updated) };
  }

  /**
   * 补充一/补充三/补充四：按「采购类型 + 采购品类」解析关联合同类型与合同模板。
   * 映射（补充三修正）：
   * - 单项采购 + 物资 → 采购合同（PURCHASE）
   * - 单项采购 + 租赁 → 租赁合同（LEASE）
   * - 引用框架协议 + 物资 → 采购执行合同（PURCHASE_EXEC）
   * - 引用框架协议 + 租赁 → 租赁执行合同（LEASE_EXEC）
   * 合同模板匹配：按合同类型字典项名称关键字匹配 ContractTemplate（执行类优先含「执行」，非执行类排除「执行」）。
   * 采购品类缺失或不匹配时返回 null。
   */
  private async resolveContractTemplate(type: string, category?: string | null) {
    // 合同类型由「采购类型 + 采购品类」统一推导（与 server/src/constants/procurementFlow.ts 的 deriveContractType 一致）
    const typeCode = deriveContractType(type as TaskType, (category as ContractCategory) ?? null);
    const typeName = CONTRACT_TYPE_LABELS[typeCode] ?? typeCode;
    const templates = await this.prisma.contractTemplate.findMany({
      where: { name: { contains: typeName }, status: 1 },
      orderBy: { createdAt: 'asc' },
    });
    const wantExec = typeCode.endsWith('_EXEC');
    const matched = templates.filter((t) => (wantExec ? t.name.includes('执行') : !t.name.includes('执行')));
    const template = matched[0] ?? templates[0] ?? null;
    return { typeCode, typeName, templateId: template?.id ?? null, templateName: template?.name ?? null };
  }

  /**
   * 补充一/任务 6：采购任务全部阶段发布完毕后，按「采购类型 + 采购品类」自动生成草稿合同并关联本任务。
   * 多单位 → 多合同：
   *  - 单项采购：按成交报告「拟推荐成交候选人」逐单位生成（候选单位即供应商）；
   *  - 引用框架协议：按事前说明「引用供应商及金额」逐单位生成；
   *  - 紧急采购：生成单份合同（无多单位概念）。
   * 所有合同通过 taskId 一对多关联本任务，下游（签章/收领单/日报/结算/付款）各自独立。
   * 关联关系只由 Contract.taskId 一条表达（采购任务侧不再有冗余的 contractId 字段）。
   */
  private async generateLinkedContract(task: TaskRow, projectId: string, user?: any) {
    const resolved = await this.resolveContractTemplate(task.type, task.procurementCategory);
    if (!resolved) return null; // 采购品类缺失或不匹配，跳过自动生成

    // 确定合同单位（名称 / 金额）：
    //  - 单项采购：取**结构化投标单位**里状态为「中标」的行（`ProcurementBidder`，勾选候选人时写入），
    //    不再直接读 JSON `candidates`——JSON 只作发布快照，结构化行才是定标的事实源；
    //    存量任务（结构化行尚未建立）在这里**幂等回填**后取，新旧数据走同一条路径；
    //  - 框架协议：取事前说明「引用供应商及金额」。
    // 单位解析统一走 resolveContractUnits（纯函数，单测覆盖）：无单位时回退单份合同（紧急采购）。
    let candidates: Array<Record<string, any>> = [];
    let referenceSuppliers: Array<Record<string, any>> = [];
    if (task.type === 'SINGLE') {
      await this.ensureBiddersFromSnapshot({ id: task.id, projectId });
      const bidders = await this.prisma.procurementBidder.findMany({
        where: { taskId: task.id },
        orderBy: [{ seq: 'asc' }, { createdAt: 'asc' }],
      });
      candidates = candidatesFromBidders(bidders as unknown as Array<Record<string, any>>);
    } else if (task.type === 'FRAMEWORK') {
      const fe = await this.prisma.frameworkExplanation.findUnique({ where: { taskId: task.id } });
      referenceSuppliers = this.parseJsonArray<Record<string, any>>(fe?.referenceSuppliers);
    }
    const units = resolveContractUnits(task.type, candidates, referenceSuppliers);

    // 采购总清单：用于把「采购阶段已算过的量价」带入合同的起草期清单，避免在合同里重录
    const totalItems = await this.prisma.procurementTotalItem.findMany({
      where: { taskId: task.id },
      orderBy: { sortOrder: 'asc' },
    });

    const created: any[] = [];
    try {
      for (const u of units) {
        const supplierId = u.name ? await this.resolveSupplierId(u.name, projectId) : null;
        const { code } = await this.contractService.nextCode({ typeCode: resolved.typeCode, projectId });
        if (!code) continue;
        const contract = await this.contractService.create(
          {
            code,
            typeCode: resolved.typeCode,
            // 五态（PURCHASE/LEASE/…）不落库：它是 `typeCode` + 采购品类的**派生值**，
            // 由纯函数 `deriveContractType()` 推导（见 constants/procurementFlow.ts），
            // 存一份副本只会制造"同一取值空间两处"的口径风险（2026-10-16 删除该列，全库已无 DB enum）。
            taskId: task.id,
            supplierId,
            isFramework: task.type === 'FRAMEWORK' ? 'Y' : 'N',
            templateId: resolved.templateId,
            amount: u.amount,
            status: CONTRACT_STATUS.DRAFT,
            autoName: true,
            materialDescription: task.content,
            // 补充二：技术质量/验收/付款标准随合同起草一并带入模板数据
            formData: JSON.stringify({
              技术质量标准: task.techQuality ?? '',
              验收方式: task.acceptanceMethod ?? '',
              付款方式: task.paymentMethod ?? '',
            }),
          },
          projectId,
          user,
        );
        created.push(contract);

        // 采购总清单 → 起草期合同清单（计划价=控制价）。
        // 多单位场景每份合同都带入同一份清单，由用户按成交单位裁剪；带入失败**不阻断**合同生成。
        if (totalItems.length) {
          try {
            await this.contractService.seedDraftFromProcurementItems(
              contract.id,
              totalItems.map((it) => ({
                materialBaseId: it.materialBaseId,
                qty: num(it.qty),
                priceBeforeTax: num(it.planPrice),
                unit: it.unit,
              })),
            );
          } catch (err) {
            console.error('[采购任务] 采购总清单带入合同清单失败（不阻断合同生成）：', err);
          }
        }
      }
    } catch (err) {
      // 任务 6：批量生成任一失败则回滚已生成的合同，避免产生残缺多合同
      if (created.length) {
        await this.prisma.contract
          .deleteMany({ where: { id: { in: created.map((c) => c.id) } } })
          .catch(() => undefined);
      }
      throw err;
    }
    return created[0] ?? null;
  }

  /** 按名称解析供应商 ID（供应商库内唯一）；未命中返回 null（合同供应商留空，由用户后续补充） */
  private async resolveSupplierId(name: string, _projectId: string): Promise<string | null> {
    const s = await this.prisma.supplier.findFirst({ where: { name } });
    return s?.id ?? null;
  }

  /**
   * 任务关联的「主合同」= 生成时间最早的合同（采购任务与合同的关联只由 `Contract.taskId` 表达）。
   * 同一批生成时 createdAt 可能相同，再按编号排序保证确定性。
   * 用途：① 幂等判据（是否已生成合同）；② 合同阶段的状态细分（取该合同的状态）；
   *      ③ 任务详情的 `contractId` 派生值（列表场景不调用，避免每条记录多一次往返）。
   */
  private async mainContract(taskId: string) {
    return this.prisma.contract.findFirst({
      where: { taskId },
      orderBy: [{ createdAt: 'asc' }, { code: 'asc' }],
    });
  }

  /**
   * 补充四：采购文件「导出合同模板 / 预览合同模板」数据来源。
   * 返回与任务「采购类型 + 采购品类」匹配的合同模板内容，以及采购发起填写的技术质量/验收/付款标准，
   * 供前端注入模板占位符并生成 Word。
   */
  async contractTemplate(taskId: string) {
    const task = await this.taskOf(taskId);
    if (!task) throw new NotFoundException('采购任务不存在');
    const resolved = await this.resolveContractTemplate(task.type, task.procurementCategory);
    const tpl = resolved?.templateId
      ? await this.prisma.contractTemplate.findUnique({ where: { id: resolved.templateId } })
      : null;
    return {
      task: this.serialize(task),
      typeCode: resolved?.typeCode ?? null,
      templateId: resolved?.templateId ?? null,
      templateName: resolved?.templateName ?? null,
      content: tpl?.content ?? '',
      techQuality: task.techQuality ?? '',
      acceptanceMethod: task.acceptanceMethod ?? '',
      paymentMethod: task.paymentMethod ?? '',
    };
  }

  /** 总采购清单明细（任务 2.2）。stage≥1 表示已发布 → 冻结 */
  async totalList(taskId: string) {
    const task = await this.taskOf(taskId);
    if (!task) throw new NotFoundException('采购任务不存在');
    const items = await this.prisma.procurementTotalItem.findMany({
      where: { taskId },
      orderBy: { sortOrder: 'asc' },
    });
    return {
      frozen: task.stage >= 1,
      status: task.status,
      statusLabel: TASK_STATUS_LABELS[task.status] ?? task.status,
      items: items.map((i) => this.serializeItem(i)),
    };
  }

  /**
   * 保存总采购清单（全量替换，仅「未发起」阶段可保存；发布后冻结）。
   * 规则（需求 2.2）：
   * - 物资名称/规格型号只能来自物资基础库（materialBaseId 必须存在）
   * - 计量单位必须存在于字典「measurement_unit」，默认带出、可改为其他字典值
   * - 控制价校验：预计采购单价 > 市场单价 → 拒绝保存
   * - 计量单位与基础库默认值不符的行：提交时同步（物资名称+规格型号+计量单位）到物资基础库
   */
  async saveTotalList(taskId: string, items: any[]) {
    const task = await this.taskOf(taskId);
    if (!task) throw new NotFoundException('采购任务不存在');
    if (task.stage >= 1) throw new BadRequestException('总采购清单已发布冻结，不可修改');
    if (task.status !== TASK_STATUS.NOT_STARTED) throw new BadRequestException('任务已进入后续流程，总采购清单不可修改');
    if (!Array.isArray(items)) throw new BadRequestException('清单数据无效');

    // 数量/单价均不允许为负：负控制价会拉低「预计采购金额」（进而影响采前会门槛），
    // 负数还会随总清单带入合同起草清单。
    const num = numOf('数量/单价', { min: 0 });

    const normalized = items.map((raw) => {
      const materialBaseId = String(raw?.materialBaseId ?? '').trim();
      if (!materialBaseId) throw new BadRequestException('物资名称/规格型号必须从物资基础库选择');
      const unit = String(raw?.unit ?? '').trim();
      if (!unit) throw new BadRequestException('计量单位不能为空');
      return {
        materialBaseId,
        materialName: String(raw?.materialName ?? '').trim(),
        spec: String(raw?.spec ?? '').trim(),
        unit,
        qty: num(raw?.qty),
        incomePrice: num(raw?.incomePrice),
        stdCost: num(raw?.stdCost),
        marketPrice: num(raw?.marketPrice),
        infoPrice: num(raw?.infoPrice),
        planPrice: num(raw?.planPrice),
      };
    });

    // 基础库与字典校验
    const baseIds = [...new Set(normalized.map((i) => i.materialBaseId))];
    const bases = await this.prisma.materialBase.findMany({ where: { id: { in: baseIds } } });
    const baseMap = new Map(bases.map((b) => [b.id, b]));
    const dictUnits = await this.prisma.dictItem.findMany({
      where: { typeCode: 'measurement_unit', status: 1 },
    });
    const unitNames = new Set(dictUnits.map((u) => u.itemName));

    for (const row of normalized) {
      const base = baseMap.get(row.materialBaseId);
      if (!base) throw new BadRequestException('所选物资不存在于物资基础库，请重新选择');
      // 名称/规格以基础库为准回填，防止前端篡改
      row.materialName = base.name;
      row.spec = base.spec;
      if (!unitNames.has(row.unit)) {
        throw new BadRequestException(`计量单位「${row.unit}」不在字典范围内，请先在字典管理中添加`);
      }
      if (row.planPrice != null && row.marketPrice != null && row.planPrice > row.marketPrice) {
        throw new BadRequestException('控制价超市场单价，重新修改');
      }
    }

    await this.prisma.$transaction(async (tx) => {
      await tx.procurementTotalItem.deleteMany({ where: { taskId } });
      if (normalized.length) {
        await tx.procurementTotalItem.createMany({
          data: normalized.map((r, idx) => ({ ...r, projectId: task.projectId, taskId, sortOrder: idx })),
        });
      }
      // 计量单位与基础库默认值不符 → 提交时同步到物资基础库（唯一键为 name+spec，更新该记录单位）
      // 需求修正（修改一 · 2.2）：计量单位与基础库默认值不符 → 提交时同步到物资基础库
      // （唯一键为 name+spec，更新该记录单位）。物资表归 material 模块，走它的写入原语。
      for (const row of normalized) {
        const base = baseMap.get(row.materialBaseId);
        if (base && base.unit !== row.unit) {
          await updateMaterialBaseUnit(tx, base.id, row.unit);
        }
      }
    });

    // 需求修正（修改一 · 2.2）：判断时机 = 总采购清单保存后。
    // 系统自动计算「预计采购合价」合计（Σ 预计采购单价 × 暂定数量），
    // 单项采购且合计 ≥ 100 万元 → 生成采前会会议纪要模块；引用框架协议或合计 < 100 万 → 不生成。
    let preMeetingRequired = task.preMeetingRequired;
    if (task.type === 'SINGLE' && task.stage === 0) {
      const amountYuan = await this.estimatedAmountYuan(taskId);
      preMeetingRequired = amountYuan >= PRE_MEETING_THRESHOLD_YUAN;
      if (preMeetingRequired !== task.preMeetingRequired) {
        await this.prisma.procurementTask.update({
          where: { id: taskId },
          // 写入即 bump：与 update() 的乐观锁语义保持一致（否则并发编辑时版本号不反映这次写入）
          data: { preMeetingRequired, version: { increment: 1 } },
        });
      }
    }

    const list = await this.totalList(taskId);
    const amountYuan = await this.estimatedAmountYuan(taskId);
    return {
      ...list,
      estimatedAmountYuan: round2(amountYuan),
      estimatedAmountWan: toWan(amountYuan),
      preMeetingRequired,
    };
  }

  // Decimal 字段统一 num() 归一为 number 再出接口，避免 Prisma.Decimal 对象直接序列化
  private serializeItem(i: any) {
    return {
      id: i.id,
      materialBaseId: i.materialBaseId,
      materialName: i.materialName,
      spec: i.spec,
      unit: i.unit,
      qty: num(i.qty),
      incomePrice: num(i.incomePrice),
      stdCost: num(i.stdCost),
      marketPrice: num(i.marketPrice),
      infoPrice: num(i.infoPrice),
      planPrice: num(i.planPrice),
      sortOrder: i.sortOrder,
    };
  }

  /**
   * 预计采购金额（元）= Σ 预计采购单价（控制价）× 暂定数量。
   * 任务 3.2：作为「是否需要采前会会议纪要」的判定依据（阈值 100 万元）。
   */
  private async estimatedAmountYuan(taskId: string): Promise<number> {
    const items = await this.prisma.procurementTotalItem.findMany({
      where: { taskId },
      select: { qty: true, planPrice: true },
    });
    // 统一引擎：精确十进制乘法（消除 1.005×3 类浮点边界）+ 逐项 2 位累加。
    // 此前是裸浮点乘 `num(planPrice)*num(qty)` 再在返回处 Math.round，
    // 会让「同一批清单在不同阶段（列表/详情/采前会判定/导出）算出不同金额」。
    return sumRounded(items.map((i) => mulDecimal(i.planPrice, i.qty)), 2);
  }

  /** 批量计算预计采购金额（元），key = taskId（列表页避免 N+1 查询） */
  private async estimatedAmountMap(taskIds: string[]): Promise<Map<string, number>> {
    const map = new Map<string, number>();
    if (!taskIds.length) return map;
    const items = await this.prisma.procurementTotalItem.findMany({
      where: { taskId: { in: taskIds } },
      select: { taskId: true, qty: true, planPrice: true },
    });
    for (const it of items) {
      map.set(it.taskId, (map.get(it.taskId) ?? 0) + (num(it.planPrice) ?? 0) * (num(it.qty) ?? 0));
    }
    return map;
  }

  /**
   * 同步合同阶段状态（批次后续「生成合同」调用）：
   * - 任务全部阶段已发布 → 按**主合同**状态映射
   *   （DRAFT→合同编制中 / APPROVING→合同待签章 / SIGNED→已完成）
   * - 尚未到合同阶段 → 不变更
   * - 无关联合同 → 按「合同编制中」（合同可由用户在起草页手动新建）
   *
   * 注：`contract.service` 在合同签章/状态互转时会**自动**调用同一套映射，
   * 本端点用于人工兜底校正（如历史数据、外部写入）。
   */
  async syncContractStatus(id: string) {
    const current = await this.taskOf(id);
    if (!current) throw new NotFoundException('采购任务不存在');
    const chain = stageChain(current.type, current.preMeetingRequired);
    if (current.stage < chain.length) return this.serialize(current); // 未到合同阶段
    const linked = await this.mainContract(id);
    const nextStatus = this.deriveStatus(
      current.type,
      current.preMeetingRequired,
      current.stage,
      linked?.status,
    );
    const contractId = linked?.id ?? null;
    if (nextStatus === current.status) return this.serialize(current, contractId);
    const updated = await this.prisma.procurementTask.update({
      where: { id }, data: { status: nextStatus, version: { increment: 1 } },
    });
    return this.serialize(updated, contractId);
  }

  async remove(id: string) {
    const current = await this.taskOf(id);
    if (!current) throw new NotFoundException('采购任务不存在');
    const chain = stageChain(current.type, current.preMeetingRequired);
    if (current.stage >= chain.length) {
      throw new BadRequestException('任务已进入合同阶段，不可删除');
    }
    await this.prisma.procurementTask.delete({ where: { id } });
    return { id };
  }

  /** 模块记录 → 阶段链 key 与 Prisma 模型（问题二：子模块删除 + 流程回退） */
  private static readonly MODULE_DELETE_MODELS: Record<string, { stageKey: string; model: string }> = {
    FRAMEWORK_EXPLANATION: { stageKey: 'FRAMEWORK_EXPLAIN', model: 'frameworkExplanation' },
    PRE_MEETING: { stageKey: 'PRE_MEETING', model: 'preMeetingMinutes' },
    NOTICE: { stageKey: 'NOTICE', model: 'procurementNotice' },
    DOCUMENT: { stageKey: 'DOCUMENT', model: 'procurementDocument' },
    RESULT_REPORT: { stageKey: 'RESULT_REPORT', model: 'procurementResultReport' },
    PRICE_COMPARE: { stageKey: 'PRICE_COMPARE', model: 'procurementPriceCompare' },
  };

  /**
   * 删除子模块记录并回退流程（问题二）：
   * - 仅允许删除流程最末端的模块（其后的阶段已有记录/已发布时须先删后面的，防止流程链断裂）；
   * - 删除后 task.stage 回退到该模块阶段、状态回退为该模块「编制中」，上一阶段恢复可编辑；
   * - 已进入合同阶段的任务不可删除任何模块。
   */
  async deleteModule(id: string, moduleKey: string) {
    const def = ProcurementTaskService.MODULE_DELETE_MODELS[String(moduleKey ?? '')];
    if (!def) throw new BadRequestException('无效的模块标识');

    const current = await this.taskOf(id);
    if (!current) throw new NotFoundException('采购任务不存在');
    const chain = stageChain(current.type, current.preMeetingRequired);
    if (current.stage >= chain.length) {
      throw new BadRequestException('任务已进入合同阶段，不可删除模块');
    }
    const moduleIndex = chain.findIndex((s) => s.key === def.stageKey);
    if (moduleIndex < 0) {
      throw new BadRequestException('该采购任务不包含此模块');
    }
    if (current.stage > moduleIndex + 1) {
      throw new BadRequestException('后续阶段已编制/发布，请先删除后面的阶段模块');
    }

    const record = await (this.prisma as any)[def.model].findUnique({ where: { taskId: id } });
    if (!record) throw new NotFoundException('该模块尚未填写内容');

    const wasPublished = current.stage === moduleIndex + 1;
    await (this.prisma as any)[def.model].delete({ where: { id: record.id } });
    const updated = await this.prisma.procurementTask.update({
      where: { id },
      data: { stage: moduleIndex, status: chain[moduleIndex].status, version: { increment: 1 } },
    });
    return {
      ...this.serialize(updated),
      stages: this.buildStages(updated),
      wasPublished,
      message: wasPublished ? '已删除该模块并回退流程，上一阶段恢复可编辑' : '已清除该模块草稿',
    };
  }

  /**
   * 采购编号：PROC-YYYYMMDD-XXX（按当日已有任务取**最大序号** +1）。
   * ⚠️ 不能用 `count() + 1`：删掉当日中间某个任务后 count 变小，就会与已存在的最大号重复，
   * 撞上 `@@unique([projectId, taskNo])` 抛未捕获的 P2002（前端看到 500）。
   */
  private async nextTaskNo(projectId: string): Promise<string> {
    const day = localDayKey().replace(/-/g, '');
    const prefix = `PROC-${day}-`;
    const rows = await this.prisma.procurementTask.findMany({
      where: { projectId, taskNo: { startsWith: prefix } },
      select: { taskNo: true },
    });
    const max = rows.reduce((m, r) => {
      const seq = parseInt(String(r.taskNo ?? '').slice(prefix.length), 10);
      return Number.isFinite(seq) && seq > m ? seq : m;
    }, 0);
    return `${prefix}${String(max + 1).padStart(3, '0')}`;
  }

  /**
   * 由阶段进度推导工作流状态。
   * 阶段链内取该阶段的编辑中状态；**合同阶段**（stage 已达链尾）的细分状态由关联合同状态决定
   * （草稿→合同编制中 / 待签章→合同待签章 / 已签章→已完成），映射见
   * `contractStageTaskStatus`（单一事实源）。
   */
  private deriveStatus(
    type: string,
    preMeetingRequired: boolean,
    stage: number,
    contractStatus?: string | null,
  ): string {
    const chain = stageChain(type, preMeetingRequired);
    if (stage >= chain.length) return contractStageTaskStatus(contractStatus);
    return chain[stage].status;
  }

  /** 阶段链视图：done（已发布）/ editing（当前）/ locked（前置未发布）；末尾附合同阶段 */
  private buildStages(r: TaskRow) {
    const chain = stageChain(r.type, r.preMeetingRequired);
    // 顺序门禁视图统一由 stageView / contractStageState 推导（单一事实源，可单测）
    const states = stageView(chain, r.stage);
    const stages = chain.map((s, i) => ({ key: s.key, label: s.label, state: states[i] }));
    stages.push({
      key: STAGE_KEYS.CONTRACT,
      label: '生成合同',
      state: contractStageState(r.stage, chain.length, r.status, TASK_STATUS.COMPLETED),
    });
    return stages;
  }

  /**
   * 框架协议事前说明（批次二 · 任务 3.1，仅 FRAMEWORK 类型任务）。
   * 状态由阶段进度推导：stage=1 编辑中（仅保存），stage≥2 已完成（发布后，仍可重新编辑）。
   */
  async frameworkExplanation(taskId: string) {
    const task = await this.taskOf(taskId);
    if (!task) throw new NotFoundException('采购任务不存在');
    if (task.type !== 'FRAMEWORK') {
      throw new BadRequestException('仅「引用框架协议」类型的采购任务可使用事前说明模块');
    }
    const record = await this.prisma.frameworkExplanation.findUnique({ where: { taskId } });
    const published = task.stage >= 2;
    return {
      task: this.serialize(task),
      editable: task.stage >= 1 && !published,
      published,
      status: published ? MODULE_RECORD_STATUS.COMPLETED : MODULE_RECORD_STATUS.EDITING,
      statusLabel: published ? '已完成' : '编辑中',
      data: record ? this.serializeExplanation(record) : null,
    };
  }

  /** 保存事前说明（编辑中/已完成均可保存；发布后重新编辑允许修改但保留 publishedAt） */
  async saveFrameworkExplanation(taskId: string, body: any) {
    const task = await this.taskOf(taskId);
    if (!task) throw new NotFoundException('采购任务不存在');
    if (task.type !== 'FRAMEWORK') {
      throw new BadRequestException('仅「引用框架协议」类型的采购任务可使用事前说明模块');
    }
    if (task.stage < 1) {
      throw new BadRequestException('总采购清单发布后才能编辑框架协议事前说明');
    }

    const text = textOf;
    const num = numOf('表格中的价格/占比', { min: 0 });
    const rows = (v: any, fields: string[]): string | null | undefined => {
      // 未传（undefined）= 不修改该字段（PATCH 语义）：发布价格对比表自动灌入的 priceCompareRows
      // 不能被「只保存框架简介」这类局部提交覆盖清空；显式传 []（清空表格）才会写 null。
      if (v === undefined) return undefined;
      if (v == null) return null;
      if (!Array.isArray(v)) throw new BadRequestException('表格数据无效');
      const normalized = v
        .filter((r: any) => r != null && typeof r === 'object')
        .map((r: any) => {
          const row: Record<string, string | number | null> = {};
          for (const f of fields) {
            row[f] = f === 'rank' || f === 'totalPrice' || f === 'execPrice' || f === 'amount' || f === 'ratio'
              ? num(r?.[f])
              : text(r?.[f]);
          }
          return row;
        });
      return normalized.length ? JSON.stringify(normalized) : null;
    };
    const files = (v: any): string | null | undefined => {
      if (v === undefined) return undefined; // 未传不修改
      if (v == null) return null;
      if (!Array.isArray(v)) throw new BadRequestException('附件数据无效');
      const normalized = v
        .filter((f: any) => f?.url)
        .map((f: any) => ({ fileName: text(f.fileName) ?? '附件', url: String(f.url), size: num(f.size) }));
      return normalized.length ? JSON.stringify(normalized) : null;
    };

    const payload = {
      frameworkIntro: text(body?.frameworkIntro),
      negotiation: text(body?.negotiation),
      inquiryRows: rows(body?.inquiryRows, ['rank', 'unit', 'totalPrice', 'taxIncluded', 'type']),
      priceCompareRows: rows(body?.priceCompareRows, ['unit', 'content', 'execPrice', 'note']),
      execution: text(body?.execution),
      costRows: rows(body?.costRows, ['item', 'amount', 'ratio', 'note']),
      attachments: files(body?.attachments),
      // 问题五：引用供应商及金额 [{supplier, amount}]（可从询价情况表自动填充最低价单位）
      referenceSuppliers: rows(body?.referenceSuppliers, ['supplier', 'amount']),
    };

    const saved = await this.prisma.frameworkExplanation.upsert({
      where: { taskId },
      create: { ...payload, projectId: task.projectId, taskId },
      update: payload,
    });
    return this.serializeExplanation(saved);
  }

  /**
   * 任务 3.6：框架协议事前说明「价格对比表」明细从本任务的采购价格对比表导入。
   * 采购价格对比表已录入明细时，逐行映射为事前说明的「价格对比表」行（幂等覆盖）：
   * - 单位 / 物资名称（含规格）/ 成交价不含税单价 / 备注。
   */
  async importPriceCompare(taskId: string) {
    const task = await this.taskOf(taskId);
    if (!task) throw new NotFoundException('采购任务不存在');
    if (task.type !== 'FRAMEWORK') {
      throw new BadRequestException('仅「引用框架协议」类型的采购任务可导入价格对比表');
    }
    const pc = await this.prisma.procurementPriceCompare.findUnique({ where: { taskId } });
    const items = this.parseJsonArray<Record<string, any>>(pc?.items);
    if (!items.length) {
      throw new BadRequestException('采购价格对比表暂无明细，无法导入（请先在「采购价格对比表」录入成交价）');
    }
    const priceCompareRows = items.map((it) => ({
      unit: String(it.unit ?? '').trim(),
      content: [it.materialName, it.spec].filter((s) => s != null && String(s).trim()).join(' / '),
      execPrice: it.dealPrice != null ? Number(it.dealPrice) : null,
      note: String(it.remark ?? '').trim(),
    }));
    const saved = await this.prisma.frameworkExplanation.upsert({
      where: { taskId },
      create: { projectId: task.projectId, taskId, priceCompareRows },
      update: { priceCompareRows },
    });
    return this.serializeExplanation(saved);
  }

  private serializeExplanation(r: {
    id: string;
    taskId: string;
    frameworkIntro: string | null;
    negotiation: string | null;
    inquiryRows: JsonValue | null;
    priceCompareRows: JsonValue | null;
    execution: string | null;
    costRows: JsonValue | null;
    attachments: JsonValue | null;
    publishedAt: Date | null;
    updatedAt: Date;
  }) {
    const parse = (v: any): any[] => this.parseJsonArray(v);
    return {
      id: r.id,
      taskId: r.taskId,
      frameworkIntro: r.frameworkIntro ?? '',
      negotiation: r.negotiation ?? '',
      inquiryRows: parse(r.inquiryRows),
      priceCompareRows: parse(r.priceCompareRows),
      execution: r.execution ?? '',
      costRows: parse(r.costRows),
      attachments: parse(r.attachments),
      publishedAt: r.publishedAt,
      updatedAt: r.updatedAt,
    };
  }

  /**
   * 采前会会议纪要（批次二 · 任务 3.2，仅「单项采购」且预计采购金额 ≥ 100 万）。
   * 状态由阶段进度推导：stage=1 编辑中（仅保存），stage≥2 已完成（发布后，仍可重新编辑）。
   */
  async preMeetingMinutes(taskId: string) {
    const task = await this.taskOf(taskId);
    if (!task) throw new NotFoundException('采购任务不存在');
    if (task.type !== 'SINGLE') {
      throw new BadRequestException('仅「单项采购」类型的采购任务可使用采前会会议纪要模块');
    }
    const amountYuan = await this.estimatedAmountYuan(taskId);
    // 生成条件：单项采购且预计采购金额 ≥ 100 万元（存量手工标记同样视为需要）
    const generated = task.preMeetingRequired || amountYuan >= PRE_MEETING_THRESHOLD_YUAN;
    const record = await this.prisma.preMeetingMinutes.findUnique({ where: { taskId } });
    const published = task.stage >= 2;
    // 补充二：采前会纪要的「技术质量标准 / 验收方式 / 付款方式」默认取自采购发起填写的任务三字段；
    // 纪要自身已填写则优先（自身覆盖任务）。
    const minutesData = record ? this.serializeMinutes(record) : null;
    if (minutesData) {
      minutesData.techQuality = minutesData.techQuality || task.techQuality || '';
      minutesData.acceptance = minutesData.acceptance || task.acceptanceMethod || '';
      minutesData.paymentTerms = minutesData.paymentTerms || task.paymentMethod || '';
    }
    return {
      task: this.serialize(task),
      /** 是否生成采前会会议纪要模块（单项采购且金额 ≥ 100 万） */
      generated,
      thresholdWan: PRE_MEETING_THRESHOLD_YUAN / 10000,
      estimatedAmountWan: toWan(amountYuan),
      editable: task.stage >= 1 && !published,
      published,
      status: published ? MODULE_RECORD_STATUS.COMPLETED : MODULE_RECORD_STATUS.EDITING,
      statusLabel: published ? '已完成' : '编辑中',
      data: minutesData,
    };
  }

  /** 保存采前会会议纪要（编辑中/已完成均可保存；发布后重新编辑保留 publishedAt） */
  async savePreMeetingMinutes(taskId: string, body: any) {
    const task = await this.taskOf(taskId);
    if (!task) throw new NotFoundException('采购任务不存在');
    if (task.type !== 'SINGLE') {
      throw new BadRequestException('仅「单项采购」类型的采购任务可使用采前会会议纪要模块');
    }
    if (task.stage < 1) {
      throw new BadRequestException('总采购清单发布后才能编辑采前会会议纪要');
    }
    const amountYuan = await this.estimatedAmountYuan(taskId);
    if (!task.preMeetingRequired && amountYuan < PRE_MEETING_THRESHOLD_YUAN) {
      throw new BadRequestException(
        `预计采购金额不足 ${PRE_MEETING_THRESHOLD_YUAN / 10000} 万元，无需编制采前会会议纪要`,
      );
    }

    const text = textOf;
    const num = numOf('表格中的数量/金额', { min: 0 });
    const date = dateOf('会议时间');
    /** 表格行：数值字段按数字存，其余按文本存；空表存 null */
    const jsonRows = (v: any, numericFields: string[], fields: string[]): string | null => {
      if (v == null) return null;
      if (!Array.isArray(v)) throw new BadRequestException('表格数据无效');
      const numeric = new Set(numericFields);
      const normalized = v
        .filter((r: any) => r != null && typeof r === 'object')
        .map((r: any) => {
          const row: Record<string, string | number | null> = {};
          for (const f of fields) row[f] = numeric.has(f) ? num(r?.[f]) : text(r?.[f]);
          return row;
        });
      return normalized.length ? JSON.stringify(normalized) : null;
    };
    /** 询价单图片（支持多张） */
    const images = (v: any): string | null => {
      if (v == null) return null;
      if (!Array.isArray(v)) throw new BadRequestException('询价单图片数据无效');
      const normalized = v
        .filter((f: any) => f?.url)
        .map((f: any) => ({ fileName: text(f.fileName) ?? '询价单', url: String(f.url), size: num(f.size) }));
      return normalized.length ? JSON.stringify(normalized) : null;
    };

    const payload = {
      meetingTime: date(body?.meetingTime),
      content: text(body?.content),
      host: text(body?.host),
      attendees: text(body?.attendees),
      writer: text(body?.writer),
      reviewer: text(body?.reviewer),
      purchaseItems: jsonRows(body?.purchaseItems, ['qty'], ['materialName', 'spec', 'unit', 'qty']),
      techQuality: text(body?.techQuality),
      acceptance: text(body?.acceptance),
      paymentTerms: text(body?.paymentTerms),
      // 成本分析表：income/cost 均为「万元」，效益额与效益率由前端按公式计算展示
      costRows: jsonRows(body?.costRows, ['income', 'cost'], ['materialName', 'spec', 'income', 'cost']),
      inquirySheets: images(body?.inquirySheets),
    };

    const saved = await this.prisma.preMeetingMinutes.upsert({
      where: { taskId },
      create: { ...payload, projectId: task.projectId, taskId },
      update: payload,
    });
    return this.serializeMinutes(saved);
  }

  private serializeMinutes(r: {
    id: string;
    taskId: string;
    meetingTime: Date | null;
    content: string | null;
    host: string | null;
    attendees: string | null;
    writer: string | null;
    reviewer: string | null;
    purchaseItems: JsonValue | null;
    techQuality: string | null;
    acceptance: string | null;
    paymentTerms: string | null;
    costRows: JsonValue | null;
    inquirySheets: JsonValue | null;
    publishedAt: Date | null;
    updatedAt: Date;
  }) {
    const parse = (v: any): any[] => this.parseJsonArray(v);
    return {
      id: r.id,
      taskId: r.taskId,
      meetingTime: r.meetingTime,
      content: r.content ?? '',
      host: r.host ?? '',
      attendees: r.attendees ?? '',
      writer: r.writer ?? '',
      reviewer: r.reviewer ?? '',
      purchaseItems: parse(r.purchaseItems),
      techQuality: r.techQuality ?? '',
      acceptance: r.acceptance ?? '',
      paymentTerms: r.paymentTerms ?? '',
      costRows: parse(r.costRows),
      inquirySheets: parse(r.inquirySheets),
      publishedAt: r.publishedAt,
      updatedAt: r.updatedAt,
    };
  }

  /**
   * 采购公告（批次二 · 任务 3.3，仅「单项采购」任务）。
   * 状态由阶段进度推导：stage=公告阶段下标 → 编辑中；stage > 公告阶段下标 → 已完成（发布后，仍可重新编辑）。
   * 采购清单不落库，始终从「总采购清单」派生（数据来自总采购清单、不可编辑）。
   */
  async notice(taskId: string) {
    const task = await this.taskOf(taskId);
    if (!task) throw new NotFoundException('采购任务不存在');
    if (task.type !== 'SINGLE') {
      throw new BadRequestException('仅「单项采购」类型的采购任务可使用采购公告模块');
    }
    const stageIndex = noticeStageIndex(task);
    const reached = task.stage >= stageIndex;
    const published = task.stage > stageIndex;
    const record = await this.prisma.procurementNotice.findUnique({ where: { taskId } });
    const items = await this.prisma.procurementTotalItem.findMany({
      where: { taskId },
      orderBy: { sortOrder: 'asc' },
    });
    return {
      task: this.serialize(task),
      /** 公告阶段在阶段链中的下标（单项采购：无采前会=1 / 有采前会=2） */
      stageIndex,
      /** 是否已进入或完成公告阶段（总清单、采前会已发布） */
      reached,
      editable: reached && !published,
      published,
      status: published ? MODULE_RECORD_STATUS.COMPLETED : MODULE_RECORD_STATUS.EDITING,
      statusLabel: published ? '已完成' : '编辑中',
      /** 采购清单（只读）：来自总采购清单 */
      purchaseItems: items.map((i) => ({
        materialName: i.materialName,
        spec: i.spec,
        unit: i.unit,
        qty: i.qty,
        remark: '',
      })),
      data: record ? this.serializeNotice(record) : null,
    };
  }

  /** 保存采购公告（编辑中/已完成均可保存；发布后重新编辑保留 publishedAt） */
  async saveNotice(taskId: string, body: any) {
    const task = await this.taskOf(taskId);
    if (!task) throw new NotFoundException('采购任务不存在');
    if (task.type !== 'SINGLE') {
      throw new BadRequestException('仅「单项采购」类型的采购任务可使用采购公告模块');
    }
    if (task.stage < noticeStageIndex(task)) {
      throw new BadRequestException('请先发布总采购清单（如有采前会会议纪要亦需发布）后再编制采购公告');
    }

    const text = textOf;
    const date = dateOf('采购时间');
    /** 动态列表（联系人 / 联系电话）：按位置保存，仅裁剪尾部空项以保证「联系人N/联系电话N」按同一位置配对 */
    const list = (v: any, label: string): string | null => {
      if (v == null) return null;
      if (!Array.isArray(v)) throw new BadRequestException(`${label}数据无效`);
      const arr = v.map((x: any) => String(x ?? '').trim());
      while (arr.length && !arr[arr.length - 1]) arr.pop();
      return arr.length ? JSON.stringify(arr) : null;
    };

    const payload = {
      procurementNo: text(body?.procurementNo),
      procurementTime: date(body?.procurementTime),
      content: text(body?.content),
      contacts: list(body?.contacts, '联系人'),
      contactPhones: list(body?.contactPhones, '联系电话'),
    };

    const saved = await this.prisma.procurementNotice.upsert({
      where: { taskId },
      create: { ...payload, projectId: task.projectId, taskId },
      update: payload,
    });
    return this.serializeNotice(saved);
  }

  private serializeNotice(r: {
    id: string;
    taskId: string;
    procurementNo: string | null;
    procurementTime: Date | null;
    content: string | null;
    techQuality: string | null;
    acceptanceMethod: string | null;
    paymentMethod: string | null;
    contacts: JsonValue | null;
    contactPhones: JsonValue | null;
    publishedAt: Date | null;
    updatedAt: Date;
  }) {
    // 列已改 jsonb：Prisma 返回已解析数组；兼容历史调用传入的 JSON 字符串
    const parseList = (v: any): string[] => this.parseJsonArray<string>(v).map((x) => String(x ?? ''));
    return {
      id: r.id,
      taskId: r.taskId,
      procurementNo: r.procurementNo ?? '',
      procurementTime: r.procurementTime,
      content: r.content ?? '',
      techQuality: r.techQuality ?? '',
      acceptanceMethod: r.acceptanceMethod ?? '',
      paymentMethod: r.paymentMethod ?? '',
      contacts: parseList(r.contacts),
      contactPhones: parseList(r.contactPhones),
      publishedAt: r.publishedAt,
      updatedAt: r.updatedAt,
    };
  }

  /**
   * 采购文件（批次二 · 任务 3.4，仅「单项采购」任务）。
   * 入口条件：采购公告已完成（stage > 采购公告阶段下标）；本阶段编辑中 ⇔ stage === 采购文件下标。
   * 采购清单不落库，始终从「总采购清单」派生：
   * 物资名称/规格型号/计量单位/暂定数量/备注来自总清单，
   * 税前单价/税率/综合单价/合价恒为空（由投标方填写）。
   */
  async document(taskId: string) {
    const task = await this.taskOf(taskId);
    if (!task) throw new NotFoundException('采购任务不存在');
    if (task.type !== 'SINGLE') {
      throw new BadRequestException('仅「单项采购」类型的采购任务可使用采购文件模块');
    }
    const noticeIndex = noticeStageIndex(task);
    const stageIndex = documentStageIndex(task);
    /** 采购公告已完成后本阶段即进入（reached）；本阶段发布后为已完成 */
    const reached = task.stage >= stageIndex;
    const published = task.stage > stageIndex;
    const record = await this.prisma.procurementDocument.findUnique({ where: { taskId } });
    const notice = await this.prisma.procurementNotice.findUnique({ where: { taskId } });
    const items = await this.prisma.procurementTotalItem.findMany({
      where: { taskId },
      orderBy: { sortOrder: 'asc' },
    });
    return {
      task: this.serialize(task),
      stageIndex,
      noticeStageIndex: noticeIndex,
      /** 采购公告是否已完成（采购文件的入口条件） */
      noticeCompleted: task.stage > noticeIndex,
      reached,
      editable: reached && !published,
      published,
      status: published ? MODULE_RECORD_STATUS.COMPLETED : MODULE_RECORD_STATUS.EDITING,
      statusLabel: published ? '已完成' : '编辑中',
      /** 来自采购公告的取值（采购编号/采购内容来自公告；技术质量标准/验收方式/付款方式来自采购发起 task） */
      notice: notice
        ? {
            procurementNo: notice.procurementNo ?? '',
            content: notice.content ?? '',
            techQuality: task.techQuality ?? '',
            acceptanceMethod: task.acceptanceMethod ?? '',
            paymentMethod: task.paymentMethod ?? '',
          }
        : null,
      /**
       * 采购清单（只读，来自总采购清单）：10 列。
       * 价格类字段恒为 null，保证「价格留空、由投标方填写」。
       */
      purchaseItems: items.map((i) => ({
        materialName: i.materialName,
        spec: i.spec,
        unit: i.unit,
        qty: i.qty,
        preTaxPrice: null,
        taxRate: null,
        unitPrice: null,
        amount: null,
        remark: '',
      })),
      data: record ? this.serializeDocument(record) : null,
    };
  }

  /** 保存采购文件（编辑中/已完成均可保存；发布后重新编辑保留 publishedAt） */
  async saveDocument(taskId: string, body: any) {
    const task = await this.taskOf(taskId);
    if (!task) throw new NotFoundException('采购任务不存在');
    if (task.type !== 'SINGLE') {
      throw new BadRequestException('仅「单项采购」类型的采购任务可使用采购文件模块');
    }
    if (task.stage < documentStageIndex(task)) {
      throw new BadRequestException('请先发布采购公告（采购公告已完成）后再编制采购文件');
    }

    const text = textOf;
    const num = numOf('响应保证金', { min: 0 });
    const date = dateOf('采购时间');

    const payload = {
      procurementTime: date(body?.procurementTime),
      responseDeposit: num(body?.responseDeposit),
      quoteDescription: text(body?.quoteDescription),
    };

    const saved = await this.prisma.procurementDocument.upsert({
      where: { taskId },
      create: { ...payload, projectId: task.projectId, taskId },
      update: payload,
    });
    return this.serializeDocument(saved);
  }

  private serializeDocument(r: any) {
    return {
      id: r.id,
      taskId: r.taskId,
      procurementTime: r.procurementTime,
      responseDeposit: num(r.responseDeposit),
      quoteDescription: r.quoteDescription ?? '',
      publishedAt: r.publishedAt,
      updatedAt: r.updatedAt,
    };
  }

  /**
   * 成交报告（批次二 · 任务 3.5，仅「单项采购」任务）。
   * 入口条件：采购文件已完成（stage > 采购文件阶段下标）；本阶段编辑中 ⇔ stage === 成交报告下标。
   * 四张表（响应单位情况汇总表 / 开启报价情况表 / 第二轮报价情况表 / 拟推荐成交候选人表）
   * 由 suppliers（导入明细）与 candidates（勾选）派生，不单独落库；
   * 「预计采购金额」来自总采购清单（Σ 控制价 × 暂定数量）。
   */
  async resultReport(taskId: string) {
    const task = await this.taskOf(taskId);
    if (!task) throw new NotFoundException('采购任务不存在');
    if (task.type !== 'SINGLE') {
      throw new BadRequestException('仅「单项采购」类型的采购任务可使用成交报告模块');
    }
    const documentIndex = documentStageIndex(task);
    const stageIndex = resultReportStageIndex(task);
    const reached = task.stage >= stageIndex;
    const published = task.stage > stageIndex;
    const record = await this.prisma.procurementResultReport.findUnique({ where: { taskId } });
    const doc = await this.prisma.procurementDocument.findUnique({ where: { taskId } });
    const notice = await this.prisma.procurementNotice.findUnique({ where: { taskId } });
    const estimatedYuan = await this.estimatedAmountYuan(taskId);
    return {
      task: this.serialize(task),
      stageIndex,
      documentStageIndex: documentIndex,
      /** 采购文件是否已完成（成交报告的入口条件） */
      documentCompleted: task.stage > documentIndex,
      reached,
      editable: reached && !published,
      published,
      status: published ? MODULE_RECORD_STATUS.COMPLETED : MODULE_RECORD_STATUS.EDITING,
      statusLabel: published ? '已完成' : '编辑中',
      /** 采购内容（默认取采购公告内容，其次取采购任务内容） */
      content: notice?.content ?? task.content ?? '',
      /** 预计采购金额（元，来自总采购清单） */
      estimatedAmount: estimatedYuan,
      /** 采购文件（响应保证金等，供页面参考展示） */
      document: doc ? this.serializeDocument(doc) : null,
      /** 响应单位明细（导入），四张表由其派生 */
      suppliers: this.parseJsonArray<Record<string, any>>(record?.suppliers),
      /** 拟推荐成交候选人（第二轮报价表勾选） */
      candidates: this.parseJsonArray<Record<string, any>>(record?.candidates),
      data: record ? this.serializeResultReport(record) : null,
    };
  }

  /** 保存成交报告（编辑中/已完成均可保存；发布后重新编辑保留 publishedAt） */
  async saveResultReport(taskId: string, body: any) {
    const task = await this.taskOf(taskId);
    if (!task) throw new NotFoundException('采购任务不存在');
    if (task.type !== 'SINGLE') {
      throw new BadRequestException('仅「单项采购」类型的采购任务可使用成交报告模块');
    }
    if (task.stage < resultReportStageIndex(task)) {
      throw new BadRequestException('请先发布采购文件（采购文件已完成）后再编制成交报告');
    }

    const text = textOf;
    const int = (v: any, label: string): number | null => intOf(label, { min: 0 })(v);
    const date = dateOf('采购开启时间');
    const suppliers = Array.isArray(body?.suppliers) ? body.suppliers : undefined;
    const candidates = Array.isArray(body?.candidates) ? body.candidates : undefined;
    /**
     * 候选人会被持久化成两份事实：JSON 快照（本表）与结构化行（`applyCandidateStatuses` 写 Decimal）。
     * 不校验时，缺名称/非数字价格会先污染快照，再让生成合同取到空单位或让 Prisma 写 NaN 抛 500。
     */
    if (candidates !== undefined) {
      for (const [i, c] of candidates.entries()) {
        if (!String(c?.name ?? '').trim()) {
          throw new BadRequestException(`第 ${i + 1} 个拟推荐成交候选人缺少单位名称`);
        }
        const raw = c?.finalPreTaxPrice;
        if (raw !== undefined && raw !== null && raw !== '') {
          const n = Number(raw);
          if (!Number.isFinite(n) || n < 0) {
            throw new BadRequestException(`第 ${i + 1} 个候选单位的「最终确认不含税价格」必须为非负数字`);
          }
        }
      }
    }

    const payload = {
      unitCount: int(body?.unitCount, '成交单位数量'),
      openTime: date(body?.openTime),
      openPlace: text(body?.openPlace),
      reviewMembers: text(body?.reviewMembers),
      approvedCount: int(body?.approvedCount, '审核通过响应单位数量'),
      participantCount: int(body?.participantCount, '参与响应单位数量'),
      abstainCount: int(body?.abstainCount, '弃权响应单位数量'),
      validFileCount: int(body?.validFileCount, '有效响应文件数量'),
      ...(suppliers !== undefined ? { suppliers } : {}),
      ...(candidates !== undefined ? { candidates } : {}),
    };

    const saved = await this.prisma.procurementResultReport.upsert({
      where: { taskId },
      create: { ...payload, projectId: task.projectId, taskId },
      update: payload,
    });
    // 定标结果同步到结构化行：勾选即「中标」（并写入最终确认价格），取消勾选回落到入围/已递交。
    // 幂等：先补齐结构化行（存量/从未导入过的任务），再按 candidates 覆盖这两件事。
    if (candidates !== undefined) {
      await this.ensureBiddersFromSnapshot({ id: task.id, projectId: task.projectId });
      await this.applyCandidateStatuses(task.id, candidates);
    }
    return this.serializeResultReport(saved);
  }

  /**
   * 任务 7：成交报告「退回 → 重发」（纯状态回退）。
   * 退回：清除成交报告发布时间、回退任务阶段到「成交报告编制中」、清理已自动生成的合同（草稿态），
   * 使报告可重新编辑并再次发布（重发）。
   * 若下游合同已签章/待签章，则禁止退回，需先驳回合同，避免产生孤儿合同。
   */
  async rejectResultReport(taskId: string) {
    const task = await this.taskOf(taskId);
    if (!task) throw new NotFoundException('采购任务不存在');
    // 下游已生成的合同（关联只由 Contract.taskId 表达）：取主合同用于状态守卫
    const linked = await this.mainContract(taskId);
    // 成交报告阶段下标（由阶段链推导，退回时回退到该下标）
    const reportIndex = resultReportStageIndex(task);
    // 状态机守卫（单一事实源）：仅单项采购 + 成交报告已发布 + 下游合同仍为草稿/不存在
    assertResultReportRejectable({
      type: task.type,
      stage: task.stage,
      reportStageIndex: reportIndex,
      linkedContractStatus: linked?.status ?? null,
    });
    if (linked) {
      // 清除已自动生成（草稿态）的合同，避免孤儿。合同行归 contract 模块，走它的写入原语。
      await deleteContractsOfTask(this.prisma, taskId);
    }
    await this.prisma.procurementResultReport.updateMany({
      where: { taskId },
      data: { publishedAt: null },
    });
    const updated = await this.prisma.procurementTask.update({
      where: { id: taskId },
      data: { stage: reportIndex, status: TASK_STATUS.RESULT_EDITING, version: { increment: 1 } },
    });
    return this.serialize(updated);
  }

  /**
   * 导入「响应单位情况汇总表」（Excel）。
   * 解析后覆盖式写入响应单位明细，四张表随之自动重建。
   */
  async importResultReport(taskId: string, buffer?: Buffer, user?: any) {
    if (!buffer) throw new BadRequestException('未上传文件');
    const task = await this.taskOf(taskId);
    if (!task) throw new NotFoundException('采购任务不存在');
    if (task.type !== 'SINGLE') {
      throw new BadRequestException('仅「单项采购」类型的采购任务可使用成交报告模块');
    }
    if (task.stage < resultReportStageIndex(task)) {
      throw new BadRequestException('请先发布采购文件（采购文件已完成）后再导入响应单位情况汇总表');
    }

    // 解析表头（第 1 行）之后的所有行。不再按行号硬性跳过第 2 行示例行，
    // 否则用户在示例行直接填写真实数据（高频用法）时该行会被丢弃，表现为「第二行导入失败」。
    const rawRows = await this.excel.parse(buffer, []);
    if (!rawRows.length)
      throw new BadRequestException('导入文件无有效数据行（请从第 3 行起填写，或直接在示例行填入真实数据）');

    const str = (v: any): string => String(v ?? '').trim();

    // 识别并跳过模板自带的示例行（第 2 行）：仅当其字段与模板示例完全一致时才视为示例行；
    // 用户若在示例行填入真实数据，则视为数据行，从而避免漏导。
    const isExampleRow = (r: any): boolean =>
      str(r['参与响应单位名称']) === '某某建材有限公司' &&
      num(r['第一轮报价不含税总额']) === 985000 &&
      num(r['第一轮报价税金']) === 128050 &&
      num(r['第二轮报价不含税总额']) === 960000 &&
      num(r['第二轮报价税金']) === 124800;

    const rows = rawRows.filter((r) => !isExampleRow(r));
    if (!rows.length)
      throw new BadRequestException('导入文件无有效数据行（识别到的行均为模板示例行，请填写真实数据）');

    const suppliers = rows.map((r, i) => ({
      seq: num(r['序号']) ?? i + 1,
      name: str(r['参与响应单位名称']),
      depositPaid: str(r['响应保证金是否缴纳']),
      sealed: str(r['响应文件密封是否完整']),
      passedFirst: str(r['是否通过第一轮报价']),
      firstPreTaxTotal: num(r['第一轮报价不含税总额']),
      firstTax: num(r['第一轮报价税金']),
      secondPreTaxTotal: num(r['第二轮报价不含税总额']),
      secondTax: num(r['第二轮报价税金']),
      remark: str(r['备注']),
    }));
    const invalid = suppliers.filter((s) => !s.name);
    if (invalid.length) {
      throw new BadRequestException(
        `导入校验失败：第 ${invalid.map((s) => s.seq).join('、')} 行缺少「参与响应单位名称」`,
      );
    }

    const saved = await this.prisma.$transaction(async (tx) => {
      const rec = await tx.procurementResultReport.upsert({
        where: { taskId },
        create: { projectId: task.projectId, taskId, suppliers },
        update: { suppliers },
      });
      // 招标域结构化（下一期）：同一事务内双写结构化投标单位——
      // JSON 快照照旧（发布文档与既有数据口径不变），结构化行成为查询/评标/定标衔接的事实源。
      await this.syncBiddersFromSuppliers(
        tx,
        { id: task.id, projectId: task.projectId },
        suppliers,
        user?.userId ?? null,
      );
      return rec;
    });
    return {
      imported: suppliers.length,
      created: suppliers.length,
      ...this.serializeResultReport(saved),
    };
  }

  /* ---------------- 招标域：结构化投标单位 + 评标记录 ---------------- */

  /**
   * 把导入的响应单位写入/更新结构化表（**双写**的另一半）。
   * - 唯一键 `(taskId, bidderName)`：重名单位在同一任务内视为同一家（与导入表语义一致）；
   * - 只更新**导入来的列**，保留用户维护的 `status` / `bidFileUrl` / `finalPreTaxTotal`
   *   （重新导入不该清掉「已定标」「已上传投标文件」这类人工结果）；
   * - 导入表里**已不存在**的单位会被删除，但**有评标记录的拒绝删除并报错**——
   *   静默丢掉用户填的评标数据比报错更糟，让用户先显式处理。
   */
  private async syncBiddersFromSuppliers(
    tx: Prisma.TransactionClient,
    task: { id: string; projectId: string },
    suppliers: Array<Record<string, any>>,
    createdBy: string | null = null,
  ): Promise<void> {
    const names = suppliers.map((s) => String(s?.name ?? '').trim()).filter(Boolean);

    const stale = await tx.procurementBidder.findMany({
      where: { taskId: task.id, bidderName: { notIn: names } },
      select: { id: true, bidderName: true, _count: { select: { evaluations: true } } },
    });
    const guarded = stale.filter((b) => b._count.evaluations > 0);
    if (guarded.length) {
      throw new BadRequestException(
        `以下响应单位已有评标记录，重新导入不会删除它们：${guarded
          .map((b) => b.bidderName)
          .join('、')}。请先在评标记录中删除，或把该单位保留在导入表中。`,
      );
    }
    if (stale.length) {
      await tx.procurementBidder.deleteMany({ where: { id: { in: stale.map((b) => b.id) } } });
    }

    for (const s of suppliers) {
      const bidderName = String(s?.name ?? '').trim();
      if (!bidderName) continue;
      const imported = {
        seq: s?.seq ?? null,
        depositPaid: textOf(s?.depositPaid),
        sealed: textOf(s?.sealed),
        passedFirst: textOf(s?.passedFirst),
        firstPreTaxTotal: s?.firstPreTaxTotal ?? null,
        firstTax: s?.firstTax ?? null,
        secondPreTaxTotal: s?.secondPreTaxTotal ?? null,
        secondTax: s?.secondTax ?? null,
        remark: textOf(s?.remark),
        supplierId: await this.resolveSupplierId(bidderName, task.projectId),
      };
      await tx.procurementBidder.upsert({
        where: { taskId_bidderName: { taskId: task.id, bidderName } },
        create: { projectId: task.projectId, taskId: task.id, bidderName, createdBy, ...imported },
        update: imported,
      });
    }
  }

  /**
   * 存量回填（幂等）：成交报告只有 JSON 快照、结构化行还没建立的采购任务，在**首次读取或生成合同**时补齐。
   * 之所以不做成一次性迁移脚本：空库、存量库、重复执行三种情况同一套逻辑即可覆盖，
   * 也不会因历史数据形态差异（缺字段/名称重复）让迁移半途失败。
   */
  private async ensureBiddersFromSnapshot(task: { id: string; projectId: string }): Promise<void> {
    const existing = await this.prisma.procurementBidder.count({ where: { taskId: task.id } });
    if (existing > 0) return;
    const report = await this.prisma.procurementResultReport.findUnique({ where: { taskId: task.id } });
    const suppliers = this.parseJsonArray<Record<string, any>>(report?.suppliers);
    if (!suppliers.length) return; // 无快照可回填（尚未导入）
    // 同名单位在导入表里重复时唯一键会撞：按名称去重，保留首行（与前端展示口径一致）
    const seen = new Set<string>();
    const deduped = suppliers.filter((s) => {
      const n = String(s?.name ?? '').trim();
      if (!n || seen.has(n)) return false;
      seen.add(n);
      return true;
    });
    await this.prisma.$transaction(async (tx) => {
      await this.syncBiddersFromSuppliers(tx, task, deduped);
    });
    await this.applyCandidateStatuses(task.id, this.parseJsonArray<Record<string, any>>(report?.candidates));
  }

  /**
   * 定标结果 → 结构化状态（在保存成交报告 / 存量回填后调用）：
   * - 勾选中的候选人 → `WON` + 写入最终确认不含税价格（生成合同的取价来源）；
   * - 原先 `WON` 但已取消勾选 → 回落「入围 / 已递交」（纯函数 `bidderStatusWhenNotWon()`）并清空确认价；
   * - **其它状态（弃权/未中标等）不动**——那是用户在手维度的结果，服务端不覆盖。
   */
  private async applyCandidateStatuses(taskId: string, candidates: Array<Record<string, any>>): Promise<void> {
    const rows = await this.prisma.procurementBidder.findMany({ where: { taskId } });
    if (!rows.length) return;
    const byName = new Map(rows.map((r) => [r.bidderName, r]));
    const won = new Set<string>();

    for (const c of candidates) {
      const name = String(c?.name ?? '').trim();
      if (!name) continue;
      const row = byName.get(name);
      if (!row) continue; // 候选人不在导入表内：不静默新建结构化行（正常流程不会出现）
      won.add(name);
      // 存量快照里的价格可能是历史脏数据（非数字）：这里兜成 null 而不是把 NaN 写进 Decimal 列
      const rawPrice = c?.finalPreTaxPrice == null || c.finalPreTaxPrice === '' ? null : Number(c.finalPreTaxPrice);
      const price = rawPrice !== null && Number.isFinite(rawPrice) ? rawPrice : null;
      const current = row.finalPreTaxTotal == null ? null : Number(row.finalPreTaxTotal);
      if (row.status !== BIDDER_STATUS.WON || current !== price) {
        await this.prisma.procurementBidder.update({
          where: { id: row.id },
          data: { status: BIDDER_STATUS.WON, finalPreTaxTotal: price },
        });
      }
    }

    for (const row of rows) {
      if (row.status === BIDDER_STATUS.WON && !won.has(row.bidderName)) {
        await this.prisma.procurementBidder.update({
          where: { id: row.id },
          data: { status: bidderStatusWhenNotWon(row.passedFirst), finalPreTaxTotal: null },
        });
      }
    }
  }

  /** 结构化投标单位 + 评标记录（成交报告页「结构化面板」的数据源；读取时顺带幂等回填存量） */
  async bidders(taskId: string) {
    const task = await this.taskOf(taskId);
    if (!task) throw new NotFoundException('采购任务不存在');
    await this.ensureBiddersFromSnapshot({ id: task.id, projectId: task.projectId });
    const [rows, evaluations] = await Promise.all([
      this.prisma.procurementBidder.findMany({
        where: { taskId },
        orderBy: [{ seq: 'asc' }, { createdAt: 'asc' }],
      }),
      this.prisma.procurementEvaluation.findMany({
        where: { taskId },
        orderBy: [{ evaluatedAt: 'asc' }, { createdAt: 'asc' }],
      }),
    ]);
    return {
      taskId,
      bidders: rows.map((r) => this.serializeBidder(r)),
      evaluations: evaluations.map((r) => this.serializeEvaluation(r)),
    };
  }

  /**
   * 保存结构化投标单位（只改用户手维的四个字段：状态 / 投标文件 / 最终确认价 / 备注）。
   * 单位本身（名称、两轮报价）来自导入表，不在这里改，避免与 JSON 快照口径分叉。
   */
  async saveBidders(taskId: string, body: any) {
    const task = await this.taskOf(taskId);
    if (!task) throw new NotFoundException('采购任务不存在');
    const list: Array<Record<string, any>> = Array.isArray(body?.bidders) ? body.bidders : [];
    const rows = await this.prisma.procurementBidder.findMany({ where: { taskId }, select: { id: true } });
    const ids = new Set(rows.map((r) => r.id));
    const price = numOf('最终确认不含税价格', { min: 0 });

    for (const item of list) {
      const id = String(item?.id ?? '').trim();
      if (!id) continue;
      // 项目/任务隔离：id 必须属于本任务，否则视为越权（不静默跳过）
      if (!ids.has(id)) throw new BadRequestException('投标单位不属于该采购任务');
      const status = await this.dict.validate(DICT_TYPES.BIDDER_STATUS, item?.status, true);
      await this.prisma.procurementBidder.update({
        where: { id },
        data: {
          status: status as string,
          bidFileUrl: textOf(item?.bidFileUrl),
          finalPreTaxTotal: price(item?.finalPreTaxTotal),
          remark: textOf(item?.remark),
        },
      });
    }
    return this.bidders(taskId);
  }

  /**
   * 保存评标记录（**全量替换**：先按任务清空再写入，与「响应单位/候选人」的覆盖式保存同一口径）。
   * 校验：评委必填、结论走字典、单位必须属于本任务（防跨任务写入）。
   */
  async saveEvaluations(taskId: string, body: any) {
    const task = await this.taskOf(taskId);
    if (!task) throw new NotFoundException('采购任务不存在');
    const list: Array<Record<string, any>> = Array.isArray(body?.evaluations) ? body.evaluations : [];
    const rows = await this.prisma.procurementBidder.findMany({ where: { taskId }, select: { id: true } });
    const ids = new Set(rows.map((r) => r.id));
    const score = numOf('评标得分', { min: 0 });
    const rank = intOf('评标排名', { min: 1 });
    const at = dateOf('评标时间');

    const data: Prisma.ProcurementEvaluationUncheckedCreateInput[] = [];
    for (const item of list) {
      const bidderId = String(item?.bidderId ?? '').trim();
      if (!bidderId) throw new BadRequestException('评标记录必须选择响应单位');
      if (!ids.has(bidderId)) throw new BadRequestException('评标单位的响应单位不属于该采购任务');
      const evaluator = textOf(item?.evaluator);
      if (!evaluator) throw new BadRequestException('评标记录的「评委」必填');
      data.push({
        projectId: task.projectId,
        taskId,
        bidderId,
        evaluator,
        score: score(item?.score),
        rank: rank(item?.rank),
        conclusion: await this.dict.validate(DICT_TYPES.EVALUATION_CONCLUSION, item?.conclusion),
        comment: textOf(item?.comment),
        evaluatedAt: at(item?.evaluatedAt),
      });
    }

    await this.prisma.$transaction(async (tx) => {
      await tx.procurementEvaluation.deleteMany({ where: { taskId } });
      for (const d of data) await tx.procurementEvaluation.create({ data: d });
    });
    return this.bidders(taskId);
  }

  private serializeBidder(b: any) {
    return {
      id: b.id,
      taskId: b.taskId,
      supplierId: b.supplierId ?? null,
      bidderName: b.bidderName,
      seq: b.seq,
      depositPaid: b.depositPaid ?? '',
      sealed: b.sealed ?? '',
      passedFirst: b.passedFirst ?? '',
      firstPreTaxTotal: b.firstPreTaxTotal == null ? null : Number(b.firstPreTaxTotal),
      firstTax: b.firstTax == null ? null : Number(b.firstTax),
      secondPreTaxTotal: b.secondPreTaxTotal == null ? null : Number(b.secondPreTaxTotal),
      secondTax: b.secondTax == null ? null : Number(b.secondTax),
      finalPreTaxTotal: b.finalPreTaxTotal == null ? null : Number(b.finalPreTaxTotal),
      status: b.status,
      bidFileUrl: b.bidFileUrl ?? '',
      remark: b.remark ?? '',
      updatedAt: b.updatedAt,
    };
  }

  private serializeEvaluation(e: any) {
    return {
      id: e.id,
      taskId: e.taskId,
      bidderId: e.bidderId,
      evaluator: e.evaluator,
      score: e.score == null ? null : Number(e.score),
      rank: e.rank,
      conclusion: e.conclusion ?? '',
      comment: e.comment ?? '',
      evaluatedAt: e.evaluatedAt,
    };
  }

  /** 「响应单位情况汇总表」导入模板（表头与导入解析列名一致） */
  async resultReportTemplate() {
    const yesNo = ['是', '否'];
    const columns: TemplateColumn[] = [
      { label: '序号', key: 'seq', type: 'int', width: 8, example: 1, desc: '可留空，系统按行序自动编号' },
      { label: '参与响应单位名称', key: 'name', required: true, type: 'text', width: 30, example: '某某建材有限公司' },
      { label: '响应保证金是否缴纳', key: 'depositPaid', type: 'select', width: 20, example: '是', options: yesNo },
      { label: '响应文件密封是否完整', key: 'sealed', type: 'select', width: 22, example: '是', options: yesNo },
      {
        label: '是否通过第一轮报价',
        key: 'passedFirst',
        type: 'select',
        width: 20,
        example: '是',
        options: yesNo,
        desc: '为「否」的单位不参与第二轮报价情况表',
      },
      {
        label: '第一轮报价不含税总额',
        key: 'firstPreTaxTotal',
        type: 'money',
        width: 22,
        example: 985000,
        desc: '单位：元；开启报价情况表按此列由小到大排名',
      },
      { label: '第一轮报价税金', key: 'firstTax', type: 'money', width: 18, example: 128050 },
      {
        label: '第二轮报价不含税总额',
        key: 'secondPreTaxTotal',
        type: 'money',
        width: 22,
        example: 960000,
        desc: '单位：元；第二轮报价情况表按此列由小到大排名',
      },
      { label: '第二轮报价税金', key: 'secondTax', type: 'money', width: 18, example: 124800 },
      { label: '备注', key: 'remark', type: 'text', width: 24, example: '' },
    ];
    return this.tpl.buildTemplate({
      moduleName: '响应单位情况汇总表',
      sheetName: '数据',
      columns,
      extraNotes: [
        '说明：导入后自动生成「响应单位情况汇总表 / 开启报价情况表 / 第二轮报价情况表 / 拟推荐成交候选人表」四张表。',
        '说明：重复导入将覆盖已有的响应单位明细，不影响手工填写的成交报告基本信息。',
      ],
    });
  }

  /**
   * 采购价格对比表（批次二 · 任务 3.6，仅「单项采购」任务）。
   * 入口条件：成交报告已完成（stage > 成交报告阶段下标）；本阶段编辑中 ⇔ stage === 价格对比表下标。
   *
   * 明细表列（共 15 列）：
   * - 序号 / 采购名称 / 规格型号 / 单位 / 数量 / 清单收入不含税单价 / 标准成本不含税单价 /
   *   控制价不含税单价 / 信息价不含税单价 —— 全部来自总采购清单（ProcurementTotalItem），
   *   只读派生、不落库；
   * - 成交价不含税单价 / 备注 —— 用户录入，落库于 items（按 materialBaseId 归位）；
   * - 各价格合价与「采购成本降低率 / 采购成交价下浮率 / 信息价下浮率」由前端计算。
   */
  async priceCompare(taskId: string) {
    const task = await this.taskOf(taskId);
    if (!task) throw new NotFoundException('采购任务不存在');
    if (task.type !== 'SINGLE' && task.type !== 'FRAMEWORK') {
      throw new BadRequestException('仅「单项采购 / 引用框架协议」类型的采购任务可使用采购价格对比表模块');
    }
    const reportIndex = resultReportStageIndex(task);
    const stageIndex = priceCompareStageIndex(task);
    const reached = task.stage >= stageIndex;
    const published = task.stage > stageIndex;
    const record = await this.prisma.procurementPriceCompare.findUnique({ where: { taskId } });
    const notice = await this.prisma.procurementNotice.findUnique({ where: { taskId } });
    const totals = await this.prisma.procurementTotalItem.findMany({
      where: { taskId },
      orderBy: { sortOrder: 'asc' },
    });

    // 已保存行按 materialBaseId 归位（兼容早期按下标保存的数据）
    const savedRows = this.parseJsonArray<Record<string, any>>(record?.items);
    const savedMap = new Map<string, Record<string, any>>();
    savedRows.forEach((r, i) => {
      const k = String(r?.materialBaseId ?? '');
      if (k) savedMap.set(k, r);
      else if (totals[i]) savedMap.set(totals[i].id, r);
    });

    // 明细行 = 总采购清单派生 + 叠加已保存的「成交价 / 备注」
    const items = totals.map((t) => {
      const saved = savedMap.get(t.id) ?? {};
      return {
        materialBaseId: t.id,
        materialName: t.materialName,
        spec: t.spec,
        unit: t.unit,
        qty: t.qty,
        incomePrice: t.incomePrice,
        stdCost: t.stdCost,
        planPrice: t.planPrice,
        infoPrice: t.infoPrice,
        dealPrice: saved.dealPrice ?? null,
        remark: String(saved.remark ?? ''),
      };
    });

    return {
      task: this.serialize(task),
      stageIndex,
      resultReportStageIndex: reportIndex,
      /** 成交报告是否已完成（价格对比表的入口条件） */
      resultReportCompleted: task.stage > reportIndex,
      reached,
      editable: reached && !published,
      published,
      status: published ? MODULE_RECORD_STATUS.COMPLETED : MODULE_RECORD_STATUS.EDITING,
      statusLabel: published ? '已完成' : '编辑中',
      /** 采购内容（默认取采购公告内容，其次取采购任务内容） */
      content: notice?.content ?? task.content ?? '',
      /** 明细表行（派生 + 已保存的成交价/备注） */
      items,
      data: record ? { ...this.serializePriceCompare(record), items } : null,
    };
  }

  /** 保存采购价格对比表（编辑中/已完成均可保存；发布后重新编辑保留 publishedAt） */
  async savePriceCompare(taskId: string, body: any) {
    const task = await this.taskOf(taskId);
    if (!task) throw new NotFoundException('采购任务不存在');
    if (task.type !== 'SINGLE' && task.type !== 'FRAMEWORK') {
      throw new BadRequestException('仅「单项采购 / 引用框架协议」类型的采购任务可使用采购价格对比表模块');
    }
    if (task.stage < priceCompareStageIndex(task)) {
      throw new BadRequestException('请先发布上一阶段（总采购清单）后再编制采购价格对比表');
    }

    const text = textOf;
    const num = (v: any, label: string): number | null => numOf(label, { min: 0 })(v);

    const method = text(body?.pricingMethod);
    if (method && !['FIXED', 'FLOATING'].includes(method)) {
      throw new BadRequestException('计价方式仅支持「固定价」或「浮动价」');
    }

    // 明细行：仅接受「成交价 / 备注」为用户输入，其余列以总采购清单为准回填，防止前端篡改；
    // 行序与总采购清单保持一致，未提交的行补齐为空白行。
    const totals = await this.prisma.procurementTotalItem.findMany({
      where: { taskId },
      orderBy: { sortOrder: 'asc' },
    });
    const submitted = new Map<string, any>();
    (Array.isArray(body?.items) ? body.items : []).forEach((r: any) => {
      const k = String(r?.materialBaseId ?? '').trim();
      if (k) submitted.set(k, r);
    });
    const items = totals.map((t) => {
      const r = submitted.get(t.id) ?? {};
      return {
        materialBaseId: t.id,
        materialName: t.materialName,
        spec: t.spec,
        unit: t.unit,
        qty: t.qty,
        incomePrice: t.incomePrice,
        stdCost: t.stdCost,
        planPrice: t.planPrice,
        infoPrice: t.infoPrice,
        dealPrice: num(r?.dealPrice, '成交价不含税单价'),
        remark: String(r?.remark ?? '').trim(),
      };
    });

    const payload = {
      pricingMethod: method,
      benefitAnalysis: text(body?.benefitAnalysis),
      items: JSON.stringify(items),
    };
    const saved = await this.prisma.procurementPriceCompare.upsert({
      where: { taskId },
      create: { ...payload, projectId: task.projectId, taskId },
      update: payload,
    });
    return this.serializePriceCompare(saved);
  }

  private serializePriceCompare(r: {
    id: string;
    taskId: string;
    pricingMethod: string | null;
    benefitAnalysis: string | null;
    items: string | null;
    publishedAt: Date | null;
    updatedAt: Date;
  }) {
    return {
      id: r.id,
      taskId: r.taskId,
      pricingMethod: r.pricingMethod ?? '',
      benefitAnalysis: r.benefitAnalysis ?? '',
      items: this.parseJsonArray<Record<string, any>>(r.items),
      publishedAt: r.publishedAt,
      updatedAt: r.updatedAt,
    };
  }

  private serializeResultReport(r: {
    id: string;
    taskId: string;
    unitCount: number | null;
    openTime: Date | null;
    openPlace: string | null;
    reviewMembers: string | null;
    approvedCount: number | null;
    participantCount: number | null;
    abstainCount: number | null;
    validFileCount: number | null;
    suppliers: JsonValue | null;
    candidates: JsonValue | null;
    publishedAt: Date | null;
    updatedAt: Date;
  }) {
    return {
      id: r.id,
      taskId: r.taskId,
      unitCount: r.unitCount,
      openTime: r.openTime,
      openPlace: r.openPlace ?? '',
      reviewMembers: r.reviewMembers ?? '',
      approvedCount: r.approvedCount,
      participantCount: r.participantCount,
      abstainCount: r.abstainCount,
      validFileCount: r.validFileCount,
      suppliers: this.parseJsonArray(r.suppliers),
      candidates: this.parseJsonArray(r.candidates),
      publishedAt: r.publishedAt,
      updatedAt: r.updatedAt,
    };
  }

  /**
   * 半结构化 JSON 字段 → 数组（四域扩展按需项 2026-10-18：列已改 PG `jsonb`）。
   * Prisma 对 `Json` 列返回**已解析的值**（数组/对象/null），但历史调用方/导入路径
   * 仍可能传 JSON 字符串，因此两种形态都兼容：字符串 → 解析；数组 → 原样；其余 → 空数组。
   */
  private parseJsonArray<T = any>(raw: JsonValue | string | any[] | null | undefined): T[] {
    if (raw == null) return [];
    if (Array.isArray(raw)) return raw as T[];
    if (typeof raw !== 'string') return [];
    try {
      const parsed = JSON.parse(raw);
      return Array.isArray(parsed) ? (parsed as T[]) : [];
    } catch {
      return [];
    }
  }

  /**
   * 任务序列化。
   * `contractId` 为**派生值**（由 Contract.taskId 反查首个合同），仅在任务详情等单条场景传入；
   * 列表场景不传（null），避免每条记录多一次往返。
   */
  private serialize(r: TaskRow, contractId: string | null = null) {
    return {
      id: r.id,
      taskNo: r.taskNo,
      type: r.type,
      content: r.content,
      purpose: r.purpose ?? '',
      status: r.status,
      statusLabel: TASK_STATUS_LABELS[r.status] ?? r.status,
      stage: r.stage,
      /** 乐观锁：更新时原样回传（`assertVersion` 强制要求，缺失即 409） */
      version: r.version,
      preMeetingRequired: r.preMeetingRequired,
      totalListId: r.totalListId,
      contractId,
      procurementCategory: r.procurementCategory ?? null,
      techQuality: r.techQuality ?? '',
      acceptanceMethod: r.acceptanceMethod ?? '',
      paymentMethod: r.paymentMethod ?? '',
      // 条款选择的回显（业务口径 2026-10-16）：前端据此在四个下拉里选中"选的是哪一条"
      technicalClauseId: r.technicalClauseId ?? null,
      qualityClauseId: r.qualityClauseId ?? null,
      paymentClauseId: r.paymentClauseId ?? null,
      acceptanceClauseId: r.acceptanceClauseId ?? null,
      createdAt: r.createdAt,
      updatedAt: r.updatedAt,
    };
  }
}
