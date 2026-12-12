import { useEffect, useState } from 'react';
import { dictApi } from '@/api/dict';
import type { DictOption } from '@/api/dict';

/**
 * 批量字典选项（2026-12 共享层审计）——各页手写 `Promise.all(types.map(t => dictApi.options(t)))`
 * 收敛到这里，统一走后端已有的 `optionsBatch`（一次请求取多类字典，避免 N 次往返）。
 *
 * @param types 字典类型编码数组（模块内视为常量，变化时会重新拉取）
 * @returns `Record<typeCode, DictOption[]>`，未到达的键为 []
 */
export function useDictOptions(types: string[]) {
  const [dicts, setDicts] = useState<Record<string, DictOption[]>>({});
  // 用拼接键做依赖，避免调用方每次传新数组导致无限重取
  const key = types.join(',');
  useEffect(() => {
    let alive = true;
    dictApi
      .optionsBatch(types)
      .then((map) => alive && setDicts(map || {}))
      .catch(() => {
        // 失败降级为逐类空数组，页面不崩；下次可见再重试（与原有 .catch(() => []) 等价）
        if (alive) {
          const empty: Record<string, DictOption[]> = {};
          types.forEach((t) => (empty[t] = []));
          setDicts(empty);
        }
      });
    return () => {
      alive = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key]);
  return dicts;
}
