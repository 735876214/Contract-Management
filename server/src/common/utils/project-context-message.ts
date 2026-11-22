/**
 * 「缺项目上下文」的唯一文案（零依赖，供 service / 工具函数 / 装饰器共用）。
 *
 * 为什么单独一个文件：这句话会被前端用来做**兜底恢复**（刷新项目列表并重放请求），
 * 但它现在有稳定的错误码（见 `common/error-codes.ts` 的 `PROJECT_CONTEXT_MISSING`），
 * 前端按 code 判定、文案只用于展示——两处都从这里取，避免再多一种写法。
 */
export const MISSING_PROJECT_CONTEXT =
  '缺少项目上下文（x-project-id），请刷新页面或重新登录选择项目';
