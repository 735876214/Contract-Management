import { useEffect, useMemo, useState } from 'react';
import { formatNumber } from '@/utils/money';
import { calcAmount } from '@/utils/calcWasm';
import { formatAmount } from '@/utils/money';
import { formatMoney } from '@/utils/money';
import { withToken } from '../utils/download';
import { Card, Table, Button, Form, Input, Select, Space, Popconfirm, Row, Col, Alert, Statistic } from 'antd';
import { message } from '@/utils/antdStatic';
import { PlusOutlined, SearchOutlined, ExportOutlined } from '@ant-design/icons';
import dayjs from 'dayjs';
import { assetApi } from '@/api/modules';
import { supplierApi } from '@/api/business';
import { dictApi } from '@/api/dict';
import { useTable } from '@/hooks/useTable';
import { useEditorTab, useTabRefresh } from '@/hooks/useTabs';
import { useContainerWidth } from '@/hooks/useContainerWidth';
import { columnKeyOf, filterVisibleColumns, mobileHiddenColumns } from '@/utils/listColumns';
import { DictSelect, DictTag } from '@/components/DictSelect';
import { ImportButton } from '@/components/ImportButton';
import { Can } from '@/components/Can';
import { EditorTabPage } from '@/components/editor/EditorTabPage';
import { DateField, MoneyInput, QtyInput, TextArea } from '@/components/controls';
import { formatDayOrNull } from '@/utils/date';

const qty = (v: any) => formatNumber(v, 2);
/** 金额（未知 → `-`，不把「未填」显示成 0）；原实现 `¥${formatAmount(v)}` 在未填时会拼出 `¥-` */
const yuan = (v: any) => formatMoney(v);

/** 调入费/维保费行只填金额，不填数量 */
const isFeeSource = (code?: string) => code === 'TRANSFER_IN_FEE' || code === 'MAINTENANCE';

const STATUS_QTY_KEYS: [string, string][] = [
  ['inUseQty', '在用'],
  ['idleQty', '闲置'],
  ['scrapQty', '报废'],
  ['lostQty', '丢失'],
];

/** 列表与「新增/编辑」是同一路由的两种形态（`?editor=new|<id>`），见 `useEditorTab` 的注释 */
const LIST_PATH = '/daily/asset';

/**
 * 手机端（窄容器 <720px）默认列集（docs/09 §4 阶段 B）：
 * 29 列在手机上要横滑 10.5 屏，这里只留「日期 / 来源 / 名称 / 数量 / 总额 + 操作」。
 * 桌面列完全不变（本页无列设置，窄容器下总是用这套预设）。
 */
const MOBILE_DEFAULT_KEYS = ['date', 'sourceCode', 'name', 'qty', 'totalAmount', 'op'];

export function Assets() {
  const [suppliers, setSuppliers] = useState<any[]>([]);
  const [units, setUnits] = useState<any[]>([]);

  useEffect(() => {
    supplierApi.options().then((res: any) => setSuppliers(res || []));
    dictApi.options('measurement_unit').then((res: any) => setUnits(res || []));
  }, []);

  const editorTab = useEditorTab(LIST_PATH);
  if (editorTab.isEditor) {
    return <AssetEditor suppliers={suppliers} units={units} seed={editorTab.seed} />;
  }
  return <AssetList suppliers={suppliers} units={units} />;
}

