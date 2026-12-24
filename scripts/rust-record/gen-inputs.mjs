/**
 * 生成 rust-anything HTTP 录制输入 scripts/rust-record/inputs.jsonl（纯 ASCII，UTF-8 无 BOM）。
 */
import fs from 'node:fs';
import path from 'node:path';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';

const require = createRequire(import.meta.url);
const __dirname = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(__dirname, '..', '..');
const jwt = require(path.join(root, 'server', 'node_modules', 'jsonwebtoken'));

const SECRET = ['cms', 'record', 'jwt', 'secret', '0123456789abcdef', '0123456789abcdef', '0123456789abcdef'].join('-');
const TOKEN = jwt.sign(
  { sub: 'cms-record-admin-0000000001', username: 'admin', tv: 0, exp: 4102444800 },
  SECRET,
  { noTimestamp: true, algorithm: 'HS256' },
);

const AUTH = { Authorization: `Bearer ${TOKEN}` };
const JSON_CT = { 'Content-Type': 'application/json' };
const PROJ = 'cms-record-proj-0000000001';

const ADMIN_PASSWORD = ['Record', 'Pass', '12345'].join('');

function hdr(rid, extra = {}) {
  return { 'x-request-id': rid, ...extra };
}

function multipartBody(filename, contentType, content) {
  const b = 'X-CMS-Record-Boundary';
  return `--${b}\r\nContent-Disposition: form-data; name="files"; filename="${filename}"\r\nContent-Type: ${contentType}\r\n\r\n${content}\r\n--${b}--\r\n`;
}

const B_CT = { 'Content-Type': 'multipart/form-data; boundary=X-CMS-Record-Boundary' };

