import { Injectable, NotFoundException , Logger } from '@nestjs/common';
import { PrismaClient } from '@prisma/client';
import * as ExcelJS from 'exceljs';
import { sendAttachmentHeaders } from '../../common/http/download';
// archiver v8 是纯 ESM 包（无 default 导出）；编译产物是 CJS，经 interop 后命名导出仍可用
import { ZipArchive as Archiver } from 'archiver';
import { PDFDocument } from 'pdf-lib';
import { StorageService } from '../../common/services/storage.service';
import { localDayKey } from '@cms/calc/time';
import { storageKeyFromUrl } from '../../common/utils/storage-url';
import { ARCHIVE_CATEGORIES, ARCHIVE_CATEGORY_BY_KEY } from '../../constants/archiveCategories';
import {
  archiveContracts,
  archiveContractsWithFinance,
  archiveFinalSettlements,
  archiveInvoiceImages,
  archiveLaborAuthLedgers,
  archiveLaborReceivingDocs,
  archiveMonthlyProfitLoss,
  archiveMonthlySettlementDates,
  archiveProject,
  archiveReceiptScans,
} from '../../query';
import { LedgerService } from '../ledger';
import { SettlementService } from '../settlement';
import { InvoiceService } from '../invoice';
import { PaymentService } from '../payment';
import { AssetService } from '../asset';
import { DailyReportService } from '../daily-report';
import { RepaymentService } from '../repayment';
import { FinanceService } from '../finance';
import { MonthlyProfitLossService } from '../cost';
import { LaborReceivingService } from '../cost';
import { periodKeyOf, startDayOf } from '../../domain/settlement-period';
import {
  type ArchiveFile,
  MANIFEST_NAME,
  PLACEHOLDER_NAME,
  buildManifestRows,
  businessFileName,
  businessFileNameKeepExt,
  dedupePath,
  extOf,
  imagePdfName,
  periodDirOf,
  prefixedFileName,
  placeholderText,
  projectRootOf,
  sanitizeSegment,
} from './archive-naming';

/**
 * 项目资料归档（附件需求 2026-10-17）：按需求目录树收集真实附件 + 实时导出 Excel → 打包 ZIP。
 *
 * 三条硬口径（业务 2026-10-17 逐条确认，实现见 `archive-naming.ts` 的纯函数）：
 * - 真实附件**按业务字段重命名**（`供应商-物资-结算账期-单据名`），不改库里的键；
 * - **收领单/发票的图片统一转单页 PDF**（pdf-lib；jpg/png 均可嵌，其他扩展名原样保留）；
 * - **台账 Excel 实时导出**（直接调各 service 的导出函数拿 Buffer，不走 HTTP）。
 *
 * ⚠️ 项目隔离：每个收集函数都显式带 `projectId`（CLAUDE.md 铁律 3）。
 * ⚠️ 本类**不做**定时任务（仓库不引入调度器），只有手动触发的一键下载。
 */
@Injectable()
export class ArchiveService {
  private readonly logger = new Logger(ArchiveService.name);
  constructor(
    private prisma: PrismaClient,
    private storage: StorageService,
    private ledgerService: LedgerService,
    private settlementService: SettlementService,
    private invoiceService: InvoiceService,
    private paymentService: PaymentService,
    private assetService: AssetService,
    private dailyReportService: DailyReportService,
    private repaymentService: RepaymentService,
    private financeService: FinanceService,
    private monthlyProfitLossService: MonthlyProfitLossService,
    private laborReceivingService: LaborReceivingService,
  ) {}

  /** 目录树（前端归档页）：每目录的文件数与明细 */
  async entries(projectId: string) {
    const project = await archiveProject(this.prisma, projectId);
    if (!project) throw new NotFoundException('项目不存在');
    // 目录树只需要「路径 + 文件名」：不生成任何 Excel Buffer（大项目上全量导出会拖慢页面、抬高内存）
    const files = await this.collectAll(projectId, project.nameAbbr, project.name, {
      startDay: startDayOf(project.settlementStartDate),
      withBuffers: false,
    });
    const groups = ARCHIVE_CATEGORIES.map((c) => {
      const items = files.filter((f) => f.zipPath.startsWith(`${projectRootOf(project.nameAbbr, project.name)}/${c.dir}/`));
      return {
        key: c.key,
        dir: c.dir,
        label: c.label,
        sourceModule: c.sourceModule,
        count: items.length,
        items: items.map((f) => ({ fileName: f.fileName, zipPath: f.zipPath })),
      };
    });
    return {
      projectRoot: projectRootOf(project.nameAbbr, project.name),
      total: files.length,
      groups,
      // 每次打包都会在包根附一份归档清单（第 23 轮优化）：前端据此提示「包内含索引」
      manifest: { name: MANIFEST_NAME, note: '包根附带，列出每个文件的目录/名称/来源模块/大小' },
    };
  }

