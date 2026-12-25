-- 离线同步（离线写 + 冲突解决，2026-12-20）：ChangeIntent / ConflictChain / ConflictEntry / EditClaim 四张表
-- 设计见 docs/offline-sync-rust-plan.md；判定内核 rust/cms-offline。
-- 注：本迁移由 prisma migrate diff 生成，已剔除那条「DROP INDEX AiEmbedding_vector_hnsw_idx」——
--     该 HNSW 索引是原始 SQL 建的，不在 schema.prisma 的 datamodel 里，diff 会误判为要删（不能删）。

-- CreateTable
CREATE TABLE "ChangeIntent" (
    "id" TEXT NOT NULL,
    "deviceId" TEXT NOT NULL,
    "userId" TEXT NOT NULL,
    "username" TEXT,
    "projectId" TEXT NOT NULL,
    "entityType" TEXT NOT NULL,
    "entityId" TEXT NOT NULL,
    "op" TEXT NOT NULL,
    "baseVersion" INTEGER,
    "payload" JSONB NOT NULL,
    "clientAt" TIMESTAMP(3) NOT NULL,
    "clockOffsetMs" INTEGER NOT NULL DEFAULT 0,
    "clockSkewKnown" BOOLEAN NOT NULL DEFAULT false,
    "receivedAt" TIMESTAMP(3) NOT NULL DEFAULT CURRENT_TIMESTAMP,
    "idempotencyKey" TEXT NOT NULL,
    "status" TEXT NOT NULL DEFAULT 'PENDING',
    "conflictId" TEXT,
    "resultVersion" INTEGER,
    "groupId" TEXT,
    "dependsOn" TEXT,
    "clockSuspicious" BOOLEAN NOT NULL DEFAULT false,
    "errorCode" TEXT,
    "message" TEXT,
    "createdAt" TIMESTAMP(3) NOT NULL DEFAULT CURRENT_TIMESTAMP,
    "updatedAt" TIMESTAMP(3) NOT NULL,

    CONSTRAINT "ChangeIntent_pkey" PRIMARY KEY ("id")
);

-- CreateTable
CREATE TABLE "ConflictChain" (
    "id" TEXT NOT NULL,
    "projectId" TEXT NOT NULL,
    "entityType" TEXT NOT NULL,
    "entityId" TEXT NOT NULL,
    "status" TEXT NOT NULL DEFAULT 'OPEN',
    "conflictType" TEXT NOT NULL,
    "currentRound" INTEGER NOT NULL DEFAULT 1,
    "serverSnapshot" JSONB NOT NULL,
    "serverVersion" INTEGER,
    "defaultPick" INTEGER,
    "resolvedBy" TEXT,
    "resolvedAt" TIMESTAMP(3),
    "resolution" TEXT,
    "createdAt" TIMESTAMP(3) NOT NULL DEFAULT CURRENT_TIMESTAMP,
    "updatedAt" TIMESTAMP(3) NOT NULL,

    CONSTRAINT "ConflictChain_pkey" PRIMARY KEY ("id")
);

-- CreateTable
CREATE TABLE "ConflictEntry" (
    "id" TEXT NOT NULL,
    "chainId" TEXT NOT NULL,
    "round" INTEGER NOT NULL,
    "intentId" TEXT,
    "mine" JSONB NOT NULL,
    "mineUserId" TEXT,
    "mineUsername" TEXT,
    "mineClientAt" TIMESTAMP(3) NOT NULL,
    "theirs" JSONB,
    "createdAt" TIMESTAMP(3) NOT NULL DEFAULT CURRENT_TIMESTAMP,

    CONSTRAINT "ConflictEntry_pkey" PRIMARY KEY ("id")
);

-- CreateTable
CREATE TABLE "EditClaim" (
    "id" TEXT NOT NULL,
    "projectId" TEXT NOT NULL,
    "entityType" TEXT NOT NULL,
    "entityId" TEXT NOT NULL,
    "holderUserId" TEXT NOT NULL,
    "holderUsername" TEXT,
    "holderDeviceId" TEXT,
    "claimedAt" TIMESTAMP(3) NOT NULL DEFAULT CURRENT_TIMESTAMP,
    "lastHeartbeatAt" TIMESTAMP(3) NOT NULL DEFAULT CURRENT_TIMESTAMP,
    "expiresAt" TIMESTAMP(3) NOT NULL,
    "releaseReason" TEXT,

    CONSTRAINT "EditClaim_pkey" PRIMARY KEY ("id")
);

-- CreateIndex
CREATE UNIQUE INDEX "ChangeIntent_idempotencyKey_key" ON "ChangeIntent"("idempotencyKey");

-- CreateIndex
CREATE INDEX "ChangeIntent_projectId_status_idx" ON "ChangeIntent"("projectId", "status");

-- CreateIndex
CREATE INDEX "ChangeIntent_entityType_entityId_idx" ON "ChangeIntent"("entityType", "entityId");

-- CreateIndex
CREATE INDEX "ChangeIntent_deviceId_idx" ON "ChangeIntent"("deviceId");

-- CreateIndex
CREATE INDEX "ChangeIntent_conflictId_idx" ON "ChangeIntent"("conflictId");

-- CreateIndex
CREATE INDEX "ChangeIntent_groupId_idx" ON "ChangeIntent"("groupId");

-- CreateIndex
CREATE INDEX "ConflictChain_projectId_status_idx" ON "ConflictChain"("projectId", "status");

-- CreateIndex
CREATE INDEX "ConflictChain_entityType_entityId_idx" ON "ConflictChain"("entityType", "entityId");

-- CreateIndex
CREATE INDEX "ConflictEntry_chainId_idx" ON "ConflictEntry"("chainId");

-- CreateIndex
CREATE UNIQUE INDEX "ConflictEntry_chainId_round_key" ON "ConflictEntry"("chainId", "round");

-- CreateIndex
CREATE INDEX "EditClaim_projectId_idx" ON "EditClaim"("projectId");

-- CreateIndex
CREATE INDEX "EditClaim_expiresAt_idx" ON "EditClaim"("expiresAt");

-- CreateIndex
CREATE UNIQUE INDEX "EditClaim_entityType_entityId_key" ON "EditClaim"("entityType", "entityId");

-- AddForeignKey
ALTER TABLE "ConflictEntry" ADD CONSTRAINT "ConflictEntry_chainId_fkey" FOREIGN KEY ("chainId") REFERENCES "ConflictChain"("id") ON DELETE CASCADE ON UPDATE CASCADE;