const cases = [
  { name: '00-health', method: 'GET', path: '/api/health', headers: hdr('rec-00-health') },
  {
    name: '01-login-ok',
    method: 'POST',
    path: '/api/auth/login',
    headers: hdr('rec-01-login-ok', JSON_CT),
    body: JSON.stringify({ username: 'admin', password: ADMIN_PASSWORD }),
    flow: { expect_status: 201 },
  },
  {
    name: '02-login-bad-pwd',
    method: 'POST',
    path: '/api/auth/login',
    headers: hdr('rec-02-login-bad-pwd', JSON_CT),
    body: JSON.stringify({ username: 'admin', password: 'WrongPass999' }),
  },
  {
    name: '03-login-empty-user',
    method: 'POST',
    path: '/api/auth/login',
    headers: hdr('rec-03-login-empty', JSON_CT),
    body: JSON.stringify({ username: '', password: 'x' }),
  },
  { name: '04-no-token-projects', method: 'GET', path: '/api/projects', headers: hdr('rec-04-no-token') },
  { name: '05-profile', method: 'GET', path: '/api/auth/profile', headers: hdr('rec-05-profile', AUTH) },
  { name: '06-file-session', method: 'GET', path: '/api/auth/file-session', headers: hdr('rec-06-file-session', AUTH) },
  { name: '07-menu', method: 'GET', path: '/api/menu', headers: hdr('rec-07-menu', AUTH) },
  { name: '08-projects-list', method: 'GET', path: '/api/projects', headers: hdr('rec-08-projects-list', AUTH) },
  { name: '09-projects-get-fixed', method: 'GET', path: `/api/projects/${PROJ}`, headers: hdr('rec-09-projects-get', AUTH) },
  { name: '10-projects-get-missing', method: 'GET', path: '/api/projects/nonexistent-proj-id', headers: hdr('rec-10-projects-missing', AUTH) },
  {
    name: '11-project-create',
    method: 'POST',
    path: '/api/projects',
    headers: hdr('rec-11-project-create', { ...AUTH, ...JSON_CT }),
    body: JSON.stringify({ code: 'PRJ-REC-001', name: '录制测试项目A', nameAbbr: '录测A', description: 'contract baseline project' }),
    flow: { expect_status: 201, capture: { proj_a_id: '/data/id' } },
  },
  {
    name: '12-project-created-read',
    method: 'GET',
    path: '/api/projects/{{proj_a_id}}',
    headers: hdr('rec-12-project-read', AUTH),
    flow: { expect_status: 200, response_refs: { '/data/id': 'proj_a_id' } },
  },
  {
    name: '13-project-create-dup-code',
    method: 'POST',
    path: '/api/projects',
    headers: hdr('rec-13-project-dup', { ...AUTH, ...JSON_CT }),
    body: JSON.stringify({ code: 'PRJ-REC-001', name: '重复编码' }),
  },
  {
    name: '14-project-create-no-code',
    method: 'POST',
    path: '/api/projects',
    headers: hdr('rec-14-project-nocode', { ...AUTH, ...JSON_CT }),
    body: JSON.stringify({ name: '缺编码' }),
  },
  { name: '15-suppliers-list-empty', method: 'GET', path: '/api/suppliers', headers: hdr('rec-15-sup-list', AUTH) },
  {
    name: '16-supplier-create',
    method: 'POST',
    path: '/api/suppliers',
    headers: hdr('rec-16-sup-create', { ...AUTH, ...JSON_CT, 'x-project-id': PROJ }),
    body: JSON.stringify({ name: '录制测试供应商甲', contactName: '张三', contactPhone: '13800000000' }),
    flow: { expect_status: 201, capture: { sup_a_id: '/data/id' } },
  },
  {
    name: '17-supplier-read',
    method: 'GET',
    path: '/api/suppliers/{{sup_a_id}}',
    headers: hdr('rec-17-sup-read', AUTH),
    flow: { expect_status: 200, response_refs: { '/data/id': 'sup_a_id' } },
  },
  {
    name: '18-supplier-dup-name',
    method: 'POST',
    path: '/api/suppliers',
    headers: hdr('rec-18-sup-dup', { ...AUTH, ...JSON_CT }),
    body: JSON.stringify({ name: '录制测试供应商甲' }),
  },
  {
    name: '19-supplier-empty-name',
    method: 'POST',
    path: '/api/suppliers',
    headers: hdr('rec-19-sup-empty', { ...AUTH, ...JSON_CT }),
    body: JSON.stringify({ contactName: '无名称' }),
  },
  { name: '20-dict-types', method: 'GET', path: '/api/dict/types', headers: hdr('rec-20-dict-types', AUTH) },
  { name: '21-dict-items-by-type', method: 'GET', path: '/api/dict/types/project_status/items', headers: hdr('rec-21-dict-items', AUTH) },
  { name: '22-contracts-list', method: 'GET', path: '/api/contracts', headers: hdr('rec-22-contracts-list', { ...AUTH, 'x-project-id': PROJ }) },
  { name: '23-invoices-list', method: 'GET', path: '/api/invoices', headers: hdr('rec-23-invoices', { ...AUTH, 'x-project-id': PROJ }) },
  { name: '24-payments-list', method: 'GET', path: '/api/payments/records', headers: hdr('rec-24-payments', { ...AUTH, 'x-project-id': PROJ }) },
  { name: '25-settlements-list', method: 'GET', path: '/api/settlements', headers: hdr('rec-25-settlements', { ...AUTH, 'x-project-id': PROJ }) },
  { name: '26-receipt-orders-list', method: 'GET', path: '/api/receipt-orders', headers: hdr('rec-26-receipts', { ...AUTH, 'x-project-id': PROJ }) },
  { name: '27-daily-reports-list', method: 'GET', path: '/api/daily-reports', headers: hdr('rec-27-daily', { ...AUTH, 'x-project-id': PROJ }) },
  { name: '28-assets-list', method: 'GET', path: '/api/assets', headers: hdr('rec-28-assets', { ...AUTH, 'x-project-id': PROJ }) },
  { name: '29-notifications-list', method: 'GET', path: '/api/notifications', headers: hdr('rec-29-notif', AUTH) },
  { name: '30-dashboard-summary', method: 'GET', path: '/api/dashboard', headers: hdr('rec-30-dash', { ...AUTH, 'x-project-id': PROJ }) },
  { name: '31-import-tasks-list', method: 'GET', path: '/api/import-tasks', headers: hdr('rec-31-import-tasks', { ...AUTH, 'x-project-id': PROJ }) },
  {
    name: '32-file-upload-no-token',
    method: 'POST',
    path: '/api/files/upload',
    headers: hdr('rec-32-upload-noauth', B_CT),
    body: multipartBody('note.txt', 'text/plain', 'hello contract cms record'),
  },
  {
    name: '33-file-upload-ok',
    method: 'POST',
    path: '/api/files/upload',
    headers: hdr('rec-33-upload-ok', { ...B_CT, ...AUTH, 'x-project-id': PROJ }),
    body: multipartBody('note.txt', 'text/plain', 'hello contract cms record'),
  },
  {
    name: '34-file-upload-dangerous-ext',
    method: 'POST',
    path: '/api/files/upload',
    headers: hdr('rec-34-upload-evil', { ...B_CT, ...AUTH, 'x-project-id': PROJ }),
    body: multipartBody('evil.svg', 'image/svg+xml', '<svg></svg>'),
  },
  {
    name: '35-file-upload-empty',
    method: 'POST',
    path: '/api/files/upload',
    headers: hdr('rec-35-upload-empty', { ...B_CT, ...AUTH, 'x-project-id': PROJ }),
    body: '--X-CMS-Record-Boundary--\r\n',
  },
  { name: '36-file-download-full', method: 'GET', path: `/api/files/p/${PROJ}/2026-12/fixed-sample.pdf`, headers: hdr('rec-36-file-get', AUTH) },
  { name: '37-file-download-range', method: 'GET', path: `/api/files/p/${PROJ}/2026-12/fixed-sample.pdf`, headers: hdr('rec-37-file-range', { ...AUTH, Range: 'bytes=0-9' }) },
  { name: '38-file-download-range-invalid', method: 'GET', path: `/api/files/p/${PROJ}/2026-12/fixed-sample.pdf`, headers: hdr('rec-38-file-416', { ...AUTH, Range: 'bytes=9999-10000' }) },
  { name: '39-file-download-no-token', method: 'GET', path: `/api/files/p/${PROJ}/2026-12/fixed-sample.pdf`, headers: hdr('rec-39-file-noauth') },
  { name: '40-file-download-cookie-auth', method: 'GET', path: `/api/files/p/${PROJ}/2026-12/fixed-sample.pdf`, headers: hdr('rec-40-file-cookie', { Cookie: `cms_token=${encodeURIComponent(TOKEN)}` }) },
  { name: '41-unknown-route', method: 'GET', path: '/api/does-not-exist-wave0', headers: hdr('rec-41-404', AUTH) },
];

const outPath = path.join(__dirname, 'inputs.jsonl');
const text = cases.map((c) => JSON.stringify(c)).join('\n') + '\n';
fs.writeFileSync(outPath, text, 'utf8');
console.log(`Wrote ${cases.length} cases to ${outPath}`);
