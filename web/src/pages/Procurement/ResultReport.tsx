import { useMemo, useState } from 'react';
import { Alert, Button, Card, Checkbox, Col, Descriptions, Input, InputNumber, Row, Space, Table, Tag, Tooltip } from 'antd';
import { message, modal } from '@/utils/antdStatic';
import type { ColumnsType } from 'antd/es/table';
import { RollbackOutlined } from '@ant-design/icons';
import dayjs from 'dayjs';
import { procurementTaskApi } from '@/api/modules';
import { taskStatusLabel, taskTypeLabel } from '@/constants/procurementWorkflow';
import { ImportButton } from '@/components/ImportButton';
import { BidderPanel } from '@/components/procurement/BidderPanel';
import type { ModuleListFilterField, ModuleListRow } from '@/components/procurement/ModuleListPage';
import { ProcurementStagePage } from '@/components/procurement/ProcurementStagePage';
import { useProcurementStageForm } from '@/hooks/useProcurementStageForm';
import { formatDayText, formatDayOrNull, formatDateTimeMinute } from '@/utils/date';

/** 列表与编辑器是同一路由的两种形态（`?editor=<taskId>`），见 `useEditorTab` 的注释 */
const LIST_PATH = '/procurement/result-report';
import {
  buildResultReportDocHtml,
  buildResultReportVariableValues,
  defaultFinalPrice,
  fmtAmount,
  rankByFirstRound,
  rankBySecondRound,
  type RankedSupplier,
  type ResultCandidate,
  type ResultReportData,
  type ResultSupplier,
} from '@/utils/procurementResultReport';
import { DateField } from '@/components/controls';

/** 模块类型（与采购模板 moduleType、变量占位符前缀一致） */
const MODULE_TYPE = 'RESULT_REPORT';

interface TaskRow {
  id: string;
  taskNo: string;
  type: string;
  content: string;
  status: string;
  stage: number;
  preMeetingRequired: boolean;
}

/** 成交报告 8 个编辑字段 */
interface ResultForm {
  unitCount: number | null;
  openTime: string | null;
  openPlace: string;
  reviewMembers: string;
  approvedCount: number | null;
  participantCount: number | null;
  abstainCount: number | null;
  validFileCount: number | null;
}

interface ResultDetail {
  task: TaskRow;
  stageIndex: number;
  documentStageIndex: number;
  /** 采购文件是否已完成（本模块入口条件） */
  documentCompleted: boolean;
  reached: boolean;
  editable: boolean;
  published: boolean;
  status: string;
  statusLabel: string;
  /** 采购内容 */
  content: string;
  /** 预计采购金额（元，来自总采购清单） */
  estimatedAmount: number | null;
  /** 响应单位明细（导入） */
  suppliers: ResultSupplier[];
  /** 拟推荐成交候选人（勾选） */
  candidates: ResultCandidate[];
  data:
    | {
        id?: string;
        unitCount?: number | null;
        openTime?: string | null;
        openPlace?: string;
        reviewMembers?: string;
        approvedCount?: number | null;
        participantCount?: number | null;
        abstainCount?: number | null;
        validFileCount?: number | null;
        publishedAt?: string | null;
      }
    | null;
}

const EMPTY_FORM: ResultForm = {
  unitCount: null,
  openTime: null,
  openPlace: '',
  reviewMembers: '',
  approvedCount: null,
  participantCount: null,
  abstainCount: null,
  validFileCount: null,
};

