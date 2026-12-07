import { sanitizeHtml } from '@/utils/sanitizeHtml';

import { useCallback, useMemo, useState } from 'react';
import { formatNumber } from '@/utils/money';
import { Alert, Button, Card, Col, Descriptions, InputNumber, Modal, Row, Space, Table } from 'antd';
import { message } from '@/utils/antdStatic';
import type { ColumnsType } from 'antd/es/table';
import { EyeOutlined, FileWordOutlined } from '@ant-design/icons';
import dayjs from 'dayjs';
import { procurementTaskApi } from '@/api/modules';
import { taskStatusLabel, taskTypeLabel } from '@/constants/procurementWorkflow';
import { getProcurementVariableGroups } from '@/constants/procurementVariables';
import RichTextEditor from '@/components/RichTextEditor';
import type { ModuleListFilterField, ModuleListRow } from '@/components/procurement/ModuleListPage';
import ProcurementStagePage from '@/components/procurement/ProcurementStagePage';
import { buildProcurementDoc, exportProcurementWord } from '@/utils/procurementExport';
import { highlightPlaceholders } from '@/utils/docExport';
import { useProcurementStageForm } from '@/hooks/useProcurementStageForm';

/** 列表与编辑器是同一路由的两种形态（`?editor=<taskId>`），见 `useEditorTab` 的注释 */
const LIST_PATH = '/procurement/document';
import {
  buildDocumentDocHtml,
  buildDocumentVariableValues,
  fmtAmount,
  stripHtml,
  sumAmount,
  type DocumentData,
  type DocumentPurchaseItem,
} from '@/utils/procurementDocument';
import { DateField } from '@/components/controls';

/** 模块类型（与采购模板 moduleType、变量占位符前缀一致） */
const MODULE_TYPE = 'DOCUMENT';
/** 补充四：合同模板预览/导出专用 moduleType（不对应任何采购模板，确保以合同模板内容为底稿） */
const CONTRACT_TPL_MODULE = 'CONTRACT_TEMPLATE';

/** 采购任务行（列表精简） */
interface TaskRow {
  id: string;
  taskNo: string;
  type: string;
  content: string;
  status: string;
  stage: number;
  preMeetingRequired: boolean;
}

/** 采购文件编辑字段 */
interface DocumentForm {
  /** 采购时间（日期） */
  procurementTime: string | null;
  /** 响应保证金（金额，元） */
  responseDeposit: number | null;
  /** 报价说明（富文本 HTML） */
  quoteDescription: string;
}

interface DocumentDetail {
  task: TaskRow;
  /** 采购文件阶段在阶段链中的下标 */
  stageIndex: number;
  /** 采购公告阶段下标 */
  noticeStageIndex: number;
  /** 采购公告是否已完成（本模块入口条件） */
  noticeCompleted: boolean;
  reached: boolean;
  editable: boolean;
  published: boolean;
  status: string;
  statusLabel: string;
  /** 来自采购公告的取值 */
  notice: {
    procurementNo: string;
    content: string;
    techQuality: string;
    acceptanceMethod: string;
    paymentMethod: string;
  } | null;
  /** 采购清单（只读，来自总采购清单；价格列留空） */
  purchaseItems: DocumentPurchaseItem[];
  data:
    | {
        id?: string;
        procurementTime?: string | null;
        responseDeposit?: number | null;
        quoteDescription?: string;
        publishedAt?: string | null;
      }
    | null;
}

const EMPTY_FORM: DocumentForm = {
  procurementTime: null,
  responseDeposit: null,
  quoteDescription: '',
};

