import { useCallback, useEffect, useMemo, useState } from 'react';
import { Alert, Button, Card, Collapse, Descriptions, Drawer, Empty, Popconfirm, Select, Space, Table, Tag, Typography } from 'antd';
import { ReloadOutlined } from '@ant-design/icons';
import { message } from '@/utils/antdStatic';
import { formatDateTime } from '@/utils/money';
import { calibrateClientClock, CLOCK_TOLERANCE_MS, type ClockSample } from '@/utils/offlineClock';
import { offlineApi } from '@/api/modules';
import type { ConflictChainRow, ConflictDetail, ConflictEntryRow } from '@/api/types/offline';
import { CONFLICT_TYPE_LABELS, conflictPickLabel, type ConflictDecision } from '@/api/types/offline';

const { Title, Text } = Typography;

/** 冲突链的状态标签 */
const STATUS_TAG: Record<string, { color: string; label: string }> = {
  OPEN: { color: 'orange', label: '待裁决' },
  RESOLVED: { color: 'green', label: '已解决' },
};

/** 冲突类型的标签（未登记的类型原样显示） */
function conflictTypeLabel(t: string): string {
  return CONFLICT_TYPE_LABELS[t] ?? t;
}

/** 把快照值渲染成短文本：对象 → JSON；null/undefined → — */
function snapshotText(v: unknown): string {
  if (v === null || v === undefined) return '—';
  if (typeof v === 'string') return v;
  if (typeof v === 'object') return JSON.stringify(v);
  return String(v);
}

/** 我方快照（稀疏 payload）vs 服务器快照（整行）→ 字段级对比行 */
interface FieldDiffRow {
  field: string;
  mine: string;
  theirs: string;
  /** 我方这次改了这个字段（mine 里带了这个 key） */
  changed: boolean;
}
function buildFieldDiff(mine: unknown, theirs: unknown): FieldDiffRow[] {
  const m = (mine ?? {}) as Record<string, unknown>;
  const t = (theirs ?? {}) as Record<string, unknown>;
  const keys = Array.from(new Set([...Object.keys(m), ...Object.keys(t)])).filter((k) => k !== '__contractId');
  const rows = keys.map((field) => ({
    field,
    mine: snapshotText(m[field]),
    theirs: snapshotText(t[field]),
    changed: Object.prototype.hasOwnProperty.call(m, field),
  }));
  // 我方改过的字段排前面（一眼看到「改了什么」），其余未改的整行快照折叠在后面
  return [...rows.filter((r) => r.changed), ...rows.filter((r) => !r.changed)];
}

/** 最后一轮（链条上最新的一轮）的 entry */
function lastEntry(entries?: ConflictEntryRow[]): ConflictEntryRow | undefined {
  if (!entries?.length) return undefined;
  return entries[entries.length - 1];
}

/**
 * 离线同步 · 冲突中心（P3）：离线写回放时的版本冲突 / 归档锁冲突。
 *
 * 口径（docs/offline-sync-rust-plan.md）：
 * - 冲突粒度 = 整行，不进自动合并，需人工裁决；
 * - 默认推荐（defaultPick）= 客户端时钟更晚的一方（`getConflict` 详情接口算）；
 * - 裁决：TAKE_MINE 用「最后一次」我方快照写回（带 serverVersion 条件）；TAKE_THEIRS 丢弃我方修改。
 */
