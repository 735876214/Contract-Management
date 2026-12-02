import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { LoginGate } from '../src/modules/auth/login-gate.ts';

/**
 * 登录并发闸门（2026-12-02 压测后新增）。
 *
 * 背景：登录是 CPU 密集（bcrypt），压测实测吞吐恒定 ~13.5 QPS，突发并发只让延迟线性膨胀。
 * LoginGate 限制**同时在算 bcrypt 的请求数**，超出排队、排队超时抛 503。
 *
 * 本文件只测信号量语义（纯进程内逻辑，无 DB、无 Redis、无真 bcrypt）：
 * - 未满时立即执行；
 * - 满了会排队，释放后依次放行；
 * - 排队超时抛 503（ServiceUnavailable）；
 * - 任务抛错也会释放槽位（finally）；
 * - 计数在结束后归零。
 */

const env = process.env;

/** 构造一个可控并发上限、极短超时的闸门（避免单测里真等 3s） */
function makeGate(max: number, timeoutMs: number): LoginGate {
  env.LOGIN_MAX_CONCURRENT = String(max);
  env.LOGIN_ACQUIRE_TIMEOUT_MS = String(timeoutMs);
  const g = new LoginGate();
  delete env.LOGIN_MAX_CONCURRENT;
  delete env.LOGIN_ACQUIRE_TIMEOUT_MS;
  return g;
}

const tick = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));

describe('LoginGate 信号量基本语义', () => {
  it('默认配置下 active/queued 初始为 0', () => {
    const g = makeGate(4, 3000);
    assert.equal(g.active, 0);
    assert.equal(g.queued, 0);
  });

  it('未满时 run 立即执行并返回结果，结束后计数归零', async () => {
    const g = makeGate(2, 3000);
    const r = await g.run(async () => 42);
    assert.equal(r, 42);
    assert.equal(g.active, 0);
    assert.equal(g.queued, 0);
  });

  it('任务抛错也释放槽位（finally），异常原样上抛', async () => {
    const g = makeGate(1, 3000);
    await assert.rejects(() => g.run(async () => { throw new Error('boom'); }), /boom/);
    assert.equal(g.active, 0);
    // 槽位已释放，下一个可以立即执行
    assert.equal(await g.run(async () => 'ok'), 'ok');
  });
});

describe('LoginGate 并发限制与排队', () => {
  it('超过上限的请求排队，前一个释放后依次放行', async () => {
    const g = makeGate(1, 3000);
    const order: string[] = [];
    // 第一个占住唯一槽位 60ms
    const p1 = g.run(async () => { order.push('a-start'); await tick(60); order.push('a-end'); });
    // 让出事件循环，确保 p1 已取得槽位
    await tick(5);
    assert.equal(g.active, 1);
    // 第二个进来应排队（active 仍 1，queued 1）
    const p2 = g.run(async () => { order.push('b-start'); order.push('b-end'); });
    await tick(5);
    assert.equal(g.active, 1);
    assert.equal(g.queued, 1);
    await Promise.all([p1, p2]);
    // b 在 a 之后才开始 => 证明排队生效
    assert.deepEqual(order, ['a-start', 'a-end', 'b-start', 'b-end']);
    assert.equal(g.active, 0);
    assert.equal(g.queued, 0);
  });

  it('排队超时抛 503（ServiceUnavailableException）', async () => {
    const g = makeGate(1, 40);
    // 占住槽位 120ms（远超 40ms 超时）
    const holder = g.run(async () => { await tick(120); });
    await tick(5);
    // 第二个排队 40ms 后应被拒
    await assert.rejects(
      () => g.run(async () => 'never'),
      (e: any) => e?.status === 503 || /登录繁忙/.test(String(e?.message)),
    );
    await holder;
    assert.equal(g.active, 0);
    assert.equal(g.queued, 0);
  });

  it('多个等待者按 FIFO 顺序放行', async () => {
    const g = makeGate(1, 3000);
    const seq: number[] = [];
    const p0 = g.run(async () => { await tick(30); });
    await tick(5);
    const ps = [1, 2, 3].map((n) => g.run(async () => { seq.push(n); }));
    await Promise.all([p0, ...ps]);
    assert.deepEqual(seq, [1, 2, 3]);
    assert.equal(g.active, 0);
  });
});