/** 补充二/补充四：将采购发起填写的技术质量/验收/付款标准注入合同模板 HTML（替换占位符，无占位符时在末尾追加章节） */
function injectContractThreeFields(
  content: string,
  techQuality: string,
  acceptanceMethod: string,
  paymentMethod: string,
): string {
  let html = content || '';
  const map: Record<string, string> = {
    技术质量标准: techQuality,
    验收方式: acceptanceMethod,
    付款方式: paymentMethod,
  };
  for (const [k, v] of Object.entries(map)) {
    html = html.split(`{{${k}}}`).join(v || '');
  }
  // 模板未含对应占位符时，追加三字段章节，确保技术质量/验收/付款标准随合同模板导出（补充二）
  if (!html.includes('技术质量标准') && (techQuality || acceptanceMethod || paymentMethod)) {
    html +=
      '<h2>技术质量标准、验收方式与付款方式</h2>' +
      `<p><strong>技术质量标准：</strong></p>${techQuality || ''}` +
      `<p><strong>验收方式：</strong></p>${acceptanceMethod || ''}` +
      `<p><strong>付款方式：</strong></p>${paymentMethod || ''}`;
  }
  return html;
}

/** 详情 → 表单（采购文件） */
function documentInitForm(d: DocumentDetail): DocumentForm {
  const data = (d?.data ?? {}) as NonNullable<DocumentDetail['data']>;
  return {
    procurementTime: data.procurementTime ? dayjs(data.procurementTime).format('YYYY-MM-DD') : null,
    responseDeposit: data.responseDeposit ?? null,
    quoteDescription: data.quoteDescription ?? '',
  };
}

