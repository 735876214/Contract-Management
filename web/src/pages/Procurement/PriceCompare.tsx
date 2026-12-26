import { useMemo, useState } from 'react';
import { Alert, Card, Col, Descriptions, Input, InputNumber, Row, Select, Table } from 'antd';
import type { ColumnsType } from 'antd/es/table';
import { procurementTaskApi } from '@/api/modules';
import { taskStatusLabel, taskTypeLabel } from '@/constants/procurementWorkflow';
import { getProcurementVariableGroups } from '@/constants/procurementVariables';
import { RichTextEditor } from '@/components/RichTextEditor';
import type { ModuleListFilterField, ModuleListRow } from '@/components/procurement/ModuleListPage';
import { ProcurementStagePage } from '@/components/procurement/ProcurementStagePage';
import { useProcurementStageForm } from '@/hooks/useProcurementStageForm';
import { formatDateTimeMinute } from '@/utils/date';

/** 列表与编辑器是同一路由的两种形态（`?editor=<taskId>`），见 `useEditorTab` 的注释 */
const LIST_PATH = '/procurement/price-compare';
import {
  buildPriceCompareDocHtml,
  buildPriceCompareVariableValues,
  deriveRow,
  fmtAmount,
  fmtQty,
  fmtRate,
  PRICING_METHODS,
  summarizePriceCompare,
  type PriceCompareItemRow,
} from '@/utils/procurementPriceCompare';

/** 模块类型（与采购模板 moduleType、变量占位符前缀一致） */
const MODULE_TYPE = 'PRICE_COMPARE';

interface TaskRow {
  id: string;
  taskNo: string;
  type: string;
  content: string;
  status: string;
  stage: number;
  preMeetingRequired: boolean;
}

/** 明细行（表格需要 key） */
interface KeyedRow extends PriceCompareItemRow {
  key: string;
  materialBaseId: string;
}

interface PriceForm {
  pricingMethod: string;
  benefitAnalysis: string;
}

interface PriceDetail {
  task: TaskRow;
  stageIndex: number;
  resultReportStageIndex: number;
  /** 成交报告是否已完成（本模块入口条件） */
  resultReportCompleted: boolean;
  reached: boolean;
  editable: boolean;
  published: boolean;
  status: string;
  statusLabel: string;
  content: string;
  /** 明细行（总采购清单派生 + 已保存的成交价/备注） */
  items: PriceCompareItemRow[];
  data:
    | {
        id?: string;
        pricingMethod?: string;
        benefitAnalysis?: string;
        publishedAt?: string | null;
        items?: PriceCompareItemRow[];
      }
    | null;
}

const EMPTY_FORM: PriceForm = { pricingMethod: '', benefitAnalysis: '' };