  /** 打包下载；`scope=all` 或某分类 key */
  async download(projectId: string, scope: string | undefined, res: any) {
    const project = await archiveProject(this.prisma, projectId);
    if (!project) throw new NotFoundException('项目不存在');
    const root = projectRootOf(project.nameAbbr, project.name);
    const startDay = startDayOf(project.settlementStartDate);
    const single = scope && scope !== 'all' ? ARCHIVE_CATEGORY_BY_KEY[scope] : undefined;
    if (scope && scope !== 'all' && !single) throw new NotFoundException(`未知的归档目录：${scope}`);
    // 只收集目标分类：此前即使只下载一个目录也会把全部台账导出跑一遍
    const files = await this.collectAll(projectId, project.nameAbbr, project.name, {
      startDay,
      withBuffers: true,
      onlyKeys: single ? new Set([single.key]) : undefined,
    });
    const scopeLabel = single?.label ?? '全部';

    // 流式打包：逐个文件读入并 append，内存只保留当前文件 + 压缩缓冲，
    // 不再把全部附件 Buffer 留在 JSZip 里（大项目会 OOM）。
    const archive = new Archiver({ zlib: { level: 9 } });
    const filename = `${root}-归档-${scopeLabel}-${localDayKey()}.zip`;
    // 流式打包（archiver 直接 pipe）：只走统一的「附件响应头」，不缓冲整个 zip
    sendAttachmentHeaders(res, filename, 'zip');
    archive.on('error', (err) => res.destroy(err));
    archive.pipe(res);

    const presentPaths: string[] = [];
    const failedFiles: string[] = [];
    /** 包内文件大小（字节），用于归档清单；目录树/Excel 生成件与真实附件都在此累计 */
    const sizeByPath = new Map<string, number>();
    for (const f of files) {
      if (f.buffer) {
        archive.append(f.buffer, { name: f.zipPath });
        sizeByPath.set(f.zipPath, f.buffer.length);
      } else if (f.storageKey) {
        try {
          const content = f.isImage ? await this.imageToPdf(f.storageKey) : await this.storage.read(f.storageKey);
          archive.append(content, { name: f.zipPath });
          sizeByPath.set(f.zipPath, Buffer.isBuffer(content) ? content.length : 0);
        } catch (e: any) {
          // 单个附件读取失败（文件被清理/格式不支持）→ 放入说明占位，不中断整个归档导出
          failedFiles.push(f.zipPath);
          // 占位说明：文件名 = 原路径 + `.说明.txt`。同一路径至多失败一次
          // （files 由 collectAll 的 dedupePath 去重），故不会产生重名条目。
          archive.append(
            `原文件未能打包：${f.fileName || f.zipPath}
原因：${e?.message || '读取失败'}
请到系统内重新下载该附件。`,
            { name: `${f.zipPath}.说明.txt` },
          );
        }
      }
      presentPaths.push(f.zipPath);
    }
    if (failedFiles.length) {
      this.logger.warn('[归档] 有 ' + failedFiles.length + ' 个附件未能打包（已放入说明占位）:', failedFiles.join(', '));
    }
    // 空目录占位：保证包内目录结构与需求一致（用户要"目录看得见"）
    const scopeDirs = single ? [single.dir] : ARCHIVE_CATEGORIES.map((c) => c.dir);
    for (const dir of scopeDirs) {
      const fullDir = `${root}/${dir}`;
      // 分类下可能有分层子目录（`月度结算单/2026年1月/…`、`分包领用汇总表/<分包商>/…`）：
      // 只要存在以 `分类根/` 为前缀的条目就算非空，不能再按「直接父目录 === 分类根」判空。
      const hasAny = presentPaths.some((p) => p.startsWith(`${fullDir}/`));
      if (!hasAny) {
        const cat = ARCHIVE_CATEGORIES.find((c) => `${c.dir}` === dir);
        archive.append(placeholderText(dir, cat?.label ?? dir), { name: `${fullDir}/${PLACEHOLDER_NAME}` });
      }
    }

    // 归档清单（第 23 轮优化）：包根放一份 `_归档清单.xlsx`，一眼看清「包里有什么、来自哪个模块、多大」，
    // 并按目录汇总计数，避免用户逐目录点开翻找。基于**实际入包**的文件（files）生成。
    try {
      const manifestBuf = await this.buildManifest({
        projectName: project.name || root,
        root,
        scopeLabel,
        files,
        sizeByPath,
        failedFiles,
      });
      archive.append(manifestBuf, { name: `${root}/${MANIFEST_NAME}` });
    } catch (e: any) {
      // 清单生成失败不能阻断整包下载（用户至少还能拿到附件本身）
      this.logger.warn('[归档] 归档清单生成失败（不影响附件打包）:', e?.message || e);
    }

    await archive.finalize();
  }

