import { IsIn } from 'class-validator';
import { CONTRACT_STATUS } from '../../constants/statuses';

/**
 * 合同状态 DTO（2026-12-12 DTO 治理 · 第一批）。
 *
 * `setStatus` 是「改变合同生命周期状态」的高风险写接口：status 由字符串驱动状态机
 * （DRAFT/APPROVING/SIGNED），必须限定在枚举白名单内。取值单一事实源是
 * `constants/statuses.ts` 的 `CONTRACT_STATUS`——这里引用它而不是裸写字符串，
 * 避免与 service 内部的 `CONTRACT_STATUSES`（同一组值）漂移。
 *
 * service 仍会做更细的迁移守卫（如「置为已签章请用签章功能」），DTO 只做入口的
 * 类型/枚举校验，二者互补、不冲突。
 */
const CONTRACT_STATUS_VALUES = Object.values(CONTRACT_STATUS);

export class SetContractStatusDto {
  @IsIn(CONTRACT_STATUS_VALUES as string[], {
    message: `状态取值非法（只允许 ${CONTRACT_STATUS_VALUES.join(' / ')}）`,
  })
  status!: string;
}