export function OfflineConflicts() {
  const [status, setStatus] = useState<string | undefined>('OPEN');
  const [rows, setRows] = useState<ConflictChainRow[]>([]);
  const [total, setTotal] = useState(0);
  const [page, setPage] = useState(1);
  const [pageSize, setPageSize] = useState(20);
  const [loading, setLoading] = useState(false);
  const [detail, setDetail] = useState<ConflictDetail | null>(null);
  const [detailLoading, setDetailLoading] = useState(false);
  const [drawerOpen, setDrawerOpen] = useState(false);
  const [resolving, setResolving] = useState(false);
  // P4 客户端时钟校准：进页面时用 GET /api/time 采一次偏移（只展示，判定在服务端）
  const [clockSample, setClockSample] = useState<ClockSample | null>(null);

  const load = useCallback(async () => {
    setLoading(true);
    try {
      const res = await offlineApi.listConflicts({ page, pageSize, status });
      setRows(res?.list ?? []);
      setTotal(res?.total ?? 0);
    } finally {
      setLoading(false);
    }
  }, [page, pageSize, status]);

  useEffect(() => {
    load();
  }, [load]);

  useEffect(() => {
    calibrateClientClock().then((s) => setClockSample(s));
  }, []);

  const openDetail = async (id: string) => {
    setDrawerOpen(true);
    setDetail(null);
    setDetailLoading(true);
    try {
      const res = await offlineApi.getConflict(id);
      setDetail(res);
    } finally {
      setDetailLoading(false);
    }
  };

  const resolve = async (decision: ConflictDecision) => {
    if (!detail) return;
    setResolving(true);
    try {
      await offlineApi.resolveConflict(detail.id, decision);
      message.success(decision === 'TAKE_MINE' ? '已采用我方修改' : '已维持服务器版本');
      await load();
      const fresh = await offlineApi.getConflict(detail.id);
      setDetail(fresh);
    } finally {
      setResolving(false);
    }
  };

  const columns = [
    {
      title: '实体',
      dataIndex: 'entityType',
      width: 180,
      render: (_: unknown, r: ConflictChainRow) => (
        <Space direction="vertical" size={0}>
          <Text strong>{r.entityType}</Text>
          <Text type="secondary" style={{ fontSize: 12 }}>
            {r.entityId}
          </Text>
        </Space>
      ),
    },
    {
      title: '冲突类型',
      dataIndex: 'conflictType',
      width: 130,
      render: (t: string) => <Tag>{conflictTypeLabel(t)}</Tag>,
    },
    { title: '轮次', dataIndex: 'currentRound', width: 70 },
    {
      title: '状态',
      dataIndex: 'status',
      width: 100,
      render: (s: string) => {
        const t = STATUS_TAG[s] ?? { color: 'default', label: s };
        return <Tag color={t.color}>{t.label}</Tag>;
      },
    },
    {
      title: '最近提交人',
      width: 120,
      render: (_: unknown, r: ConflictChainRow) => lastEntry(r.entries)?.mineUsername ?? '—',
    },
    {
      title: '最近提交时间',
      width: 170,
      render: (_: unknown, r: ConflictChainRow) => formatDateTime(lastEntry(r.entries)?.mineClientAt),
    },
    { title: '创建时间', dataIndex: 'createdAt', width: 170, render: (v: string) => formatDateTime(v) },
    {
      title: '操作',
      width: 100,
      fixed: 'right' as const,
      render: (_: unknown, r: ConflictChainRow) => (
        <Button type="link" size="small" onClick={() => openDetail(r.id)}>
          查看裁决
        </Button>
      ),
    },
  ];

  const detailEntries = useMemo(() => detail?.entries ?? [], [detail]);
  const isOpen = detail?.status === 'OPEN';

  return (
    <Space direction="vertical" size={16} style={{ width: '100%' }}>
      <div>
        <Title level={4} style={{ marginBottom: 4 }}>
          冲突中心
        </Title>
        <Text type="secondary">
          离线写回放（/api/offline/intents）遇到版本冲突或归档锁冲突时，进这里由人裁决——冲突粒度 = 整行，不做字段级自动合并。
        </Text>
        {clockSample ? (
          <div>
            <Text type="secondary" style={{ fontSize: 12 }}>
              本机时钟偏移（serverNow − localNow）：{clockSample.offsetMs} ms
              {Math.abs(clockSample.offsetMs) > CLOCK_TOLERANCE_MS
                ? ' · 超过 5 分钟容忍值，提交的 intent 会被标记为时钟可疑（强制人工）'
                : ' · 在 5 分钟容忍值内'}
            </Text>
          </div>
        ) : null}
      </div>

      <Card
        size="small"
        title={
          <Space>
            <span>冲突链</span>
            <Select
              size="small"
              style={{ width: 140 }}
              value={status ?? '__ALL__'}
              onChange={(v) => {
                setStatus(v === '__ALL__' ? undefined : v);
                setPage(1);
              }}
              options={[
                { value: 'OPEN', label: '待裁决' },
                { value: 'RESOLVED', label: '已解决' },
                { value: '__ALL__', label: '全部' },
              ]}
            />
          </Space>
        }
        extra={
          <Button icon={<ReloadOutlined />} onClick={() => load()}>
            刷新
          </Button>
        }
      >
        <Table
          rowKey="id"
          size="small"
          loading={loading}
          dataSource={rows}
          columns={columns}
          scroll={{ x: 1000 }}
          pagination={{
            current: page,
            pageSize,
            total,
            showSizeChanger: true,
            showTotal: (t) => `共 ${t} 条`,
            onChange: (p, ps) => {
              setPage(p);
              setPageSize(ps);
            },
          }}
        />
      </Card>

      <Drawer
        open={drawerOpen}
        width={900}
        title="冲突裁决"
        onClose={() => setDrawerOpen(false)}
        destroyOnClose
      >
        {detailLoading ? (
          <Empty description="加载中…" />
        ) : !detail ? (
          <Empty description="暂无数据" />
        ) : (
          <Space direction="vertical" size={16} style={{ width: '100%' }}>
            <Descriptions size="small" column={2} bordered>
              <Descriptions.Item label="实体">
                {detail.entityType} / {detail.entityId}
              </Descriptions.Item>
              <Descriptions.Item label="冲突类型">{conflictTypeLabel(detail.conflictType)}</Descriptions.Item>
              <Descriptions.Item label="状态">
                <Tag color={STATUS_TAG[detail.status]?.color}>{STATUS_TAG[detail.status]?.label ?? detail.status}</Tag>
              </Descriptions.Item>
              <Descriptions.Item label="当前轮次">{detail.currentRound}</Descriptions.Item>
              <Descriptions.Item label="服务器版本">{detail.serverVersion ?? '—'}</Descriptions.Item>
              <Descriptions.Item label="创建时间">{formatDateTime(detail.createdAt)}</Descriptions.Item>
              {detail.resolution ? (
                <Descriptions.Item label="裁决结果" span={2}>
                  {detail.resolution === 'TAKE_MINE' ? '采用我方' : detail.resolution === 'TAKE_THEIRS' ? '维持服务器' : detail.resolution}
                  {detail.resolvedAt ? ` · ${formatDateTime(detail.resolvedAt)}` : ''}
                </Descriptions.Item>
              ) : null}
            </Descriptions>

            {isOpen ? (
              <Alert
                type={detail.defaultPick === -1 ? 'warning' : 'info'}
                showIcon
                message={`默认推荐：${conflictPickLabel(detail.defaultPick)}`}
                description={
                  detailEntries.length > 0 && detailEntries[detailEntries.length - 1].clockSuspicious
                    ? '最新一轮的客户端时钟可疑（偏差 > 5 分钟 / 同设备时间回退 / 未校准）→ 强制人工裁决。'
                    : '默认按客户端时钟（clientAt）更晚的一方推荐；同一时刻或时钟可疑时强制人工裁决。'
                }
              />
            ) : null}

            {detailEntries.map((entry) => {
              const diff = buildFieldDiff(entry.mine, entry.theirs);
              const changed = diff.filter((r) => r.changed);
              const rest = diff.filter((r) => !r.changed);
              return (
                <Card key={entry.id} size="small" title={`第 ${entry.round} 轮`}>
                  <Space direction="vertical" size={8} style={{ width: '100%' }}>
                    <Space size={8} wrap>
                      <Text type="secondary">
                        提交人：{entry.mineUsername ?? entry.mineUserId ?? '—'} · 客户端时间：{formatDateTime(entry.mineClientAt)}
                      </Text>
                      {entry.clockSuspicious ? (
                        <Tag color="red">时钟可疑（强制人工）</Tag>
                      ) : entry.clockSuspicious === false ? (
                        <Tag color="green">时钟正常</Tag>
                      ) : null}
                      {entry.clockOffsetMs !== null && entry.clockOffsetMs !== undefined ? (
                        <Text type="secondary">校准偏移 {entry.clockOffsetMs} ms</Text>
                      ) : null}
                      {entry.clockSkewKnown === false ? <Text type="secondary">未校准时钟</Text> : null}
                    </Space>
                    <Table
                      rowKey="field"
                      size="small"
                      pagination={false}
                      dataSource={changed}
                      columns={[
                        { title: '我方修改的字段', dataIndex: 'field', width: 180 },
                        { title: '我方（离线修改）', dataIndex: 'mine' },
                        { title: '服务器当前', dataIndex: 'theirs' },
                      ]}
                    />
                    {rest.length ? (
                      <Collapse
                        size="small"
                        items={[
                          {
                            key: 'rest',
                            label: `其余 ${rest.length} 个未改字段（服务器整行快照）`,
                            children: (
                              <Table
                                rowKey="field"
                                size="small"
                                pagination={{ pageSize: 20, hideOnSinglePage: true }}
                                dataSource={rest}
                                columns={[
                                  { title: '字段', dataIndex: 'field', width: 180 },
                                  { title: '我方（离线修改）', dataIndex: 'mine' },
                                  { title: '服务器当前', dataIndex: 'theirs' },
                                ]}
                              />
                            ),
                          },
                        ]}
                      />
                    ) : null}
                  </Space>
                </Card>
              );
            })}

            {isOpen ? (
              <Space>
                <Popconfirm
                  title="采用我方修改？"
                  description="将用最后一次我方快照整行写回（版本号 +1）。"
                  onConfirm={() => resolve('TAKE_MINE')}
                >
                  <Button type="primary" loading={resolving}>
                    采用我方（TAKE_MINE）
                  </Button>
                </Popconfirm>
                <Popconfirm
                  title="维持服务器版本？"
                  description="将丢弃我方的离线修改，仅关闭这条冲突链。"
                  onConfirm={() => resolve('TAKE_THEIRS')}
                >
                  <Button loading={resolving}>维持服务器（TAKE_THEIRS）</Button>
                </Popconfirm>
              </Space>
            ) : null}
          </Space>
        )}
      </Drawer>
    </Space>
  );
}