  /**
   * 生成归档清单 xlsx：头部元数据（项目名 / 导出时间 / 文件总数 / 目录数 / 失败数）+ 明细表（序号/目录/文件名/来源模块/大小）。
   * 纯格式化 + ExcelJS 写出，读的是下载时真实入包的文件列表。
   */
  private async buildManifest(input: {
    projectName: string;
    root: string;
    scopeLabel: string;
    files: ArchiveFile[];
    sizeByPath: Map<string, number>;
    failedFiles: string[];
  }): Promise<Buffer> {
    const { projectName, scopeLabel, files, sizeByPath, failedFiles } = input;
    const rows = buildManifestRows(
      files,
      (dir) => this.sourceModuleOfDir(dir),
      (zipPath) => sizeByPath.get(zipPath) ?? null,
    );
    // 目录汇总（按出现顺序）
    const dirSet = new Set(rows.map((r) => r.dir));
    const wb = new ExcelJS.Workbook();
    const ws = wb.addWorksheet('归档清单');

    ws.columns = [
      { width: 8 }, // 序号
      { width: 42 }, // 目录
      { width: 46 }, // 文件名
      { width: 22 }, // 来源模块
      { width: 14 }, // 大小
    ];
    const title = ws.getCell('A1');
    title.value = `${projectName} · 归档清单（${scopeLabel}）`;
    title.font = { bold: true, size: 14 };
    ws.mergeCells('A1:E1');
    ws.getRow(1).height = 24;

    const meta: Array<[string, string]> = [
      ['导出时间', new Date().toLocaleString('zh-CN', { hour12: false })],
      ['文件总数', String(rows.length)],
      ['目录数', String(dirSet.size)],
      ['未能打包的文件', failedFiles.length ? `${failedFiles.length} 个（已在对应目录放 .说明.txt）` : '无'],
    ];
    let mr = 2;
    for (const [k, v] of meta) {
      ws.getCell(mr, 1).value = k;
      ws.getCell(mr, 1).font = { bold: true };
      ws.mergeCells(mr, 1, mr, 2);
      ws.getCell(mr, 3).value = v;
      ws.mergeCells(mr, 3, mr, 5);
      mr += 1;
    }
    mr += 1; // 空一行

    const header = ['序号', '目录', '文件名', '来源模块', '大小'];
    const headerRow = ws.getRow(mr);
    headerRow.values = header;
    headerRow.font = { bold: true };
    headerRow.alignment = { horizontal: 'center', vertical: 'middle' };
    headerRow.eachCell((c) => {
      c.fill = { type: 'pattern', pattern: 'solid', fgColor: { argb: 'FFF0F0F0' } };
      c.border = {
        top: { style: 'thin' }, left: { style: 'thin' }, bottom: { style: 'thin' }, right: { style: 'thin' },
      };
    });
    ws.views = [{ state: 'frozen', ySplit: mr }];
    mr += 1;
    for (const r of rows) {
      ws.getRow(mr).values = [r.seq, r.dir || '（包根）', r.fileName, r.sourceModule || '-', r.size == null ? '-' : r.size];
      mr += 1;
    }
    const buf = await wb.xlsx.writeBuffer();
    return Buffer.from(buf);
  }

