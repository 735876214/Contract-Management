import type { ReactNode } from 'react';
import { useMemo } from 'react';
import { Alert, Button, Space, Spin } from 'antd';
import type { ColumnsType } from 'antd/es/table';
import { EyeOutlined, FileWordOutlined, SendOutlined } from '@ant-design/icons';
import { message } from '@/utils/antdStatic';
import { exportProcurementWord } from '@/utils/procurementExport';
import { TaskViewModal } from '@/components/procurement/TaskViewModal';
import { PreviewPublishModal } from '@/components/PreviewPublishModal';
import { ModuleListPage, moduleStatusOf,
  type ModuleListFilterField,
  type ModuleListRow, } from '@/components/procurement/ModuleListPage';
import { EditorTabPage } from '@/components/editor/EditorTabPage';
import type { useProcurementStageForm, StageFormDetailBase } from '@/hooks/useProcurementStageForm';

/**
 * 采购阶段单据页的**外壳**组件（P3-3 同构收敛）。
 *
 * 六个阶段页面（框架协议事前说明 / 采前会会议纪要 / 采购公告 / 采购文件 / 成交报告 /
 * 采购价格对比表）在 `useProcurementStageForm` 收敛了**生命周期**之后，仍逐页重复了约
 * 120–150 行**纯 JSX 外壳**：`sf` 解构、文档导出四件套（docData/docCtx/rawDocHtml/
 * varValues/exportFilename/handleExport）、`ModuleListPage` + 逐字相同的 `rowMenuItems`、
 * `EditorTabPage` 外壳 + 预览/导出/发布按钮、`TaskViewModal`、`PreviewPublishModal`。
 *
 * 本组件把这些外壳收进一处，页面只保留**真正的差异**：
 * - 列表：moduleKey / baseParams / toolbar 文案 / extraFilters / extraColumns
 * - 编辑：标题文案 / initForm / buildSavePayload / validatePublish（走 hook，页面自传）
 * - 文档：docData/docCtx 的构建 + `buildDocHtml` / `buildVarValues` / 文件名后缀
 * - 正文 JSX：通过 `children` **渲染函数**注入（正文差异大，组件不约束其形态）
 *
 * **边界**：正文区域（表格列、富文本、联系人动态行、附件上传…）不在本组件内，由页面
 * 通过 `children(docData, docCtx)` 自由渲染——这是 hook 注释里"不抽 JSX 正文"的延��，
 * 抽壳只吃外壳、不吃正文。
 *
 * 页面用法：
 * ```tsx
 * const sf = useProcurementStageForm<Detail, Form>({...});
 * return (
 *   <ProcurementStagePage
 *     sf={sf}
 *     moduleKey="NOTICE"
 *     listPath={LIST_PATH}
 *     listBaseParams={{ type: 'SINGLE' }}
 *     listToolbarText="仅显示单项采购类型的任务…"
 *     extraFilters={extraFilters}
 *     extraColumns={extraColumns}
 *     editorTitle={(t) => `采购公告 · 编辑${t ? ` · ${t.taskNo}` : ''}`}
 *     content={(d) => form.content || d?.task?.content}
 *     buildDocData={(form, d) => ({...})}
 *     buildDocCtx={(project, content, d) => ({...})}
 *     docTitleSuffix="采购公告"
 *     filenameSuffix="采购公告"
 *     buildDocHtml={(docData, docCtx, title) => buildNoticeDocHtml(...)}
 *     buildVarValues={(docData, docCtx) => buildNoticeVariableValues(...)}
 *     previewModalTexts={{ confirmTitle, confirmDescription, tipMessage }}
 *   >
 *     {(docData, docCtx) => (<> ...正文... </>)}
 *   </ProcurementStagePage>
 * );
 * ```
 */

/** `useProcurementStageForm` 返回值类型（用 ReturnType 反推，避免重复声明） */
export type StageFormController<TDetail extends StageFormDetailBase, TForm> = ReturnType<
  typeof useProcurementStageForm<TDetail, TForm>
>;

/** 预览 / 发布弹窗文案（各模块仅本节文案不同） */
export interface PreviewModalTexts {
  confirmTitle: string;
  confirmDescription: string;
  /** 顶部提示文案（可选） */
  tipMessage?: string;
}

export interface ProcurementStagePageProps<TDetail extends StageFormDetailBase, TForm> {
  /** `useProcurementStageForm(...)` 的返回值 */
  sf: StageFormController<TDetail, TForm>;
  /** 列表路径（编辑器页签归属） */
  listPath: string;

