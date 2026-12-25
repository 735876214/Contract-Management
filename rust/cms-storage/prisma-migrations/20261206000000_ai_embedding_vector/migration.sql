-- 阶段 0：向量检索底座（pgvector）
-- 前置：镜像需含 pgvector 扩展（docker-compose 已改为 pgvector/pgvector:pg16）。
-- 若部署在 pgvector 不可用的 PG 上，本迁移会在 CREATE EXTENSION 处失败——这是有意的快速失败：
-- 没有向量扩展时语义检索无法工作，宁可迁移时报错，也不要建出一张永远写不进向量的空表。

-- 1) 扩展（幂等）。pgvector 0.8.x
CREATE EXTENSION IF NOT EXISTS vector;

-- 2) 向量表。维度固定 1024（与 AI_EMBEDDING_DIM 默认一致）。
--    向量列由 Prisma 的 Unsupported("vector(1024)") 声明，Prisma 不读它，读写走原始 SQL。
CREATE TABLE "AiEmbedding" (
    "id" TEXT NOT NULL,
    "projectId" TEXT NOT NULL,
    "source" TEXT NOT NULL,
    "refId" TEXT NOT NULL,
    "chunk" INTEGER NOT NULL DEFAULT 0,
    "content" TEXT NOT NULL,
    "model" TEXT NOT NULL,
    "dim" INTEGER NOT NULL,
    "vector" vector(1024),
    "createdAt" TIMESTAMP(3) NOT NULL DEFAULT CURRENT_TIMESTAMP,
    "updatedAt" TIMESTAMP(3) NOT NULL,
    CONSTRAINT "AiEmbedding_pkey" PRIMARY KEY ("id")
);

-- 3) 唯一键：同一项目+来源+记录+块+模型 只存一份（重灌走 upsert）
CREATE UNIQUE INDEX "AiEmbedding_projectId_source_refId_chunk_model_key"
  ON "AiEmbedding"("projectId", "source", "refId", "chunk", "model");

-- 4) 常用过滤：按项目+来源拉候选（检索先过滤再算距离）
CREATE INDEX "AiEmbedding_projectId_source_idx" ON "AiEmbedding"("projectId", "source");
CREATE INDEX "AiEmbedding_model_idx" ON "AiEmbedding"("model");

-- 5) HNSW 近似最近邻索引**不在本迁移里建**。
--    原因：Prisma 的 `migrate diff --exit-code`（CI 迁移完整性门禁）无法在 schema.prisma 里表达
--    HNSW 索引，会把迁移里多出来的这个索引判成漂移（"Removed index on columns (vector)"）而红。
--    改为运行期幂等创建：`EmbeddingStoreService.onModuleInit()` 用 `CREATE INDEX IF NOT EXISTS ... USING hnsw`
--    建（空表上极快，且带 IF NOT EXISTS 不会重复建）。索引定义：
--      CREATE INDEX "AiEmbedding_vector_hnsw_idx" ON "AiEmbedding" USING hnsw ("vector" vector_cosine_ops);
