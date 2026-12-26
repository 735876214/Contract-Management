import { useEffect, useMemo, useState } from 'react';
import { formatDateTime } from '@/utils/money';
import { Card, Table, Button, Form, Input, Select, Tree, Space, Modal, Popconfirm, Tag, Row, Col } from 'antd';
import { message } from '@/utils/antdStatic';
import { PlusOutlined, ReloadOutlined, DeleteOutlined } from '@ant-design/icons';
import { systemApi } from '@/api/auth';
import { useTable } from '@/hooks/useTable';
import { TextArea } from '@/components/controls';

const STATUS_TAG = (v: any) => (v === 1 || v === '1' ? <Tag color="green">启用</Tag> : <Tag>停用</Tag>);

/**
 * 系统参数分组名映射：参数键首段 → 中文名。
 * 放在**模块级**：写成组件内字面量会让它每次渲染都是新对象，
 * 进而成为 useMemo/useEffect 的依赖项（ESLint 也会报 missing dependency）。
 */
const GROUP_LABELS: Record<string, string> = {
  contract: '合同参数',
  supplier: '供应商参数',
  repayment: '还款协议',
  multi: '项目模式',
};

/* ---------------- 用户管理 ---------------- */
function UsersTab() {
  const { loading, list, pagination, reload } = useTable<any>((p) => systemApi.users(p));
  const [roles, setRoles] = useState<any[]>([]);
  const [modal, setModal] = useState(false);
  const [editing, setEditing] = useState<any>(null);
  const [pwdModal, setPwdModal] = useState(false);
  const [pwdUser, setPwdUser] = useState<any>(null);
  const [pwd, setPwd] = useState('');
  const [form] = Form.useForm();

  useEffect(() => {
    systemApi.roles().then((r: any) => setRoles(r || []));
  }, []);

  const openCreate = () => {
    setEditing(null);
    form.resetFields();
    form.setFieldsValue({ status: 1 });
    setModal(true);
  };

  const openEdit = (row: any) => {
    setEditing(row);
    form.resetFields();
    form.setFieldsValue({
      ...row,
      /**
       * 后端返回的 `roles` 是 `UserRole[]`（{ roleId, role }），而角色下拉的 value 是**角色 id**。
       * 直接回填对象会让 Select 显示成无匹配项，且保存时被原样提交——后端只认 `roleIds`，角色变更静默丢失。
       */
      roles: (Array.isArray(row.roles) ? row.roles : [])
        .map((r: any) => (typeof r === 'string' ? r : r?.roleId || r?.role?.id))
        .filter(Boolean),
    });
    setModal(true);
  };

  const submit = async () => {
    const values: any = await form.validateFields();
    // 服务端写入字段是 roleIds（updateUser 在事务里整体替换 userRole）；roles 只是本页 SELECT 的字段名
    const { roles, ...rest } = values;
    const payload = { ...rest, roleIds: roles || [] };
    if (editing) await systemApi.updateUser(editing.id, payload);
    else await systemApi.createUser(payload);
    message.success('保存成功');
    setModal(false);
    reload();
  };

  const openReset = (row: any) => {
    setPwdUser(row);
    setPwd('');
    setPwdModal(true);
  };

  const submitReset = async () => {
    await systemApi.resetPassword(pwdUser.id, pwd);
    message.success('密码已重置');
    setPwdModal(false);
  };

  return (
    <Card
      title="用户管理"
      extra={<Button type="primary" icon={<PlusOutlined />} onClick={openCreate}>新增用户</Button>}
    >
      <Table
        rowKey="id"
        loading={loading}
        dataSource={list}
        pagination={pagination}
        scroll={{ x: 1400 }}
        columns={[
          { title: '用户名', dataIndex: 'username', width: 160 },
          { title: '姓名', dataIndex: 'realName', width: 120 },
          { title: '手机', dataIndex: 'phone', width: 140 },
          { title: '邮箱', dataIndex: 'email', width: 200, ellipsis: true },
          { title: '状态', dataIndex: 'status', width: 90, render: STATUS_TAG },
          {
            title: '角色',
            width: 220,
            ellipsis: true,
            // 后端没有 roleNames 字段（返回的是 roles[{ roleId, role }]），原来该列永远是空白
            render: (_: any, row: any) =>
              (Array.isArray(row.roles) ? row.roles : [])
                .map((r: any) => r?.role?.name || r?.name || '')
                .filter(Boolean)
                .join('、') || '-',
          },
          {
            title: '操作',
            width: 220,
            fixed: 'right',
            render: (_: any, row: any) => (
              <Space size={4}>
                <Button type="link" size="small" onClick={() => openEdit(row)}>编辑</Button>
                <Button type="link" size="small" icon={<ReloadOutlined />} onClick={() => openReset(row)}>重置密码</Button>
                <Popconfirm title="确认删除该用户？" onConfirm={async () => { await systemApi.removeUser(row.id); message.success('已删除'); reload(); }}>
                  <Button type="link" size="small" danger>删除</Button>
                </Popconfirm>
              </Space>
            ),
          },
        ]}
      />

      <Modal title={editing ? '编辑用户' : '新增用户'} open={modal} onOk={submit} onCancel={() => setModal(false)} width={640} destroyOnHidden>
        <Form form={form} layout="vertical">
          <Form.Item name="username" label="用户名" rules={[{ required: true }]}>
            <Input disabled={!!editing} />
          </Form.Item>
          {!editing && (
            <Form.Item
              name="password"
              label="密码"
              rules={[
                { required: true, message: '请输入密码' },
                { min: 8, message: '密码至少 8 位，且需包含字母和数字' },
              ]}
            >
              <Input.Password />
            </Form.Item>
          )}
          <Form.Item name="realName" label="姓名" rules={[{ required: true }]}>
            <Input />
          </Form.Item>
          <Form.Item name="phone" label="手机"><Input /></Form.Item>
          <Form.Item name="email" label="邮箱"><Input /></Form.Item>
          <Form.Item name="status" label="状态" rules={[{ required: true }]}>
            <Select options={[{ value: 1, label: '启用' }, { value: 0, label: '停用' }]} />
          </Form.Item>
          <Form.Item name="roles" label="角色">
            <Select
              mode="multiple"
              allowClear
              placeholder="请选择角色"
              options={roles.map((r) => ({ value: r.id, label: r.name }))}
            />
          </Form.Item>
        </Form>
      </Modal>

      <Modal
        title={`重置密码 - ${pwdUser?.realName || pwdUser?.username}`}
        open={pwdModal}
        onOk={submitReset}
        onCancel={() => setPwdModal(false)}
        okText="确认重置"
        // 与服务端口令口径一致（≥ 8 位 + 字母与数字）：不合格时直接置灰，不让用户吃一个 400
        okButtonProps={{ disabled: pwd.trim().length < 8 }}
      >
        <Input.Password placeholder="请输入新密码（至少 8 位，需包含字母和数字）" value={pwd} onChange={(e) => setPwd(e.target.value)} />
        <div style={{ marginTop: 8, color: 'var(--cms-muted-soft)', fontSize: 12 }}>
          重置后该用户已登录的会话会立即失效，需用新密码重新登录。
        </div>
      </Modal>
    </Card>
  );
}

