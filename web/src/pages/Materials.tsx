import { useEffect, useState } from 'react';
import { withToken } from '../utils/download';
import { Card, Table, Button, Form, Input, Space, Popconfirm, Tag, Select, Radio } from 'antd';
import { message } from '@/utils/antdStatic';
import { PlusOutlined, SearchOutlined, ExportOutlined, StopOutlined, CheckCircleOutlined, LockOutlined } from '@ant-design/icons';
import { materialApi } from '@/api/modules';
import { dictApi } from '@/api/dict';
import { useTable } from '@/hooks/useTable';
import { useEditorTab, useTabRefresh } from '@/hooks/useTabs';
import { usePermission } from '@/hooks/usePermission';
import { EditorTabPage } from '@/components/editor/EditorTabPage';
import { ImportButton } from '@/components/ImportButton';
import { Can } from '@/components/Can';
import { TextArea } from '@/components/controls';

const YES_NO = [
  { label: '是', value: true },
  { label: '否', value: false },
];

/** 列表与「新增/编辑」是同一路由的两种形态（`?editor=new|<id>`） */
const LIST_PATH = '/base/material';

export function Materials() {
  const editorTab = useEditorTab(LIST_PATH);
  if (editorTab.isEditor) {
    return <MaterialEditor seed={editorTab.seed} />;
  }
  return <MaterialList />;
}

