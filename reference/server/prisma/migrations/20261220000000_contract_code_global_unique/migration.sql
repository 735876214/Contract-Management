-- 合同编号全系统唯一（2026-12-20）：DB 唯一索引兜底。
-- 原约束 @@unique([projectId, code]) 只拦项目内同号；跨项目同号在 DB 上仍可写入，
-- 「全局唯一」（contract.code.unique.scope 默认 GLOBAL）过去只在应用层 checkCode 校验，
-- 并发两个请求可双双通过预检 → 同号合同入库。改 @@unique([code]) 让 DB 兜底。
-- 如存在跨项目同号存量数据，本迁移失败并给出组数：先人工改号后重放（不静默删数据）。
DO $$
DECLARE dup_codes integer;
BEGIN
  SELECT COUNT(*) INTO dup_codes FROM (
    SELECT "code" FROM "Contract" GROUP BY "code" HAVING COUNT(*) > 1
  ) d;
  IF dup_codes > 0 THEN
    RAISE EXCEPTION '存在 % 组重复的合同编号（跨项目同号），请先人工改号后再应用本迁移', dup_codes;
  END IF;
END $$;

DROP INDEX IF EXISTS "Contract_projectId_code_key";

CREATE UNIQUE INDEX "Contract_code_key" ON "Contract"("code");