/* ---------------- 角色管理 ---------------- */
function RolesTab() {
  const [roles, setRoles] = useState<any[]>([]);
  const [permissions, setPermissions] = useState<any[]>([]);
  const [modal, setModal] = useState(false);
  const [editing, setEditing] = useState<any>(null);
  const [form] = Form.useForm();
  const [checkedKeys, setCheckedKeys] = useState<any[]>([]);

  const load = () => systemApi.roles().then((r: any) => setRoles(r || []));
  useEffect(() => {
    load();
    systemApi.permissions().then((r: any) => setPermissions(r || []));
  }, []);

  const treeData = permissions.map((p) => ({
    title: p.module,
    key: p.module,
    selectable: false,
    children: (p.items || []).map((i: any) => ({ title: i.name, key: i.id })),
  }));

  const openCreate = () => {
    setEditing(null);
    form.resetFields();
    setCheckedKeys([]);
    setModal(true);
  };

  const openEdit = (row: any) => {
    setEditing(row);
    form.resetFields();
    form.setFieldsValue({ code: row.code, name: row.name, remark: row.remark });
    /**
     * 后端返回的是 `permissions: [{ permissionId, permission }]`，**没有** `permissionIds`。
     * 原来读 `row.permissionIds || []` 会让树全部不勾选；保存时提交空数组 → 该角色权限被整体清空。
     */
    setCheckedKeys(
      (Array.isArray(row.permissions) ? row.permissions : [])
        .map((p: any) => p?.permissionId || p?.permission?.id)
        .filter(Boolean),
    );
    setModal(true);
  };

  const submit = async () => {
    const values: any = await form.validateFields();
    /**
     * 树的分组节点 key 是**模块编码**（如 `contract`），只有叶子才是权限 id。
     * 勾选叶子时 antd 会把父节点一并计入 checkedKeys —— 直接提交会拿模块编码当 permissionId
     * 写关联表（外键失败 → 保存必报错）。这里只保留权限 id。
     */
    const validIds = new Set<string>(
      permissions.flatMap((p: any) => (p.items || []).map((i: any) => String(i.id))),
    );
    const permissionIds = (checkedKeys as any[]).map((k) => String(k)).filter((k) => validIds.has(k));
    const payload = { ...values, permissionIds };
    if (editing) await systemApi.updateRole(editing.id, payload);
    else await systemApi.createRole(payload);
    message.success('保存成功');
    setModal(false);
    load();
  };

  return (
    <Card title="角色管理" extra={<Button type="primary" icon={<PlusOutlined />} onClick={openCreate}>新增角色</Button>}>
      <Table
      scroll={{ x: 'max-content' }}
        rowKey="id"
        dataSource={roles}
        pagination={false}
        columns={[
          { title: '角色编码', dataIndex: 'code', width: 180 },
          { title: '名称', dataIndex: 'name', width: 180 },
          { title: '备注', dataIndex: 'remark', ellipsis: true },
          {
            title: '权限数',
            width: 100,
            // 后端没有 permissionCount 字段，按关联行计算（原来的 fallback 读的是 editing，行与行之间会串）
            render: (_: any, row: any) => (Array.isArray(row.permissions) ? row.permissions.length : 0),
          },
          {
            title: '操作',
            width: 160,
            fixed: 'right',
            render: (_: any, row: any) => (
              <Space size={4}>
                <Button type="link" size="small" onClick={() => openEdit(row)}>编辑</Button>
                <Popconfirm title="确认删除该角色？" onConfirm={async () => { await systemApi.removeRole(row.id); message.success('已删除'); load(); }}>
                  <Button type="link" size="small" danger>删除</Button>
                </Popconfirm>
              </Space>
            ),
          },
        ]}
      />
      <Modal title={editing ? '编辑角色' : '新增角色'} open={modal} onOk={submit} onCancel={() => setModal(false)} width={560} destroyOnHidden>
        <Form form={form} layout="vertical">
          <Form.Item name="code" label="角色编码" rules={[{ required: true }]}><Input disabled={!!editing} /></Form.Item>
          <Form.Item name="name" label="名称" rules={[{ required: true }]}><Input /></Form.Item>
          <Form.Item name="remark" label="备注"><TextArea rows={2} style={{ width: '100%' }} /></Form.Item>
          <Form.Item label="权限">
            <Tree
              checkable
              treeData={treeData}
              checkedKeys={checkedKeys}
              onCheck={(keys) => setCheckedKeys(keys as any[])}
            />
          </Form.Item>
        </Form>
      </Modal>
    </Card>
  );
}