function MaterialList() {
  const editorTab = useEditorTab(LIST_PATH);
  const tabRefresh = useTabRefresh(LIST_PATH);
  const { loading, list, search, reload, pagination } = useTable<any>((p) => materialApi.list(p));
  const canEdit = usePermission('material:edit');
  // 物资一二级分类（需求 2.2）：一级 material_category、二级 material_type（extField1 关联一级 code）
  const [catL1, setCatL1] = useState<any[]>([]);
  const [catL2, setCatL2] = useState<any[]>([]);

  useEffect(() => {
    dictApi.options('material_category').then((r) => setCatL1(r || [])).catch(() => undefined);
    dictApi.options('material_type').then((r) => setCatL2(r || [])).catch(() => undefined);
  }, []);

  // 编辑器标签保存后 bump 令牌 → 本（被缓存的）列表标签重新取数
  useEffect(() => {
    if (tabRefresh) reload();
  }, [tabRefresh, reload]);

  return (
    <Card
      title="物资基础库"
      extra={
        <Space>
          <Can code="material:edit">
            <ImportButton moduleName="物资基础库" templateUrl={materialApi.templateUrl()} uploadUrl={materialApi.importUrl()} validateUrl={materialApi.validateUrl()} onDone={reload} />
          </Can>
          <Button icon={<ExportOutlined />} onClick={() => window.open(withToken(materialApi.exportUrl()))}>导出</Button>
          <Can code="material:edit">
            <Button type="primary" icon={<PlusOutlined />} onClick={() => editorTab.openCreate()}>新增物资</Button>
          </Can>
        </Space>
      }
    >
      <Form layout="inline" style={{ marginBottom: 16, rowGap: 8 }} onFinish={(v) => search(v)}>
        <Form.Item name="keyword">
          <Input placeholder="物资名称/规格/MDM/DSC编码" allowClear prefix={<SearchOutlined />} style={{ width: 260 }} />
        </Form.Item>
        <Form.Item name="categoryLevel1">
          <Select
            allowClear
            placeholder="一级分类"
            style={{ width: 140 }}
            options={catL1.map((i: any) => ({ value: i.label ?? i.name, label: i.label ?? i.name }))}
          />
        </Form.Item>
        <Form.Item name="categoryLevel2">
          <Select
            allowClear
            placeholder="二级分类"
            style={{ width: 160 }}
            options={catL2.map((i: any) => ({ value: i.label ?? i.name, label: i.label ?? i.name }))}
          />
        </Form.Item>
        <Form.Item><Button type="primary" htmlType="submit">查询</Button></Form.Item>
      </Form>

      <Table
        rowKey="id"
        loading={loading}
        dataSource={list}
        pagination={pagination}
        scroll={{ x: 1450 }}
        columns={[
          { title: '物资名称', dataIndex: 'name', width: 220, render: (v, row) => (
            <Space>{v}{row.status === 0 && <Tag color="default">已停用</Tag>}</Space>
          ) },
          { title: '规格型号', dataIndex: 'spec', width: 180 },
          { title: '一级分类', dataIndex: 'categoryLevel1', width: 130, render: (v) => v || '-' },
          { title: '二级分类', dataIndex: 'categoryLevel2', width: 130, render: (v) => v || '-' },
          { title: '计量单位', dataIndex: 'unit', width: 110, render: (v) => v || '-' },
          {
            title: '是否资产',
            dataIndex: 'isAsset',
            width: 100,
            render: (v) => (v ? <Tag color="blue">是</Tag> : <Tag>否</Tag>),
          },
          {
            title: '是否安全物资',
            dataIndex: 'isSafetyMaterial',
            width: 130,
            render: (v) => (v ? <Tag color="green">是</Tag> : <Tag>否</Tag>),
          },
          { title: 'MDM编码', dataIndex: 'mdmCode', width: 160, render: (v) => v || '-' },
          { title: 'DSC编码', dataIndex: 'dscCode', width: 160, render: (v) => v || '-' },
          { title: '被引用次数', dataIndex: 'refCount', width: 110, render: (v) => (v > 0 ? <Tag color="blue">{v} 条</Tag> : '-') },
          { title: '备注', dataIndex: 'remark', width: 200, ellipsis: true, render: (v) => v || '-' },
          {
            title: '操作',
            width: 220,
            fixed: 'right',
            render: (_, row) =>
              canEdit ? (
                <Space size={4}>
                  <Button type="link" size="small" onClick={() => editorTab.openEdit(row.id, row)}>编辑</Button>
                  <Popconfirm
                    title={row.refCount > 0 ? `该物资已被 ${row.refCount} 条合同清单引用，删除会破坏历史合同数据，建议改为停用。仍要删除吗？` : '确认删除该物资？'}
                    okButtonProps={{ danger: row.refCount > 0 }}
                    onConfirm={async () => {
                      try {
                        await materialApi.remove(row.id);
                        message.success('已删除');
                        reload();
                      } catch { /* 后端已提示引用阻止 */ }
                    }}
                  >
                    <Button type="link" size="small" danger>删除</Button>
                  </Popconfirm>
                  <Button
                    type="link"
                    size="small"
                    icon={row.status === 1 ? <StopOutlined /> : <CheckCircleOutlined />}
                    onClick={async () => {
                      await materialApi.toggle(row.id);
                      message.success(row.status === 1 ? '已停用（历史合同数据保留）' : '已启用');
                      reload();
                    }}
                  >
                    {row.status === 1 ? '停用' : '启用'}
                  </Button>
                </Space>
              ) : null,
          },
        ]}
      />
    </Card>
  );
}