  /* ---------- 列表配置 ---------- */
  moduleKey: string;
  /**
   * 导出 Word / 预览用的模块类型（默认同 moduleKey）。框架协议事前说明的列表/删除模块键是
   * `FRAMEWORK_EXPLANATION`，但导出 Word 走的是 `FRAMEWORK`，故允许单独指定。
   */
  exportModuleType?: string;
  listBaseParams?: Record<string, unknown>;
  listToolbarText?: ReactNode;
  /** 列表空态文案（透传 ModuleListPage.emptyText） */
  listEmptyText?: string;
  extraFilters?: ModuleListFilterField[];
  extraColumns?: ColumnsType<ModuleListRow>;

  /* ---------- 编辑器配置 ---------- */
  /** 页头标题（可拿到当前任务） */
  editorTitle: (task: TDetail['task']) => ReactNode;

  /* ---------- 文档构建 ---------- */
  /**
   * 当前"采购内容"（内容标题/文件名用）。各页取值来源不同：有的取 form.content、
   * 有的取 detail.notice.content，故由页面提供。
   */
  content: (detail: TDetail | null) => string;
  /** 文档数据（供 buildDocHtml / buildVarValues） */
  buildDocData: (form: TForm, detail: TDetail | null) => unknown;
  /** 文档上下文 */
  buildDocCtx: (
    project: StageFormController<TDetail, TForm>['project'],
    content: string,
    detail: TDetail | null,
  ) => unknown;
  /** 文档标题后缀（如「采购公告」），拼接为 `{项目简称}-{内容}-{后缀}` */
  docTitleSuffix: string;
  /** 导出文件名后缀（如「采购公告」），拼接为 `{项目简称}-{内容}-{后缀}.docx` */
  filenameSuffix: string;
  /** 生成模块内置文档 HTML（含 {{占位符}}，未替换） */
  buildDocHtml: (docData: any, docCtx: any, title: string) => string;
  /** 生成变量取值 */
  buildVarValues: (docData: any, docCtx: any) => Record<string, string>;

  /* ---------- 预览 / 发布弹窗 ---------- */
  previewModalTexts: PreviewModalTexts;

  /* ---------- 逃生舱口 ---------- */
  /**
   * 底栏 `footerLeft` 追加按钮（默认已有「预览」「导出Word」）。如采购文件额外需要
   * 「预览合同模板 / 导出合同模板」时，用它追加。
   */
  extraFooterLeft?: (ctx: {
    currentTask: TDetail['task'];
    handleExport: () => Promise<void>;
  }) => ReactNode;
  /** 编辑器页脚下方（`EditorTabPage` 之后）追加的弹窗等（如合同模板预览 Modal） */
  renderAfterEditor?: (ctx: {
    detail: TDetail | null;
    currentTask: TDetail['task'];
  }) => ReactNode;

  /**
   * 正文渲染函数：拿到文档数据/上下文，以及 `sf` 上的表单状态。
   * 页面在这里写「展示信息卡 + 各章节卡 + 表格」等真正差异化的正文。
   */
  children: (ctx: {
    docData: any;
    docCtx: any;
    /** 采购内容（同 content 回调） */
    content: string;
    form: TForm;
    detail: TDetail | null;
    currentTask: TDetail['task'];
    editable: boolean;
    /** 当前任务 id（导入等操作需要） */
    taskId: string | null;
    /** 重新拉详情（导入完成后刷新用） */
    loadDetail: (id: string) => void;
  }) => ReactNode;
}