  /** 目录段 → 来源业务模块（按注册表最长前缀匹配；子目录 `5.物资结算/月度结算单/2026年1月` 也能命中分类） */
  private sourceModuleOfDir(dir: string): string {
    const d = String(dir || '');
    let best: { dir: string; sourceModule: string } | undefined;
    for (const c of ARCHIVE_CATEGORIES) {
      if (d === c.dir || d.startsWith(`${c.dir}/`)) {
        if (!best || c.dir.length > best.dir.length) best = c;
      }
    }
    return best?.sourceModule ?? '';
  }

  /** 收集全部（Excel 动态生成 + 真实附件收集），注册表顺序即目录顺序 */
  private async collectAll(
    projectId: string,
    nameAbbr: string | null,
    name: string | null,
    opts: { startDay: number; withBuffers: boolean; onlyKeys?: Set<string> },
  ): Promise<ArchiveFile[]> {
    const { startDay, withBuffers, onlyKeys } = opts;
    /** 只有真正打包时才生成 Excel（目录树/计数场景不需要 Buffer） */
    const buf = async (fn: () => Promise<Buffer>): Promise<Buffer | undefined> => (withBuffers ? fn() : undefined);
    const root = projectRootOf(nameAbbr, name);
    const out: ArchiveFile[] = [];
    const used = new Set<string>();
    const push = (dir: string, fileName: string, meta: { storageKey?: string; buffer?: Buffer; isImage?: boolean }) => {
      const zipPath = dedupePath(used, `${root}/${dir}/${fileName}`);
      used.add(zipPath);
      out.push({ zipPath, fileName, ...meta });
    };

    for (const cat of ARCHIVE_CATEGORIES) {
      if (onlyKeys && !onlyKeys.has(cat.key)) continue;
      switch (cat.key) {
        case 'contract': {
          push(cat.dir, '合同台账.xlsx', { buffer: await buf(() => this.ledgerService.export(projectId)) });
          const contracts = await archiveContracts(this.prisma, projectId);
          for (const c of contracts) {
            if (c.signedFilePath) {
              push(cat.dir, prefixedFileName(c.code || '合同', c.signedFileName || '签章合同.pdf'), {
                storageKey: c.signedFilePath,
              });
            }
            for (const a of c.attachments) {
              push(cat.dir, prefixedFileName(c.code || '合同', a.fileName), { storageKey: this.keyOf(a.url) });
            }
          }
          break;
        }
        case 'settle-ledger':
          push(cat.dir, '结算台账.xlsx', { buffer: await buf(() => this.settlementService.exportLedger(projectId)) });
          break;
        case 'daily-asset':
          push(cat.dir, '总日报.xlsx', { buffer: await buf(() => this.dailyReportService.export(projectId)) });
          push(cat.dir, '资产台账.xlsx', { buffer: await buf(async () => Buffer.from((await this.assetService.export(projectId) as any).buffer as unknown as ArrayBuffer)) });
          break;
        case 'receipt-scan': {
          const orders = await archiveReceiptScans(this.prisma, projectId);
          for (const o of orders) {
            const supplier = o.supplierName || '-';
            const material = o.materialName || o.materialContractNo || '-';
            const period = this.periodOf(o.settleDate ?? o.orderDate, startDay);
            const parts = { supplier, material, period, docName: '收领单' };
            // 只有 jpg/png 能嵌进 PDF；docx/gif/webp/bmp 会回退原样打包，命名必须保留真实扩展名
            const name = o.scanFileName || o.scanUrl!;
            const pdfable = this.isPdfableImage(name);
            push(cat.dir, pdfable ? businessFileName(parts, true) : businessFileNameKeepExt(parts, name), {
              storageKey: o.scanUrl!,
              isImage: pdfable,
            });
          }
          break;
        }
        case 'settle-monthly': {
          // 非草稿结算单的结算日期（`notDraft` 口径在 query 层统一维护）
          const settleDates = await archiveMonthlySettlementDates(this.prisma, projectId);
          // 账期目录：`2026.1` → `2026年1月`（需求原例；`sanitizeSegment` 清掉 Date.toString 的非法字符之外，
          // 这里必须在收集期就转成中文月——Date.toString 含 `:` 等字符，靠清洗会出现 "Sat_Feb_28_2026" 这种目录）
          // 每期目录只导**该期**的台账行（settleMonth = 期末所在月，与台账月份派生同口径）；
          // 此前每期都塞同一份全项目台账，归档内容张冠李戴。
          const byPeriod = new Map<string, string>(); // 目录名 → settleMonth
          for (const settleDate of settleDates) {
            if (!settleDate) continue;
            // 结算期标签必须走「结算起始日」口径（periodKeyOf），自然月在下期起始日 ≠ 1 时会整体错一个月
            const settleMonth = periodKeyOf(startDay, settleDate);
            if (!settleMonth) continue;
            const dir = periodDirOf(settleMonth);
            if (!byPeriod.has(dir)) byPeriod.set(dir, settleMonth);
          }
          for (const [dir, settleMonth] of byPeriod) {
            push(`${cat.dir}/${dir}`, '结算单.xlsx', {
              buffer: await buf(() => this.settlementService.exportLedger(projectId, settleMonth)),
            });
          }
          break;
        }
        case 'settle-final': {
          const finals = await archiveFinalSettlements(this.prisma, projectId);
          for (const f of finals) {
            const supplier = f.supplierName || '-';
            const contractName = f.contractName || f.code || '-';
            push(cat.dir, `${sanitizeSegment(supplier)}-${sanitizeSegment(contractName)}-总结算书.xlsx`, {
              buffer: await buf(() => this.settlementService.exportComplianceSheet(f.contractId, projectId)),
            });
            if (f.attachmentUrl) {
              push(cat.dir, prefixedFileName(`${sanitizeSegment(supplier)}-${sanitizeSegment(contractName)}`, f.attachmentName || '总结算书附件'), {
                storageKey: this.keyOf(f.attachmentUrl),
              });
            }
          }
          break;
        }
        case 'sub-receiving': {
          // 分包单位领用月度汇总（2026-10-17 第三批替换旧手工台账）：
          // 分包单位领用**单据**（一单 = 分包单位×结算期）：按单导出三表工作簿
          const docs = await archiveLaborReceivingDocs(this.prisma, projectId);
          for (const d of docs) {
            push(`${cat.dir}/${sanitizeSegment(d.subcontractorName)}`, `盘点领用表-${this.periodLabelOfPeriod(d.period)}.xlsx`, {
              buffer: await buf(() => this.laborReceivingService.exportWorkbook(d.id)),
            });
          }
          break;
        }
        case 'payment':
          push(cat.dir, '付款台账.xlsx', { buffer: await buf(() => this.paymentService.exportRecords(projectId)) });
          break;
        case 'invoice': {
          push(cat.dir, '发票台账.xlsx', { buffer: await buf(() => this.invoiceService.export(projectId)) });
          const invoices = await archiveInvoiceImages(this.prisma, projectId);
          for (const i of invoices) {
            const supplier = i.supplierName || i.issuer || '-';
            const material = i.contractName || '-';
            const key = this.keyOf(i.imageUrl!);
            const parts = { supplier, material, period: i.settlePeriod, docName: '发票汇总' };
            const pdfable = this.isPdfableImage(key);
            push(cat.dir, pdfable ? imagePdfName(parts) : businessFileNameKeepExt(parts, key), {
              storageKey: key,
              isImage: pdfable,
            });
          }
          break;
        }
        case 'profit-loss': {
          // 月度盈亏分析（2026-10-17 第三批替换原手工台账）：一月一条，导出三 sheet 工作簿
          const records = await archiveMonthlyProfitLoss(this.prisma, projectId);
          for (const rec of records) {
            const label = periodDirOf(rec.period);
            push(cat.dir, `降本、创效、主材盈亏分析表-${label}.xlsx`, {
              buffer: await buf(() => this.monthlyProfitLossService.exportWorkbook(rec.id, projectId)),
            });
          }
          break;
        }
        case 'finance-fund': {
          const contracts = await archiveContractsWithFinance(this.prisma, projectId);
          for (const c of contracts) {
            const label = `${sanitizeSegment(c.supplierName || '-')}-${sanitizeSegment(c.name || c.code)}`;
            if (c.factoringCount > 0) {
              push(cat.dir, `保理费用-${label}.xlsx`, { buffer: await buf(() => this.factoringBuffer(c.id)) });
            }
            if (c.overdueCount > 0) {
              push(cat.dir, `逾期利息-${label}.xlsx`, { buffer: await buf(() => this.overdueBuffer(c.id)) });
            }
          }
          break;
        }
        case 'labor-auth': {
          push(cat.dir, '分包授权台账.xlsx', { buffer: await buf(() => this.laborAuthBuffer(projectId)) });
          const scs = await archiveLaborAuthLedgers(this.prisma, projectId);
          for (const sc of scs) {
            if (sc.signedAuthFile) {
              push(cat.dir, prefixedFileName(sc.subcontractorName, '授权委托书' + extOf(sc.signedAuthFile)), {
                storageKey: this.keyOf(sc.signedAuthFile),
              });
            }
          }
          break;
        }
        case 'repayment':
          push(cat.dir, '还款协议.xlsx', { buffer: await buf(() => this.repaymentService.export(projectId)) });
          break;
      }
    }
    return out;
  }

