/**
 * 登录并发闸门（进程级信号量）。
 *
 * 由来（2026-12-02 压测）：登录是 CPU 密集操作（bcrypt）。即使换用原生/NAPI 实现，
 * 突发高并发登录仍会占满 libuv 线程池与 CPU，把同一进程里的列表等只读接口一起拖慢。
 * 压测实测：登录吞吐恒定 ~13.5 QPS（bcryptjs），并发拉高只让延迟线性膨胀到数秒。
 *
 * 做法：限制**同一时刻真正在算 bcrypt 的请求数**（默认 4）。超出的排队等待；
 * 等待超过 `acquireTimeoutMs`（默认 3s）仍未轮到 → 抛 503，让客户端退避重试，
 * 而不是把所有请求都堆在内存里等成"永远转圈"。
 *
 * 与 LoginThrottle 的分工（两者互补，别混）：
 * - LoginThrottle：防**撞库/爆破**——同一「用户名+IP」15 分钟内错 5 次锁定，是安全闸门。
 * - LoginGate（本文件）：防**过载**——限制同时进行的 bcrypt 计算数，是容量闸门。
 * 正常办公时段多人同时登录不会触发（默认 4 个并发槽位 + 3s 排队等待足够宽）。
 *
 * 纯进程内状态：每个 worker 各自一份（cluster 下 N 个 worker 就是 N×slots）。
 * 这是有意的——闸门目的是保护**本进程**的 CPU/线程池，跨进程共享反而失去意义。
 */
import { Injectable, Logger, ServiceUnavailableException } from '@nestjs/common';

const DEFAULT_MAX_CONCURRENT = 4;
const DEFAULT_ACQUIRE_TIMEOUT_MS = 3000;

@Injectable()
export class LoginGate {
  private readonly logger = new Logger(LoginGate.name);
  private readonly maxConcurrent: number;
  private readonly acquireTimeoutMs: number;
  private running = 0;
  private readonly waiters: Array<{ resolve: () => void; reject: (e: Error) => void; timer: NodeJS.Timeout }> = [];

  constructor() {
    const max = Number(process.env.LOGIN_MAX_CONCURRENT);
    this.maxConcurrent = Number.isFinite(max) && max >= 1 ? Math.floor(max) : DEFAULT_MAX_CONCURRENT;
    const t = Number(process.env.LOGIN_ACQUIRE_TIMEOUT_MS);
    this.acquireTimeoutMs = Number.isFinite(t) && t > 0 ? Math.floor(t) : DEFAULT_ACQUIRE_TIMEOUT_MS;
  }

  /** 当前在算的请求数（测试/观察用） */
  get active(): number {
    return this.running;
  }

  /** 当前排队等待数（测试/观察用） */
  get queued(): number {
    return this.waiters.length;
  }

  /**
   * 在闸门保护下执行 CPU 密集操作（bcrypt）。
   * 拿不到槽位且排队超时 → 抛 503（客户端应退避重试）。
   */
  async run<T>(task: () => Promise<T>): Promise<T> {
    await this.acquire();
    try {
      return await task();
    } finally {
      this.release();
    }
  }

  private acquire(): Promise<void> {
    if (this.running < this.maxConcurrent) {
      this.running += 1;
      return Promise.resolve();
    }
    // 已满：排队，带超时
    return new Promise<void>((resolve, reject) => {
      const timer = setTimeout(() => {
        const idx = this.waiters.findIndex((w) => w.timer === timer);
        if (idx >= 0) this.waiters.splice(idx, 1);
        this.logger.warn(`[login-gate] 排队超过 ${this.acquireTimeoutMs}ms 仍无空闲槽位，拒绝本次登录`);
        reject(new ServiceUnavailableException('登录繁忙，请稍后重试'));
      }, this.acquireTimeoutMs);
      // 定时器不应拖住进程退出
      if (typeof timer.unref === 'function') timer.unref();
      this.waiters.push({ resolve, reject, timer });
    });
  }

  private release(): void {
    const next = this.waiters.shift();
    if (next) {
      clearTimeout(next.timer);
      // 槽位直接转交给下一个等待者（running 不变，避免先减后加的竞态）
      next.resolve();
      return;
    }
    this.running = Math.max(0, this.running - 1);
  }
}
