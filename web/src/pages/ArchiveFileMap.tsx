import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { Button, Empty, Input, Select, Spin, Tag } from 'antd';
import { archiveApi } from '@/api/modules';
import type { ArchiveMapNode, ArchiveMapResponse } from '@/api/types/archive';
import { withToken } from '../utils/download';
import { chartPalette, palette } from '@/theme';

/**
 * 项目文件地图（导图视图 · 借鉴「案序」的导图式文件整理）。
 *
 * 数据来自 `GET /archive/map`（同一份 collectAll 的树形视图）：项目根 → 分类 → 合同文件夹 → 收领单/月度结算单/总结算书 → 文件。
 * 交互：单击文件夹折叠/展开 · 拖动平移 · 滚轮以鼠标为锚点缩放（0.25x–3x）· 搜索 · 类型筛选 · 点击文件在线打开（/archive/file?path=）。
 * 布局：按节点固定高度排（目录 51 / 文件 30），同列留 8px 间隙 → 节点互不遮挡。
 */

const COLW = [215, 200, 320, 150, 280, 150];
const COL_GAP = 54;
const VGAP = 8;
const PAD = 24;
const H_DIR = 51;
const H_FILE = 30;
const H_ROOT = 51;
const ZMIN = 0.25;
const ZMAX = 3;

interface Placed { n: ArchiveMapNode; depth: number; x: number; y: number; w: number; h: number; }

const colW = (d: number) => COLW[Math.min(d, COLW.length - 1)];
const heightOf = (n: ArchiveMapNode) => (n.kind === 'file' ? H_FILE : n.kind === 'root' ? H_ROOT : H_DIR);

function layoutTree(root: ArchiveMapNode, closed: Set<string>, keep: Set<string> | null): { placed: Placed[]; edges: [Placed, Placed][] } {
  const placed: Placed[] = [];
  const edges: [Placed, Placed][] = [];
  let y = PAD;
  const visible = (n: ArchiveMapNode) => !keep || keep.has(n.id);
  const colX = [PAD];
  for (let d = 1; d < 8; d++) colX[d] = colX[d - 1] + colW(d - 1) + COL_GAP;

  const walk = (n: ArchiveMapNode, depth: number, parent: Placed | null): { top: number; bottom: number } | null => {
    if (keep && !keep.has(n.id)) return null;
    const rec: Placed = { n, depth, x: colX[Math.min(depth, 7)], y: 0, w: colW(depth), h: heightOf(n) };
    const kids = (n.children || []).filter((k) => visible(k) && !closed.has(n.id));
    if (!kids.length) {
      rec.y = y;
      y += rec.h + VGAP;
      placed.push(rec);
      if (parent) edges.push([parent, rec]);
      return { top: rec.y, bottom: rec.y + rec.h };
    }
    const ranges: { top: number; bottom: number }[] = [];
    for (const k of kids) {
      const r = walk(k, depth + 1, rec);
      if (r) ranges.push(r);
    }
    if (!ranges.length) {
      rec.y = y;
      y += rec.h + VGAP;
      placed.push(rec);
      if (parent) edges.push([parent, rec]);
      return { top: rec.y, bottom: rec.y + rec.h };
    }
    const top = ranges[0].top;
    const bottom = ranges[ranges.length - 1].bottom;
    rec.y = Math.round((top + bottom) / 2 - rec.h / 2);
    placed.push(rec);
    if (parent) edges.push([parent, rec]);
    return { top: Math.min(top, rec.y), bottom: Math.max(bottom, rec.y + rec.h) };
  };
  walk(root, 0, null);
  return { placed, edges };
}

const CATS: string[] = [...chartPalette, palette.warning, palette.accentAmber];
const NEUTRAL = palette.mutedSoft;
const colorFor = (n: ArchiveMapNode, rootKids: string[]) => {
  if (n.kind === 'root' || n.kind === 'file') return NEUTRAL;
  const first = n.id.split('/')[0];
  const idx = rootKids.indexOf(first);
  return CATS[(idx < 0 ? 0 : idx) % CATS.length];
};