  /** 各台账导出（Buffer 形态；简单台账按全量导出，分组交给目录） */
  private async laborAuthBuffer(projectId: string): Promise<Buffer> {
    return this.laborAuthExport(projectId);
  }

  private async factoringBuffer(contractId: string): Promise<Buffer> {
    const r = await this.financeService.exportFactoring(contractId);
    return Buffer.from(r.buffer as unknown as ArrayBuffer);
  }

  private async overdueBuffer(contractId: string): Promise<Buffer> {
    const r = await this.financeService.exportOverdue(contractId);
    return Buffer.from(r.buffer as unknown as ArrayBuffer);
  }

  /** 从 URL/键提取 StorageService 相对键（统一实现见 common/utils/storage-url.ts） */
  private keyOf(urlOrKey: string): string {
    return storageKeyFromUrl(urlOrKey);
  }

  /** 能否真正转成 PDF：pdf-lib 只认 jpg/png（gif/webp/bmp 会回退原文件） */
  private isPdfableImage(keyOrName: string): boolean {
    return ['.jpg', '.jpeg', '.png'].includes(extOf(keyOrName));
  }

  /** 归属结算期（账期）标签：优先结算单的结算日期，回退收领单日期；期 = 结算起始日 → 下月同日前一日 */
  private periodOf(date: Date | null, startDay: number): string {
    if (!date) return '-';
    const month = periodKeyOf(startDay, date);
    if (!month) return '-';
    const [y, m] = month.split('-');
    return `${y}.${Number(m)}`;
  }

