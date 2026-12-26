import { sanitizeHtml } from '@/utils/sanitizeHtml';
import { formatMoney, formatDateTime } from '@/utils/money';

import { useCallback, useEffect, useMemo, useState } from 'react';
import { Alert, Button, Card, Col, Form, Input, InputNumber, Modal, Row, Select, Space, Spin, Tabs, Tag, Tooltip } from 'antd';
import { message, modal } from '@/utils/antdStatic';
import {
  CheckOutlined,
  EyeOutlined,
  PlusOutlined,
  SendOutlined,
} from '@ant-design/icons';
import dayjs from 'dayjs';
import { contractApi, supplierApi, templateApi } from '@/api/business';
import { DictSelect, DictTag } from '@/components/DictSelect';
import { useAuthStore } from '@/store/auth';
import { useTabsStore } from '@/store/tabs';
import { useEditorTab, useTabRefresh } from '@/hooks/useTabs';
import { usePermission } from '@/hooks/usePermission';
import { ModuleListPage, type ModuleListFilterField, type ModuleListRow } from '@/components/procurement/ModuleListPage';
import { MaterialPoolTab } from '@/components/contract/MaterialPoolTab';
import { ContractItemTab } from '@/components/contract/ContractItemTab';
import { highlightPlaceholders } from '@/utils/docExport';
import { EditorTabPage } from '@/components/editor/EditorTabPage';
import { ClauseSelectRow } from '@/components/clause/ClauseSelectRow';
import { DateField } from '@/components/controls';

/** 草稿超时阈值（需求 2.1.3：新增后 2 小时内未完成即视为超时） */
const OVERDUE_HOURS = 2;


/** 计算草稿超时剩余/超出分钟数：正数为剩余，负数为已超时 */
function overdueMinutes(createTime: string): number {
  return OVERDUE_HOURS * 60 - dayjs().diff(dayjs(createTime), 'minute');
}

/** 列表 / 新增 / 起草 是同一路由的三种形态（`?editor=new|<id>`），见 `useEditorTab` 的注释 */
const LIST_PATH = '/contract/draft';

/**
 * 合同起草页面（需求 2.1 / 2.4；问题四：列表区统一标准列表页规约）
 * - 草稿列表：仅展示当前用户「未完成」（status=DRAFT 或空）的草稿（需求 2.3），
 *   发布后的合同自动流转至「合同查询」菜单，不再出现在本列表
 * - 列表行「更多 → 编辑」打起草编辑器页签，「更多 → 删除」删除草稿
 * - 新增合同：先填 类型/供应商/物资描述/模板 → 创建草稿 → 换成该草稿的编辑器标签
 * - 起草编辑器：基础信息 + Tab1 物料编码清单 + Tab2 合同清单（税率为只读自动带出）
 * - 状态流转：保存（存草稿）→ 预览确认（模板变量替换 HTML）→ 发布（完成，清单推送至合同物资）
 */
