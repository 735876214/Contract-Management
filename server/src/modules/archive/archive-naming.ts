/**
 * 项目资料归档的**命名与目录纯逻辑**（附件需求 2026-10-17）。
 *
 * 为什么单独抽零依赖文件：命名规则错了会让归档包「看起来对、实际对不上业务」
 * （如发票的账期取错字段、重名覆盖），且这些规则要被 `archiveNaming.spec.mts` 直接加载锁定
 * （`.mts` 硬约束：零相对 import）。IO（查库、读文件、zip）在 `archive.service.ts`。
 *
 * 口径（业务 2026-10-17 逐条确认）：
 * - 目录第一段 = `Project.nameAbbr`（文字版简称），为空回退 `name`；
 * - 收领单/发票 = `供应商-物资-结算账期-单据名.pdf`（**图片统一转单页 PDF**，扩展名固定 .pdf）；
 * - 月度结算单/总结算书是 **Excel**（系统数据导出，不是上传附件）；
 * - 分包领用按分包商分目录、盈亏分析按账期导出；
 * - 重名自动追加 `(2)`；空目录放 `_说明.txt`（占位可见）。
 */

/** 收集到的单个文件（IO 前的中间形态） */
export interface ArchiveFile {
  /** ZIP 内相对路径（已含项目简称与目录序号，POSIX `/` 分隔） */
  zipPath: string;
  /** 原始显示名（entries 接口给前端看） */
  fileName: string;
  /** StorageService 键（真实落盘文件）；Excel 动态生成时为空 */
  storageKey?: string;
  /** 动态生成的内容（Excel）；真实文件时为空 */
  buffer?: Buffer;
  /** 图片转 PDF：storageKey 指向 jpg/png 时为 true（service 读出后调 imageToPdf） */
  isImage?: boolean;
}

/** 归档目录分类（注册表；与 `archiveCategories.ts` 配套） */
export interface ArchiveCategory {
  key: string;
  /** ZIP 内目录（相对项目根，POSIX `/`，带序号前缀） */
  dir: string;
  label: string;
}

/** 项目简称段：nameAbbr 为空回退 name；再为空用「未命名项目」 */
export function projectRootOf(nameAbbr: string | null | undefined, name: string | null | undefined): string {
  return sanitizeSegment(nameAbbr || name || '未命名项目');
}