export function ResultReport() {
  const [suppliers, setSuppliers] = useState<ResultSupplier[]>([]);
  const [candidates, setCandidates] = useState<ResultCandidate[]>([]);

  const sf = useProcurementStageForm<ResultDetail, ResultForm>({
    moduleType: MODULE_TYPE,
    listPath: LIST_PATH,
    load: (id) => procurementTaskApi.resultReport(id) as unknown as Promise<ResultDetail>,
    // 带额外状态（suppliers/candidates）：由 onLoaded 自行 setForm
    initForm: () => EMPTY_FORM,
    onLoaded: (d, setForm) => {
      const data = (d?.data ?? {}) as NonNullable<ResultDetail['data']>;
      setForm({
        unitCount: data.unitCount ?? null,
        openTime:formatDayOrNull(data.openTime),
        openPlace: data.openPlace ?? '',
        reviewMembers: data.reviewMembers ?? '',
        approvedCount: data.approvedCount ?? null,
        participantCount: data.participantCount ?? null,
        abstainCount: data.abstainCount ?? null,
        validFileCount: data.validFileCount ?? null,
      });
      setSuppliers(Array.isArray(d?.suppliers) ? d.suppliers : []);
      setCandidates(Array.isArray(d?.candidates) ? d.candidates : []);
    },
    buildSavePayload: (form) => ({
      unitCount: form.unitCount,
      openTime: form.openTime || null,
      openPlace: form.openPlace,
      reviewMembers: form.reviewMembers,
      approvedCount: form.approvedCount,
      participantCount: form.participantCount,
      abstainCount: form.abstainCount,
      validFileCount: form.validFileCount,
      candidates,
    }),
    save: (id, payload) => procurementTaskApi.saveResultReport(id, payload as any),
    emptyForm: EMPTY_FORM,
    validatePublish: (form) => {
      if (!form.openTime) return '请先选择「采购开启时间」再发布';
      if (!suppliers.length) return '请先导入「响应单位情况汇总表」再发布';
      return null;
    },
    publishSuccessMessage: '已发布，成交报告状态变更为「已完成」',
  });
  const {
    taskId,
    detail,
    form,
    patchForm,
    currentTask: currentTaskRaw,
    editable,
    setModalMode,
    editorTab,
    setDirty,
  } = sf;
  const currentTask = currentTaskRaw as ResultDetail['task'] | null;
  const content = detail?.content || currentTask?.content || '';

  /** 开启报价情况表（第一轮报价不含税总额升序） */
  const firstRoundRows = useMemo(() => rankByFirstRound(suppliers), [suppliers]);
  /** 第二轮报价情况表（仅「通过第一轮报价=是」，第二轮报价不含税总额升序） */
  const secondRoundRows = useMemo(() => rankBySecondRound(suppliers), [suppliers]);

  /** 关闭编辑器页签（发布 / 退回后都回到列表，并让列表重新取数） */
  const closeEdit = () => {
    setDirty(false);
    editorTab.closeEditor();
  };

  /* ---------------- 候选人勾选（第二轮报价表） ---------------- */

  const isChecked = (index: number) => candidates.some((c) => c.supplierIndex === index);

  const toggleCandidate = (row: RankedSupplier, checked: boolean) => {
    setDirty(true);
    setCandidates((list) => {
      if (checked) {
        if (list.some((c) => c.supplierIndex === row.index)) return list;
        return [
          ...list,
          {
            supplierIndex: row.index,
            name: String(row.supplier.name ?? ''),
            // 最终确认不含税价格默认取第二轮报价（未通过第一轮时回退第一轮）
            finalPreTaxPrice: defaultFinalPrice(row.supplier),
            remark: String(row.supplier.remark ?? ''),
          },
        ];
      }
      return list.filter((c) => c.supplierIndex !== row.index);
    });
  };

  const patchCandidate = (index: number, patch: Partial<ResultCandidate>) => {
    setDirty(true);
    setCandidates((list) => list.map((c, i) => (i === index ? { ...c, ...patch } : c)));
  };

  /** 任务 7：成交报告「退回 → 重发」（纯状态回退；若下游合同已签章则禁止） */
  const handleRejectResultReport = async () => {
    if (!taskId) return;
    modal.confirm({
      title: '成交报告退回重发',
      content:
        '确认退回成交报告吗？退回后报告恢复为「编制中」可重新编辑并再次发布（重发），已自动生成的合同草稿将被清理。',
      okText: '确认退回',
      okButtonProps: { danger: true },
      cancelText: '取消',
      onOk: async () => {
        try {
          await procurementTaskApi.rejectResultReport(taskId);
          message.success('已退回，成交报告恢复编制中，可重新发布');
          setModalMode(null);
          closeEdit();
        } catch (e: any) {
          message.error(e?.message || '退回失败');
        }
      },
    });
  };

  /* ---------------- 表格列 ---------------- */

  const estAmount = fmtAmount(detail?.estimatedAmount) || '-';

  const summaryColumns: ColumnsType<ResultSupplier> = [
    { title: '序号', width: 60, render: (_v, _r, i) => i + 1 },
    { title: '参与响应单位', dataIndex: 'name', render: (v: string | null) => v || '-' },
    { title: '响应保证金是否缴纳', dataIndex: 'depositPaid', width: 160, render: (v: string | null) => v || '-' },
    { title: '响应文件密封是否完整', dataIndex: 'sealed', width: 180, render: (v: string | null) => v || '-' },
    { title: '备注', dataIndex: 'remark', width: 160, render: (v: string | null) => v || '-' },
  ];

  const firstRoundColumns: ColumnsType<RankedSupplier> = [
    { title: '排名', dataIndex: 'rank', width: 70, render: (v: number) => <Tag color="blue">{v}</Tag> },
    { title: '参与响应单位', width: 220, render: (_v, r) => r.supplier.name || '-' },
    {
      title: '第一次报价不含税总额',
      width: 190,
      align: 'right',
      render: (_v, r) => fmtAmount(r.supplier.firstPreTaxTotal) || '-',
    },
    { title: '预计采购金额', width: 150, align: 'right', render: () => estAmount },
    {
      title: '第一轮报价税金',
      width: 140,
      align: 'right',
      render: (_v, r) => fmtAmount(r.supplier.firstTax) || '-',
    },
  ];

  const secondRoundColumns: ColumnsType<RankedSupplier> = [
    {
      title: '拟推荐',
      width: 80,
      align: 'center',
      render: (_v, r) => (
        <Tooltip title="勾选后自动填入「拟推荐成交候选人表」">
          <Checkbox
            disabled={!editable}
            checked={isChecked(r.index)}
            onChange={(e) => toggleCandidate(r, e.target.checked)}
          />
        </Tooltip>
      ),
    },
    { title: '排名', dataIndex: 'rank', width: 70, render: (v: number) => <Tag color="blue">{v}</Tag> },
    { title: '参与响应单位', width: 220, render: (_v, r) => r.supplier.name || '-' },
    {
      title: '第二次报价不含税总额',
      width: 190,
      align: 'right',
      render: (_v, r) => fmtAmount(r.supplier.secondPreTaxTotal) || '-',
    },
    { title: '预计采购金额', width: 150, align: 'right', render: () => estAmount },
    {
      title: '第二轮报价税金',
      width: 140,
      align: 'right',
      render: (_v, r) => fmtAmount(r.supplier.secondTax) || '-',
    },
  ];

  const candidateColumns: ColumnsType<ResultCandidate> = [
    { title: '序号', width: 60, render: (_v, _r, i) => i + 1 },
    { title: '拟推荐成交候选人', dataIndex: 'name', render: (v: string) => v || '-' },
    {
      title: '最终确认不含税价格',
      dataIndex: 'finalPreTaxPrice',
      width: 220,
      render: (v: number | null | undefined, _r, i) =>
        editable ? (
          <InputNumber
            style={{ width: '100%' }}
            min={0}
            precision={2}
            value={typeof v === 'number' ? v : null}
            placeholder="请输入"
            onChange={(val) => patchCandidate(i, { finalPreTaxPrice: val ?? null })}
          />
        ) : (
          fmtAmount(v) || '-'
        ),
    },
    {
      title: '备注',
      dataIndex: 'remark',
      width: 220,
      render: (v: string | null | undefined, _r, i) =>
        editable ? (
          <Input
            value={typeof v === 'string' ? v : ''}
            placeholder="请输入"
            onChange={(e) => patchCandidate(i, { remark: e.target.value })}
          />
        ) : (
          v || '-'
        ),
    },
    {
      title: '操作',
      width: 90,
      fixed: 'right',
      render: (_v, r) => (
        <Button
          type="link"
          size="small"
          danger
          disabled={!editable}
          onClick={() =>
            setCandidates((list) => list.filter((c) => c.supplierIndex !== r.supplierIndex))
          }
        >
          移除
        </Button>
      ),
    },
  ];

  /** 成交报告模块特有筛选项 */
  const extraFilters: ModuleListFilterField[] = [
    { key: 'open', label: '开启时间', control: 'dateRange' },
    // 问题五：按成交供应商（拟推荐成交候选人）筛选
    { key: 'winner', label: '成交供应商', control: 'input', placeholder: '请输入成交供应商' },
  ];

  /** 成交报告模块特有表格列 */
  const extraColumns: ColumnsType<ModuleListRow> = [
    {
      // 问题五：成交供应商 = 拟推荐成交候选人（candidates）
      title: '成交供应商',
      key: 'winner',
      width: 180,
      ellipsis: { showTitle: true },
      render: (_v, row) => {
        const names: string[] = (row.module?.candidates ?? [])
          .map((c: any) => String(c?.name ?? c?.unit ?? '').trim())
          .filter(Boolean);
        return names.length ? names.join('、') : '-';
      },
    },
    {
      title: '开启时间',
      key: 'openTime',
      width: 120,
      render: (_v, row) =>
row.module?.openTime ? formatDayText(row.module.openTime) : '-',
    },
    {
      title: '成交单位数量',
      key: 'unitCount',
      width: 120,
      render: (_v, row) => row.module?.unitCount ?? '-',
    },
    {
      title: '通过单位数',
      key: 'approvedCount',
      width: 110,
      render: (_v, row) => row.module?.approvedCount ?? '-',
    },
  ];

  return (
    <ProcurementStagePage<ResultDetail, ResultForm>
      sf={sf}
      moduleKey={MODULE_TYPE}
      listPath={LIST_PATH}
      listBaseParams={{ type: 'SINGLE' }}
      listToolbarText="仅显示单项采购类型的任务；编辑与发布以任务所处阶段为准（需先完成采购文件）"
      extraFilters={extraFilters}
      extraColumns={extraColumns}
      editorTitle={(t) => `成交报告 · 编辑${t ? ` · ${t.taskNo}` : ''}`}
      content={(d) => d?.content || d?.task?.content || ''}
      buildDocData={(f, d) => ({
        unitCount: f.unitCount,
        openTime: f.openTime,
        openPlace: f.openPlace,
        reviewMembers: f.reviewMembers,
        approvedCount: f.approvedCount,
        participantCount: f.participantCount,
        abstainCount: f.abstainCount,
        validFileCount: f.validFileCount,
        suppliers: d?.suppliers ?? [],
        candidates: d?.candidates ?? [],
      })}
      buildDocCtx={(p, content: string, d) => ({
        projectName: p.name,
        projectAbbr: p.nameAbbr,
        undertaker: p.undertaker,
        provinceCity: p.provinceCity,
        siteLocation: p.siteLocation,
        projectAddress: p.projectAddress,
        content,
        estimatedAmount: d?.estimatedAmount ?? null,
      })}
      docTitleSuffix="成交报告"
      filenameSuffix="成交报告"
      buildDocHtml={(docData, docCtx, title) =>
        buildResultReportDocHtml(docData as ResultReportData, docCtx, title)
      }
      buildVarValues={(docData, docCtx) =>
        buildResultReportVariableValues(docData as ResultReportData, docCtx)
      }
      previewModalTexts={{
        confirmTitle: '确认发布成交报告？',
        confirmDescription: '发布前将自动保存当前内容；发布后状态变更为「已完成」，任务状态流转到下一阶段。',
        tipMessage: '请核对成交报告内容与四张表，确认无误后点击「确认发布」。',
      }}
      extraFooterLeft={({ currentTask: t }) => (
        <>
          {/* 任务 7：成交报告「退回 → 重发」（仅已发布且单项采购类型） */}
          {detail?.published && t?.type === 'SINGLE' && (
            <Button danger icon={<RollbackOutlined />} onClick={handleRejectResultReport}>
              退回重发
            </Button>
          )}
        </>
      )}
    >
      {({ currentTask, taskId, loadDetail }) => (
        <>
          {detail && !detail.reached && (
            <Alert type="info" showIcon message="该采购任务尚未进入成交报告阶段（需先完成采购文件）。" />
          )}
          {detail?.published && editable && (
            <Alert type="warning" showIcon message="重新编辑模式：修改后请保存，发布状态保持「已完成」。" />
          )}

          {/* 展示信息 */}
          <Card size="small" title="展示信息">
            <Descriptions column={3} size="small" bordered>
              <Descriptions.Item label="采购内容">{content || '-'}</Descriptions.Item>
              <Descriptions.Item label="预计采购金额">
                {detail?.estimatedAmount == null ? '-' : `${estAmount} 元`}
              </Descriptions.Item>
              <Descriptions.Item label="采购开启时间">{form.openTime || '-'}</Descriptions.Item>
              <Descriptions.Item label="采购类型">{taskTypeLabel(currentTask.type)}</Descriptions.Item>
              <Descriptions.Item label="任务状态">{taskStatusLabel(currentTask.status)}</Descriptions.Item>
              <Descriptions.Item label="发布时间">
                {detail?.data?.publishedAt ? formatDateTimeMinute(detail.data.publishedAt) : '-'}
              </Descriptions.Item>
            </Descriptions>
          </Card>

          {/* 一、成交报告基本信息 */}
          <Card size="small" title="一、成交报告基本信息">
            <Row gutter={[16, 16]}>
              <Col xs={24} md={6}>
                <div style={{ color: 'var(--cms-muted-soft)', fontSize: 12, marginBottom: 4 }}>成交单位数量</div>
                {editable ? (
                  <InputNumber
                    style={{ width: '100%' }}
                    min={0}
                    precision={0}
                    value={form.unitCount}
                    placeholder="请输入"
                    onChange={(v) => patchForm({ unitCount: v ?? null })}
                  />
                ) : (
                  <div style={{ minHeight: 22 }}>{form.unitCount ?? '-'}</div>
                )}
              </Col>
              <Col xs={24} md={6}>
                <div style={{ color: 'var(--cms-muted-soft)', fontSize: 12, marginBottom: 4 }}>采购开启时间</div>
                {editable ? (
                  <DateField
                    format="YYYY-MM-DD" style={{ width: '100%' }}
                    value={form.openTime ? dayjs(form.openTime) : null}
                    onChange={(d) => patchForm({ openTime: d ? d.format('YYYY-MM-DD') : null })}
                  />
                ) : (
                  <div style={{ minHeight: 22 }}>{form.openTime || '-'}</div>
                )}
              </Col>
              <Col xs={24} md={6}>
                <div style={{ color: 'var(--cms-muted-soft)', fontSize: 12, marginBottom: 4 }}>开启地点</div>
                {editable ? (
                  <Input
                    value={form.openPlace}
                    placeholder="请输入"
                    onChange={(e) => patchForm({ openPlace: e.target.value })}
                  />
                ) : (
                  <div style={{ minHeight: 22 }}>{form.openPlace || '-'}</div>
                )}
              </Col>
              <Col xs={24} md={6}>
                <div style={{ color: 'var(--cms-muted-soft)', fontSize: 12, marginBottom: 4 }}>评审小组成员</div>
                {editable ? (
                  <Input
                    value={form.reviewMembers}
                    placeholder="请输入"
                    onChange={(e) => patchForm({ reviewMembers: e.target.value })}
                  />
                ) : (
                  <div style={{ minHeight: 22 }}>{form.reviewMembers || '-'}</div>
                )}
              </Col>
              <Col xs={24} md={6}>
                <div style={{ color: 'var(--cms-muted-soft)', fontSize: 12, marginBottom: 4 }}>
                  审核通过响应单位数量
                </div>
                {editable ? (
                  <InputNumber
                    style={{ width: '100%' }}
                    min={0}
                    precision={0}
                    value={form.approvedCount}
                    placeholder="请输入"
                    onChange={(v) => patchForm({ approvedCount: v ?? null })}
                  />
                ) : (
                  <div style={{ minHeight: 22 }}>{form.approvedCount ?? '-'}</div>
                )}
              </Col>
              <Col xs={24} md={6}>
                <div style={{ color: 'var(--cms-muted-soft)', fontSize: 12, marginBottom: 4 }}>
                  参与响应单位数量
                </div>
                {editable ? (
                  <InputNumber
                    style={{ width: '100%' }}
                    min={0}
                    precision={0}
                    value={form.participantCount}
                    placeholder="请输入"
                    onChange={(v) => patchForm({ participantCount: v ?? null })}
                  />
                ) : (
                  <div style={{ minHeight: 22 }}>{form.participantCount ?? '-'}</div>
                )}
              </Col>
              <Col xs={24} md={6}>
                <div style={{ color: 'var(--cms-muted-soft)', fontSize: 12, marginBottom: 4 }}>
                  弃权响应单位数量
                </div>
                {editable ? (
                  <InputNumber
                    style={{ width: '100%' }}
                    min={0}
                    precision={0}
                    value={form.abstainCount}
                    placeholder="请输入"
                    onChange={(v) => patchForm({ abstainCount: v ?? null })}
                  />
                ) : (
                  <div style={{ minHeight: 22 }}>{form.abstainCount ?? '-'}</div>
                )}
              </Col>
              <Col xs={24} md={6}>
                <div style={{ color: 'var(--cms-muted-soft)', fontSize: 12, marginBottom: 4 }}>
                  有效响应文件数量
                </div>
                {editable ? (
                  <InputNumber
                    style={{ width: '100%' }}
                    min={0}
                    precision={0}
                    value={form.validFileCount}
                    placeholder="请输入"
                    onChange={(v) => patchForm({ validFileCount: v ?? null })}
                  />
                ) : (
                  <div style={{ minHeight: 22 }}>{form.validFileCount ?? '-'}</div>
                )}
              </Col>
            </Row>
          </Card>

          {/* 二、导入响应单位情况汇总表 */}
          <Card
            size="small"
            title="二、响应单位情况汇总表（导入）"
            extra={
              <span style={{ color: 'var(--cms-muted-soft)', fontSize: 12 }}>
                导入后自动生成下方四张表；重复导入将覆盖已有明细
              </span>
            }
          >
            <Space wrap>
              <ImportButton
                moduleName="响应单位情况汇总表"
                templateUrl={
                  taskId ? () => procurementTaskApi.resultReportTemplateUrl(taskId) : undefined
                }
                onUpload={(file) => procurementTaskApi.importResultReport(taskId!, file)}
                onDone={() => taskId && loadDetail(taskId)}
                disabled={!editable}
                extraHint="导入将覆盖已有的响应单位明细。"
              />
              <span style={{ color: 'var(--cms-muted-soft)', fontSize: 12 }}>
                已导入 {suppliers.length} 家响应单位
              </span>
            </Space>
            <Table
              style={{ marginTop: 12 }}
              size="small"
              rowKey={(_r, i) => String(i)}
              columns={summaryColumns}
              dataSource={suppliers}
              pagination={false}
              scroll={{ x: 900 }}
              locale={{ emptyText: '暂无数据，请点击上方「导入」上传响应单位情况汇总表' }}
            />
          </Card>

          {/* 三、开启报价情况表 */}
          <Card
            size="small"
            title="三、开启报价情况表"
            extra={
              <span style={{ color: 'var(--cms-muted-soft)', fontSize: 12 }}>
                排序规则：按第一轮报价不含税总额由小到大
              </span>
            }
          >
            <Table
              size="small"
              rowKey={(r) => `first-${r.index}`}
              columns={firstRoundColumns}
              dataSource={firstRoundRows}
              pagination={false}
              scroll={{ x: 900 }}
              locale={{ emptyText: '暂无数据' }}
            />
          </Card>

          {/* 四、第二轮报价情况表（勾选生成候选人） */}
          <Card
            size="small"
            title="四、第二轮报价情况表"
            extra={
              <span style={{ color: 'var(--cms-muted-soft)', fontSize: 12 }}>
                仅「通过第一轮报价=是」的单位；按第二轮报价不含税总额由小到大；勾选后生成候选人表
              </span>
            }
          >
            <Table
              size="small"
              rowKey={(r) => `second-${r.index}`}
              columns={secondRoundColumns}
              dataSource={secondRoundRows}
              pagination={false}
              scroll={{ x: 950 }}
              locale={{ emptyText: '暂无通过第一轮报价的单位' }}
            />
          </Card>

          {/* 五、拟推荐成交候选人表 */}
          <Card
            size="small"
            title="五、拟推荐成交候选人表"
            extra={
              <span style={{ color: 'var(--cms-muted-soft)', fontSize: 12 }}>
                在第二轮报价情况表中勾选后自动填入
              </span>
            }
          >
            <Table
              size="small"
              rowKey={(r) => `cand-${r.supplierIndex ?? r.name}`}
              columns={candidateColumns}
              dataSource={candidates}
              pagination={false}
              scroll={{ x: 800 }}
              locale={{ emptyText: '暂无数据，请在第二轮报价情况表中勾选' }}
            />
          </Card>

          {/* 六、七、招标域结构化：投标单位状态/投标文件 + 评标记录（与 JSON 快照双写） */}
          {taskId ? <BidderPanel taskId={taskId} editable={editable} /> : null}
        </>
      )}
    </ProcurementStagePage>
  );
}