export function ProcurementStagePage<TDetail extends StageFormDetailBase, TForm>(
  props: ProcurementStagePageProps<TDetail, TForm>,
) {
  const {
    sf,
    listPath,
    moduleKey,
    exportModuleType,
    listBaseParams,
    listToolbarText,
    listEmptyText,
    extraFilters,
    extraColumns,
    editorTitle,
    content: contentOf,
    buildDocData,
    buildDocCtx,
    docTitleSuffix,
    filenameSuffix,
    buildDocHtml,
    buildVarValues,
    previewModalTexts,
    extraFooterLeft,
    renderAfterEditor,
    children,
  } = props;

  const {
    tabRefresh,
    taskId,
    listRefresh,
    handleDeleteModule,
    handleViewRow,
    editRow,
    handleRowExport,
    detail,
    detailLoading,
    form,
    currentTask: currentTaskRaw,
    editable,
    dirty,
    saving,
    publishing,
    modalMode,
    setModalMode,
    openPublishPreview,
    handlePublish,
    handleSave,
    project,
    viewRow,
    setViewRow,
    loadDetail,
  } = sf;
  const currentTask = currentTaskRaw as TDetail['task'];

  const content = contentOf(detail);
  const docData = useMemo(() => buildDocData(form, detail), [buildDocData, form, detail]);
  const docCtx = useMemo(
    () => buildDocCtx(project, content, detail),
    [buildDocCtx, project, content, detail],
  );

  /** 模块内置文档 HTML（含 {{占位符}}，未替换；统一管线内完成模板优先与变量替换） */
  const rawDocHtml = useMemo(() => {
    if (!currentTask) return '';
    const title = `${project.nameAbbr || project.name || ''}-${content}-${docTitleSuffix}`;
    return buildDocHtml(docData, docCtx, title);
  }, [docData, docCtx, currentTask, project, content, docTitleSuffix, buildDocHtml]);

  /** 变量取值（统一预览 / 导出共用） */
  const varValues = useMemo(
    () => buildVarValues(docData, docCtx),
    [buildVarValues, docData, docCtx],
  );

  const exportFilename = `${project.nameAbbr || project.name || '项目'}-${content}-${filenameSuffix}.docx`;

  const handleExport = async () => {
    if (!currentTask) return;
    await exportProcurementWord({
      moduleType: (exportModuleType ?? moduleKey) as any,
      taskId: taskId ?? undefined,
      docHtml: rawDocHtml,
      values: varValues,
      filename: exportFilename,
    });
    message.success(`已导出：${exportFilename}`);
  };

  return (
    <Space direction="vertical" size={12} style={{ width: '100%' }}>
      {/* 标准列表页：仅非编辑页签渲染，避免编辑页上方混入完整列表 */}
      {!taskId && (
        <ModuleListPage
          moduleKey={moduleKey}
          baseParams={listBaseParams}
          extraFilters={extraFilters}
          extraColumns={extraColumns}
          toolbarLeft={
            listToolbarText ? (
              <span style={{ color: 'var(--cms-muted-soft)', fontSize: 13 }}>{listToolbarText}</span>
            ) : undefined
          }
          refreshKey={listRefresh + tabRefresh}
          editPermission="procurement:edit"
          emptyText={listEmptyText}
          onView={handleViewRow}
          onEdit={editRow}
          onDelete={handleDeleteModule}
          rowMenuItems={(row, { canEdit }) => {
            const published = moduleStatusOf(row).value === 'PUBLISHED';
            return published
              ? [
                  {
                    key: 'exportWord',
                    label: (
                      <span>
                        <FileWordOutlined /> 导出Word
                      </span>
                    ),
                    onClick: () => handleRowExport(row),
                  },
                  ...(canEdit
                    ? [{ key: 'reEdit', label: '重新编辑', onClick: () => editRow(row, true) }]
                    : []),
                ]
              : [];
          }}
        />
      )}

      {/* 任务查看弹窗：已完成行「查看」→ 居中弹窗 */}
      <TaskViewModal task={viewRow} open={!!viewRow} onClose={() => setViewRow(null)} />

      {/* 编辑器页签（未填写/编辑中行「编辑」直接进入；底部操作栏 sticky） */}
      {taskId && (
        <EditorTabPage
          listPath={listPath}
          title={editorTitle(currentTask)}
          saving={saving}
          saveText="保 存"
          onSave={editable ? handleSave : undefined}
          // 本页有独立的「发布」流程，保存不关标签
          closeOnSave={false}
          dirty={dirty}
          footerLeft={
            <Space wrap size={8}>
              {currentTask && (
                <Button icon={<EyeOutlined />} onClick={() => setModalMode('preview')}>
                  预览
                </Button>
              )}
              {currentTask && (
                <Button icon={<FileWordOutlined />} onClick={handleExport}>
                  导出Word
                </Button>
              )}
              {extraFooterLeft?.({ currentTask, handleExport })}
            </Space>
          }
          footerExtra={
            detail && !detail.published && editable ? (
              <Button type="primary" icon={<SendOutlined />} onClick={openPublishPreview}>
                发布
              </Button>
            ) : null
          }
        >
          <Spin spinning={detailLoading}>
            {!currentTask && !detailLoading && (
              <Alert type="warning" showIcon message="任务详情加载失败，请关闭后重试。" />
            )}
            {currentTask && (
              <Space direction="vertical" size={12} style={{ width: '100%' }}>
                {children({ docData, docCtx, content, form, detail, currentTask, editable, taskId, loadDetail })}
              </Space>
            )}
          </Spin>
        </EditorTabPage>
      )}

      {renderAfterEditor?.({ detail, currentTask })}

      {/* 统一预览 / 发布流程（发布前确认与发布后预览共用） */}
      <PreviewPublishModal
        open={modalMode !== null}
        mode={modalMode ?? 'preview'}
        moduleType={exportModuleType ?? moduleKey}
        taskId={taskId ?? undefined}
        docHtml={rawDocHtml}
        values={varValues}
        publishing={publishing}
        filename={exportFilename}
        projectAbbr={project.nameAbbr}
        content={content}
        confirmTitle={previewModalTexts.confirmTitle}
        confirmDescription={previewModalTexts.confirmDescription}
        tipMessage={previewModalTexts.tipMessage}
        onPublish={handlePublish}
        onClose={() => setModalMode(null)}
      />
    </Space>
  );
}
