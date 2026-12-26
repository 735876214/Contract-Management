import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { Alert, Button, Card, Col, Empty, Row, Select, Space, Statistic, Table, Tag, Typography } from 'antd';
import { ReloadOutlined, SyncOutlined } from '@ant-design/icons';
import { message } from '@/utils/antdStatic';
import { isTauriRuntime, tauriInvoke, type LocalOutboxIntent, type OutboxSummary } from '@/utils/offlineOutbox';
import { syncOutbox } from '@/utils/offlineSync';
import { notifyOutboxChanged } from '@/components/OutboxIndicator';
import {
  canRetryOutbox,
  describeOutboxSummary,
  filterOutboxByStatus,
  formatOutboxClientAt,
  outboxStatusMeta,
  sortOutboxForDisplay,
} from '@/utils/offlineOutboxUi';

const { Title, Text } = Typography;

/**
 * 离线同步 · 离线队列（P7 · 桌面端）。
 *
 * 只在 Tauri 桌面壳里可用（isTauriRuntime()）：读本地 SQLite outbox（outbox_list / outbox_summary），
 * 「立即同步」→ syncOutbox()（outbox_pending → POST /offline/intents → 回执回写），
 * 「重试」→ outbox_retry（FAILED → PENDING）。浏览器里显示「仅桌面客户端」。
 *
 * 口径：docs/offline-sync-rust-plan.md P5 / P7；desktop/README.md。
 */