/* ---------------- 系统参数 ---------------- */
const PARAM_REMARK: Record<string, string> = {
  'contract.code.unique.scope': '（已停用）合同编号已固定为全系统唯一，该参数不再生效',
  'supplier.share.scope': '供应商库共享范围',
  'multi.project.enabled': '是否启用多项目模式',
  'repayment.code.prefix': '还款协议编号前缀',
  'contract.code.prefix': '合同编号前缀',
  'contract.code.fixed_prefix': '合同编号固定前缀（第1段，如 CSCEC）',
  'contract.code.type_mapping': '合同类型→编号第2段映射（按字典「合同类型」项名称匹配）',
  'contract.code.sub_type_mapping': '合同子类型→编号第4段映射（按字典「合同子类型」项名称匹配）',
  'contract.code.seq_digits': '合同编号顺序码位数（如 3 → 001）',
  'contract.code.year_reset': '顺序码是否按年重置（true/false）',
};

/** JSON 映射表编辑器（名称 ↔ 编码段，支持增删改） */
function MappingEditor({ value, onChange }: { value: string; onChange: (v: string) => void }) {
  const parseEntries = (raw: string): [string, string][] => {
    try {
      return Object.entries(JSON.parse(raw || '{}')).map(([k, v]) => [String(k), String(v ?? '')]);
    } catch {
      return [];
    }
  };
  const [entries, setEntries] = useState<[string, string][]>(() => parseEntries(value));
  useEffect(() => {
    setEntries((prev) => {
      const parsed = parseEntries(value);
      const serializedPrev: Record<string, string> = {};
      prev.forEach(([k, v]) => {
        if (k.trim()) serializedPrev[k.trim()] = v.trim();
      });
      const serializedNext: Record<string, string> = {};
      parsed.forEach(([k, v]) => {
        if (k.trim()) serializedNext[k.trim()] = v.trim();
      });
      if (JSON.stringify(serializedPrev) === JSON.stringify(serializedNext)) {
        return prev;
      }
      return parsed;
    });
  }, [value]);

  const update = (list: [string, string][]) => {
    setEntries(list);
    const out: Record<string, string> = {};
    list.forEach(([k, v]) => {
      if (k.trim()) out[k.trim()] = v.trim();
    });
    onChange(JSON.stringify(out));
  };
  return (
    <div>
      {entries.map(([k, v], i) => (
        <Space.Compact key={i} style={{ marginBottom: 4, display: 'flex' }}>
          <Input
            style={{ width: 150 }}
            value={k}
            placeholder="字典项名称"
            onChange={(e) => {
              const list = [...entries];
              list[i] = [e.target.value, v];
              update(list);
            }}
          />
          <Input
            style={{ width: 100 }}
            value={v}
            placeholder="编码段"
            onChange={(e) => {
              const list = [...entries];
              list[i] = [k, e.target.value];
              update(list);
            }}
          />
          <Button size="small" type="text" danger icon={<DeleteOutlined />} onClick={() => update(entries.filter((_, j) => j !== i))} />
        </Space.Compact>
      ))}
      <Button size="small" icon={<PlusOutlined />} onClick={() => setEntries((prev) => [...prev, ['', '']])}>
        添加映射
      </Button>
    </div>
  );
}

