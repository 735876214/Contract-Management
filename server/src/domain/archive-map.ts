/**
 * 项目文件地图（导图）· 纯函数原语（零 DB、零装饰器、可被 `.mts` spec 直接加载）。
 *
 * 借鉴「案序」的导图式文件整理：把项目资料归档 `zipPath` 的扁平列表，按 `/` 拆段
 * 还原成「项目根 → 分类 → 子目录（账期 / 分包商）→ 文件」的树，
 * 并给每个目录节点算一份「类型汇总」（扩展名 → 数量，对应案序卡片上的「Excel 7」）。
 *
 * 输入只依赖 `ArchiveFile` 的 `zipPath`（实为 `<projectRoot>/<归档目录>/<子目录…>/<文件名>`），
 * 不查库、不改名——树的形状完全由 collectAll 的既有口径决定，本模块只做重新归类。
 */

export interface ArchiveMapNode {
  /** 稳定 id：'root' 或去掉项目根后的路径（如 '5.物资结算/月度结算单/2026年1月'） */
  id: string;
  /** 段名（根 = 项目根名） */
  name: string;
  kind: 'root' | 'dir' | 'file';
  /** 自身 + 子孙的文件数（file 恒为 1） */
  fileCount: number;
  /** 仅 root/dir：扩展名（小写、不带点）→ 数量；无扩展名归 'other' */
  extCounts?: Record<string, number>;
  children?: ArchiveMapNode[];
  /** 仅 file：ZIP 内相对路径（前端用来打开 /archive/file?path=） */
  zipPath?: string;
  /** 仅 file：小写扩展名，不带点（无扩展名 = 'other'） */
  ext?: string;
  /** 仅 file：真实落盘文件的存储键（有则可直接 /api/files/<key> 打开） */
  storageKey?: string;
  /** 仅 file：true = 实时导出的 Excel（无 storageKey） */
  generated?: boolean;
}

export interface ArchiveMapFileInput {
  zipPath: string;
  storageKey?: string;
}

/** 打包占位文件（打包时才有，不进地图） */
export const ARCHIVE_MAP_PLACEHOLDER = '_说明.txt';

/** 取文件名的扩展名归类（小写、不带点）；无扩展名 → 'other' */
export function extKeyOfName(name: string): string {
  const base = String(name || '').split('/').pop() || '';
  const i = base.lastIndexOf('.');
  if (i <= 0 || i === base.length - 1) return 'other';
  return base.slice(i + 1).toLowerCase() || 'other';
}

interface DirAcc {
  name: string;
  /** 相对项目根（不含项目根）的路径，作为 id */
  id: string;
  children: Map<string, DirAcc>;
  files: ArchiveMapNode[];
}

function newAcc(name: string, id: string): DirAcc {
  return { name, id, children: new Map(), files: [] };
}

/** 统一比较：中文 + 数字感知（`1.合同…` 排在 `2.…` 前，不被字典序排成 1,10,11,13,2） */
function cmpName(a: string, b: string): number {
  return a.localeCompare(b, 'zh-Hans-CN', { numeric: true });
}

/**
 * 把 `collectAll` 的 zipPath 列表构建成「项目根 → 分类 → 子目录 → 文件」树。
 *
 * 规则（契约，见 `server/test/archiveMap.spec.mts`）：
 * - 剥掉首段 projectRoot（若 zipPath 以 `projectRoot/` 开头）；否则按全路径拆；
 * - `_说明.txt` 占位跳过；
 * - 同层：目录在前（按名）、文件在后（按名）；
 * - `fileCount` = 子孙文件数；`extCounts` 汇总子孙的扩展名；
 * - 空列表 → 只有 root（fileCount 0）。
 */
export function buildArchiveMap(files: ArchiveMapFileInput[], projectRoot: string): ArchiveMapNode {
  const rootName = projectRoot || '项目';
  const root = newAcc(rootName, 'root');
  const prefix = projectRoot ? `${projectRoot}/` : '';

  for (const f of files) {
    const zipPath = String(f.zipPath || '');
    if (!zipPath) continue;
    let rest = zipPath;
    if (prefix && rest.startsWith(prefix)) rest = rest.slice(prefix.length);
    const segs = rest.split('/').filter(Boolean);
    if (!segs.length) continue;
    const fileName = segs[segs.length - 1];

    const dirPath = segs.slice(0, -1).join('/');
    if (fileName === ARCHIVE_MAP_PLACEHOLDER) {
      // 空目录占位（_说明.txt）不进树，但它所在的目录要出现（如：没有签章件的合同文件夹 · 空合同文件夹）
      let acc = root;
      for (let i = 0; i < segs.length - 1; i++) {
        const seg = segs[i];
        let next = acc.children.get(seg);
        if (!next) {
          next = newAcc(seg, segs.slice(0, i + 1).join('/'));
          acc.children.set(seg, next);
        }
        acc = next;
      }
      continue;
    }
    let acc = root;
    for (let i = 0; i < segs.length - 1; i++) {
      const seg = segs[i];
      let next = acc.children.get(seg);
      if (!next) {
        next = newAcc(seg, i === 0 && dirPath === seg ? seg : segs.slice(0, i + 1).join('/'));
        acc.children.set(seg, next);
      }
      acc = next;
    }
    const ext = extKeyOfName(fileName);
    const node: ArchiveMapNode = {
      id: `${dirPath}/${fileName}`,
      name: fileName,
      kind: 'file',
      fileCount: 1,
      zipPath,
      ext,
    };
    if (f.storageKey) node.storageKey = f.storageKey;
    else node.generated = true;
    acc.files.push(node);
  }

  return finalizeDir(root, true);
}

function finalizeDir(acc: DirAcc, isRoot = false): ArchiveMapNode {
  const extCounts: Record<string, number> = {};
  const childNodes: ArchiveMapNode[] = [];

  const dirs = [...acc.children.values()].sort((a, b) => cmpName(a.name, b.name));
  for (const d of dirs) childNodes.push(finalizeDir(d));

  const fl = [...acc.files].sort((a, b) => cmpName(a.name, b.name));
  for (const f of fl) childNodes.push(f);

  for (const n of childNodes) {
    if (n.kind === 'file') {
      const k = n.ext || 'other';
      extCounts[k] = (extCounts[k] || 0) + 1;
    } else {
      for (const [k, v] of Object.entries(n.extCounts || {})) extCounts[k] = (extCounts[k] || 0) + v;
    }
  }
  for (const k of Object.keys(extCounts)) if (!extCounts[k]) delete extCounts[k];

  const fileCount = childNodes.reduce((s, n) => s + n.fileCount, 0);
  const node: ArchiveMapNode = {
    id: acc.id,
    name: acc.name,
    kind: isRoot ? 'root' : 'dir',
    fileCount,
    extCounts,
    children: childNodes,
  };
  return node;
}