export function OfflineOutbox() {
  const tauri = isTauriRuntime();
  const [rows, setRows] = useState<LocalOutboxIntent[]>([]);
  const [summary, setSummary] = useState<OutboxSummary | null>(null);
  const [loading, setLoading] = useState(false);
  const [syncing, setSyncing] = useState(false);
  const [statusFilter, setStatusFilter] = useState<string>('__ALL__');

  const load = useCallback(async () => {
    if (!tauri) return;
    setLoading(true);
    try {
      const list = (await tauriInvoke<LocalOutboxIntent[]>('outbox_list')) ?? [];
      const sum = await tauriInvoke<OutboxSummary>('outbox_summary');
      setRows(list);
      setSummary(sum ?? null);
      notifyOutboxChanged();
    } catch (e) {
      message.error(e instanceof Error ? e.message : '加载离线队列失败');
    } finally {
      setLoading(false);
    }
  }, [tauri]);

  useEffect(() => {
    void load();
  }, [load]);

  /** 立即同步：syncOutbox() 内部 outbox_pending → applyIntents → 回执回写 */
  const onSync = useCallback(async () => {
    if (!tauri) return;
    setSyncing(true);
    try {
      const r = await syncOutbox();
      if (!r) return;
      message.success(`同步完成：送 ${r.sent} 条，成功 ${r.ok}，失败 ${r.failed}`);
      await load();
    } catch (e) {
      message.error('同步失败：' + (e instanceof Error ? e.message : String(e)));
    } finally {
      setSyncing(false);
    }
  }, [tauri, load]);

  // 进页自动同步一次：有「待发」就 syncOutbox()（幂等；失败只记 attempts 不清队列）。
  // 用 ref 记住「本次挂载已自动试过」，避免 load → setState → 再触发 effect 的循环。
  const autoSyncTried = useRef(false);
  useEffect(() => {
    if (!tauri || autoSyncTried.current) return;
    if ((summary?.pending ?? 0) <= 0) return;
    autoSyncTried.current = true;
    void onSync();
  }, [tauri, summary?.pending, onSync]);

  /** 重试：FAILED → PENDING（outbox_retry） */
  const onRetry = async (id: string) => {
    try {
      await tauriInvoke('outbox_retry', { id });
      await load();
    } catch (e) {
      message.error(e instanceof Error ? e.message : '重试失败');
    }
  };

  const displayRows = useMemo(
    () => sortOutboxForDisplay(filterOutboxByStatus(rows, statusFilter === '__ALL__' ? '' : statusFilter)),
    [rows, statusFilter],
  );

  const columns = [
    {
      title: '实体',
      dataIndex: 'entityType',
      width: 200,
      render: (_: unknown, r: LocalOutboxIntent) => (
        <Space direction="vertical" size={0}>
          <Text strong>{r.entityType}</Text>
          <Text type="secondary" style={{ fontSize: 12 }}>
            {r.entityId}
          </Text>
        </Space>
      ),
    },
    { title: '操作', dataIndex: 'op', width: 90 },
    {
      title: '本地状态',
      dataIndex: 'status',
      width: 110,
      render: (s: string) => {
        const m = outboxStatusMeta(s);
        return <Tag color={m.color}>{m.label}</Tag>;
      },
    },
    { title: '服务端回执', dataIndex: 'serverStatus', width: 120, render: (v: string | null) => v ?? '—' },
    { title: '错误码', dataIndex: 'errorCode', width: 120, render: (v: string | null) => v ?? '—' },
    { title: '尝试', dataIndex: 'attempts', width: 70 },
    {
      title: 'clientAt',
      dataIndex: 'clientAt',
      width: 170,
      render: (v: number) => formatOutboxClientAt(v),
    },
    {
      title: '操作',
      width: 80,
      fixed: 'right' as const,
      render: (_: unknown, r: LocalOutboxIntent) =>
        canRetryOutbox(r) ? (
          <Button type="link" size="small" onClick={() => void onRetry(r.id)}>
            重试
          </Button>
        ) : null,
    },
  ];

  if (!tauri) {
    return (
      <Space direction="vertical" size={16} style={{ width: '100%' }}>
        <div>
          <Title level={4} style={{ marginBottom: 4 }}>
            离线队列
          </Title>
          <Text type="secondary">离线写的本地队列（SQLite outbox）只在 Tauri 桌面客户端里有。</Text>
        </div>
        <Alert type="info" showIcon message="仅桌面客户端可用" description="请在 CMS 桌面客户端（Tauri）里打开本页。浏览器端没有本地离线队列。" />
        <Empty description="浏览器端不提供离线队列" />
      </Space>
    );
  }

  return (
    <Space direction="vertical" size={16} style={{ width: '100%' }}>
      <div>
        <Title level={4} style={{ marginBottom: 4 }}>
          离线队列
        </Title>
        <Text type="secondary">{describeOutboxSummary(summary)}</Text>
      </div>

      <Row gutter={16}>
        <Col span={8}>
          <Card size="small">
            <Statistic title="待发" value={summary?.pending ?? 0} />
          </Card>
        </Col>
        <Col span={8}>
          <Card size="small">
            <Statistic title="已发" value={summary?.sent ?? 0} />
          </Card>
        </Col>
        <Col span={8}>
          <Card size="small">
            <Statistic title="失败" value={summary?.failed ?? 0} />
          </Card>
        </Col>
      </Row>

      <Card
        size="small"
        title={
          <Space>
            <span>本地 outbox</span>
            <Select
              size="small"
              style={{ width: 140 }}
              value={statusFilter}
              onChange={(v) => setStatusFilter(v)}
              options={[
                { value: '__ALL__', label: '全部' },
                { value: 'PENDING', label: '待同步' },
                { value: 'SENT', label: '已发送' },
                { value: 'FAILED', label: '失败' },
              ]}
            />
          </Space>
        }
        extra={
          <Space>
            <Button size="small" icon={<ReloadOutlined />} onClick={() => void load()} loading={loading}>
              刷新
            </Button>
            <Button size="small" type="primary" icon={<SyncOutlined />} onClick={() => void onSync()} loading={syncing}>
              立即同步
            </Button>
          </Space>
        }
      >
        <Table<LocalOutboxIntent>
          size="small"
          rowKey="id"
          loading={loading}
          dataSource={displayRows}
          columns={columns}
          pagination={{ pageSize: 20, showSizeChanger: false }}
          scroll={{ x: 900 }}
        />
      </Card>
    </Space>
  );
}
