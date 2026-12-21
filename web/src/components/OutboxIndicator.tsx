import { useCallback, useEffect, useState } from 'react';
import { Badge, Button, Tooltip } from 'antd';
import { CloudSyncOutlined } from '@ant-design/icons';
import { useNavigate } from 'react-router-dom';
import { isTauriRuntime, tauriInvoke, type OutboxSummary } from '@/utils/offlineOutbox';
import { syncOutbox } from '@/utils/offlineSync';

/** 离线队列变更后广播（页面 load/sync/retry 之后 dispatch，顶栏指示据此刷新） */
export const OUTBOX_CHANGED_EVENT = 'cms-outbox-changed';

export function notifyOutboxChanged(): void {
  if (typeof window !== 'undefined') window.dispatchEvent(new Event(OUTBOX_CHANGED_EVENT));
}

/**
 * 顶栏「离线队列」指示（P7 · 桌面端，仅 Tauri 显示）：待发条数 Badge → 点击进 /offline/outbox。
 * 联网（window online）时自动 syncOutbox()，成功后刷新计数。
 */
export function OutboxIndicator() {
  const navigate = useNavigate();
  const [pending, setPending] = useState(0);
  const [failed, setFailed] = useState(0);
  const tauri = isTauriRuntime();

  const load = useCallback(async () => {
    if (!tauri) return;
    const s = await tauriInvoke<OutboxSummary>('outbox_summary');
    setPending(s?.pending ?? 0);
    setFailed(s?.failed ?? 0);
  }, [tauri]);

  useEffect(() => {
    if (!tauri) return;
    void load();
    const onOnline = () => {
      void syncOutbox().finally(() => void load());
    };
    const onChanged = () => void load();
    window.addEventListener('online', onOnline);
    window.addEventListener(OUTBOX_CHANGED_EVENT, onChanged);
    return () => {
      window.removeEventListener('online', onOnline);
      window.removeEventListener(OUTBOX_CHANGED_EVENT, onChanged);
    };
  }, [tauri, load]);

  if (!tauri) return null;

  return (
    <Tooltip title={`离线队列：待发 ${pending} 条${failed ? ` · 失败 ${failed} 条` : ''}`}>
      <Badge count={pending} size="small">
        <Button
          type="text"
          aria-label="离线队列"
          icon={<CloudSyncOutlined />}
          onClick={() => navigate('/offline/outbox')}
        />
      </Badge>
    </Tooltip>
  );
}