function ParamsTab() {
  const [params, setParams] = useState<any[]>([]);
  const [groupKeyword, setGroupKeyword] = useState('');
  const [currentGroup, setCurrentGroup] = useState<string | null>(null);

  const load = () => systemApi.params().then((r: any) => setParams(r || []));
  useEffect(() => { load(); }, []);

  /** 按参数键首段分组 */
  const groups = useMemo(() => {
    const map: Record<string, number> = {};
    params.forEach((p) => {
      const g = String(p.key).split('.')[0];
      map[g] = (map[g] || 0) + 1;
    });
    return Object.entries(map)
      .map(([code, count]) => ({ code, label: GROUP_LABELS[code] || code, count }))
      .filter((g) => !groupKeyword || g.label.includes(groupKeyword) || g.code.includes(groupKeyword))
      .sort((a, b) => a.code.localeCompare(b.code));
  }, [params, groupKeyword]);

  useEffect(() => {
    if (!currentGroup && groups.length) setCurrentGroup(groups[0].code);
  }, [groups, currentGroup]);

  const groupParams = params.filter((p) => String(p.key).split('.')[0] === currentGroup);

  const onChangeValue = (key: string, v: string) =>
    setParams((ps) => ps.map((p) => (p.key === key ? { ...p, value: v } : p)));

  const save = async () => {
    await systemApi.saveParams(params.map((p) => ({ key: p.key, value: p.value })));
    message.success('参数已保存');
    load();
  };

  const currentLabel = GROUP_LABELS[currentGroup || ''] || currentGroup || '';

  return (
    <Row gutter={16}>
      <Col xs={24} lg={7}>
        <Card title="参数分组">
          <Input.Search
            placeholder="搜索分组"
            allowClear
            onSearch={() => undefined}
            onChange={(e) => setGroupKeyword(e.target.value)}
            style={{ marginBottom: 12 }}
          />
          <div style={{ maxHeight: 'calc(100vh - 260px)', overflow: 'auto' }}>
            {groups.map((g) => (
              <div
                key={g.code}
                onClick={() => setCurrentGroup(g.code)}
                style={{
                  padding: '8px 12px',
                  cursor: 'pointer',
                  borderRadius: 6,
                  marginBottom: 4,
                  background: currentGroup === g.code ? 'var(--cms-surface-card)' : 'transparent',
                  display: 'flex',
                  justifyContent: 'space-between',
                  alignItems: 'center',
                }}
              >
                <span>
                  {g.label} <span style={{ color: 'var(--cms-muted-soft)', fontSize: 12 }}>{g.code}</span>
                </span>
                <Tag>{g.count}</Tag>
              </div>
            ))}
            {!groups.length && <div style={{ color: 'var(--cms-muted-soft)', padding: '8px 12px' }}>暂无匹配分组</div>}
          </div>
        </Card>
      </Col>

      <Col xs={24} lg={17}>
        <Card
          title={`参数明细${currentLabel ? ` · ${currentLabel}` : ''}`}
          extra={
            <Space>
              <Button icon={<ReloadOutlined />} onClick={load}>刷新</Button>
              <Button type="primary" onClick={save}>保存</Button>
            </Space>
          }
        >
          <Table
          scroll={{ x: 'max-content' }}
            rowKey="key"
            dataSource={groupParams}
            pagination={false}
            columns={[
              { title: '参数键', dataIndex: 'key', width: 240 },
              {
                title: '参数值',
                dataIndex: 'value',
                width: 340,
                render: (v: any, row: any) =>
                  row.key.endsWith('_mapping') ? (
                    <MappingEditor value={v} onChange={(nv) => onChangeValue(row.key, nv)} />
                  ) : (
                    <Input value={v} onChange={(e) => onChangeValue(row.key, e.target.value)} />
                  ),
              },
              {
                title: '说明',
                dataIndex: 'remark',
                ellipsis: true,
                className: 'col-secondary',
                render: (v: any, row: any) => v || PARAM_REMARK[row.key] || '-',
              },
            ]}
          />
        </Card>
      </Col>
    </Row>
  );
}