/** 目录段清洗：ZIP 路径非法字符（`\/:*?"<>|`）替换为 `_`，去首尾空白与点 */
export function sanitizeSegment(input: string): string {
  return String(input || '')
    .replace(/[\\/:*?"<>|]/g, '_')
    .replace(/^[\s.]+|[\s.]+$/g, '')
    .trim() || '_';
}

/** 从 StorageService 键/URL 提取扩展名（含点，小写；无扩展名返回 ''） */
export function extOf(keyOrName: string): string {
  const name = String(keyOrName || '').split('/').pop() || '';
  const i = name.lastIndexOf('.');
  return i < 0 ? '' : name.slice(i).toLowerCase();
}

/**
 * 「供应商-物资-结算账期-单据名」式命名（收领单/发票）。
 * ⚠️ 图片统一转单页 PDF：无论原文件是 jpg/png 还是 pdf，**扩展名一律 .pdf**（修正 5）。
 * 各段缺省时段位用 `-` 占位（保持"四段式"结构可读，与需求举例一致）。
 */
export function businessFileName(
  parts: { supplier?: string | null; material?: string | null; period?: string | null; docName: string },
  _forcePdf: boolean,
): string {
  const seg = (v: string | null | undefined) => sanitizeSegment(v || '-') || '-';
  const base = `${seg(parts.supplier)}-${seg(parts.material)}-${seg(parts.period)}-${sanitizeSegment(parts.docName)}`;
  return `${base}.pdf`;
}

/**
 * 「供应商-物资-结算账期-单据名」式命名，但**保留真实扩展名**。
 *
 * 用于收领单/发票里**不能转 PDF** 的附件（如 docx、gif/webp/bmp）：`businessFileName()` 恒输出 .pdf，
 * 而这些文件会原样打包（`imageToPdf` 回退），若仍叫 .pdf 就会出现「名字是 PDF、内容是 Word/PNG」打不开的文件。
 */
export function businessFileNameKeepExt(
  parts: { supplier?: string | null; material?: string | null; period?: string | null; docName: string },
  originalName: string | null | undefined,
): string {
  const seg = (v: string | null | undefined) => sanitizeSegment(v || '-') || '-';
  const base = `${seg(parts.supplier)}-${seg(parts.material)}-${seg(parts.period)}-${sanitizeSegment(parts.docName)}`;
  return `${base}${extOf(originalName || '') || '.bin'}`;
}

/** 非图片附件的命名：保留原扩展名，主体可带前缀（如 `合同编号-文件名`） */
export function prefixedFileName(prefix: string, originalName: string): string {
  const ext = extOf(originalName);
  const base = sanitizeSegment(originalName.slice(0, originalName.length - ext.length)) || '附件';
  return `${sanitizeSegment(prefix)}-${base}${ext}`;
}

/** 重名消解：已存在同名路径时追加 (2)、(3)…（保留扩展名） */
export function dedupePath(existing: Set<string>, desired: string): string {
  if (!existing.has(desired)) return desired;
  const i = desired.lastIndexOf('.');
  const base = i < 0 ? desired : desired.slice(0, i);
  const ext = i < 0 ? '' : desired.slice(i);
  let n = 2;
  while (existing.has(`${base}(${n})${ext}`)) n += 1;
  return `${base}(${n})${ext}`;
}

/** 空目录的占位说明文件名 */
export const PLACEHOLDER_NAME = '_说明.txt';

/** 占位说明文案（让包内目录结构与需求一致、空目录可见） */
export function placeholderText(dir: string, label: string): string {
  return [
    `目录：${dir}`,
    `来源：${label}`,
    '',
    '当前该目录下暂无文件。可能原因：对应业务模块尚未录入数据，或尚未上传附件。',
    '待该模块产生数据/附件后，重新执行「一键下载全部」即可在此目录看到对应文件。',
    '',
  ].join('\r\n');
}

/** 账期目录段：`2026.1` → `2026年1月`（需求举例 `月度结算单/2026年1月/…`） */
export function periodDirOf(period: string | null | undefined): string {
  const raw = String(period || '').trim();
  const m = raw.match(/^(\d{4})[.\-/年]\s*(\d{1,2})/);
  if (m) return `${m[1]}年${Number(m[2])}月`;
  return sanitizeSegment(raw || '未分账期');
}

/** 图片 → 单页 PDF 后的 ZIP 文件名（收领单/发票专用：强制 .pdf） */
export function imagePdfName(
  parts: { supplier?: string | null; material?: string | null; period?: string | null; docName: string },
): string {
  return businessFileName(parts, true);
}

/**
 * 按合同归档（第二版口径）· 合同文件夹名 = `<合同编号>-<合同名称>`（三处同一套，1/5/8 分支同名对应）。
 * - 例：`contractFolderName('HT-2026-001', '施工总承包合同') === 'HT-2026-001-施工总承包合同'`
 * - 过 `sanitizeSegment`（ZIP 路径非法字符 → `_`）；
 * - **整体限 60 字**（按码点截断）；
 * - 合同编号为空（理论不出现）回退 `合同-<id 前6位>`（用 `fallbackId` 传入）；
 * - 缺段用 `-` 占位（同 businessFileName 的既有做法）。
 */
export const CONTRACT_FOLDER_MAX = 60;
export function contractFolderName(
  code: string | null | undefined,
  name: string | null | undefined,
  fallbackId?: string | null,
): string {
  const rawC = String(code ?? '').trim();
  const rawN = String(name ?? '').trim();
  const c = rawC ? sanitizeSegment(rawC).trim() : '';
  const n = rawN ? sanitizeSegment(rawN).trim() : '';
  let joined: string;
  if (!c) joined = fallbackId ? `合同-${String(fallbackId).slice(0, 6)}` : `合同-${n || '未命名'}`;
  else joined = `${c}-${n || c}`;
  const cps = [...joined];
  return cps.length > CONTRACT_FOLDER_MAX ? cps.slice(0, CONTRACT_FOLDER_MAX).join('').trim() : joined;
}

/** 未关联合同的单据文件夹（排在最后） */
export const UNLINKED_CONTRACT_FOLDER = '未关联合同';

/** 按合同归档的分类：把 `cat.dir`（合同内逻辑路径）插到合同文件夹之下 → `5.物资结算/<folder>/收领单` */
export function contractScopedDir(cat: { dir: string }, folder: string): string {
  const i = cat.dir.indexOf('/');
  if (i < 0) return `${cat.dir}/${folder}`;
  return `${cat.dir.slice(0, i)}/${folder}${cat.dir.slice(i)}`;
}

/** 判断一个 zipPath 属于哪个归档分类（含按合同归档后的新结构，如 `5.物资结算/<cf>/收领单/x.pdf`） */
export function categoryMatchesZipPath(
  zipPath: string,
  root: string,
  cat: { dir: string; contractScoped?: boolean },
): boolean {
  const p = String(zipPath || '');
  if (!p.startsWith(`${root}/`)) return false;
  const rel = p.slice(root.length + 1);
  if (rel.startsWith(`${cat.dir}/`)) return true;
  if (!cat.contractScoped) return false;
  const i = cat.dir.indexOf('/');
  if (i < 0) return false;
  const head = cat.dir.slice(0, i);
  const tail = cat.dir.slice(i);            // '/收领单'
  if (!rel.startsWith(`${head}/`)) return false;
  const rest = rel.slice(head.length + 1);
  const j = rest.indexOf('/');
  if (j < 0) return false;
  return rest.slice(j).startsWith(`${tail}/`);
}

/** 归档清单/索引文件的固定名（放包根，便于一眼找到「包里都有什么」） */
export const MANIFEST_NAME = '_归档清单.xlsx';

/** 归档清单里的一行（纯模型；真正的 xlsx 写出在 archive.service） */
export interface ArchiveManifestRow {
  /** 序号（1 起） */
  seq: number;
  /** 包内目录（相对项目根，POSIX `/`；根级文件为空串） */
  dir: string;
  /** 文件名 */
  fileName: string;
  /** 来源业务模块（目录注册表 sourceModule） */
  sourceModule: string;
  /** 文件大小（字节；未知时为 null） */
  size: number | null;
}

/** 从 ZIP 内相对路径拆出「目录 / 文件名」两段（POSIX `/`；无目录时 dir 为空串） */
export function splitZipPath(zipPath: string): { dir: string; fileName: string } {
  const p = String(zipPath || '');
  const i = p.lastIndexOf('/');
  if (i < 0) return { dir: '', fileName: p };
  return { dir: p.slice(0, i), fileName: p.slice(i + 1) };
}

/**
 * 由收集到的文件列表生成**归档清单行**（纯函数，便于单测）。
 *
 * @param files 收集结果（按打包顺序）
 * @param root 项目根目录段（清单里把目录显示为「相对项目根」，不含项目名本身更易读；这里保留完整相对路径）
 * @param dirModuleOf 目录段 → 来源模块标签（由目录注册表提供；命中不到时用空串）
 * @param sizeOf 取文件大小（打包时已知；目录树场景未知则返回 null）
 */
export function buildManifestRows(
  files: ReadonlyArray<{ zipPath: string; fileName: string }>,
  dirModuleOf: (dir: string) => string,
  sizeOf?: (zipPath: string) => number | null,
): ArchiveManifestRow[] {
  return files.map((f, idx) => {
    const { dir, fileName } = splitZipPath(f.zipPath);
    return {
      seq: idx + 1,
      dir,
      fileName,
      sourceModule: dirModuleOf(dir),
      size: sizeOf ? sizeOf(f.zipPath) : null,
    };
  });
}