export default function Document() {
  const sf = useProcurementStageForm<DocumentDetail, DocumentForm>({
    moduleType: MODULE_TYPE,
    listPath: LIST_PATH,
    load: (id) => procurementTaskApi.document(id) as unknown as Promise<DocumentDetail>,
    initForm: documentInitForm,
    buildSavePayload: (form) => ({
      procurementTime: form.procurementTime || null,
      responseDeposit: form.responseDeposit,
      quoteDescription: form.quoteDescription,
    }),
    save: (id, payload) => procurementTaskApi.saveDocument(id, payload as any),
    emptyForm: EMPTY_FORM,
    validatePublish: (form) => {
      if (!form.procurementTime) return '请先选择「采购时间」再发布';
      if (form.responseDeposit == null) return '请先填写「响应保证金」再发布';
      return null;
    },
    publishSuccessMessage: '已发布，采购文件状态变更为「已完成」',
  });
  const { taskId, detail, form, patchForm, editable, currentTask: currentTaskRaw, project } = sf;
  const currentTask = currentTaskRaw as DocumentDetail['task'] | null;

  /** 补充四：合同模板预览 */
  const [contractPreviewOpen, setContractPreviewOpen] = useState(false);
  const [contractHtml, setContractHtml] = useState('');

  /** 采购内容（默认取采购公告内容 / 采购任务内容） */
  const content = detail?.notice?.content || currentTask?.content || '';

  /** 采购清单（只读） */
  const purchaseItems = useMemo(() => detail?.purchaseItems ?? [], [detail]);

  /**
   * 补充四：拉取「与采购文件关联的合同模板」内容，并把采购发起填写的
   * 技术质量/验收/付款标准注入（替换占位符或追加章节），返回注入后 HTML 与导出文件名。
   */
  const getContractTemplateHtml = useCallback(async (): Promise<{ html: string; filename: string }> => {
    if (!taskId) return { html: '', filename: '' };
    const res: any = await procurementTaskApi.contractTemplate(taskId);
    const ct = res?.data ?? res ?? {};
    const injected = injectContractThreeFields(
      ct?.content || '',
      ct?.techQuality || '',
      ct?.acceptanceMethod || '',
      ct?.paymentMethod || '',
    );
    const tmplName = ct?.templateName || '合同模板';
    const filename = `${project.nameAbbr || project.name || '项目'}-${content}-${tmplName}.docx`;
    return { html: injected, filename };
  }, [taskId, project.nameAbbr, project.name, content]);

  /** 补充四：预览采购合同模板（注入三标准后渲染） */
  const handlePreviewContractTemplate = async () => {
    if (!taskId) return;
    try {
      const { html } = await getContractTemplateHtml();
      const built = await buildProcurementDoc(
        { moduleType: CONTRACT_TPL_MODULE, docHtml: html, values: {} },
        { inlineImages: false },
      );
      setContractHtml(built.html || html);
      setContractPreviewOpen(true);
    } catch (e: any) {
      message.error(e?.message || '合同模板预览失败');
    }
  };

  /** 补充四：导出采购合同模板 Word（注入三标准后导出） */
  const handleExportContractTemplate = async () => {
    if (!taskId) return;
    try {
      const { html, filename } = await getContractTemplateHtml();
      await exportProcurementWord({
        moduleType: CONTRACT_TPL_MODULE,
        docHtml: html,
        values: {},
        filename,
      });
      message.success(`已导出：${filename}`);
    } catch (e: any) {
      message.error(e?.message || '合同模板导出失败');
    }
  };

  /* ---------------- 采购清单（只读）列 ---------------- */

  /** 价格类列由投标方填写，系统内留空 */
  const priceCell = (v: number | null | undefined) => (v == null ? '-' : fmtAmount(v));

  const purchaseColumns: ColumnsType<DocumentPurchaseItem> = [
    { title: '序号', width: 56, render: (_v, _r, i) => i + 1 },
    { title: '物资名称', dataIndex: 'materialName', render: (v: string | null) => v || '-' },
    { title: '规格型号', dataIndex: 'spec', render: (v: string | null) => v || '-' },
    { title: '计量单位', dataIndex: 'unit', width: 90, render: (v: string | null) => v || '-' },
    {
      title: '暂定数量',
      dataIndex: 'qty',
      width: 100,
      render: (v: number | null) => (v != null ? formatNumber(v) : '-'),
    },
    // 以下四列留空（由投标方填写）
    { title: '税前单价', dataIndex: 'preTaxPrice', width: 100, align: 'right' as const, render: priceCell },
    { title: '税率', dataIndex: 'taxRate', width: 80, align: 'right' as const, render: priceCell },
    { title: '综合单价', dataIndex: 'unitPrice', width: 100, align: 'right' as const, render: priceCell },
    { title: '合价', dataIndex: 'amount', width: 110, align: 'right' as const, render: priceCell },
    { title: '备注', dataIndex: 'remark', width: 140, render: (v: string | null) => v || '-' },
  ];

  /** 采购文件模块特有筛选项 */
  const extraFilters: ModuleListFilterField[] = [{ key: 'procTime', label: '采购时间', control: 'dateRange' }];

  /** 采购文件模块特有表格列 */
  const extraColumns: ColumnsType<ModuleListRow> = [
    {
      title: '采购时间',
      key: 'procurementTime',
      width: 120,
      render: (_v, row) =>
        row.module?.procurementTime ? dayjs(row.module.procurementTime).format('YYYY-MM-DD') : '-',
    },
    {
      title: '响应保证金（元）',
      key: 'responseDeposit',
      width: 140,
      render: (_v, row) =>
        row.module?.responseDeposit != null
          ? formatNumber(row.module.responseDeposit, 2)
          : '-',
    },
  ];

  return (
    <ProcurementStagePage<DocumentDetail, DocumentForm>
      sf={sf}
      moduleKey={MODULE_TYPE}
      listPath={LIST_PATH}
      listBaseParams={{ type: 'SINGLE' }}
      listToolbarText="仅显示单项采购类型的任务；编辑与发布以任务所处阶段为准（需先完成采购公告）"
      extraFilters={extraFilters}
      extraColumns={extraColumns}
      editorTitle={(t) => `采购文件 · 编辑${t ? ` · ${t.taskNo}` : ''}`}
      content={(d) => d?.notice?.content || d?.task?.content || ''}
      buildDocData={(f, d) => ({
        procurementTime: f.procurementTime,
        responseDeposit: f.responseDeposit,
        quoteDescription: f.quoteDescription,
        purchaseItems: d?.purchaseItems ?? [],
      })}
      buildDocCtx={(p, content: string, d) => ({
        projectName: p.name,
        projectAbbr: p.nameAbbr,
        undertaker: p.undertaker,
        provinceCity: p.provinceCity,
        siteLocation: p.siteLocation,
        projectAddress: p.projectAddress,
        content,
        procurementNo: d?.notice?.procurementNo,
        techQuality: d?.notice?.techQuality,
        acceptanceMethod: d?.notice?.acceptanceMethod,
        paymentMethod: d?.notice?.paymentMethod,
      })}
      docTitleSuffix="采购文件"
      filenameSuffix="采购文件"
      buildDocHtml={(docData, docCtx, title) => buildDocumentDocHtml(docData as DocumentData, docCtx, title)}
      buildVarValues={(docData, docCtx) => buildDocumentVariableValues(docData as DocumentData, docCtx)}
      previewModalTexts={{
        confirmTitle: '确认发布采购文件？',
        confirmDescription: '发布前将自动保存当前内容；发布后状态变更为「已完成」，任务状态流转到下一阶段。',
        tipMessage: '请核对采购文件内容与采购清单，确认无误后点击「确认发布」。',
      }}
      extraFooterLeft={({ currentTask: t }) => (
        <>
          {t && (
            <Button icon={<EyeOutlined />} onClick={handlePreviewContractTemplate}>
              预览合同模板
            </Button>
          )}
          {t && (
            <Button icon={<FileWordOutlined />} onClick={handleExportContractTemplate}>
              导出合同模板
            </Button>
          )}
        </>
      )}
      renderAfterEditor={({ currentTask: t }) => (
        /* 补充四：合同模板预览（注入技术质量/验收/付款标准后渲染，与导出所见即所得） */
        <Modal
          title={`合同模板 · 预览${t ? ` · ${t.taskNo}` : ''}`}
          width={1000}
          centered
          open={contractPreviewOpen}
          onCancel={() => setContractPreviewOpen(false)}
          styles={{ body: { maxHeight: 'calc(100vh - 220px)', overflowY: 'auto' } }}
          footer={
            <Space style={{ float: 'right' }}>
              <Button onClick={() => setContractPreviewOpen(false)}>关闭</Button>
              <Button icon={<FileWordOutlined />} onClick={handleExportContractTemplate}>
                导出合同模板
              </Button>
            </Space>
          }
        >
          <div className="cq">
            <div
              className="doc-preview"
              style={{ maxHeight: '60vh', minHeight: 120, overflow: 'auto', border: '1px solid var(--cms-hairline-soft)' }}
              dangerouslySetInnerHTML={{
                __html: sanitizeHtml(highlightPlaceholders(contractHtml)) || '<p style="color:var(--cms-muted-soft)">暂无内容</p>',
              }}
            />
          </div>
        </Modal>
      )}
    >
      {({ currentTask }) => (
        <>
          {detail && !detail.reached && (
            <Alert type="info" showIcon message="该采购任务尚未进入采购文件阶段（需先完成采购公告）。" />
          )}
          {detail?.published && editable && (
            <Alert type="warning" showIcon message="重新编辑模式：修改后请保存，发布状态保持「已完成」。" />
          )}

          {/* 展示信息 */}
          <Card size="small" title="展示信息">
            <Descriptions column={3} size="small" bordered>
              <Descriptions.Item label="采购内容">{content || '-'}</Descriptions.Item>
              <Descriptions.Item label="采购编号">{detail?.notice?.procurementNo || '-'}</Descriptions.Item>
              <Descriptions.Item label="采购时间">{form.procurementTime || '-'}</Descriptions.Item>
              <Descriptions.Item label="采购类型">
                {taskTypeLabel(currentTask.type)}
              </Descriptions.Item>
              <Descriptions.Item label="任务状态">
                {taskStatusLabel(currentTask.status)}
              </Descriptions.Item>
              <Descriptions.Item label="发布时间">
                {detail?.data?.publishedAt ? dayjs(detail.data.publishedAt).format('YYYY-MM-DD HH:mm') : '-'}
              </Descriptions.Item>
            </Descriptions>
          </Card>

          {/* 一、采购文件基本信息 */}
          <Card size="small" title="一、采购文件基本信息">
            <Row gutter={[16, 16]}>
              <Col xs={24} md={8}>
                <div style={{ color: 'var(--cms-muted-soft)', fontSize: 12, marginBottom: 4 }}>采购时间</div>
                {editable ? (
                  <DateField
                    format="YYYY-MM-DD"
                    style={{ width: '100%' }}
                    value={form.procurementTime ? dayjs(form.procurementTime) : null}
                    onChange={(d) => patchForm({ procurementTime: d ? d.format('YYYY-MM-DD') : null })}
                  />
                ) : (
                  <div style={{ minHeight: 22 }}>{form.procurementTime || '-'}</div>
                )}
              </Col>
              <Col xs={24} md={8}>
                <div style={{ color: 'var(--cms-muted-soft)', fontSize: 12, marginBottom: 4 }}>响应保证金（元）</div>
                {editable ? (
                  <InputNumber
                    style={{ width: '100%' }}
                    min={0}
                    precision={2}
                    placeholder="请输入响应保证金金额"
                    value={form.responseDeposit}
                    onChange={(v) => patchForm({ responseDeposit: v ?? null })}
                  />
                ) : (
                  <div style={{ minHeight: 22 }}>
                    {form.responseDeposit == null ? '-' : `${fmtAmount(form.responseDeposit)} 元`}
                  </div>
                )}
              </Col>
              <Col xs={24} md={8}>
                <div style={{ color: 'var(--cms-muted-soft)', fontSize: 12, marginBottom: 4 }}>采购编号</div>
                <div style={{ minHeight: 22 }}>{detail?.notice?.procurementNo || '-'}</div>
              </Col>
            </Row>
          </Card>

          {/* 二、采购清单（只读，来自总采购清单） */}
          <Card
            size="small"
            title="二、采购清单"
            extra={
              <span style={{ color: 'var(--cms-muted-soft)', fontSize: 12 }}>
                数据来自总采购清单，不可编辑；价格列由投标方填写
              </span>
            }
          >
            <Table
              size="small"
              rowKey={(_r, i) => String(i)}
              columns={purchaseColumns}
              dataSource={purchaseItems}
              pagination={false}
              scroll={{ x: 1100 }}
              locale={{ emptyText: '暂无数据（总采购清单为空或尚未编制）' }}
              summary={() =>
                purchaseItems.length ? (
                  <>
                    <Table.Summary.Row>
                      <Table.Summary.Cell index={0} colSpan={8} align="center">
                        <strong>合价合计</strong>
                      </Table.Summary.Cell>
                      <Table.Summary.Cell index={8}>
                        <strong>{sumAmount(purchaseItems) || '-'}</strong>
                      </Table.Summary.Cell>
                      <Table.Summary.Cell index={9} />
                    </Table.Summary.Row>
                    <Table.Summary.Row>
                      <Table.Summary.Cell index={0} colSpan={2} align="center">
                        <strong>报价说明</strong>
                      </Table.Summary.Cell>
                      <Table.Summary.Cell index={2} colSpan={8}>
                        {stripHtml(form.quoteDescription) || '-'}
                      </Table.Summary.Cell>
                    </Table.Summary.Row>
                  </>
                ) : null
              }
            />
          </Card>

          {/* 三、报价说明（富文本） */}
          <Card size="small" title="三、报价说明">
            <RichTextEditor
              value={form.quoteDescription}
              onChange={(html) => patchForm({ quoteDescription: html })}
              variableGroups={getProcurementVariableGroups(MODULE_TYPE)}
              variableScope="procurement"
              disabled={!editable}
              minHeight={200}
              placeholder="请填写报价说明"
            />
          </Card>
        </>
      )}
    </ProcurementStagePage>
  );
}