/* ---------------- 日志 ---------------- */
/** 尝试把 JSON 字符串格式化展示，失败原样输出 */
function tryPretty(v: any): string {
  if (!v) return '-';
  try {
    return JSON.stringify(JSON.parse(v), null, 2);
  } catch {
    return String(v);
  }
}

/**
 * 日志页面（需求 2.1 修正：无 Tab 切换）
 * 操作日志与登录日志以卡片分栏布局上下展示。
 */
function LogsPage() {
  const op = useTable<any>((p) => systemApi.operationLogs(p));
  const login = useTable<any>((p) => systemApi.loginLogs(p));
  const [filters, setFilters] = useState<any>({});
  const [detail, setDetail] = useState<any>(null);

  const applyFilters = () => op.search(filters);
  const resetFilters = () => {
    setFilters({});
    op.search({
      keyword: undefined,
      module: undefined,
      action: undefined,
      result: undefined,
      actor: undefined,
    });
  };

  return (
    <Space direction="vertical" size={16} style={{ width: '100%' }}>
      <Card title="操作日志">
        <Space style={{ marginBottom: 12 }} wrap>
          <Input
            allowClear
            placeholder="关键字（用户 / 动作 / 请求 / 业务ID）"
            style={{ width: 240 }}
            value={filters.keyword}
            onChange={(e) => setFilters((f: any) => ({ ...f, keyword: e.target.value }))}
          />
          <Select
            allowClear
            placeholder="模块"
            style={{ width: 150 }}
            value={filters.module}
            onChange={(v) => setFilters((f: any) => ({ ...f, module: v }))}
            options={[
              '项目信息', '供应商库', '合同台账', '合同物资清单', '物资基础库', '物资日报',
              '结算单', '结算台账', '付款台账', '发票台账', '还款协议', '资产管理台账',
              '数据字典', '合同模板', '资金费用', '系统管理',
            ].map((v) => ({ label: v, value: v }))}
          />
          <Select
            allowClear
            placeholder="动作"
            style={{ width: 110 }}
            value={filters.action}
            onChange={(v) => setFilters((f: any) => ({ ...f, action: v }))}
            options={['新增', '修改', '删除', '导入', '导出', '查询', '启停'].map((v) => ({ label: v, value: v }))}
          />
          <Select
            allowClear
            placeholder="结果"
            style={{ width: 110 }}
            value={filters.result}
            onChange={(v) => setFilters((f: any) => ({ ...f, result: v }))}
            options={[{ label: '成功', value: 'SUCCESS' }, { label: '失败', value: 'FAIL' }]}
          />
          {/* 来源（2026-11-24 MCP 审计）：AI 经 MCP 工具发起的操作会带 actorTool，人工为 null */}
          <Select
            allowClear
            placeholder="来源"
            style={{ width: 150 }}
            value={filters.actor}
            onChange={(v) => setFilters((f: any) => ({ ...f, actor: v }))}
            options={[
              { label: 'AI / MCP 调用', value: 'mcp' },
              { label: '人工操作', value: 'human' },
            ]}
          />
          <Button type="primary" onClick={applyFilters}>查询</Button>
          <Button onClick={resetFilters}>重置</Button>
          <Button icon={<ReloadOutlined />} onClick={op.reload}>刷新</Button>
        </Space>
        <Table
          rowKey="id"
          loading={op.loading}
          dataSource={op.list}
          pagination={op.pagination}
          scroll={{ x: 1500 }}
          columns={[
            { title: '用户', dataIndex: 'username', width: 120, render: (v: any) => v || '-' },
            {
              title: '来源',
              dataIndex: 'actorTool',
              width: 150,
              render: (v: any) =>
                v ? <Tag color="purple">AI · {v}</Tag> : <Tag>人工</Tag>,
            },
            { title: '模块', dataIndex: 'module', width: 130 },
            { title: '动作', dataIndex: 'action', width: 80 },
            {
              title: '结果',
              dataIndex: 'result',
              width: 80,
              render: (v: any) => <Tag color={v === 'FAIL' ? 'red' : 'green'}>{v === 'FAIL' ? '失败' : '成功'}</Tag>,
            },
            { title: '请求', dataIndex: 'url', ellipsis: true },
            {
              title: '导入统计',
              dataIndex: 'importRows',
              width: 130,
              render: (v: any, row: any) =>
                v == null ? '-' : (
                  <span>
                    共 {v} 行，成功 <span style={{ color: 'var(--cms-success)' }}>{row.successCount ?? 0}</span>
                    {row.failCount ? <span style={{ color: 'var(--cms-error)' }}>，失败 {row.failCount}</span> : null}
                  </span>
                ),
            },
            { title: '耗时(ms)', dataIndex: 'duration', width: 90, render: (v: any) => v ?? '-' },
            { title: 'IP', dataIndex: 'ip', width: 130 },
            {
              title: '时间',
              dataIndex: 'createdAt',
              width: 180,
              render: (v: any) => formatDateTime(v),
            },
            {
              title: '操作',
              width: 80,
              fixed: 'right',
              render: (_: any, row: any) => (
                <Button type="link" size="small" onClick={() => setDetail(row)}>详情</Button>
              ),
            },
          ]}
        />
        <Modal
          title="操作日志详情"
          open={!!detail}
          onCancel={() => setDetail(null)}
          footer={null}
          width={860}
        >
          {detail && (
            <div style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
              <div>
                <strong>发起方</strong>
                <div style={{ marginTop: 4 }}>
                  {detail.actorTool ? (
                    <Tag color="purple">AI · MCP 工具 {detail.actorTool}</Tag>
                  ) : (
                    <Tag>人工操作</Tag>
                  )}
                </div>
              </div>
              <div>
                <strong>请求参数</strong>
                <pre style={{ maxHeight: 200, overflow: 'auto', background: 'var(--cms-surface-soft)', padding: 8, borderRadius: 4, margin: '4px 0 0' }}>
                  {tryPretty(detail.params)}
                </pre>
              </div>
              <div>
                <strong>变更前数据</strong>
                <pre style={{ maxHeight: 240, overflow: 'auto', background: 'var(--cms-tone-amber-bg)', padding: 8, borderRadius: 4, margin: '4px 0 0' }}>
                  {tryPretty(detail.beforeData)}
                </pre>
              </div>
              <div>
                <strong>变更后数据</strong>
                <pre style={{ maxHeight: 240, overflow: 'auto', background: 'var(--cms-tone-success-bg)', padding: 8, borderRadius: 4, margin: '4px 0 0' }}>
                  {tryPretty(detail.afterData)}
                </pre>
              </div>
              {detail.message && (
                <div>
                  <strong>错误信息</strong>
                  <pre style={{ background: 'var(--cms-tone-error-bg)', padding: 8, borderRadius: 4, margin: '4px 0 0', color: 'var(--cms-error)' }}>
                    {detail.message}
                  </pre>
                </div>
              )}
            </div>
          )}
        </Modal>
      </Card>

      <Card title="登录日志">
        <Table
          rowKey="id"
          loading={login.loading}
          dataSource={login.list}
          pagination={login.pagination}
          scroll={{ x: 800 }}
          columns={[
            { title: '用户名', dataIndex: 'username', width: 160 },
            { title: 'IP', dataIndex: 'ip', width: 160 },
            // 后端 LoginLog.result 取值是 'SUCCESS' / 'FAIL'（log.service.login 默认 'SUCCESS'），不是中文/数字
            { title: '结果', dataIndex: 'result', width: 120, render: (v: any) => (v === 'SUCCESS' ? <Tag color="green">成功</Tag> : <Tag color="red">失败</Tag>) },
            // 后端字段是 createdAt（不是 time）
            { title: '时间', dataIndex: 'createdAt', width: 200, render: (v: any) => formatDateTime(v) },
          ]}
        />
      </Card>
    </Space>
  );
}

/**
 * 需求 2.1 修正：每个二级菜单对应独立页面，无 Tab 切换。
 * 各 Tab 组件本身已渲染带标题的 Card，直接作为页面导出。
 */
export function SystemUsersPage() {
  return <UsersTab />;
}

export function SystemRolesPage() {
  return <RolesTab />;
}

export function SystemParamsPage() {
  return <ParamsTab />;
}

export function SystemLogsPage() {
  return <LogsPage />;
}

/** 兼容旧路由 /system：默认展示用户管理 */
export function System() {
  return <SystemUsersPage />;
}