export function ArchiveFileMap() {
  const [map, setMap] = useState<ArchiveMapResponse | null>(null);
  const [loading, setLoading] = useState(true);
  const [query, setQuery] = useState('');
  const [extFilter, setExtFilter] = useState<string | undefined>(undefined);
  const [closed, setClosed] = useState<Set<string>>(new Set());
  const [scale, setScale] = useState(1);
  const [tx, setTx] = useState(0);
  const [ty, setTy] = useState(0);
  const wrapRef = useRef<HTMLDivElement>(null);
  const dragRef = useRef<{ down: boolean; moved: boolean; sx: number; sy: number; stx: number; sty: number } | null>(null);

  const load = useCallback(() => {
    setLoading(true);
    archiveApi
      .map()
      .then((res: any) => {
        setMap(res);
        // 初始化：只展开到第一层分类（root → 分类），合同文件夹、子目录折叠
        const initClosed = new Set<string>();
        (function walk(n: ArchiveMapNode, depth: number) {
          if (n.kind === 'dir' && depth >= 2) initClosed.add(n.id);
          (n.children || []).forEach((c) => walk(c, depth + 1));
        })(res.root, 0);
        setClosed(initClosed);
      })
      .finally(() => setLoading(false));
  }, []);

  useEffect(() => { load(); }, [load]);

  const root = map?.root;
  const rootKids = useMemo(() => (root?.children || []).slice(0, 8).map((c) => c.name), [root]);

  // 过滤：有命中子孙的目录 + 命中文件
  const keep = useMemo<Set<string> | null>(() => {
    if (!query.trim() && !extFilter) return null;
    const set = new Set<string>();
    const q = query.trim().toLowerCase();
    const hitFile = (n: ArchiveMapNode) =>
      (!q || n.name.toLowerCase().includes(q)) && (!extFilter || n.ext === extFilter);
    const addAll = (n: ArchiveMapNode) => { set.add(n.id); (n.children || []).forEach(addAll); };
    const walk = (n: ArchiveMapNode, anc: string[]): boolean => {
      let hit = false;
      if (n.kind === 'file') {
        hit = hitFile(n);
        if (hit) { set.add(n.id); anc.forEach((a) => set.add(a)); }
        return hit;
      }
      // 目录名命中（如「收领单」「2026年1月」「HT-2026-0001-…合同」）→ 整个子树都在命中范围内
      if (q && n.name.toLowerCase().includes(q)) {
        anc.forEach((a) => set.add(a));
        addAll(n);
        return true;
      }
      let any = false;
      for (const c of n.children || []) if (walk(c, [...anc, n.id])) any = true;
      if (any) set.add(n.id);
      return any;
    };
    if (root) walk(root, []);
    return set;
  }, [root, query, extFilter]);

  const { placed, edges } = useMemo(
    () => (root ? layoutTree(root, keep ? new Set<string>() : closed, keep) : { placed: [], edges: [] }),
    [root, closed, keep],
  );

  const canvasW = useMemo(() => Math.max(1100, ...placed.map((p) => p.x + p.w)) + 40, [placed]);
  const canvasH = useMemo(() => Math.max(...placed.map((p) => p.y), 0) + 120, [placed]);

  const clamp = (s: number) => Math.max(ZMIN, Math.min(ZMAX, s));
  const zoomAt = (next: number, cx: number, cy: number) => {
    const ns = clamp(next);
    const k = ns / scale;
    setTx(cx - (cx - tx) * k);
    setTy(cy - (cy - ty) * k);
    setScale(ns);
  };
  const zoomCenter = (f: number) => {
    const w = wrapRef.current;
    if (w) zoomAt(scale * f, w.clientWidth / 2, w.clientHeight / 2);
  };
  const fit = () => {
    const w = wrapRef.current;
    if (!w) return;
    setScale(Math.max(ZMIN, Math.min(1, Math.min(w.clientWidth / canvasW, w.clientHeight / canvasH))));
    setTx(0); setTy(0);
  };

  // 用 ref 保存最新的 scale/tx/ty，滚轮监听只挂一次（不依赖闭包旧值）
  const viewRef = useRef({ scale, tx, ty });
  viewRef.current = { scale, tx, ty };

  // 滚轮缩放（非 passive，才能 preventDefault）
  useEffect(() => {
    const w = wrapRef.current;
    if (!w) return;
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      const r = w.getBoundingClientRect();
      const unit = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? 200 : 1;
      const v = viewRef.current;
      const ns = clamp(v.scale * Math.pow(1.0018, -e.deltaY * unit));
      const k = ns / v.scale;
      const cx = e.clientX - r.left;
      const cy = e.clientY - r.top;
      setTx(cx - (cx - v.tx) * k);
      setTy(cy - (cy - v.ty) * k);
      setScale(ns);
    };
    w.addEventListener('wheel', onWheel, { passive: false });
    return () => w.removeEventListener('wheel', onWheel);
  }, [map]);   // map 变化（首屏加载完 → ref 才出现）后重新挂监听

  const onPointerDown = (e: React.PointerEvent) => {
    if (e.button !== 0) return;
    if ((e.target as HTMLElement).closest('.fm-zoombar')) return;
    dragRef.current = { down: true, moved: false, sx: e.clientX, sy: e.clientY, stx: tx, sty: ty };
  };
  const onPointerMove = (e: React.PointerEvent) => {
    const d = dragRef.current;
    if (!d || !d.down) return;
    const dx = e.clientX - d.sx, dy = e.clientY - d.sy;
    if (!d.moved && Math.abs(dx) + Math.abs(dy) > 4) d.moved = true;
    if (d.moved) { setTx(d.stx + dx); setTy(d.sty + dy); }
  };
  // 拖动（指针移动 > 4px）结束后的那次 click 要吞掉：否则在文件节点上拖一下松手会误开文件、
  // 在目录节点上拖动会误折叠（2026-12-20 审计修）。pointerup → click 同步派发，setTimeout(0) 再解除。
  const suppressClickRef = useRef(false);
  const onPointerUp = () => {
    if (dragRef.current?.moved) {
      suppressClickRef.current = true;
      setTimeout(() => { suppressClickRef.current = false; }, 0);
    }
    if (dragRef.current) dragRef.current.down = false;
  };

  const toggle = (id: string) => {
    setClosed((prev) => { const s = new Set(prev); if (s.has(id)) s.delete(id); else s.add(id); return s; });
  };

  const openFile = (n: ArchiveMapNode) => {
    if (n.zipPath) window.open(withToken(archiveApi.fileUrl(n.zipPath)));
  };

  /** 节点点击（文件 / 目录统一入口）：刚拖动过就吞掉这次 click */
  const onNodeClick = (n: ArchiveMapNode) => {
    if (suppressClickRef.current) { suppressClickRef.current = false; return; }
    if (n.kind === 'file') openFile(n);
    else toggle(n.id);
  };

  if (loading) return <Spin style={{ display: 'block', margin: '60px auto' }} />;
  if (!root) return <Empty description="暂无文件地图数据" />;
  // 搜索/筛选没有任何命中：给出空态（避免一整块白板不知所以）
  if (keep && placed.length === 0) {
    return (
      <div>
        <div style={{ display: 'flex', alignItems: 'center', gap: 10, flexWrap: 'wrap', padding: '8px 0 10px' }}>
          <Input placeholder="搜索文件 / 目录…" allowClear style={{ width: 240 }} value={query} onChange={(e) => setQuery(e.target.value)} />
          <Button onClick={() => { setQuery(''); setExtFilter(undefined); }}>清空筛选</Button>
        </div>
        <Empty description="没有匹配的文件或目录" />
      </div>
    );
  }

  const exts = Object.keys(root.extCounts || {}).sort();

  return (
    <div>
      <style>{`
        .fm-wrap{position:relative;border-top:1px solid var(--cms-hairline);overflow:hidden;height:720px;cursor:grab;touch-action:none;background:var(--cms-canvas)}
        .fm-wrap.dragging{cursor:grabbing}
        .fm-canvas{position:absolute;left:0;top:0;transform-origin:0 0;will-change:transform}
        .fm-node{position:absolute;border-radius:10px;border:1px solid var(--cms-hairline);background:var(--cms-paper);box-sizing:border-box;cursor:pointer;user-select:none;overflow:hidden}
        .fm-node:hover{border-color:var(--cms-primary)}
        .fm-node .nm{font-size:13px;line-height:1.35;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;padding:0 10px}
        .fm-node .sub{font-size:11px;color:var(--cms-muted-soft);margin-top:2px;white-space:nowrap;padding:0 10px}
        .fm-node.root{background:var(--cms-surface-dark);color:var(--cms-on-dark);border-color:var(--cms-surface-dark);border-radius:12px}
        .fm-node.root .sub{color:var(--cms-on-dark-soft)}
        .fm-node.cat{background:var(--cms-surface-soft)}
        .fm-node.dir{background:var(--cms-paper)}
        .fm-node.file{background:var(--cms-paper);border-style:dashed}
        .fm-node.hl{border-color:var(--cms-primary);background:var(--cms-surface-soft)}
        .fm-toggle{position:absolute;right:-11px;top:50%;transform:translateY(-50%);width:20px;height:20px;border-radius:50%;border:1px solid var(--cms-hairline);background:var(--cms-paper);color:var(--cms-muted);font-size:12px;line-height:18px;text-align:center}
        .fm-zoombar{position:absolute;left:14px;bottom:14px;display:flex;gap:6px;z-index:5}
        .fm-pct{display:inline-flex;align-items:center;justify-content:center;min-width:52px;height:30px;font-size:12px;color:var(--cms-muted);border:1px solid var(--cms-hairline);border-radius:8px;background:var(--cms-paper);padding:0 6px;cursor:pointer}
      `}</style>
      <div style={{ display: 'flex', alignItems: 'center', gap: 10, flexWrap: 'wrap', padding: '8px 0 10px' }}>
        <Input
          placeholder="搜索文件 / 目录…"
          allowClear
          style={{ width: 240 }}
          value={query}
          onChange={(e) => setQuery(e.target.value)}
        />
        <Select
          style={{ width: 150 }}
          placeholder="全部类型"
          allowClear
          value={extFilter}
          options={exts.map((x) => ({ value: x, label: `${x} · ${root.extCounts?.[x] ?? 0}` }))}
          onChange={(v) => setExtFilter(v)}
        />
        <Button onClick={() => setClosed(new Set())}>展开全部</Button>
        <Button onClick={() => { const s = new Set<string>(); (function w(n: ArchiveMapNode) { if (n.kind !== 'file' && n.children?.length) s.add(n.id); (n.children || []).forEach(w); })(root); setClosed(s); }}>折叠全部</Button>
        <Button onClick={fit}>适应窗口</Button>
      </div>
      <div
        className={`fm-wrap${dragRef.current?.moved ? ' dragging' : ''}`}
        ref={wrapRef}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerCancel={onPointerUp}
      >
        <div className="fm-canvas" style={{ width: canvasW, height: canvasH, transform: `translate(${tx}px,${ty}px) scale(${scale})` }}>
          <svg width={canvasW} height={canvasH} style={{ position: 'absolute', left: 0, top: 0, overflow: 'visible', pointerEvents: 'none' }}>
            {edges.map(([a, b], i) => {
              const x1 = a.x + a.w, y1 = a.y + 18;
              const x2 = b.x, y2 = b.y + 18;
              const mx = (x1 + x2) / 2;
              return (
                <path key={i} d={`M ${x1} ${y1} C ${mx} ${y1}, ${mx} ${y2}, ${x2} ${y2}`} fill="none" stroke={colorFor(a.n, rootKids)} strokeWidth={1.6} opacity={0.72} />
              );
            })}
          </svg>
          {placed.map((p) => {
            const n = p.n;
            const cls = n.kind === 'root' ? 'root' : n.kind === 'file' ? 'file' : p.depth === 1 ? 'cat' : 'dir';
            const hasKids = n.kind !== 'file' && (n.children?.length ?? 0) > 0;
            return (
              <div
                key={n.id}
                className={`fm-node ${cls}${keep ? ' hl' : ''}`}
                style={{ left: p.x, top: p.y, width: p.w, height: p.h, ...(n.kind !== 'file' && n.kind !== 'root' ? { borderLeft: `4px solid ${colorFor(n, rootKids)}` } : {}) }}
                onClick={() => onNodeClick(n)}
                title={n.name}
              >
                <div className="nm" style={{ paddingTop: n.kind === 'file' ? 5 : 7 }}>{n.name}</div>
                {n.kind !== 'file' && (
                  <div className="sub">
                    📁 {n.fileCount} 个 · {Object.entries(n.extCounts || {}).map(([k, v]) => `${k} ${v}`).join(' · ')}
                  </div>
                )}
                {hasKids && <div className="fm-toggle">{closed.has(n.id) ? '＋' : '－'}</div>}
                {n.kind === 'file' && n.ext && <Tag style={{ marginLeft: 8, fontSize: 10, lineHeight: '14px' }}>{n.ext}</Tag>}
              </div>
            );
          })}
        </div>
        <div className="fm-zoombar">
          <Button size="small" onClick={() => zoomCenter(1 / 1.2)}>－</Button>
          <span className="fm-pct" onClick={() => { const w = wrapRef.current; if (w) zoomAt(1, w.clientWidth / 2, w.clientHeight / 2); }}>{Math.round(scale * 100)}%</span>
          <Button size="small" onClick={() => zoomCenter(1.2)}>＋</Button>
          <Button size="small" onClick={fit}>适应窗口</Button>
        </div>
      </div>
      <div style={{ padding: '8px 0 0', color: 'var(--cms-muted-soft)', fontSize: 12 }}>
        共 <b>{placed.filter((p) => p.n.kind === 'file').length}</b> / {root.fileCount} 个文件 · 拖动画布平移 · 滚轮缩放 · 单击目录折叠 / 展开 · 点击文件在线打开
      </div>
    </div>
  );
}