export function PriceCompare() {
  const [rows, setRows] = useState<KeyedRow[]>([]);

  const sf = useProcurementStageForm<PriceDetail, PriceForm>({
    moduleType: MODULE_TYPE,
    listPath: LIST_PATH,
    load: (id) => procurementTaskApi.priceCompare(id) as unknown as Promise<PriceDetail>,
    initForm: () => EMPTY_FORM,
    onLoaded: (d, setForm) => {
      const data = (d?.data ?? {}) as NonNullable<PriceDetail['data']>;
      setForm({
        pricingMethod: data.pricingMethod ?? '',
        benefitAnalysis: data.benefitAnalysis ?? '',
      });
      const list = Array.isArray(d?.items) ? d.items : [];
      setRows(
        list.map((r, i) => ({
          ...r,
          key: r.materialBaseId ? String(r.materialBaseId) : `row-${i}`,
          materialBaseId: String(r.materialBaseId ?? ''),
          dealPrice: r.dealPrice ?? null,
          remark: r.remark ?? '',
        })),
      );
    },
    buildSavePayload: (form) => ({
      pricingMethod: form.pricingMethod,
      benefitAnalysis: form.benefitAnalysis,
      // 仅提交用户录入的两列，其余列由后端按总采购清单回填
      items: rows.map((r) => ({
        materialBaseId: r.materialBaseId,
        dealPrice: r.dealPrice ?? null,
        remark: r.remark ?? '',
      })),
    }),
    save: (id, payload) => procurementTaskApi.savePriceCompare(id, payload as any),
    emptyForm: EMPTY_FORM,
    validatePublish: (form) => {
      if (!form.pricingMethod) return '请先选择「计价方式」再发布';
      if (!form.benefitAnalysis.trim() || form.benefitAnalysis === '<p><br></p>')
        return '请先填写「采购效益分析说明」再发布';
      return null;
    },
    publishSuccessMessage: '已发布，采购价格对比表状态变更为「已完成」',
  });
  const { setForm, setDirty, form, currentTask: currentTaskRaw, editable, project } = sf;
  const currentTask = currentTaskRaw as PriceDetail['task'] | null;
  const content = sf.detail?.content || currentTask?.content || '';

  /** 表底汇总（清单收入总金额 / 标准成本总金额 / 采购效益率 / 采购成本降低率） */
  const summary = useMemo(() => summarizePriceCompare(rows), [rows]);

  const patchRow = (key: string, patch: Partial<KeyedRow>) => {
    setRows((prev) => prev.map((r) => (r.key === key ? { ...r, ...patch } : r)));
    setDirty(true);
  };

  /* ---------------- 表格列（18 列） ---------------- */

  const columns: ColumnsType<KeyedRow> = [
    { title: '序号', width: 56, fixed: 'left', render: (_v, _r, i) => i + 1 },
    {
      title: '采购名称',
      dataIndex: 'materialName',
      width: 160,
      fixed: 'left',
      render: (v: string | null | undefined) => v || '-',
    },
    { title: '规格型号', dataIndex: 'spec', width: 130, render: (v) => v || '-' },
    { title: '单位', dataIndex: 'unit', width: 70, render: (v) => v || '-' },
    {
      title: '数量',
      dataIndex: 'qty',
      width: 90,
      align: 'right',
      render: (v) => fmtQty(v) || '-',
    },
    {
      title: '清单收入\n不含税单价',
      dataIndex: 'incomePrice',
      width: 120,
      align: 'right',
      render: (v) => fmtAmount(v) || '-',
    },
    {
      title: '清单收入\n不含税合价',
      width: 130,
      align: 'right',
      render: (_v, r) => fmtAmount(deriveRow(r).incomeAmount) || '-',
    },
    {
      title: '标准成本\n不含税单价',
      dataIndex: 'stdCost',
      width: 120,
      align: 'right',
      render: (v) => fmtAmount(v) || '-',
    },
    {
      title: '标准成本\n不含税合价',
      width: 130,
      align: 'right',
      render: (_v, r) => fmtAmount(deriveRow(r).stdAmount) || '-',
    },
    {
      title: '控制价\n不含税单价',
      dataIndex: 'planPrice',
      width: 120,
      align: 'right',
      render: (v) => fmtAmount(v) || '-',
    },
    {
      title: '信息价\n不含税单价',
      dataIndex: 'infoPrice',
      width: 120,
      align: 'right',
      render: (v) => fmtAmount(v) || '-',
    },
    {
      title: '信息价\n不含税合价',
      width: 130,
      align: 'right',
      render: (_v, r) => fmtAmount(deriveRow(r).infoAmount) || '-',
    },
    {
      title: '成交价\n不含税单价',
      width: 140,
      align: 'right',
      render: (v: number | null | undefined, r) =>
        editable ? (
          <InputNumber
            size="small"
            style={{ width: '100%' }}
            min={0}
            precision={2}
            value={v ?? null}
            placeholder="录入成交价"
            onChange={(val) => patchRow(r.key, { dealPrice: val ?? null })}
          />
        ) : (
          fmtAmount(v) || '-'
        ),
    },
    {
      title: '成交价\n不含税合价',
      width: 130,
      align: 'right',
      render: (_v, r) => fmtAmount(deriveRow(r).dealAmount) || '-',
    },
    {
      title: '采购成本降低率',
      width: 130,
      align: 'right',
      render: (_v, r) => fmtRate(deriveRow(r).costReduceRate) || '-',
    },
    {
      title: '采购成交价下浮率',
      width: 140,
      align: 'right',
      render: (_v, r) => fmtRate(deriveRow(r).dealDiscountRate) || '-',
    },
    {
      title: '信息价下浮率',
      width: 120,
      align: 'right',
      render: (_v, r) => fmtRate(deriveRow(r).infoDiscountRate) || '-',
    },
    {
      title: '备注',
      width: 180,
      render: (v: string | null | undefined, r) =>
        editable ? (
          <Input
            size="small"
            value={v ?? ''}
            placeholder="请输入"
            onChange={(e) => patchRow(r.key, { remark: e.target.value })}
          />
        ) : (
          v || '-'
        ),
    },
  ];

  /** 计价方式展示名 */
  const pricingMethodLabel = (v: string | null | undefined) =>
    v === 'FIXED' ? '固定价' : v === 'FLOATING' ? '浮动价' : '-';

  /** 价格对比表模块特有筛选项 */
  const extraFilters: ModuleListFilterField[] = [
    {
      key: 'pricingMethod',
      label: '计价方式',
      control: 'select',
      options: [
        { label: '全部', value: '' },
        { label: '固定价', value: 'FIXED' },
        { label: '浮动价', value: 'FLOATING' },
      ],
    },
  ];

  /** 价格对比表模块特有表格列 */
  const extraColumns: ColumnsType<ModuleListRow> = [
    {
      title: '计价方式',
      key: 'pricingMethod',
      width: 110,
      render: (_v, row) => pricingMethodLabel(row.module?.pricingMethod),
    },
  ];

  return (
    <ProcurementStagePage<PriceDetail, PriceForm>
      sf={sf}
      moduleKey={MODULE_TYPE}
      listPath={LIST_PATH}
      listToolbarText="显示「单项采购 / 引用框架协议」中已到达本阶段的任务；编辑与发布以任务所处阶段为准（单项采购需先完成成交报告，框架协议需先发布总清单）"
      extraFilters={extraFilters}
      extraColumns={extraColumns}
      editorTitle={(t) => `采购价格对比表 · 编辑${t ? ` · ${t.taskNo}` : ''}`}
      content={(d) => d?.content || d?.task?.content || ''}
      buildDocData={(f) => ({
        pricingMethod: f.pricingMethod,
        benefitAnalysis: f.benefitAnalysis,
        items: rows,
      })}
      buildDocCtx={(p, content: string) => ({
        projectName: p.name,
        projectCode: p.code,
        projectAbbr: p.nameAbbr,
        undertaker: p.undertaker,
        provinceCity: p.provinceCity,
        siteLocation: p.siteLocation,
        projectAddress: p.projectAddress,
        content,
      })}
      docTitleSuffix="采购价格对比表"
      filenameSuffix="采购价格对比表"
      buildDocHtml={(docData, docCtx, title) => buildPriceCompareDocHtml(docData as any, docCtx, title)}
      buildVarValues={(docData, docCtx) => buildPriceCompareVariableValues(docData as any, docCtx)}
      previewModalTexts={{
        confirmTitle: '确认发布采购价格对比表？',
        confirmDescription: '发布前将自动保存当前内容；发布后状态变更为「已完成」，任务状态流转到下一阶段。',
        tipMessage: '请核对明细表与表底汇总数据，确认无误后点击「确认发布」。',
      }}
    >
      {({ currentTask }) => (
        <>
          {sf.detail && !sf.detail.reached && (
            <Alert
              type="info"
              showIcon
              message={
                currentTask?.type === 'FRAMEWORK'
                  ? '该采购任务尚未进入采购价格对比表阶段（需先发布总采购清单）。'
                  : '该采购任务尚未进入采购价格对比表阶段（需先完成成交报告）。'
              }
            />
          )}
          {sf.detail?.published && editable && (
            <Alert type="warning" showIcon message="重新编辑模式：修改后请保存，发布状态保持「已完成」。" />
          )}

          {/* 展示信息 */}
          <Card size="small" title="展示信息">
            <Descriptions column={3} size="small" bordered>
              <Descriptions.Item label="项目名称及编码">
                {[project.name, project.code ? `${`（${project.code}）`}` : ''].join('') || '-'}
              </Descriptions.Item>
              <Descriptions.Item label="采购内容">{content || '-'}</Descriptions.Item>
              <Descriptions.Item label="计价方式">
                {pricingMethodLabel(form.pricingMethod) || '-'}
              </Descriptions.Item>
              <Descriptions.Item label="采购类型">{taskTypeLabel(currentTask.type)}</Descriptions.Item>
              <Descriptions.Item label="任务状态">{taskStatusLabel(currentTask.status)}</Descriptions.Item>
              <Descriptions.Item label="发布时间">
                {sf.detail?.data?.publishedAt ? formatDateTimeMinute(sf.detail.data.publishedAt) : '-'}
              </Descriptions.Item>
            </Descriptions>
          </Card>

          {/* 一、项目基本情况 */}
          <Card size="small" title="一、项目基本情况">
            <Row gutter={[16, 16]}>
              <Col xs={24} md={12}>
                <div style={{ color: 'var(--cms-muted-soft)', fontSize: 12, marginBottom: 4 }}>项目名称及编码</div>
                <div style={{ minHeight: 32, lineHeight: '32px' }}>
                  {project.name || '-'}
                  {project.code ? `（${project.code}）` : ''}
                </div>
              </Col>
              <Col xs={24} md={12}>
                <div style={{ color: 'var(--cms-muted-soft)', fontSize: 12, marginBottom: 4 }}>计价方式</div>
                {editable ? (
                  <Select
                    style={{ width: '100%' }}
                    placeholder="请选择计价方式"
                    value={form.pricingMethod || undefined}
                    options={PRICING_METHODS.map((m) => ({ value: m.value, label: m.label }))}
                    onChange={(v) => { setDirty(true); setForm((f) => ({ ...f, pricingMethod: v })); }}
                  />
                ) : (
                  <div style={{ minHeight: 32, lineHeight: '32px' }}>
                    {pricingMethodLabel(form.pricingMethod) || '-'}
                  </div>
                )}
              </Col>
            </Row>
          </Card>

          {/* 二、采购效益分析说明 */}
          <Card size="small" title="二、采购效益分析说明">
            <RichTextEditor
              value={form.benefitAnalysis}
              onChange={(html) => { setDirty(true); setForm((f) => ({ ...f, benefitAnalysis: html })); }}
              variableGroups={getProcurementVariableGroups(MODULE_TYPE)}
              variableScope="procurement"
              disabled={!editable}
              minHeight={180}
              placeholder="请填写采购效益分析说明（可插入变量占位符）"
            />
          </Card>

          {/* 三、采购价格对比明细表 */}
          <Card
            size="small"
            title="三、采购价格对比明细表"
            extra={
              <span style={{ color: 'var(--cms-muted-soft)', fontSize: 12 }}>
                采购名称/规格/单位/数量/清单收入/标准成本/控制价/信息价来自总采购清单（只读）；成交价与备注由人工录入
              </span>
            }
          >
            <Table<KeyedRow>
              size="small"
              rowKey="key"
              columns={columns}
              dataSource={rows}
              pagination={false}
              scroll={{ x: 2450 }}
              locale={{ emptyText: '暂无明细（请先编制并发布总采购清单）' }}
            />
            <Descriptions style={{ marginTop: 12 }} size="small" bordered column={4} title="表底汇总">
              <Descriptions.Item label="清单收入不含税总金额">
                {fmtAmount(summary.incomeAmount) || '-'} 元
              </Descriptions.Item>
              <Descriptions.Item label="标准成本不含税总金额">
                {fmtAmount(summary.stdAmount) || '-'} 元
              </Descriptions.Item>
              <Descriptions.Item label="采购效益率">{fmtRate(summary.benefitRate) || '-'}</Descriptions.Item>
              <Descriptions.Item label="采购成本降低率">{fmtRate(summary.costReduceRate) || '-'}</Descriptions.Item>
            </Descriptions>
            <div style={{ color: 'var(--cms-muted-soft)', fontSize: 12, marginTop: 8 }}>
              计算规则：利润额 = 清单收入 − 成交价；采购效益率 = 利润额 ÷ 清单收入；
              采购成本降低率 =（标准成本 − 成交价）÷ 标准成本；信息价下浮率 =（信息价 − 成交价）÷ 信息价。
            </div>
          </Card>
        </>
      )}
    </ProcurementStagePage>
  );
}