function AssetList({ suppliers, units }: { suppliers: any[]; units: any[] }) {
  const editorTab = useEditorTab(LIST_PATH);
  const tabRefresh = useTabRefresh(LIST_PATH);
  const { ref: cqRef, size: containerSize } = useContainerWidth<HTMLDivElement>();
  const { loading, list, pagination, search, reload } = useTable<any>((p) => assetApi.list(p));

  // 编辑器标签保存后 bump 令牌 → 本（被缓存的）列表标签重新取数
  useEffect(() => {
    if (tabRefresh) reload();
  }, [tabRefresh, reload]);

  /** 物资进出场汇总（只做物资；费用行单独统计，2026-10-18） */
  const [flow, setFlow] = useState<any>(null);
  useEffect(() => {
    assetApi
      .flowSummary()
      .then((res: any) => setFlow(res))
      .catch(() => {});
  }, [tabRefresh]);

  const columns: any[] = [
    { title: '序号', key: 'index', width: 70, fixed: 'left', render: (_: any, __: any, i: number) => (pagination.current - 1) * pagination.pageSize + i + 1 },
    { title: '日期', dataIndex: 'date', width: 110, fixed: 'left', render: (v: any) => (v ? String(v).slice(0, 10) : '-') },
    { title: '来源', dataIndex: 'sourceCode', width: 110, fixed: 'left', render: (v: any) => <DictTag typeCode="asset_ledger_source" value={v} /> },
    { title: '资产类别（一级）', dataIndex: 'categoryL1Code', width: 140, render: (v: any) => <DictTag typeCode="asset_category_l1" value={v} /> },
    { title: '资产类别（重点关注）', dataIndex: 'categoryFocusCode', width: 160, render: (v: any) => <DictTag typeCode="asset_category_focus" value={v} /> },
    { title: '资产名称', dataIndex: 'name', width: 140 },
    { title: '规格型号', dataIndex: 'spec', width: 150 },
    { title: '单位', dataIndex: 'unit', width: 70, render: (v: any) => units.find((u) => u.value === v)?.label || v || '-' },
    { title: '进/出场数量', dataIndex: 'qty', width: 110, align: 'right' as const, render: qty },
    { title: '进/出场单价', dataIndex: 'price', width: 110, align: 'right' as const, render: (v: any) => formatAmount(v) },
    { title: '进/出场总额（现值）', dataIndex: 'totalAmount', width: 160, align: 'right' as const, render: (v: any) => formatAmount(v) },
    { title: '供应单位', dataIndex: 'supplierId', width: 160, render: (v: any) => suppliers.find((s) => s.id === v)?.name || '-' },
    { title: '领用单位/部门', dataIndex: 'receiveUnit', width: 140 },
    { title: '责任人', dataIndex: 'responsible', width: 90 },
    ...STATUS_QTY_KEYS.flatMap(([k, label]) => [
      { title: label, dataIndex: k, width: 80, align: 'right' as const, render: qty },
      { title: `${label}金额`, dataIndex: `${k.slice(0, -3)}Amount`, width: 110, align: 'right' as const, render: (v: any) => formatAmount(v) },
    ]),
    { title: '备注', dataIndex: 'remark', width: 150 },
    { title: '周转次数', dataIndex: 'turnoverCount', width: 90, align: 'right' as const, render: qty },
    { title: '原值单价', dataIndex: 'originalPrice', width: 100, align: 'right' as const, render: (v: any) => formatAmount(v) },
    { title: '原值总额', dataIndex: 'originalTotal', width: 110, align: 'right' as const, render: (v: any) => formatAmount(v) },
    { title: '调出进场单价', dataIndex: 'transferOutPrice', width: 130, align: 'right' as const, render: (v: any) => formatAmount(v) },
    { title: '调出进场金额', dataIndex: 'transferOutAmount', width: 130, align: 'right' as const, render: (v: any) => formatAmount(v) },
    {
      title: '操作',
      key: 'op',
      width: 130,
      fixed: 'right' as const,
      render: (_: any, row: any) => (
        <Can code="asset:edit">
          <Space size={4}>
            <Button type="link" size="small" onClick={() => editorTab.openEdit(row.id, row)}>编辑</Button>
            <Popconfirm title="确认删除？" onConfirm={async () => { await assetApi.remove(row.id); message.success('已删除'); reload(); }}>
              <Button type="link" size="small" danger>删除</Button>
            </Popconfirm>
          </Space>
        </Can>
      ),
    },
  ];

  const mobileHidden = mobileHiddenColumns(columns.map(columnKeyOf).filter(Boolean), MOBILE_DEFAULT_KEYS);
  const visibleColumns = containerSize.isNarrow ? filterVisibleColumns(columns, mobileHidden) : columns;

  return (
    <div ref={cqRef} className="cq">
    <Card title="资产管理台账">
      <Alert
        type="info"
        showIcon
        style={{ marginBottom: 16 }}
        message="进/出场总额 = 数量 × 单价 自动计算；在用/闲置/报废/丢失数量之和应等于进/出场数量；「调入费/维保费」行只填单价（金额），不填数量。"
      />
      <Row gutter={[12, 12]} style={{ marginBottom: 16 }}>
        <Col xs={24} md={8}>
          <Card size="small">
            <Statistic
              title="进场（采购 / 调入）"
              value={(flow?.inQty ?? undefined) as any}
              formatter={(v) => qty(v)}
              suffix={<span style={{ fontSize: 12 }}>数量 · 金额 {yuan(flow?.inAmount)}</span>}
            />
          </Card>
        </Col>
        <Col xs={24} md={8}>
          <Card size="small">
            <Statistic
              title="出场（调出 / 处置）"
              value={(flow?.outQty ?? undefined) as any}
              formatter={(v) => qty(v)}
              suffix={<span style={{ fontSize: 12 }}>数量 · 金额 {yuan(flow?.outAmount)}</span>}
            />
          </Card>
        </Col>
        <Col xs={24} md={8}>
          <Card size="small">
            <Statistic title="费用（调入费 / 维保费）" value={yuan(flow?.feeAmount)} />
          </Card>
        </Col>
      </Row>
      <Form layout="inline" style={{ marginBottom: 16, rowGap: 8 }} onFinish={(v) => search(v)}>
        <Form.Item name="keyword"><Input placeholder="名称/规格/领用单位" allowClear /></Form.Item>
        <Form.Item name="direction">
          <Select
            placeholder="进出场方向"
            allowClear
            style={{ width: 140 }}
            options={[
              { value: 'IN', label: '进场（采购/调入）' },
              { value: 'OUT', label: '出场（调出/处置）' },
              { value: 'FEE', label: '费用行' },
            ]}
          />
        </Form.Item>
        <Form.Item name="sourceCode"><DictSelect typeCode="asset_ledger_source" placeholder="来源" /></Form.Item>
        <Form.Item name="categoryL1Code"><DictSelect typeCode="asset_category_l1" placeholder="资产类别（一级）" /></Form.Item>
        <Form.Item name="categoryFocusCode"><DictSelect typeCode="asset_category_focus" placeholder="重点关注类别" /></Form.Item>
        <Form.Item><Button type="primary" htmlType="submit" icon={<SearchOutlined />}>查询</Button></Form.Item>
      </Form>

      <div style={{ marginBottom: 16, textAlign: 'right' }}>
        <Space>
          <Can code="asset:edit">
            <ImportButton moduleName="资产管理台账" templateUrl={assetApi.templateUrl()} uploadUrl={assetApi.importUrl()} validateUrl={assetApi.validateUrl()} onDone={reload} />
          </Can>
          <Button icon={<ExportOutlined />} onClick={() => window.open(withToken(assetApi.exportUrl()))}>导出</Button>
          <Can code="asset:edit">
            <Button type="primary" icon={<PlusOutlined />} onClick={() => editorTab.openCreate()}>新增台账</Button>
          </Can>
        </Space>
      </div>

      <Table
        rowKey="id"
        loading={loading}
        dataSource={list}
        pagination={pagination}
        scroll={{ x: 2600 }}
        columns={visibleColumns}
      />
    </Card>
    </div>
  );
}

