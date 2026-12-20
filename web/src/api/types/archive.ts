/**
 * 项目资料归档域（`archiveApi`）。真理源：`server/src/modules/archive/*`。
 * 目录树 + 打包下载地址；无金额字段。
 */

/** 归档目录树节点（`GET /archive/entries`）。形状为宽松的树节点（后端按目录结构生成）。 */
export interface ArchiveEntry {
  key: string;
  title: string;
  /** 是否为目录 */
  isDir?: boolean;
  count?: number;
  children?: ArchiveEntry[];
  [extra: string]: unknown;
}


/** 文件地图节点（`GET /archive/map`，形态与 server/src/domain/archive-map.ts 的 ArchiveMapNode 一一对应）。 */
export interface ArchiveMapNode {
  /** 稳定 id：'root' 或去掉项目根后的路径（如 '5.物资结算/HT-2026-005-水泥采购合同/收领单'） */
  id: string;
  /** 段名（根 = 项目根名） */
  name: string;
  kind: 'root' | 'dir' | 'file';
  /** 自身 + 子孙的文件数（file 恒为 1） */
  fileCount: number;
  /** 仅 root/dir：扩展名（小写、不带点）→ 数量；无扩展名归 'other' */
  extCounts?: Record<string, number>;
  children?: ArchiveMapNode[];
  /** 仅 file：ZIP 内相对路径（前端用来调 /archive/file?path=） */
  zipPath?: string;
  /** 仅 file：小写扩展名，不带点（无扩展名 = 'other'） */
  ext?: string;
  /** 仅 file：真实落盘文件的存储键 */
  storageKey?: string;
  /** 仅 file：true = 实时导出的 Excel（无 storageKey） */
  generated?: boolean;
}

/** 文件地图响应（`GET /archive/map`）。 */
export interface ArchiveMapResponse {
  projectRoot: string;
  total: number;
  root: ArchiveMapNode;
}
