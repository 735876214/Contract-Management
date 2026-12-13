import { useEffect, useState } from 'react';
import { withToken } from '../utils/download';
import { Card, Table, Button, Form, Input, Space, Modal, Popconfirm, Tag, Descriptions, Select } from 'antd';
import { message } from '@/utils/antdStatic';
import { PlusOutlined, SearchOutlined, ExportOutlined } from '@ant-design/icons';
import { supplierApi } from '@/api/business';
import { useTable } from '@/hooks/useTable';
import { useEditorTab, useTabRefresh } from '@/hooks/useTabs';
import { usePermission } from '@/hooks/usePermission';
import { useContainerWidth } from '@/hooks/useContainerWidth';
import { EditorTabPage } from '@/components/editor/EditorTabPage';
import { ImportButton } from '@/components/ImportButton';
import { Can } from '@/components/Can';
import { TextArea } from '@/components/controls';

const FIELDS = [
  ['legalPerson', '法人姓名'],
  ['legalPhone', '法人电话'],
  ['contractAuthPerson', '合同授权人姓名'],
  ['contractAuthPhone', '合同授权人电话'],
  ['contractAuthIdNo', '合同授权人身份证号'],
  ['contactName', '联系人姓名'],
  ['contactPhone', '联系人电话'],
  ['contactEmail', '联系人邮箱'],
  ['bankName', '银行名称'],
  ['bankAccount', '银行账号'],
  ['address', '公司地址'],
] as const;

/** 列表与「新增/编辑」是同一路由的两种形态（`?editor=new|<id>`），见 useEditorTab 注释 */
const LIST_PATH = '/base/supplier';

export function Suppliers() {
  const editorTab = useEditorTab(LIST_PATH);
  if (editorTab.isEditor) {
    return <SupplierEditor seed={editorTab.seed} />;
  }
  return <SupplierList />;
}

function SupplierList() {
  const editorTab = useEditorTab(LIST_PATH);
  const tabRefresh = useTabRefresh(LIST_PATH);
  const canEdit = usePermission('supplier:edit');
  const { loading, list, search, reload, pagination } = useTable<any>((p) => supplierApi.list(p));

  // 编辑器标签保存后 bump 令牌 → 本（被缓存的）列表标签重新取数
  useEffect(() => {
    if (tabRefresh) reload();
  }, [tabRefresh, reload]);

  const [detail, setDetail] = useState<any>(null);

  return (
    <Card
      title="供应商库"
      extra={
        <Space>
          <Can code="supplier:edit">
            <ImportButton moduleName="供应商信息" templateUrl={supplierApi.templateUrl()} uploadUrl={supplierApi.importUrl()} validateUrl={supplierApi.validateUrl()} onDone={reload} />
          </Can>
          <Button icon={<ExportOutlined />} onClick={() => window.open(withToken(supplierApi.exportUrl()))}>导出</Button>
          <Can code="supplier:edit">
            <Button type="primary" icon={<PlusOutlined />} onClick={() => editorTab.openCreate()}>
              新增供应商
            </Button>
          </Can>
        </Space>
      }
    >
      <Form layout="inline" style={{ marginBottom: 16, rowGap: 8 }} onFinish={(v) => search(v)}>
        <Form.Item name="keyword"><Input placeholder="名称/法人/联系人" allowClear prefix={<SearchOutlined />} /></Form.Item>
        <Form.Item name="status">
          <Select
            allowClear
            placeholder="状态"
            style={{ width: 140 }}
            options={[{ value: 1, label: '启用' }, { value: 0, label: '停用' }]}
          />
        </Form.Item>
        <Form.Item><Button type="primary" htmlType="submit">查询</Button></Form.Item>
      </Form>

      <Table
        rowKey="id"
        loading={loading}
        dataSource={list}
        pagination={pagination}
        scroll={{ x: 1600 }}
        columns={[
          { title: '供应商名称', dataIndex: 'name', width: 240, fixed: 'left' },
          { title: '法人姓名', dataIndex: 'legalPerson', width: 110 },
          { title: '法人电话', dataIndex: 'legalPhone', width: 130 },
          { title: '合同授权人', dataIndex: 'contractAuthPerson', width: 130 },
          { title: '授权人电话', dataIndex: 'contractAuthPhone', width: 130 },
          { title: '联系人', dataIndex: 'contactName', width: 110 },
          { title: '联系人电话', dataIndex: 'contactPhone', width: 130 },
          { title: '银行名称', dataIndex: 'bankName', width: 200 },
          { title: '银行账号', dataIndex: 'bankAccount', width: 200 },
          {
            title: '状态',
            dataIndex: 'status',
            width: 90,
            render: (s) => (s === 1 ? <Tag color="green">启用</Tag> : <Tag>停用</Tag>),
          },
          { title: '引用合同', dataIndex: 'contractCount', width: 100 },
          {
            title: '操作',
            width: 220,
            fixed: 'right',
            render: (_, row) =>
              canEdit ? (
                <Space size={4}>
                  <Button type="link" size="small" onClick={() => editorTab.openEdit(row.id, row)}>编辑</Button>
                  <Button type="link" size="small" onClick={async () => { await supplierApi.toggle(row.id); reload(); }}>
                    {row.status === 1 ? '停用' : '启用'}
                  </Button>
                  <Popconfirm title="被合同引用时不可删除" onConfirm={async () => { await supplierApi.remove(row.id); message.success('已删除'); reload(); }}>
                    <Button type="link" size="small" danger>删除</Button>
                  </Popconfirm>
                </Space>
              ) : null,
          },
        ]}
      />

      {/* 详情弹窗（查看，不是编辑）；列数按弹窗容器宽度降级 */}
      <Modal title="供应商详情" width={520} centered open={!!detail} onCancel={() => setDetail(null)} footer={null}>
        <SupplierDetailBody detail={detail} />
      </Modal>
    </Card>
  );
}

