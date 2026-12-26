import { useEffect, useRef, useState } from 'react';
import { Alert, Button, Descriptions, Form, Input, Modal, Select, Space, Steps, Tag } from 'antd';
import { message, modal } from '@/utils/antdStatic';
import type { ColumnsType } from 'antd/es/table';
import { FileWordOutlined, PlusOutlined } from '@ant-design/icons';
import { procurementTaskApi } from '@/api/modules';
import { TotalListEditor, TotalListEditorContent,
  type TotalListContentRef, } from '@/components/procurement/TotalListEditor';
import { formatDateTimeMinute } from '@/utils/date';
import { ClauseSelectRow } from '@/components/clause/ClauseSelectRow';
import { TaskViewModal } from '@/components/procurement/TaskViewModal';
import { ModuleListPage, type ModuleListRow } from '@/components/procurement/ModuleListPage';
import { EditorTabPage } from '@/components/editor/EditorTabPage';
import { useEditorTab, useTabRefresh } from '@/hooks/useTabs';
import { useTabsStore } from '@/store/tabs';
import { usePermission } from '@/hooks/usePermission';
import {
  BASIC_EDITABLE_STATUSES,
  PROCUREMENT_TASK_TYPES,
  TASK_STATUS_COLORS,
  TASK_STATUS_LABELS,
  taskStatusLabel,
  taskTypeLabel,
  taskTypeTone,
  type FlowStage,
} from '@/constants/procurementWorkflow';
import { exportTaskModuleWord, TASK_MODULE_LABELS, type TaskModuleType } from '@/utils/procurementTaskDocs';
import { TextArea } from '@/components/controls';

/** 采购品类（补充三：采购发起第一步填写；决定合同模板映射） */
const PROCUREMENT_CATEGORIES = [
  { value: '物资', label: '物资' },
  { value: '租赁', label: '租赁' },
];

/** 采购任务行（批次二 · 任务 2.1；列表数据同 ModuleListRow，用途字段另行透出） */
interface TaskRow {
  id: string;
  taskNo: string;
  type: string;
  content: string;
  purpose: string;
  status: string;
  stage: number;
  /** 乐观锁（服务端 2026-11-13 起强制回传；缺失/过期 409） */
  version?: number;
  preMeetingRequired: boolean;
  estimatedAmountWan?: number;
  totalListId: string | null;
  contractId: string | null;
  procurementCategory?: string | null;
  createdAt: string;
}

/** 列表与「新建/继续编辑」是同一路由的两种形态（`?editor=new|<id>`），见 `useEditorTab` 的注释 */
const LIST_PATH = '/procurement/initiate';

/**
 * 采购发起（新建/编辑三步流程，问题一 + 补充三）：
 * 第一步 基本信息 + 采购品类 → 第二步 编制总采购清单 → 第三步 技术质量标准/验收方式/付款方式（保存并发布）。
 *
 * 三步向导改成**编辑器页签**（`?editor=new|<id>`）后：
 * - 列表标签不再被向导顶掉（可以一边开着列表一边编）；
 * - 原本 Modal 底部的「下一步 / 保存并发布」会被长内容（步骤二的总清单表格 `scroll.x=1620`、
 *   步骤三的三个富文本）**滚出视口** —— 这是改造前的一个真实缺陷，现在由 `EditorTabPage`
 *   的 sticky 底栏消除。
 *
 * 本组件同时承载列表与向导两种形态（由 `isEditor` 分支），**逻辑与字段一概未动**。
 */