  /** Date → `YYYY.M`（账期标签；periodDirOf 再转成 `YYYY年M月` 目录） */
  /** 'YYYY-MM' → 'YYYY年M月'（分包单位领用汇总导出文件名用；认不出原样返回） */
  private periodLabelOfPeriod(period: string): string {
    const m = String(period).match(/^(\d{4})-(\d{2})$/);
    return m ? `${m[1]}年${Number(m[2])}月` : period;
  }

  /** 图片 → 单页 PDF（修正 5：归档包不接受裸 jpg/png）。
   * ⚠️ pdf-lib 只能嵌 jpg/png；gif/webp/bmp 等不会走到这里（调用方用 isPdfableImage 分流、
   *    按真实扩展名命名）→ 回退分支只兜底损坏的 jpg/png，仍按原文件打包。 */
  private async imageToPdf(storageKey: string): Promise<Buffer> {
    const raw = await this.storage.read(storageKey);
    const pdf = await PDFDocument.create();
    let embedded;
    try {
      embedded = await pdf.embedJpg(raw);
    } catch {
      try {
        embedded = await pdf.embedPng(raw);
      } catch {
        return raw; // 非 jpg/png：原样打包，保留文件本身
      }
    }
    // 页面尺寸 = 图片尺寸（1pt = 1px，扫描件足够）
    const page = pdf.addPage([embedded.width, embedded.height]);
    page.drawImage(embedded, { x: 0, y: 0, width: embedded.width, height: embedded.height });
    return Buffer.from(await pdf.save());
  }

  /** 劳务台账 Excel（占位：批次 B 末尾由 labor.service.export 实现，见下） */
  private async laborAuthExport(projectId: string): Promise<Buffer> {
    const { exportLaborAuthWorkbook } = await import('../labor');
    return exportLaborAuthWorkbook(this.prisma, projectId, this.storage);
  }
}