function MaterialEditor({ seed }: { seed: unknown }) {
  const editorTab = useEditorTab(LIST_PATH);
  const [form] = Form.useForm();
  const [saving, setSaving] = useState(false);
  const [dirty, setDirty] = useState(false);
  const editing = seed as any | undefined;
  // 物资一二级分类（需求 2.2）
  const [catL1, setCatL1] = useState<any[]>([]);
  const [catL2, setCatL2] = useState<any[]>([]);
  // 需求 2.3.1：计量单位只能取自字典「measurement_unit」
  const [units, setUnits] = useState<any[]>([]);
  const watchCatL1 = Form.useWatch('categoryLevel1', form);
  // 需求 2.3.1：计量单位创建后不可修改
  const unitLocked = !!editing?.unit;

  useEffect(() => {
    dictApi.options('material_category').then((r) => setCatL1(r || [])).catch(() => undefined);
    dictApi.options('material_type').then((r) => setCatL2(r || [])).catch(() => undefined);
    dictApi.options('measurement_unit').then((r) => setUnits(r || [])).catch(() => undefined);
  }, []);

  useEffect(() => {
    form.resetFields();
    // 需求 2.1.1：两个属性必填，默认「否」
    if (editing) form.setFieldsValue(editing);
    else form.setFieldsValue({ isAsset: false, isSafetyMaterial: false });
    setDirty(false);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [editing]);

  // 二级分类按所选一级过滤（extField1 === 一级 value）；未选一级时展示全部
  const l2Options = catL2
    .filter((i: any) => !watchCatL1 || !i.extField1 || i.extField1 === catL1.find((x: any) => x.label === watchCatL1)?.value)
    .map((i: any) => ({ value: i.label ?? i.name, label: i.label ?? i.name }));

  const submit = async () => {
    const values = await form.validateFields();
    setSaving(true);
    try {
      if (editing) await materialApi.update(editing.id, { ...values, version: editing.version });
      else await materialApi.create(values);
      message.success('保存成功');
      editorTab.closeEditor();
    } finally {
      setSaving(false);
    }
  };

  return (
    <EditorTabPage
      listPath={LIST_PATH}
      title={editing ? '编辑物资' : '新增物资'}
      saving={saving}
      dirty={dirty}
      onSave={submit}
    >
      <Form form={form} layout="vertical" onValuesChange={() => setDirty(true)}>
        <Form.Item name="name" label="物资名称" rules={[{ required: true, message: '请输入物资名称' }]}>
          <Input placeholder="如：螺纹钢" />
        </Form.Item>
        <Form.Item name="spec" label="规格型号" rules={[{ required: true, message: '请输入规格型号' }]}>
          <Input placeholder="如：HRB400E Φ12" />
        </Form.Item>
        <Form.Item name="categoryLevel1" label="一级分类">
          <Select
            allowClear
            placeholder="请选择一级分类"
            options={catL1.map((i: any) => ({ value: i.label ?? i.name, label: i.label ?? i.name }))}
            onChange={() => form.setFieldValue('categoryLevel2', undefined)}
          />
        </Form.Item>
        <Form.Item name="categoryLevel2" label="二级分类">
          <Select allowClear placeholder="请选择二级分类" options={l2Options} />
        </Form.Item>
        {/* 需求 2.3.1：计量单位只能从字典选择；创建后不可修改 */}
        <Form.Item
          name="unit"
          label="计量单位"
          rules={[{ required: true, message: '请选择计量单位' }]}
          extra={unitLocked ? '计量单位创建后不可修改；如需新单位请先在【系统管理 → 字典管理】中添加' : '只能从字典「计量单位」中选择'}
        >
          <Select
            showSearch
            optionFilterProp="label"
            disabled={unitLocked}
            placeholder="请选择计量单位"
            options={units.map((u) => ({ value: u.label, label: u.label }))}
            notFoundContent="字典中暂无计量单位，请先在【系统管理 → 字典管理】中添加"
            suffixIcon={unitLocked ? <LockOutlined /> : undefined}
          />
        </Form.Item>
        {/* 需求 2.1.1：是否资产 / 是否安全物资 由物资基础库统一维护（必填） */}
        <Form.Item name="isAsset" label="是否资产" rules={[{ required: true, message: '请选择是否资产' }]}>
          <Radio.Group options={YES_NO} optionType="button" buttonStyle="solid" />
        </Form.Item>
        <Form.Item
          name="isSafetyMaterial"
          label="是否安全物资"
          rules={[{ required: true, message: '请选择是否安全物资' }]}
        >
          <Radio.Group options={YES_NO} optionType="button" buttonStyle="solid" />
        </Form.Item>
        <Form.Item name="mdmCode" label="MDM编码（可空）"><Input /></Form.Item>
        <Form.Item name="dscCode" label="DSC编码（可空）"><Input /></Form.Item>
        <Form.Item name="remark" label="备注"><TextArea rows={2} style={{ width: '100%' }} /></Form.Item>
      </Form>
    </EditorTabPage>
  );
}
