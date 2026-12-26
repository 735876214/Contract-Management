import { useCallback, useEffect, useMemo, useState } from 'react';
import { withToken } from '../utils/download';
import { Row, Col, Card, Table, Button, Input, Space, Modal, Form, Tag, Popconfirm, InputNumber, Select, Tooltip, Descriptions } from 'antd';
import { message, modal } from '@/utils/antdStatic';
import { PlusOutlined, ExportOutlined, ImportOutlined, ReloadOutlined, ArrowLeftOutlined } from '@ant-design/icons';
import { dictApi } from '@/api/dict';
import { useDictStore } from '@/store/dict';
import { useContainerWidth } from '@/hooks/useContainerWidth';
import { usePermission } from '@/hooks/usePermission';
import { Can } from '@/components/Can';
import { TextArea } from '@/components/controls';

const COLORS = ['blue', 'green', 'red', 'orange', 'gold', 'cyan', 'purple', 'magenta', 'volcano', 'geekblue', 'default'];

export function Dict() {
  /** 字典写入：后端是 `dict:edit` **或** `system:config` 任一即可（OR 语义，见 dict.controller） */
  const canEdit = usePermission(['dict:edit', 'system:config']);
  const [types, setTypes] = useState<any[]>([]);
  const [typeKeyword, setTypeKeyword] = useState('');
  const [currentType, setCurrentType] = useState<any>(null);
  const [items, setItems] = useState<any[]>([]);
  const [loading, setLoading] = useState(false);
  const [typeModal, setTypeModal] = useState(false);
  const [itemModal, setItemModal] = useState(false);
  const [saving, setSaving] = useState(false);
  const [editingItem, setEditingItem] = useState<any>(null);
  const [editingType, setEditingType] = useState<any>(null);
  const [typeForm] = Form.useForm();
  const [itemForm] = Form.useForm();
  const invalidate = useDictStore((s) => s.invalidate);
  /**
   * 窄容器主从降级：`xs=24` 会让「类型列表」与「字典项」上下堆叠，
   * 选一个类型后要往下滚很久才看得到明细（375px 实测：列表高约 1.5 屏）。
   * 窄容器改成「列表 → 点进明细」单栏切换，宽容器两栏并存不受影响。
   * 判定用**容器宽度**（`useContainerWidth`，行内注释见 DESIGN.md §10.2）——
   * 视口值只归页面外壳使用，本页两栏形态由自己所在容器决定。
   */
  const { ref: cqRef, size: containerSize } = useContainerWidth<HTMLDivElement>();
  const isNarrow = containerSize.isNarrow;
  const [mobileDetail, setMobileDetail] = useState(false);
  /**
   * 窄容器下**只隐藏另一栏是不够的，还要把可见栏拉满整行**：
   * `Col` 的 `lg={7}`/`lg={17}` 按**视口**断点生效，当视口 ≥1200 而容器 <720
   * （分屏 / 嵌入等窄容器场景）时，剩下的那一栏仍只占 7/24 或 17/24 的宽度——
   * 500px 容器里只剩 ~146px，标题与「新增」按钮重叠、搜索框被压成一条。
   * 容器级响应式的判定与宽度必须同源，故这里用容器档位直接覆盖 flex 宽度。
   */
  const colStyle = (hidden: boolean) =>
    isNarrow
      ? { display: hidden ? ('none' as const) : undefined, flex: '0 0 100%', maxWidth: '100%' }
      : undefined;

  const loadTypes = useCallback(async (keyword = '') => {
    const res: any = await dictApi.types({ keyword, pageSize: 500 });
    setTypes(res.list || []);
    // 用函数式更新取「首个类型」：loadTypes 因此不再依赖 currentType，
    // 否则挂载 effect（依赖 loadTypes）会随 currentType 变化连环重跑
    setCurrentType((prev: any) => prev ?? (res.list?.length ? res.list[0] : prev));
  }, []);

  const loadItems = useCallback(async (typeCode: string) => {
    if (!typeCode) return;
    setLoading(true);
    try {
      const res: any = await dictApi.items({ typeCode, pageSize: 500 });
      setItems(res || []);
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    loadTypes();
  }, [loadTypes]);

  useEffect(() => {
    if (currentType) loadItems(currentType.code);
  }, [currentType, loadItems]);

  const filteredTypes = useMemo(
    () => types.filter((t) => !typeKeyword || t.code.includes(typeKeyword) || t.name.includes(typeKeyword)),
    [types, typeKeyword],
  );

  const submitType = async () => {
    if (saving) return;
    const values = await typeForm.validateFields();
    setSaving(true);
    try {
      if (editingType) await dictApi.updateType(editingType.id, values);
      else await dictApi.createType(values);
      message.success('保存成功');
      setTypeModal(false);
      typeForm.resetFields();
      setEditingType(null);
      loadTypes(typeKeyword);
      invalidate();
    } finally {
      setSaving(false);
    }
  };

  const submitItem = async () => {
    if (saving) return;
    const values = await itemForm.validateFields();
    const payload = { ...values, typeCode: currentType.code };
    setSaving(true);
    try {
      if (editingItem) await dictApi.updateItem(editingItem.id, payload);
      else await dictApi.createItem(payload);
      message.success('保存成功');
      setItemModal(false);
      itemForm.resetFields();
      setEditingItem(null);
      loadItems(currentType.code);
      invalidate(currentType.code);
    } finally {
      setSaving(false);
    }
  };

  const removeItem = async (row: any) => {
    await dictApi.removeItem(row.id);
    message.success('删除成功');
    loadItems(currentType.code);
    invalidate(currentType.code);
  };

  const toggleItem = async (row: any) => {
    await dictApi.toggleItem(row.id);
    loadItems(currentType.code);
    invalidate(currentType.code);
  };

  const move = async (row: any, dir: -1 | 1) => {
    const idx = items.findIndex((i) => i.id === row.id);
    const target = idx + dir;
    if (target < 0 || target >= items.length) return;
    const ids = items.map((i) => i.id);
    [ids[idx], ids[target]] = [ids[target], ids[idx]];
    await dictApi.sortItems(currentType.code, ids);
    loadItems(currentType.code);
    invalidate(currentType.code);
  };

  return (
    <Row gutter={16} ref={cqRef} className="cq">
      <Col xs={24} lg={7} style={colStyle(mobileDetail)}>
        <Card
          title="字典类型"
          extra={
            canEdit ? (
              <Button
                type="primary"
                size="small"
                icon={<PlusOutlined />}
                onClick={() => {
                  setEditingType(null);
                  typeForm.resetFields();
                  setTypeModal(true);
                }}
              >
                新增
              </Button>
            ) : null
          }
        >
          <Input.Search placeholder="搜索编码/名称" allowClear onSearch={loadTypes} onChange={(e) => setTypeKeyword(e.target.value)} style={{ marginBottom: 12 }} />
          <div style={{ maxHeight: 'calc(100vh - 260px)', overflow: 'auto' }}>
            {filteredTypes.map((t) => (
              <div
                key={t.id}
                onClick={() => { setCurrentType(t); setMobileDetail(true); }}
                style={{
                  padding: '8px 12px',
                  cursor: 'pointer',
                  borderRadius: 6,
                  marginBottom: 4,
                  background: currentType?.id === t.id ? 'var(--cms-surface-card)' : 'transparent',
                  display: 'flex',
                  justifyContent: 'space-between',
                  alignItems: 'center',
                }}
              >
                <Tooltip title={t.remark}>
                  <span>
                    {t.name} <span style={{ color: 'var(--cms-muted-soft)', fontSize: 12 }}>{t.code}</span>
                  </span>
                </Tooltip>
                <Space size={4}>
                  <Tag>{t.itemCount ?? 0}</Tag>
                  <Can code={['dict:edit', 'system:config']}>
                    <Button
                      type="link"
                      size="small"
                      onClick={(e) => {
                        e.stopPropagation();
                        setEditingType(t);
                        typeForm.setFieldsValue(t);
                        setTypeModal(true);
                      }}
                    >
                      编辑
                    </Button>
                  </Can>
                </Space>
              </div>
            ))}
          </div>
        </Card>
      </Col>

      <Col xs={24} lg={17} style={colStyle(!mobileDetail)}>
        <Card
          title={
            isNarrow ? (
              <Space size={4}>
                <Button type="text" size="small" icon={<ArrowLeftOutlined />} onClick={() => setMobileDetail(false)}>
                  字典类型
                </Button>
                {currentType && <span>· {currentType.name}</span>}
              </Space>
            ) : currentType ? `字典项 · ${currentType.name}` : '字典项'
          }
          extra={
            <Space>
              <Button icon={<ReloadOutlined />} onClick={() => currentType && loadItems(currentType.code)} disabled={!currentType}>
                刷新
              </Button>
              <Can code={['dict:edit', 'system:config']}>
              <Button
                icon={<ImportOutlined />}
                disabled={!currentType}
                onClick={() => {
                  const input = document.createElement('input');
                  input.type = 'file';
                  input.accept = '.xlsx,.xls';
                  input.onchange = async () => {
                    const file = input.files?.[0];
                    if (!file) return;
                    const fd = new FormData();
                    fd.append('file', file);
                    const token = localStorage.getItem('cms_token');
                    // 预校验：不写库，全部通过后再导入
                    const vRes = await fetch(dictApi.validateUrl(currentType.code), {
                      method: 'POST',
                      headers: {
                        Authorization: `Bearer ${token}`,
                        'x-project-id': localStorage.getItem('cms_project_id') || '',
                      },
                      body: fd,
                    });
                    const vBody = await vRes.json();
                    if (vBody.code !== 0) { message.error(vBody.message); return; }
                    const vErrors = vBody.data?.errors || [];
                    if (vBody.data?.valid === false || vErrors.length) {
                      modal.error({
                        title: `预校验未通过：${vErrors.length} 行存在问题，未写入任何数据`,
                        width: 560,
                        content: (
                          <ul style={{ maxHeight: 300, overflowY: 'auto', paddingLeft: 18 }}>
                            {vErrors.map((e: any, i: number) => (
                              <li key={i} style={{ color: 'var(--cms-error)' }}>
                                {e.row ? `第 ${e.row} 行` : ''}{e.field ? `【${e.field}】` : ''}：{e.message}
                              </li>
                            ))}
                          </ul>
                        ),
                      });
                      return;
                    }
                    const res = await fetch(dictApi.importUrl(currentType.code), {
                      method: 'POST',
                      headers: {
                        Authorization: `Bearer ${token}`,
                        'x-project-id': localStorage.getItem('cms_project_id') || '',
                      },
                      body: fd,
                    });
                    const body = await res.json();
                    if (body.code === 0) {
                      message.success(`导入完成：新增 ${body.data.created}，更新 ${body.data.updated}`);
                      loadItems(currentType.code);
                      invalidate(currentType.code);
                    } else message.error(body.message);
                  };
                  input.click();
                }}
              >
                导入
              </Button>
              </Can>
              <Button
                icon={<ExportOutlined />}
                disabled={!currentType}
                onClick={() => window.open(withToken(dictApi.exportUrl(currentType.code)))}
              >
                导出
              </Button>
              <Can code={['dict:edit', 'system:config']}>
                <Button
                  type="primary"
                  icon={<PlusOutlined />}
                  disabled={!currentType}
                  onClick={() => {
                    setEditingItem(null);
                    itemForm.resetFields();
                    itemForm.setFieldsValue({ status: 1, sortOrder: items.length + 1 });
                    setItemModal(true);
                  }}
                >
                  新增字典项
                </Button>
              </Can>
            </Space>
          }
        >
          {currentType?.remark && (
            <Descriptions size="small" column={1} style={{ marginBottom: 12 }}>
              <Descriptions.Item label="说明">{currentType.remark}</Descriptions.Item>
            </Descriptions>
          )}
          <Table
            rowKey="id"
            size="small"
            loading={loading}
            dataSource={items}
            scroll={{ x: 900 }}
            pagination={false}
            columns={[
              { title: '排序', dataIndex: 'sortOrder', width: 70 },
              { title: '字典项编码', dataIndex: 'itemCode', width: 150 },
              { title: '字典项名称', dataIndex: 'itemName', width: 160 },
              {
                title: '标签颜色',
                dataIndex: 'color',
                width: 110,
                render: (c: string) => (c ? <Tag color={c}>{c}</Tag> : '-'),
              },
              { title: '扩展字段1', dataIndex: 'extField1', width: 130, render: (v: string) => v || '-' },
              {
                title: '状态',
                dataIndex: 'status',
                width: 90,
                render: (s: number) => (s === 1 ? <Tag color="green">启用</Tag> : <Tag>停用</Tag>),
              },
              { title: '备注', dataIndex: 'remark', render: (v: string) => v || '-' },
              {
                title: '操作',
                // 5 个 small 按钮实测共 236px（编辑/停用/上移/下移/删除 各 44 + 间距），
                // 原 210 会把「删除」裁在固定列右缘外（桌面与手机都点不到）。留 16px 内边距余量。
                width: 260,
                fixed: 'right',
                render: (_: any, row: any) =>
                  canEdit ? (
                    <Space size={4} wrap>
                      <Button type="link" size="small" onClick={() => { setEditingItem(row); itemForm.setFieldsValue(row); setItemModal(true); }}>
                        编辑
                      </Button>
                      <Button type="link" size="small" onClick={() => toggleItem(row)}>
                        {row.status === 1 ? '停用' : '启用'}
                      </Button>
                      <Button type="link" size="small" onClick={() => move(row, -1)}>
                        上移
                      </Button>
                      <Button type="link" size="small" onClick={() => move(row, 1)}>
                        下移
                      </Button>
                      <Popconfirm
                        title="确认删除该字典项？被业务数据引用时不可删除"
                        onConfirm={() => removeItem(row)}
                      >
                        <Button type="link" size="small" danger>
                          删除
                        </Button>
                      </Popconfirm>
                    </Space>
                  ) : null,
              },
            ]}
          />
        </Card>
      </Col>

      <Modal
        title={editingType ? '编辑字典类型' : '新增字典类型'}
        open={typeModal}
        onOk={submitType}
        confirmLoading={saving}
        onCancel={() => setTypeModal(false)}
        destroyOnHidden
      >
        <Form form={typeForm} layout="vertical">
          <Form.Item name="code" label="字典类型编码" rules={[{ required: true }]}>
            <Input placeholder="如 contract_type" disabled={!!editingType} />
          </Form.Item>
          <Form.Item name="name" label="字典类型名称" rules={[{ required: true }]}>
            <Input />
          </Form.Item>
          <Form.Item name="sort" label="排序号">
            <InputNumber style={{ width: '100%' }} />
          </Form.Item>
          <Form.Item name="status" label="状态">
            <Select options={[{ value: 1, label: '启用' }, { value: 0, label: '停用' }]} />
          </Form.Item>
          <Form.Item name="remark" label="备注">
            <TextArea rows={2} style={{ width: '100%' }} />
          </Form.Item>
        </Form>
      </Modal>

      <Modal
        title={editingItem ? '编辑字典项' : '新增字典项'}
        open={itemModal}
        onOk={submitItem}
        confirmLoading={saving}
        onCancel={() => setItemModal(false)}
        destroyOnHidden
      >
        <Form form={itemForm} layout="vertical">
          <Form.Item name="itemCode" label="字典项编码" rules={[{ required: true }]}>
            <Input placeholder="如 FRAMEWORK" disabled={!!editingItem} />
          </Form.Item>
          <Form.Item name="itemName" label="字典项名称" rules={[{ required: true }]}>
            <Input />
          </Form.Item>
          <Form.Item name="sortOrder" label="排序号">
            <InputNumber style={{ width: '100%' }} />
          </Form.Item>
          <Form.Item name="color" label="标签颜色（用于 Tag 展示）">
            <Select allowClear options={COLORS.map((c) => ({ value: c, label: c }))} />
          </Form.Item>
          <Form.Item name="extField1" label="扩展字段1（如关联材料类别编码）">
            <Input />
          </Form.Item>
          <Form.Item name="status" label="状态">
            <Select options={[{ value: 1, label: '启用' }, { value: 0, label: '停用' }]} />
          </Form.Item>
          <Form.Item name="remark" label="备注">
            <TextArea rows={2} style={{ width: '100%' }} />
          </Form.Item>
        </Form>
      </Modal>
    </Row>
  );
}