function AssetEditor({ suppliers, units, seed }: { suppliers: any[]; units: any[]; seed: unknown }) {
  const [form] = Form.useForm();
  const [saving, setSaving] = useState(false);
  const [dirty, setDirty] = useState(false);
  /** 列表页递过来的整行；`undefined` = 新增（其表单正文 `AssetForm` 原样复用，字段未动） */
  const editing = seed as any | undefined;

  useEffect(() => {
    if (editing) {
      form.setFieldsValue({ ...editing, date: editing.date ? dayjs(editing.date) : null });
    } else {
      form.resetFields();
      form.setFieldsValue({ date: dayjs() });
    }
    setDirty(false);
    // 仅在换记录时回填（form 实例稳定）
  }, [editing, form]);

  const submit = async () => {
    const v = await form.validateFields();
    const payload = { ...v, date:formatDayOrNull(v.date) };
    setSaving(true);
    try {
      if (editing) await assetApi.update(editing.id, { ...payload, version: editing.version });
      else await assetApi.create(payload);
      message.success('保存成功');
    } finally {
      setSaving(false);
    }
  };

  return (
    <EditorTabPage
      listPath={LIST_PATH}
      title={editing ? '编辑资产台账' : '新增资产台账'}
      saving={saving}
      dirty={dirty}
      onSave={submit}
    >
      <AssetForm form={form} suppliers={suppliers} units={units} onDirty={() => setDirty(true)} />
    </EditorTabPage>
  );
}

