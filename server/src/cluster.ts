import cluster from 'node:cluster';
import { availableParallelism } from 'node:os';
import { Logger } from '@nestjs/common';

/**
 * 多 worker 启动器（可选）。
 *
 * 由来（2026-12-02 压测）：只读混合接口在单进程下并发≈100 达 ~427 QPS 即饱和
 * （PostgreSQL 仅用 4.5% CPU，瓶颈是 Node 单进程只用一核的事件循环）。
 * 用 cluster 把可用核数利用起来，吞吐可近似线性提升，业务代码零改动。
 *
 * 口径（默认行为与改造前逐字一致）：
 * - 未设 `CMS_WORKERS` 或 ≤1 → **单进程**直接 bootstrap（不 fork，行为等同旧版）。
 * - `CMS_WORKERS` >1 → primary 进程不监听端口，只负责 fork N 个 worker；worker 干活。
 *   `CMS_WORKERS=cpu` 时取 `availableParallelism()`（容器里按 cgroup 配额算核数）。
 * - worker 意外退出（崩溃）→ primary 自动补一个（自愈），不退出。
 *
 * ⚠️ **多 worker 的前提是配 `REDIS_URL`**：登录节流 `LoginThrottle`、AI 配额 `AiQuota`
 * 默认是**进程内 Map**。不开 Redis 就上多 worker，会把「15 分钟错 5 次锁定」放大成
 * 「×worker 数」，撞库防护被稀释（`RedisService` 注释点名的场景）。这里检测到
 * 「多 worker 但没配 REDIS_URL」时打**醒目警告**，但不阻断——NAS 单机小规模仍可运行，
 * 由部署者按风险自决。生产多副本请务必配 REDIS_URL。
 */
export function startWithCluster(bootstrap: () => Promise<void>): void {
  const logger = new Logger('Cluster');
  const raw = (process.env.CMS_WORKERS ?? '').trim();
  const workers = resolveWorkerCount(raw);

  if (workers <= 1) {
    // 单进程：与改造前完全一致
    void bootstrap();
    return;
  }

  if (cluster.isPrimary) {
    logger.log(`[cluster] 以 ${workers} 个 worker 启动（CMS_WORKERS=${raw}）`);
    if (!(process.env.REDIS_URL ?? '').trim()) {
      logger.warn(
        '[cluster] 未配置 REDIS_URL：登录节流/AI 配额为进程内状态，多 worker 下各记各的，' +
          '「同账号+IP 15 分钟错 5 次锁定」会被放大 ' + workers + ' 倍。生产请配置 REDIS_URL。',
      );
    }
    for (let i = 0; i < workers; i += 1) cluster.fork();
    // 自愈：worker 非正常退出就补一个（正常退出一般是滚动更新的 SIGTERM，也补上不影响）
    cluster.on('exit', (worker, code, signal) => {
      logger.warn(`[cluster] worker ${worker.process?.pid} 退出 (code=${code}, signal=${signal})，重启一个`);
      cluster.fork();
    });
    return;
  }

  // worker 进程：真正跑 Nest 应用
  void bootstrap();
}

/** 解析 worker 数：空/非法 → 1（单进程）；`cpu` → 可用核数；数字 → clamp 到 [1, 核数*2] */
function resolveWorkerCount(raw: string): number {
  if (!raw) return 1;
  if (raw.toLowerCase() === 'cpu') return Math.max(1, availableParallelism());
  const n = Number(raw);
  if (!Number.isFinite(n) || n < 1) return 1;
  // 上限兜底：避免手滑写成 1000 fork 把机器打死；2× 核数是常见实践上限
  return Math.min(Math.floor(n), Math.max(1, availableParallelism() * 2));
}
