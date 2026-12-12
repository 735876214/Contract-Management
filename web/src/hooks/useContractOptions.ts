import { useEffect, useState } from 'react';
import { contractApi } from '@/api/business';
import type { ContractOption } from '@/api/types/contract';

/**
 * 合同下拉选项（2026-12 共享层审计）——12 个页面各自 `contractApi.options().then(setContracts)`。
 *
 * ⚠️ 用**轻量 options 接口**而非列表接口：列表接口 pageSize 上限 500，合同超过 500 份时
 * 后续合同会在下拉里静默消失。此 hook 统一这个口径。
 *
 * @returns { contracts } 原始合同数组（需要更多字段的页面用）
 * @returns { options }  `{ value: id, label: "code name" }`，直接给 Select
 */
export function useContractOptions() {
  const [contracts, setContracts] = useState<ContractOption[]>([]);
  useEffect(() => {
    let alive = true;
    contractApi
      .options()
      .then((list) => alive && setContracts(list || []))
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, []);
  const options = contracts.map((c) => ({ value: c.id, label: `${c.code} ${c.name}` }));
  return { contracts, options };
}
