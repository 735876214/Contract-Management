import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import {
  scanSensitive,
  maskValue,
  summarizeSensitive,
  redactText,
  SENSITIVE_KINDS,
} from '../src/modules/ai-core/content-safety.ts';

/**
 * 阶段 0 · 内容安全底座：敏感信息识别与脱敏的口径锁。
 *
 * 这段是纯正则 + 纯变换，最容易被"顺手改坏"（差一个字符就漏报/误报），
 * 所以用真值夹具逐类锁死：认出什么、掩码留几位、短串怎么处理、去重是否生效。
 */

describe('scanSensitive：敏感信息识别', () => {
  it('识别 18 位身份证（含 X 末位）', () => {
    const hits = scanSensitive('客户身份证 110101199003071234 已登记');
    assert.equal(hits.length, 1);
    assert.equal(hits[0].kind, SENSITIVE_KINDS.ID_CARD);
    assert.equal(hits[0].value, '110101199003071234');
  });
  it('识别手机号（1[3-9] 开头 11 位）', () => {
    const hits = scanSensitive('联系电话 13812345678');
    assert.equal(hits.length, 1);
    assert.equal(hits[0].kind, SENSITIVE_KINDS.PHONE);
  });
  it('普通 11 位数字（非 1[3-9] 开头）不误报手机号', () => {
    const hits = scanSensitive('单据编号 20000000000');
    assert.equal(hits.filter((h) => h.kind === SENSITIVE_KINDS.PHONE).length, 0);
  });
  it('识别邮箱', () => {
    const hits = scanSensitive('邮箱 zhangsan@example.com');
    assert.equal(hits[0].kind, SENSITIVE_KINDS.EMAIL);
    assert.equal(hits[0].value, 'zhangsan@example.com');
  });
  it('识别统一社会信用代码', () => {
    const hits = scanSensitive('信用代码 91110000MA01ABCD2X 有效');
    assert.equal(hits.length, 1);
    assert.equal(hits[0].kind, SENSITIVE_KINDS.USCC);
  });
  it('识别 16~19 位银行账号', () => {
    const hits = scanSensitive('卡号 6222020000000000000 请核对');
    assert.equal(hits.length, 1);
    assert.equal(hits[0].kind, SENSITIVE_KINDS.BANK_ACCOUNT);
  });
  it('身份证不会被银行账号规则重复命中（去重）', () => {
    const hits = scanSensitive('110101199003071234');
    assert.equal(hits.length, 1);
    assert.equal(hits[0].kind, SENSITIVE_KINDS.ID_CARD);
  });
  it('空串/普通文本 → 无命中', () => {
    assert.deepEqual(scanSensitive(''), []);
    assert.deepEqual(scanSensitive('这是一段没有任何敏感信息的说明文字'), []);
  });
  it('命中按位置升序', () => {
    const hits = scanSensitive('a 13812345678 b zhangsan@example.com');
    assert.ok(hits[0].index < hits[1].index);
  });
});

describe('maskValue：掩码', () => {
  it('身份证保留首 3 尾 4', () => {
    assert.equal(maskValue(SENSITIVE_KINDS.ID_CARD, '110101199003071234'), '110***********1234');
  });
  it('手机号保留首 3 尾 4', () => {
    assert.equal(maskValue(SENSITIVE_KINDS.PHONE, '13812345678'), '138****5678');
  });
  it('邮箱只保留 @ 前首字符 + 域名', () => {
    assert.equal(maskValue(SENSITIVE_KINDS.EMAIL, 'zhangsan@example.com'), 'z*******@example.com');
  });
  it('短串（≤ head+tail）整体掩码', () => {
    assert.equal(maskValue(SENSITIVE_KINDS.PHONE, '1234567'), '*******');
  });
  it('确定性：同输入同输出', () => {
    assert.equal(
      maskValue(SENSITIVE_KINDS.BANK_ACCOUNT, '6222020000000000000'),
      maskValue(SENSITIVE_KINDS.BANK_ACCOUNT, '6222020000000000000'),
    );
  });
});

describe('summarizeSensitive：分类计数', () => {
  it('按类别统计命中数', () => {
    const hits = scanSensitive('13812345678 与 13912345678，邮箱 a@b.com');
    const c = summarizeSensitive(hits);
    assert.equal(c.PHONE, 2);
    assert.equal(c.EMAIL, 1);
    assert.equal(c.ID_CARD, 0);
  });
});

describe('redactText：整段脱敏', () => {
  it('替换所有命中且保留其余文本', () => {
    const { text, hits } = redactText('电话 13812345678，邮箱 a@b.com，完毕');
    assert.equal(hits.length, 2);
    assert.ok(text.includes('138****5678'));
    assert.ok(text.includes('a*@b.com')); // local 段只有 1 位：保留首字符 + * + 域名
    assert.ok(text.includes('完毕'));
  });
  it('无命中 → 原样返回', () => {
    const r = redactText('普通文本');
    assert.equal(r.text, '普通文本');
    assert.equal(r.hits.length, 0);
  });
});
