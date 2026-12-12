import { IsInt, IsOptional, IsString } from 'class-validator';

/**
 * 总结算单写接口 DTO（2026-12-12 DTO 治理 · 第五批）。
 * final-settlement.service 的 FIELDS 只有 remark（状态只经由 attach 上传附件变更、不接受直传）。
 * update 仍需 version（assertVersion）。
 */
export class UpdateFinalSettlementDto {
  @IsString()
  @IsOptional()
  remark?: string;

  @IsInt()
  @IsOptional()
  version?: number;
}