function AssetForm({
  form,
  suppliers,
  units,
  onDirty,
}: {
  form: any;
  suppliers: any[];
  units: any[];
  onDirty?: () => void;
}) {
  const sourceCode = Form.useWatch('sourceCode', form);
  const feeMode = isFeeSource(sourceCode);
  // 数量/单价联动展示各项金额
  const qtyV = Form.useWatch('qty', form);
  const priceV = Form.useWatch('price', form);
  const inUseQtyV = Form.useWatch('inUseQty', form);
  const idleQtyV = Form.useWatch('idleQty', form);
  const scrapQtyV = Form.useWatch('scrapQty', form);
  const lostQtyV = Form.useWatch('lostQty', form);
  const derived = useMemo(() => {
    const q = Number(qtyV);
    const total = qtyV != null && priceV != null ? calcAmount(qtyV, priceV, 2) : null;
    const statusVals = [inUseQtyV, idleQtyV, scrapQtyV, lostQtyV];
    const hasStatusQty = statusVals.some((v) => v != null && v !== '');
    const statusTotal = statusVals.reduce<number>((s, n) => s + (Number(n) || 0), 0);
    return {
      total: total != null ? total.toFixed(2) : null,
      mismatch: hasStatusQty && q > 0 && Math.abs(statusTotal - q) > 0.0001 ? statusTotal : null,
    };
  }, [qtyV, priceV, inUseQtyV, idleQtyV, scrapQtyV, lostQtyV]);

  const qtyRules = feeMode ? [] : [{ required: true, message: '请填写数量' }];

  return (
    <Form form={form} layout="vertical" onValuesChange={onDirty}>
      <Row gutter={16}>
        <Col xs={24} md={6}>
          <Form.Item name="date" label="日期" rules={[{ required: true }]}><DateField format="YYYY-MM-DD" style={{ width: '100%' }} /></Form.Item>
        </Col>
        <Col xs={24} md={6}>
          <Form.Item name="sourceCode" label="来源" rules={[{ required: true }]}><DictSelect typeCode="asset_ledger_source" /></Form.Item>
        </Col>
        <Col xs={24} md={6}>
          <Form.Item name="categoryL1Code" label="资产类别（一级）" rules={[{ required: true }]}><DictSelect typeCode="asset_category_l1" /></Form.Item>
        </Col>
        <Col xs={24} md={6}>
          <Form.Item name="categoryFocusCode" label="资产类别（重点关注）"><DictSelect typeCode="asset_category_focus" /></Form.Item>
        </Col>
        <Col xs={24} md={6}>
          <Form.Item name="name" label="资产名称" rules={[{ required: true }]}><Input /></Form.Item>
        </Col>
        <Col xs={24} md={6}>
          <Form.Item name="spec" label="规格型号"><Input /></Form.Item>
        </Col>
        <Col xs={24} md={6}>
          {/* 需求 2.3.2：资产台账计量单位自动继承物资基础库，不可手动修改 */}
          <Form.Item name="unit" label="单位" extra="自动继承物资基础库，不可修改">
            <Select
              disabled
              placeholder="自动继承"
              options={units.map((u) => ({ value: u.value, label: u.label }))}
            />
          </Form.Item>
        </Col>
        <Col xs={24} md={6}>
          <Form.Item name="qty" label={feeMode ? '数量（该来源无需填写）' : '进/出场数量'} rules={qtyRules} tooltip="负数表示退货/调出冲减">
            <MoneyInput disabled={feeMode} style={{ width: '100%' }} />
          </Form.Item>
        </Col>
        <Col xs={24} md={6}>
          <Form.Item name="price" label={feeMode ? '金额' : '进/出场单价'} rules={[{ required: true, message: '请填写金额' }]}>
            <MoneyInput min={0} style={{ width: '100%' }} />
          </Form.Item>
        </Col>
        <Col xs={24} md={6}>
          <Form.Item label="进/出场总额（自动）">
            <Input value={derived.total != null ? `¥${derived.total}` : ''} disabled placeholder="数量 × 单价" />
          </Form.Item>
        </Col>
        <Col xs={24} md={12}>
          <Form.Item name="supplierId" label="供应单位">
            <Select showSearch optionFilterProp="label" allowClear placeholder="供应商" options={suppliers.map((s) => ({ value: s.id, label: s.name }))} />
          </Form.Item>
        </Col>
        <Col xs={24} md={6}>
          <Form.Item name="receiveUnit" label="领用单位/部门"><Input /></Form.Item>
        </Col>
        <Col xs={24} md={6}>
          <Form.Item name="responsible" label="责任人"><Input /></Form.Item>
        </Col>
        {STATUS_QTY_KEYS.map(([k, label]) => (
          <Col xs={12} md={6} key={k}>
            <Form.Item name={k} label={`${label}数量`} rules={feeMode ? [] : [{ required: true, message: `请填写${label}数量` }]}>
              <MoneyInput
                style={{ width: '100%' }}
                precision={2}
                disabled={feeMode}
              />
            </Form.Item>
          </Col>
        ))}
        {derived.mismatch != null && (
          <Col xs={24}>
            <Alert type="error" showIcon message={`在用/闲置/报废/丢失数量合计（${derived.mismatch}）不等于进/出场数量（${Number(qtyV)}），请核对。`} />
          </Col>
        )}
        <Col xs={24} md={6}>
          <Form.Item name="turnoverCount" label="周转次数（含本次）"><QtyInput min={0} style={{ width: '100%' }} /></Form.Item>
        </Col>
        <Col xs={24} md={6}>
          <Form.Item name="originalPrice" label="原值单价"><MoneyInput min={0} style={{ width: '100%' }} /></Form.Item>
        </Col>
        <Col xs={24} md={6}>
          <Form.Item name="transferOutPrice" label="调出物资本项目进场时单价"><MoneyInput min={0} style={{ width: '100%' }} /></Form.Item>
        </Col>
        <Col xs={24}>
          <Form.Item name="remark" label="备注"><TextArea rows={2} style={{ width: '100%' }} /></Form.Item>
        </Col>
      </Row>
    </Form>
  );
}