function SupplierDetailBody({ detail }: { detail: any }) {
  const { ref, size } = useContainerWidth<HTMLDivElement>();
  return (
    <div ref={ref} className="cq">
      <Descriptions column={size.isNarrow ? 1 : 2} size="small" bordered>
        <Descriptions.Item label="供应商名称">{detail?.name}</Descriptions.Item>
        {FIELDS.map(([key, label]) => (
          <Descriptions.Item key={key} label={label}>{detail?.[key] || '-'}</Descriptions.Item>
        ))}
        <Descriptions.Item label="备注">{detail?.remark || '-'}</Descriptions.Item>
      </Descriptions>
    </div>
  );
}

function SupplierEditor({ seed }: { seed: unknown }) {
  const editorTab = useEditorTab(LIST_PATH);
  const [form] = Form.useForm();
  const [saving, setSaving] = useState(false);
  const [dirty, setDirty] = useState(false);
  const editing = seed as any | undefined;

  useEffect(() => {
    form.resetFields();
    if (editing) form.setFieldsValue(editing);
    setDirty(false);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [editing]);

  const submit = async () => {
    const values = await form.validateFields();
    setSaving(true);
    try {
      // 乐观锁：编辑态必须回传 version，否则后端 assertVersion 抛 409
      if (editing) await supplierApi.update(editing.id, { ...values, version: (editing as any).version });
      else await supplierApi.create(values);
      message.success('保存成功');
      editorTab.closeEditor();
    } finally {
      setSaving(false);
    }
  };

  return (
    <EditorTabPage
      listPath={LIST_PATH}
      title={editing ? '编辑供应商' : '新增供应商'}
      saving={saving}
      dirty={dirty}
      onSave={submit}
    >
      <Form form={form} layout="vertical" onValuesChange={() => setDirty(true)}>
        <Form.Item name="name" label="供应商名称（系统内唯一）" rules={[{ required: true }]}><Input /></Form.Item>
        {FIELDS.map(([key, label]) => (
          <Form.Item key={key} name={key} label={label}><Input /></Form.Item>
        ))}
        <Form.Item name="remark" label="备注"><TextArea rows={2} style={{ width: '100%' }} /></Form.Item>
      </Form>
    </EditorTabPage>
  );
}