export function ContractDraft() {
  const editorTab = useEditorTab(LIST_PATH);
  const canEdit = usePermission('contract:edit');
  const isCreate = editorTab.editorId === 'new';
  const recordId = editorTab.editorId && editorTab.editorId !== 'new' ? editorTab.editorId : null;

  const currentProjectId = useAuthStore((s) => s.currentProjectId);
  const [listRefresh, setListRefresh] = useState(0);
  const refreshList = useCallback(() => setListRefresh((k) => k + 1), []);
  /** 列表原始数据（用于顶部超时提醒统计） */
  const [allRows, setAllRows] = useState<any[]>([]);
  /** 编辑器保存/发布后 bump → 被缓存的列表标签重新取数 */
  const tabRefresh = useTabRefresh(LIST_PATH);
  useEffect(() => {
    if (tabRefresh) refreshList();
  }, [tabRefresh, refreshList]);

  // ===== 新增合同（编辑器页签的 "new" 形态） =====
  const [createForm] = Form.useForm();
  const [suppliers, setSuppliers] = useState<any[]>([]);
  const [templates, setTemplates] = useState<any[]>([]);
  const [creating, setCreating] = useState(false);

  // ===== 起草编辑器 =====
  const [editing, setEditing] = useState<any>(null); // 当前草稿合同
  const [basicForm] = Form.useForm();
  const [saving, setSaving] = useState(false);
  const [publishing, setPublishing] = useState(false);
  const [activeTab, setActiveTab] = useState('pool');
  // 需求修正3：发布前必须预览确认；内容变更后重新禁用
  const [previewed, setPreviewed] = useState(false);
  /** 起草编辑器里的未保存改动（关闭页签时确认） */
  const [dirty, setDirty] = useState(false);
  // 需求修正2：合同税率实时值（状态提升，Tab2 物料税率实时绑定）
  const watchTaxRate = Form.useWatch('taxRatePct', basicForm);
  const contractTaxPct =
    watchTaxRate == null || watchTaxRate === '' ? null : Number(watchTaxRate);

  // ===== 预览 =====
  const [previewOpen, setPreviewOpen] = useState(false);
  const [previewLoading, setPreviewLoading] = useState(false);
  const [preview, setPreview] = useState<{ templateName: string; html: string } | null>(null);

  /** 标准列表数据源：草稿接口返回全量数组，此处做关键词过滤 + 前端分页 */
  const fetcher = useCallback(async (params: Record<string, any>) => {
    const res: any = await contractApi.drafts();
    let list: any[] = Array.isArray(res) ? res : res?.list || [];
    setAllRows(list);
    const kw = String(params.keyword || '').trim();
    if (kw) {
      list = list.filter(
        (r) => (r.code || '').includes(kw) || (r.name || '').includes(kw),
      );
    }
    const total = list.length;
    const page = params.page || 1;
    const pageSize = params.pageSize || 10;
    return { list: list.slice((page - 1) * pageSize, page * pageSize), total };
  }, []);

  useEffect(() => {
    supplierApi.options().then((res: any) => setSuppliers(res || []));
    templateApi.list({ pageSize: 200, page: 1 }).then((res: any) => setTemplates(res?.list || res || []));
  }, []);

  // ==================== 新增草稿 ====================
  const handleCreate = async () => {
    const values = await createForm.validateFields();
    setCreating(true);
    try {
      // 编号自动生成：CSCEC-WZCG-项目字母简称-层级-日期顺序码
      let code = '';
      try {
        const nc = await contractApi.nextCode({
          typeCode: values.typeCode,
          projectId: currentProjectId,
        });
        code = nc?.code || '';
      } catch {
        /* 映射缺失时由用户稍后在台账页补填 */
      }
      if (!code) {
        message.error('合同编号自动生成失败，请检查系统参数 contract.code 配置');
        return;
      }
      const created: any = await contractApi.create({ ...values, code, status: 'DRAFT' });
      message.success('草稿已创建，请完善清单后发布');
      createForm.resetFields();
      refreshList();
      useTabsStore.getState().bumpRefresh(LIST_PATH);
      // 换成本草稿的编辑器标签（关掉 "new" 标签，但**不要**导航回列表——否则会闪一下列表）
      const newId = created?.id || created?.data?.id;
      useTabsStore.getState().closeTab(editorTab.tabKey);
      editorTab.openEdit(newId, {});
    } finally {
      setCreating(false);
    }
  };

  // ==================== 起草编辑器：进入时拉详情 ====================
  useEffect(() => {
    if (!recordId) return;
    setPreviewed(false); // 需求修正3：打开/切换草稿时重置预览确认状态
    setActiveTab('pool');
    setDirty(false);
    // 需求修正3：编辑器与列表是两个实例，故按 id 自己拉一次详情
    contractApi
      .detail(recordId)
      .then((detail: any) => {
        setEditing(detail);
        basicForm.setFieldsValue({
          code: detail.code,
          name: detail.name,
          typeCode: detail.typeCode,
          subTypeCode: detail.subTypeCode,
          supplierId: detail.supplierId,
          materialDescription: detail.materialDescription,
          templateId: detail.templateId,
          signDate: detail.signDate ? dayjs(detail.signDate) : null,
          // 合同级税率：全站单轨百分数（13 = 13%），直接回填
          taxRatePct: detail.taxRatePct != null ? Number(detail.taxRatePct) : null,
          // 条款选择回显（业务口径 2026-10-16）
          technicalClauseId: detail.technicalClauseId,
          qualityClauseId: detail.qualityClauseId,
          acceptanceClauseId: detail.acceptanceClauseId,
          paymentClauseId: detail.paymentClauseId,
        });
        editorTab.setTitle(`合同起草 · ${detail.code || ''}`.trim());
      })
      .catch(() => undefined);
    // recordId 是种子之外的唯一依赖（详情只按它拉一次）
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [recordId]);

  /** 保存基础信息（自动触发名称重建：后端按 TMHB-XX-项目-物资-类型-供应商 规则生成） */
  const saveBasic = async (silent = false): Promise<boolean> => {
    if (!editing) return false;
    const values = await basicForm.validateFields();
    setSaving(true);
    try {
      await contractApi.update(editing.id, {
        typeCode: values.typeCode,
        subTypeCode: values.subTypeCode,
        supplierId: values.supplierId,
        materialDescription: values.materialDescription,
        templateId: values.templateId,
        signDate: values.signDate ? values.signDate.format('YYYY-MM-DD') : null,
        // 合同级税率：单轨百分数，用户填 13 → 存 13；保存后 Tab2 所有物料税率自动同步
        taxRatePct: values.taxRatePct != null && values.taxRatePct !== '' ? Number(values.taxRatePct) : null,
        // 条款选择（业务口径 2026-10-16）：Contract 的 4 个条款外键
        technicalClauseId: values.technicalClauseId || null,
        qualityClauseId: values.qualityClauseId || null,
        acceptanceClauseId: values.acceptanceClauseId || null,
        paymentClauseId: values.paymentClauseId || null,
        // 乐观锁：后端 assertVersion 强制要求回传（缺失=409）
        version: (editing as any).version,
      });
      const detail: any = await contractApi.detail(editing.id);
      setEditing(detail);
      basicForm.setFieldsValue({
        code: detail.code,
        name: detail.name,
        signDate: detail.signDate ? dayjs(detail.signDate) : null,
        taxRatePct: detail.taxRatePct != null ? Number(detail.taxRatePct) : null,
      });
      if (!silent) message.success('已保存');
      // 需求修正3：基础信息变更后需重新预览确认，发布按钮重新禁用
      setPreviewed(false);
      setDirty(false);
      if (silent) {
        useTabsStore.getState().bumpRefresh(LIST_PATH);
      }
      return true;
    } finally {
      setSaving(false);
    }
  };

  // ==================== 预览确认（需求 2.4 / 需求修正3：发布前必须预览） ====================
  const handlePreview = async () => {
    const ok = await saveBasic(true);
    if (!ok) return;
    const templateId = basicForm.getFieldValue('templateId');
    if (!templateId) {
      message.warning('请先在基础信息中选择合同模板');
      return;
    }
    setPreviewLoading(true);
    try {
      const res: any = await templateApi.generate({ templateId, contractId: editing.id });
      setPreview({ templateName: res?.templateName || '合同预览', html: highlightPlaceholders(res?.html || '') });
      setPreviewOpen(true);
    } finally {
      setPreviewLoading(false);
    }
  };

  /** 预览「确认无误」后发布按钮才可用（需求修正3） */
  const handlePreviewConfirm = () => {
    setPreviewed(true);
    setPreviewOpen(false);
    message.success('预览确认完成，现在可以发布合同');
  };

  // ==================== 发布（完成） ====================
  const handlePublish = async () => {
    // 需求修正3：必须先预览确认才能发布
    if (!previewed) {
      message.warning('请先点击「预览合同」并在预览中确认无误后，再发布');
      return;
    }
    if (!basicForm.getFieldValue('templateId')) {
      message.warning('发布前请先选择合同模板并保存');
      setActiveTab('basic');
      return;
    }
    modal.confirm({
      title: '发布确认',
      width: 520,
      content: (
        <div>
          <p>发布后将执行以下动作，确认继续？</p>
          <ol style={{ paddingLeft: 20, margin: 0 }}>
            <li>合同清单推送至「合同物资」，作为正式执行数据；</li>
            <li>合同状态置为「待签章」，从草稿列表移除并进入「合同查询」；</li>
            <li>按所选模板生成合同正文（可先点击「预览合同」确认）；</li>
            <li>发布后合同类型不可再修改，可在「合同查询」中上传签章。</li>
          </ol>
        </div>
      ),
      okText: '确认发布',
      cancelText: '再检查一下',
      onOk: async () => {
        const ok = await saveBasic(true);
        if (!ok) return;
        setPublishing(true);
        try {
          await contractApi.publish(editing.id);
          message.success('合同已发布，状态：待签章');
          setDirty(false);
          editorTab.closeEditor();
        } finally {
          setPublishing(false);
        }
      },
    });
  };

  // ==================== 删除草稿 ====================
  const handleRemove = (row: ModuleListRow) => {
    const r = row as any;
    modal.confirm({
      title: '删除草稿',
      content: `确认删除草稿「${r.name || r.code}」？删除后不可恢复。`,
      okText: '删除',
      okType: 'danger',
      cancelText: '取消',
      onOk: async () => {
        await contractApi.removeDraft(row.id);
        message.success('草稿已删除');
        refreshList();
      },
    });
  };

  const overdueCount = useMemo(
    () => allRows.filter((r) => overdueMinutes(r.createdAt) <= 0).length,
    [allRows],
  );

  /** 筛选项（问题四：标准筛选区） */
  const extraFilters: ModuleListFilterField[] = [
    { key: 'keyword', label: '合同编号 / 名称', control: 'input', placeholder: '请输入关键词' },
  ];

  /** 表格列（问题四：generic 模式完整列定义） */
  const extraColumns: any[] = [
    { title: '合同编号', dataIndex: 'code', width: 200, fixed: 'left' },
    { title: '合同名称', dataIndex: 'name', width: 220, ellipsis: true },
    { title: '供应商名称', dataIndex: ['supplier', 'name'], width: 200, ellipsis: true, render: (v: any) => v || '-' },
    { title: '合同类型', dataIndex: 'typeCode', width: 140, render: (v: any) => (v ? <DictTag typeCode="contract_type" value={v} /> : '-') },
    { title: '合同额', dataIndex: 'amount', width: 140, align: 'right' as const, render: (v: any) => formatMoney(v) },
    {
      title: '状态',
      dataIndex: 'status',
      width: 100,
      render: () => <Tag color="default">草稿中</Tag>,
    },
    {
      title: '超时提醒',
      key: 'draftStatus',
      width: 160,
      render: (_: any, row: any) => {
        const mins = overdueMinutes(row.createdAt);
        return mins > 0 ? (
          <Tag>剩余 {Math.floor(mins / 60)} 小时 {mins % 60} 分</Tag>
        ) : (
          <Tag color="orange">已超时 {-mins} 分钟</Tag>
        );
      },
    },
    {
      title: '最后编辑时间',
      dataIndex: 'updatedAt',
      width: 170,
      render: (v: any) => formatDateTime(v),
    },
  ];

  return (
    <>
      {!isCreate && !recordId && (
        <Space direction="vertical" size={16} style={{ width: '100%' }}>
      {overdueCount > 0 && (
        <Alert
          type="warning"
          showIcon
          message={`您有 ${overdueCount} 份合同草稿已超过 ${OVERDUE_HOURS} 小时未完成，请及时处理`}
        />
      )}

      <ModuleListPage
        mode="generic"
        columnConfigKey="contract.draft"
        fetcher={fetcher}
        extraFilters={extraFilters}
        extraColumns={extraColumns}
        emptyText="暂无合同草稿"
        refreshKey={listRefresh + tabRefresh}
        editPermission="contract:edit"
        onEdit={(row) => editorTab.openEdit(row.id, {})}
        onDelete={handleRemove}
        toolbarLeft={
          canEdit ? (
            <Button type="primary" icon={<PlusOutlined />} onClick={() => editorTab.openCreate()}>
              新增合同
            </Button>
          ) : null
        }
      />

        </Space>
      )}

      {/* ==================== 新增合同（编辑器页签的 "new" 形态） ==================== */}
      {isCreate && (
        <EditorTabPage
          listPath={LIST_PATH}
          title="新增合同草稿"
          saving={creating}
          saveText="创建草稿"
          onSave={handleCreate}
          // 「创建草稿」只建单据、不关标签（随后换成该草稿的编辑器标签）
          closeOnSave={false}
          dirty={dirty}
        >
          <Form form={createForm} layout="vertical" onValuesChange={() => setDirty(true)}>
          <Form.Item name="typeCode" label="合同类型" rules={[{ required: true, message: '请选择合同类型' }]}>
            <DictSelect typeCode="contract_type" placeholder="请选择合同类型" />
          </Form.Item>
          <Form.Item name="supplierId" label="供应商" rules={[{ required: true, message: '请选择供应商' }]}>
            <Select
              showSearch
              optionFilterProp="label"
              placeholder="请选择供应商"
              options={suppliers.map((s: any) => ({ value: s.id, label: s.name }))}
            />
          </Form.Item>
          <Form.Item
            name="materialDescription"
            label="物资名称描述"
            rules={[{ required: true, message: '请输入物资名称描述（用于合同名称自动生成）' }]}
            extra="示例：步道砖、盲道砖 —— 将用于合同名称 TMHB-CG-项目-物资描述-类型-供应商"
          >
            <Input placeholder="如：步道砖、盲道砖" />
          </Form.Item>
          <Form.Item
            name="templateId"
            label="合同模板"
            rules={[{ required: true, message: '请选择合同模板' }]}
            extra="发布时按模板自动生成合同正文，可在起草过程中随时更换"
          >
            <Select
              showSearch
              optionFilterProp="label"
              placeholder="请选择合同模板"
              options={templates.map((t: any) => ({ value: t.id, label: t.name }))}
            />
          </Form.Item>
          </Form>
        </EditorTabPage>
      )}

      {/* ==================== 起草弹窗（问题三：居中弹窗） ==================== */}
      {/* ==================== 起草编辑器（记录形态） ==================== */}
      {recordId && (
        <EditorTabPage
          listPath={LIST_PATH}
          title="合同起草"
          titleExtra={
            <Space>
              {editing?.code && <Tag color="geekblue">{editing.code}</Tag>}
              {editing?.status === 'SIGNED' ? (
                <Tag color="green">已签章</Tag>
              ) : editing?.status === 'APPROVING' ? (
                <Tag color="blue">待签章</Tag>
              ) : (
                <Tag color="default">草稿中</Tag>
              )}
            </Space>
          }
          saving={saving}
          saveText="保存（草稿）"
          onSave={() => saveBasic()}
          // 起草是多步的（基础信息 → 清单 → 预览 → 发布）；「保存」不关标签，只有「发布」才关
          closeOnSave={false}
          dirty={dirty}
          footerLeft={
            <Space wrap size={8}>
              <Button icon={<EyeOutlined />} loading={previewLoading} onClick={handlePreview}>
                预览合同
              </Button>
            </Space>
          }
          footerExtra={
            /* 需求修正3：预览确认无误后发布按钮才可用（禁用态也要能问出原因，故包一层 span 给 Tooltip） */
            <Tooltip title={previewed ? '发布合同' : '请先点击「预览合同」并确认无误'}>
              <span>
                <Button
                  type="primary"
                  icon={<SendOutlined />}
                  loading={publishing}
                  disabled={!previewed}
                  onClick={handlePublish}
                >
                  发布（完成）
                </Button>
              </span>
            </Tooltip>
          }
        >
        {editing ? (
          <Space direction="vertical" size={16} style={{ width: '100%' }}>
            <Card size="small" title="基础信息">
              <Form form={basicForm} layout="vertical" onValuesChange={() => setDirty(true)}>
                <Row gutter={16}>
                  <Col xs={24} md={12}>
                    <Form.Item label="合同编号（自动生成，保存后不可变更）">
                      <Input value={basicForm.getFieldValue('code')} disabled />
                    </Form.Item>
                  </Col>
                  <Col xs={24} md={12}>
                    <Form.Item label="合同名称（自动生成：TMHB-XX-项目-物资-类型-供应商）">
                      <Input value={basicForm.getFieldValue('name')} disabled />
                    </Form.Item>
                  </Col>
                </Row>
                <Row gutter={16}>
                  <Col xs={24} md={8}>
                    {/* 需求 2.1：合同发布后（待签章/已签章）合同类型固化不可修改 */}
                    <Form.Item name="typeCode" label="合同类型" rules={[{ required: true }]}>
                      <DictSelect
                        typeCode="contract_type"
                        disabled={!!editing.status && editing.status !== 'DRAFT'}
                      />
                    </Form.Item>
                  </Col>
                  <Col xs={24} md={8}>
                    <Form.Item name="supplierId" label="供应商" rules={[{ required: true }]}>
                      <Select
                        showSearch
                        optionFilterProp="label"
                        options={suppliers.map((s: any) => ({ value: s.id, label: s.name }))}
                      />
                    </Form.Item>
                  </Col>
                  <Col xs={24} md={8}>
                    <Form.Item
                      name="materialDescription"
                      label="物资名称描述"
                      rules={[{ required: true }]}
                    >
                      <Input placeholder="如：步道砖、盲道砖" />
                    </Form.Item>
                  </Col>
                </Row>
                <Row gutter={16}>
                  <Col xs={24} md={8}>
                    <Form.Item
                      name="templateId"
                      label="合同模板"
                      rules={[{ required: true, message: '发布前必须选择模板' }]}
                    >
                      <Select
                        showSearch
                        optionFilterProp="label"
                        placeholder="请选择合同模板"
                        options={templates.map((t: any) => ({ value: t.id, label: t.name }))}
                      />
                    </Form.Item>
                  </Col>
                  <Col xs={24} md={8}>
                    <Form.Item
                      name="signDate"
                      label="签订日期"
                      extra="支持日期选择器或按 YYYY-MM-DD 手动输入"
                    >
                      <DateField format="YYYY-MM-DD" placeholder="yyyy-mm-dd" style={{ width: '100%' }} />
                    </Form.Item>
                  </Col>
                  <Col xs={24} md={8}>
                    <Form.Item
                      name="taxRatePct"
                      label="合同税率(%)"
                      extra="整个合同的统一税率（如 13 表示 13%）。保存后 Tab2 合同清单所有物料税率自动同步为该值（只读）"
                    >
                      <InputNumber style={{ width: '100%' }} min={0} max={100} precision={2} placeholder="如 13" />
                    </Form.Item>
                  </Col>
                </Row>
                {/* 条款选择（业务口径 2026-10-16）：Contract 本就有 4 个条款外键，
                    旧合同编辑页会填，新起草页此前没有入口 —— 不补的话合同模板里的
                    {{技术条款}} 等变量恒为空。同样"只选不录"，条款库维护在 /base/clause。 */}
                <ClauseSelectRow form={basicForm} />
              </Form>
            </Card>

            <Card size="small" title="物资清单">
              <Tabs
                activeKey={activeTab}
                onChange={setActiveTab}
                items={[
                  {
                    key: 'pool',
                    label: 'Tab1 · 物料编码清单',
                    children: (
                      <MaterialPoolTab
                        contractId={editing.id}
                        onChanged={() => setPreviewed(false)}
                      />
                    ),
                  },
                  {
                    key: 'items',
                    label: 'Tab2 · 合同清单',
                    children: (
                      <ContractItemTab
                        contractId={editing.id}
                        contractTaxPct={contractTaxPct}
                        onDirty={() => setPreviewed(false)}
                      />
                    ),
                  },
                ]}
              />
            </Card>
          </Space>
        ) : (
          <Spin />
        )}
        </EditorTabPage>
      )}

      {/* ==================== 合同正文预览（需求修正3：确认无误后发布才可用） ==================== */}
      <Modal
        title={`预览确认 · ${preview?.templateName || ''}`}
        open={previewOpen}
        onCancel={() => setPreviewOpen(false)}
        footer={[
          <Button key="back" onClick={() => setPreviewOpen(false)}>
            返回修改
          </Button>,
          <Button key="confirm" type="primary" icon={<CheckOutlined />} onClick={handlePreviewConfirm}>
            确认无误
          </Button>,
        ]}
        width={900}
        destroyOnHidden
      >
        <Alert
          type="info"
          showIcon
          style={{ marginBottom: 12 }}
          message="请核对合同完整内容；点击「确认无误」后「发布」按钮才可用。若返回修改合同内容，需重新预览确认。"
        />
        <div
          style={{ maxHeight: 520, overflow: 'auto', border: '1px solid var(--cms-hairline-soft)', padding: 16, background: 'var(--cms-paper)' }}
          dangerouslySetInnerHTML={{ __html: sanitizeHtml(preview?.html) }}
        />
      </Modal>
    </>
  );
}