export function Initiate() {
  const editorTab = useEditorTab(LIST_PATH);
  const canEdit = usePermission('procurement:edit');
  const isEditor = editorTab.isEditor;
  /** 「继续编辑」时由列表页递过来的整行 */
  const seedRow = (editorTab.seed as { row?: TaskRow } | undefined)?.row;

  const [form] = Form.useForm();
  const [editing, setEditing] = useState<TaskRow | null>(null);
  const [saving, setSaving] = useState(false);

  /** 新建三步流程状态：0 基本信息 / 1 编制总采购清单 / 2 技术质量·验收·付款 */
  const [createStep, setCreateStep] = useState(0);
  const [createdTask, setCreatedTask] = useState<{
    id: string;
    taskNo: string;
    status: string;
    stage: number;
    /** 乐观锁：每次保存后用服务端返回值刷新（publish 也会 bump） */
    version: number;
  } | null>(null);
  /** 第二步（编制总采购清单）内容区动作引用 */
  const contentRef = useRef<TotalListContentRef | null>(null);
  const [publishing, setPublishing] = useState(false);
  /** 第二步「下一步」保存总清单时的加载态（补充三：总清单保存后即进入第三步填写三字段） */
  const [advancing, setAdvancing] = useState(false);
  /** 向导里的未保存改动（关闭页签时确认） */
  const [dirty, setDirty] = useState(false);

  const [detail, setDetail] = useState<(TaskRow & { stages?: FlowStage[] }) | null>(null);
  const [detailOpen, setDetailOpen] = useState(false);
  /** 任务查看弹窗（问题一：已完成任务「查看」→ 任务信息+采购明细+Word 文档） */
  const [viewRow, setViewRow] = useState<ModuleListRow | null>(null);
  /** 总采购清单只读查看弹窗（问题三补充：居中弹窗，非侧边抽屉） */
  const [listTask, setListTask] = useState<ModuleListRow | null>(null);
  /** 列表刷新键 */
  const [listRefresh, setListRefresh] = useState(0);
  const refreshList = () => setListRefresh((k) => k + 1);
  /** 向导保存/发布后 bump → 被缓存的列表标签重新取数 */
  const tabRefresh = useTabRefresh(LIST_PATH);
  useEffect(() => {
    if (tabRefresh) refreshList();
  }, [tabRefresh]);

  // ==================== 向导：进入时的初值 ====================

  useEffect(() => {
    if (!isEditor) return;
    setCreateStep(0);
    setDirty(false);
    form.resetFields();
    if (!seedRow) {
      // 新建：采购类型默认「单项采购」
      setEditing(null);
      setCreatedTask(null);
      form.setFieldsValue({ type: 'SINGLE' });
      return;
    }
    // 继续编辑：预填基本信息 + 采购品类 + 三字段，从第一步进入（可回看/修改采购品类）
    setEditing(seedRow);
    setCreatedTask({
      id: seedRow.id,
      taskNo: seedRow.taskNo,
      status: seedRow.status,
      stage: seedRow.stage,
      version: seedRow.version ?? 0,
    });
    procurementTaskApi
      .detail(seedRow.id)
      .then((d: any) => {
        const task = d?.data ?? d;
        // 详情返回的 version 最权威（列表行可能来自旧缓存，没有 version 字段）
        if (typeof task?.version === 'number') {
          setCreatedTask((prev) => (prev ? { ...prev, version: task.version } : prev));
          setEditing((prev) => (prev ? { ...prev, version: task.version } : prev));
        }
        form.setFieldsValue({
          type: seedRow.type,
          content: seedRow.content,
          purpose: seedRow.purpose,
          procurementCategory: seedRow.procurementCategory ?? undefined,
          // 条款选择回显（业务口径 2026-10-16：第三步已从富文本改为"选择条款"）
          technicalClauseId: task?.technicalClauseId ?? undefined,
          qualityClauseId: task?.qualityClauseId ?? undefined,
          acceptanceClauseId: task?.acceptanceClauseId ?? undefined,
          paymentClauseId: task?.paymentClauseId ?? undefined,
        });
      })
      .catch(() => {
        form.setFieldsValue({
          type: seedRow.type,
          content: seedRow.content,
          purpose: seedRow.purpose,
          procurementCategory: seedRow.procurementCategory ?? undefined,
        });
      });
    // seed 由「打开编辑器」时一次性给定，故只在进入向导时回填
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [isEditor]);

  // ==================== 向导：动作 ====================

  /** 第一步「下一步：编制总采购清单」：新建则创建任务，编辑则保存基本信息，均进入第二步 */
  const handleSave = async () => {
    const values = await form.validateFields();
    setSaving(true);
    try {
      if (editing) {
        // 编辑态：保存基本信息（含采购品类）后进入第二步
        // 乐观锁：带上最近一次服务端返回的 version（详情接口会刷新它）。
        // 服务端 assertVersion 要求必填，缺失直接 409 —— 这里先给出可读提示。
        const lockVersion = createdTask?.version ?? editing.version;
        if (typeof lockVersion !== 'number') {
          message.error('缺少版本号，请刷新列表后重试');
          return;
        }
        const saved: any = await procurementTaskApi.update(editing.id, {
          content: values.content,
          purpose: values.purpose,
          procurementCategory: values.procurementCategory || null,
          version: lockVersion,
        });
        const savedVersion = (saved?.data ?? saved)?.version;
        if (typeof savedVersion === 'number') {
          setCreatedTask((prev) => (prev ? { ...prev, version: savedVersion } : prev));
          setEditing((prev) => (prev ? { ...prev, version: savedVersion } : prev));
        }
        message.success('基本信息已保存，请继续编制总采购清单');
        setCreateStep(1);
      } else if (createdTask) {
        // 已创建过（从第二步返回第一步再前进）：同步采购品类与内容/用途
        const saved: any = await procurementTaskApi.update(createdTask.id, {
          content: values.content,
          purpose: values.purpose,
          procurementCategory: values.procurementCategory || null,
          version: createdTask.version,
        });
        const savedVersion = (saved?.data ?? saved)?.version;
        if (typeof savedVersion === 'number') {
          setCreatedTask((prev) => (prev ? { ...prev, version: savedVersion } : prev));
        }
        useTabsStore.getState().bumpRefresh(LIST_PATH);
        setCreateStep(1);
      } else {
        // 第一步：创建任务后进入第二步（编制总采购清单）
        const res: any = await procurementTaskApi.create({
          type: values.type,
          content: values.content,
          procurementCategory: values.procurementCategory || null,
        });
        const task = res?.data ?? res;
        message.success('基本信息已保存，请继续编制总采购清单');
        setCreatedTask({
          id: task.id,
          taskNo: task.taskNo,
          status: task.status ?? 'NOT_STARTED',
          stage: task.stage ?? 0,
          version: task.version ?? 0,
        });
        // 任务已落库：标签标题从「新建」换成带编号的（用户一眼知道在处理哪一个）
        editorTab.setTitle(`采购发起 · ${task.taskNo}`);
        setCreateStep(1);
        // 任务已落库，让列表标签也能看到
        refreshList();
        useTabsStore.getState().bumpRefresh(LIST_PATH);
      }
      setDirty(false);
    } finally {
      setSaving(false);
    }
  };

  /** 第二步「下一步：填写技术质量等」：保存总采购清单（不发布），成功后进入第三步 */
  const goToStep3 = async () => {
    if (!createdTask) return;
    setAdvancing(true);
    try {
      const ok = await contentRef.current?.save();
      if (ok) setCreateStep(2);
    } finally {
      setAdvancing(false);
    }
  };

  /** 第三步「保存并发布」：写入条款选择（后端快照进文本列），然后发布总清单阶段，关闭页签并回列表 */
  const handleFinalPublish = async () => {
    if (!createdTask) return;
    const values = await form.validateFields([
      'technicalClauseId',
      'qualityClauseId',
      'acceptanceClauseId',
      'paymentClauseId',
    ]);
    setPublishing(true);
    try {
      const saved: any = await procurementTaskApi.update(createdTask.id, {
        technicalClauseId: values.technicalClauseId || null,
        qualityClauseId: values.qualityClauseId || null,
        acceptanceClauseId: values.acceptanceClauseId || null,
        paymentClauseId: values.paymentClauseId || null,
        version: createdTask.version,
      });
      const savedVersion = (saved?.data ?? saved)?.version;
      if (typeof savedVersion === 'number') {
        setCreatedTask((prev) => (prev ? { ...prev, version: savedVersion } : prev));
      }
      await procurementTaskApi.publish(createdTask.id);
      message.success('采购任务已发布，条款已随任务固化（快照）');
      setDirty(false);
      editorTab.closeEditor();
    } finally {
      setPublishing(false);
    }
  };

  /** 上一步：2→1 / 1→0 */
  const goPrevStep = () => setCreateStep((s) => Math.max(0, s - 1));

  // ==================== 列表：动作 ====================

  const openDetail = async (id: string) => {
    const d: any = await procurementTaskApi.detail(id);
    setDetail(d?.data ?? d);
    setDetailOpen(true);
  };

  /** 列表行查看（问题一）：已完成任务 → 任务查看弹窗（采购明细+Word 文档）；其余 → 任务详情弹窗 */
  const handleViewRow = (row: ModuleListRow) => {
    if (row.status === 'COMPLETED') setViewRow(row);
    else void openDetail(row.id);
  };

  /** 已完成任务「更多 → 导出Word」子菜单项（问题二：按模块逐个导出） */
  const exportWordChildren = (row: ModuleListRow) =>
    (Object.keys(TASK_MODULE_LABELS) as TaskModuleType[]).map((m) => ({
      key: `export-${m}`,
      label: TASK_MODULE_LABELS[m],
      onClick: async () => {
        try {
          const filename = await exportTaskModuleWord(m, row.id);
          message.success(`已导出：${filename}`);
        } catch (e: any) {
          message.error(e?.message || '导出失败，请稍后重试');
        }
      },
    }));

  const handleRemove = (row: ModuleListRow) => {
    modal.confirm({
      title: '确认删除该采购任务？',
      content: '删除后任务的全部阶段数据（总清单/各模块文档）将一并移除，不可恢复。',
      okText: '确认删除',
      okType: 'danger',
      onOk: async () => {
        await procurementTaskApi.remove(row.id);
        message.success('已删除');
        refreshList();
      },
    });
  };

  /** 列表特有列（问题四：generic 模式完整列定义） */
  const extraColumns: ColumnsType<ModuleListRow> = [
    {
      title: '采购编号',
      dataIndex: 'taskNo',
      width: 170,
      render: (v: string, row) => (
        <Button type="link" size="small" style={{ padding: 0 }} onClick={() => openDetail(row.id)}>
          {v}
        </Button>
      ),
    },
    { title: '采购内容', dataIndex: 'content', ellipsis: { showTitle: true }, render: (v: string) => v || '-' },
    {
      title: '采购类型',
      dataIndex: 'type',
      width: 120,
      render: (t: string) => <Tag color={taskTypeTone(t)}>{taskTypeLabel(t)}</Tag>,
    },
    {
      title: '采购品类',
      dataIndex: 'procurementCategory',
      width: 100,
      render: (v: string | null | undefined) =>
        v ? <Tag color="purple">{v}</Tag> : <span style={{ color: 'var(--cms-muted-soft)' }}>-</span>,
    },
    {
      title: '状态',
      dataIndex: 'status',
      width: 150,
      render: (s: string) => <Tag color={TASK_STATUS_COLORS[s] ?? 'default'}>{taskStatusLabel(s)}</Tag>,
    },
    {
      title: '预计金额（万元）',
      dataIndex: 'estimatedAmountWan',
      width: 130,
      align: 'right',
      render: (v: number | null | undefined) => (v != null && v !== undefined ? String(v) : '-'),
    },
    {
      title: '创建时间',
      dataIndex: 'createdAt',
      width: 150,
      render: (v: string) => (formatDateTimeMinute(v, '-')),
    },
  ];

  /** 列表特有筛选项 */
  const extraFilters = [
    {
      key: 'status',
      label: '状态',
      control: 'select' as const,
      options: Object.entries(TASK_STATUS_LABELS).map(([value, label]) => ({ value, label })),
    },
    { key: 'type', label: '采购类型', control: 'select' as const, options: PROCUREMENT_TASK_TYPES },
    {
      key: 'procurementCategory',
      label: '采购品类',
      control: 'select' as const,
      options: PROCUREMENT_CATEGORIES.map((c) => ({ value: c.value, label: c.label })),
    },
    { key: 'keyword', label: '关键词', control: 'input' as const, placeholder: '编号 / 采购内容' },
  ];

  /* ==================== 向导视图（编辑器页签） ==================== */

  if (isEditor) {
    /** 底部主按钮随步骤切换：0 → 下一步（编制总清单）；1 → 无（下一步在左槽）；2 → 保存并发布 */
    const onSave = createStep === 0 ? handleSave : createStep === 2 ? handleFinalPublish : undefined;
    return (
      <EditorTabPage
        listPath={LIST_PATH}
        title={editing ? '采购发起 · 继续编辑' : '采购发起 · 新建'}
        titleExtra={createdTask?.taskNo ? <span className="cms-hint">{createdTask.taskNo}</span> : null}
        saving={createStep === 0 ? saving : publishing}
        saveText={createStep === 0 ? '下一步：编制总采购清单' : '保存并发布'}
        onSave={onSave}
        // 向导是多步的：「下一步」只推进步骤、不关标签（关标签由最后一步的发布自己做）
        closeOnSave={false}
        dirty={dirty}
        footerLeft={
          <Space wrap size={8}>
            {createStep > 0 && <Button onClick={goPrevStep}>上一步</Button>}
            {createStep === 1 && (
              <Button type="primary" loading={advancing} disabled={!createdTask} onClick={goToStep3}>
                下一步：填写技术质量等
              </Button>
            )}
          </Space>
        }
      >
        <Steps
          size="small"
          current={createStep}
          items={[{ title: '基本信息' }, { title: '编制总采购清单' }, { title: '技术质量/验收/付款' }]}
          style={{ marginBottom: 16 }}
        />
        {createStep === 1 && createdTask ? (
          <TotalListEditorContent
            ref={contentRef}
            task={createdTask}
            embedded
            onSaved={() => {
              setCreatedTask((t) => (t ? { ...t, status: 'NOT_STARTED' } : t));
              setDirty(false);
            }}
            onDirty={() => setDirty(true)}
          />
        ) : createStep === 2 && createdTask ? (
          <Form form={form} layout="vertical" onValuesChange={() => setDirty(true)}>
            <Alert
              type="info"
              showIcon
              closable
              style={{ marginBottom: 12 }}
              message="技术质量 / 验收方式 / 付款方式从「基础信息管理 → 合同条款」中选择（条款正文随任务保存为快照，后续修改条款库不影响本任务）；如需新增或调整条款，请前往合同条款页。"
            />
            <ClauseSelectRow form={form} onAfterChange={() => setDirty(true)} />
          </Form>
        ) : (
          <Form form={form} layout="vertical" onValuesChange={() => setDirty(true)}>
            <Form.Item name="type" label="采购类型" rules={[{ required: true, message: '请选择采购类型' }]}>
              <Select disabled={!!editing} options={PROCUREMENT_TASK_TYPES} placeholder="请选择采购类型" />
            </Form.Item>
            <Form.Item name="content" label="采购内容" rules={[{ required: true, message: '请填写采购内容' }]}>
              <Input placeholder="如：钢筋采购" maxLength={100} />
            </Form.Item>
            {/* 补充三：采购品类（物资/租赁），第一步填写，决定合同模板映射 */}
            <Form.Item
              name="procurementCategory"
              label="采购品类"
              rules={[{ required: true, message: '请选择采购品类' }]}
            >
              <Select options={PROCUREMENT_CATEGORIES} placeholder="请选择采购品类（物资 / 租赁）" />
            </Form.Item>
            {editing && (
              <>
                <Form.Item name="purpose" label="采购用途">
                  <TextArea rows={3} placeholder="选填" maxLength={500} style={{ width: '100%' }} />
                </Form.Item>
                <Alert
                  type="info"
                  showIcon
                  message="保存基本信息后，可进入第二步编制总采购清单，再于第三步填写技术质量/验收/付款标准；是否需要采前会会议纪要由总采购清单的预计采购合价合计自动判定（单项采购且合计 ≥ 100 万元时生成）。"
                />
              </>
            )}
            {!editing && (
              <Alert
                type="info"
                showIcon
                message="填写基本信息与采购品类后进入第二步编制总采购清单，再于第三步填写技术质量/验收/付款标准；是否需要采前会会议纪要由总采购清单的预计采购合价合计自动判定，无需手动选择。"
              />
            )}
          </Form>
        )}
      </EditorTabPage>
    );
  }

  /* ==================== 列表视图 ==================== */

  return (
    <Space direction="vertical" size={12} style={{ width: '100%' }}>
      {/* 标准列表页（问题四：与六模块/合同/结算页面统一规约） */}
      <ModuleListPage
        mode="generic"
        columnConfigKey="procurement.initiate"
        fetcher={(params) => procurementTaskApi.list(params)}
        extraFilters={extraFilters as never}
        extraColumns={extraColumns}
        refreshKey={listRefresh + tabRefresh}
        editPermission="procurement:edit"
        actionBeforeSearch={
          canEdit ? (
            <Button type="primary" icon={<PlusOutlined />} onClick={() => editorTab.openCreate()}>
              任务发起
            </Button>
          ) : null
        }
        onView={handleViewRow}
        onDelete={handleRemove}
        rowMenuItems={(row) => {
          const basicEditable = BASIC_EDITABLE_STATUSES.includes(row.status);
          return [
            {
              key: 'totalList',
              label: row.stage >= 1 ? '总采购清单(已冻结)' : '总采购清单',
              onClick: () => setListTask(row),
            },
            {
              key: 'continue',
              label: '继续编辑',
              disabled: !basicEditable || !canEdit,
              onClick: () => editorTab.openEdit(row.id, { row: row as unknown as TaskRow }),
            },
            // 问题二：已完成任务提供各模块 Word 文档导出子菜单
            ...(row.status === 'COMPLETED'
              ? [
                  {
                    key: 'exportWord',
                    label: (
                      <span>
                        <FileWordOutlined /> 导出Word
                      </span>
                    ),
                    children: exportWordChildren(row),
                  },
                ]
              : []),
          ];
        }}
      />

      {/* 任务查看弹窗（问题一：已完成任务「查看」→ 任务信息+采购明细+Word 文档） */}
      <TaskViewModal task={viewRow} open={!!viewRow} onClose={() => setViewRow(null)} />

      {/* 详情 + 工作流（问题三：居中弹窗；行内/详情发布入口取消，各阶段发布在各模块页面与总清单第二步进行） */}
      <Modal
        title={detail ? `采购任务 · ${detail.taskNo}` : '采购任务'}
        width={640}
        centered
        open={detailOpen}
        onCancel={() => setDetailOpen(false)}
        footer={null}
      >
        {detail && (
          <Space direction="vertical" size={16} style={{ width: '100%' }}>
            <Descriptions column={1} size="small" bordered>
              <Descriptions.Item label="采购编号">{detail.taskNo}</Descriptions.Item>
              <Descriptions.Item label="采购类型">
                <Tag color={taskTypeTone(detail.type)}>{taskTypeLabel(detail.type)}</Tag>
              </Descriptions.Item>
              <Descriptions.Item label="采购内容">{detail.content}</Descriptions.Item>
              <Descriptions.Item label="采购品类">
                {detail.procurementCategory ? (
                  <Tag color="purple">{detail.procurementCategory}</Tag>
                ) : (
                  <span style={{ color: 'var(--cms-muted-soft)' }}>未填写</span>
                )}
              </Descriptions.Item>
              <Descriptions.Item label="采购用途">{detail.purpose || '-'}</Descriptions.Item>
              <Descriptions.Item label="当前状态">
                <Tag color={TASK_STATUS_COLORS[detail.status] ?? 'default'}>{taskStatusLabel(detail.status)}</Tag>
              </Descriptions.Item>
              <Descriptions.Item label="预计采购合价合计">
                {detail.estimatedAmountWan != null ? `${detail.estimatedAmountWan} 万元` : '-'}
              </Descriptions.Item>
              <Descriptions.Item label="采前会会议纪要">
                {detail.type === 'FRAMEWORK' ? (
                  <Tag>不需要（引用框架协议）</Tag>
                ) : detail.preMeetingRequired ? (
                  <Tag color="orange">需要（预计采购合价合计 ≥ 100 万元）</Tag>
                ) : (
                  <Tag>不需要（预计采购合价合计 &lt; 100 万元）</Tag>
                )}
              </Descriptions.Item>
              <Descriptions.Item label="创建时间">
                {formatDateTimeMinute(detail.createdAt, '-')}
              </Descriptions.Item>
            </Descriptions>

            <div>
              <div style={{ marginBottom: 12, fontWeight: 600 }}>工作流进度（前一任务未发布时后续任务禁用）</div>
              <Steps
                direction="vertical"
                size="small"
                items={(detail.stages ?? []).map((s) => ({
                  title: s.label,
                  status: s.state === 'done' ? 'finish' : s.state === 'editing' ? 'process' : 'wait',
                  description:
                    s.state === 'done' ? '已发布' : s.state === 'editing' ? '编制中' : '前置任务未发布，已锁定',
                }))}
              />
            </div>
          </Space>
        )}
      </Modal>

      {/* 总采购清单只读查看（问题三补充：居中弹窗） */}
      <TotalListEditor
        task={
          listTask
            ? { id: listTask.id, taskNo: listTask.taskNo, status: listTask.status, stage: listTask.stage }
            : null
        }
        open={!!listTask}
        onClose={() => setListTask(null)}
      />
    </Space>
  );
}
