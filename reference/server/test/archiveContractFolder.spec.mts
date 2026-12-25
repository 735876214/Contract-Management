import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import {
  CONTRACT_FOLDER_MAX,
  UNLINKED_CONTRACT_FOLDER,
  categoryMatchesZipPath,
  contractFolderName,
  contractScopedDir,
} from '../src/modules/archive/archive-naming.ts';
import { ARCHIVE_CATEGORIES } from '../src/constants/archiveCategories.ts';

/**
 * 按合同归档（第二版口径）· 纯函数锁：
 * 合同文件夹 = `<合同编号>-<合同名称>`，同一合同在 1 / 5 / 8 三个分支同名对应；
 * 按合同归档的分类把 `<class dir>` 插到合同文件夹之下（`5.物资结算/<cf>/收领单`）。
 */
describe('按合同归档：contractFolderName', () => {
  it('合同编号-合同名称（例：HT-2026-001-施工总承包合同）', () => {
    assert.equal(contractFolderName('HT-2026-001', '施工总承包合同'), 'HT-2026-001-施工总承包合同');
    assert.equal(contractFolderName('HT-2026-005', '水泥采购合同'), 'HT-2026-005-水泥采购合同');
  });
  it('非法字符清洗为 _；首尾空白/点去除', () => {
    assert.equal(contractFolderName('HT/2026:001', ' 施工*总承包?合同 '), 'HT_2026_001-施工_总承包_合同');
  });
  it('整体限 60 字（按码点截断）', () => {
    const longName = '超长合同名称'.repeat(20);
    const got = contractFolderName('HT-2026-001', longName);
    assert.equal([...got].length, CONTRACT_FOLDER_MAX);
  });
  it('合同编号为空回退 合同-<id 前6位>；name 为空回退 code', () => {
    assert.equal(contractFolderName('', '施工合同', 'abcdef123456'), '合同-abcdef');
    assert.equal(contractFolderName('HT-001', ''), 'HT-001-HT-001');
  });
  it('未关联合同常量', () => {
    assert.equal(UNLINKED_CONTRACT_FOLDER, '未关联合同');
  });
});

describe('按合同归档：contractScopedDir / categoryMatchesZipPath', () => {
  const receipt = ARCHIVE_CATEGORIES.find((c) => c.key === 'receipt-scan')!;
  const invoice = ARCHIVE_CATEGORIES.find((c) => c.key === 'invoice')!;
  const ledger = ARCHIVE_CATEGORIES.find((c) => c.key === 'settle-ledger')!;
  const cf = 'HT-2026-005-水泥采购合同';

  it('4 个分类标了 contractScoped（收领单 / 月度结算单 / 总结算书 / 发票台账）', () => {
    const scoped = ARCHIVE_CATEGORIES.filter((c) => c.contractScoped).map((c) => c.key).sort();
    assert.deepEqual(scoped, ['invoice', 'receipt-scan', 'settle-final', 'settle-monthly']);
  });

  it('contractScopedDir：5.物资结算/收领单 → 5.物资结算/<cf>/收领单；8.发票台账 → 8.发票台账/<cf>', () => {
    assert.equal(contractScopedDir(receipt, cf), '5.物资结算/' + cf + '/收领单');
    assert.equal(contractScopedDir(invoice, cf), '8.发票台账/' + cf);
  });

  it('categoryMatchesZipPath：新结构（合同文件夹隔着）也判对', () => {
    const root = '项目A';
    assert.equal(categoryMatchesZipPath(`${root}/5.物资结算/${cf}/收领单/s.pdf`, root, receipt), true);
    assert.equal(categoryMatchesZipPath(`${root}/5.物资结算/${cf}/月度结算单/2026年1月/结算单.xlsx`, root, ARCHIVE_CATEGORIES.find((c) => c.key === 'settle-monthly')!), true);
    assert.equal(categoryMatchesZipPath(`${root}/8.发票台账/${cf}/发票台账.xlsx`, root, invoice), true);
    assert.equal(categoryMatchesZipPath(`${root}/8.发票台账/发票台账.xlsx`, root, invoice), true);
    assert.equal(categoryMatchesZipPath(`${root}/2.结算台账/结算台账.xlsx`, root, ledger), true);
    assert.equal(categoryMatchesZipPath(`${root}/5.物资结算/${cf}/收领单/s.pdf`, root, ledger), false);
    assert.equal(categoryMatchesZipPath('另一项目/5.物资结算/x/收领单/s.pdf', root, receipt), false);
  });

  it('同一合同在 1 / 5 / 8 三处的文件夹名相等（一一对应锁）', () => {
    const contract = ARCHIVE_CATEGORIES.find((c) => c.key === 'contract')!;
    const a = contractFolderName('HT-2026-001', '施工总承包合同');
    const b = contractFolderName('HT-2026-001', '施工总承包合同');
    assert.equal(a, b);
    assert.ok(contractScopedDir(contract, a).startsWith('1.合同台账及扫描件/'));
    assert.ok(contractScopedDir(receipt, a).startsWith('5.物资结算/' + a + '/'));
    assert.ok(contractScopedDir(invoice, a).startsWith('8.发票台账/' + a));
  });
});
