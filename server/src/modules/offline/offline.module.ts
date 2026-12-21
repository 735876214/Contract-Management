import { Module } from '@nestjs/common';
import { OfflineService } from './offline.service';
import { OfflineController, ServerTimeController } from './offline.controller';
import { ClaimService } from './claim.service';
import { ClaimController } from './claim.controller';

@Module({
  controllers: [OfflineController, ServerTimeController, ClaimController],
  providers: [OfflineService, ClaimService],
  exports: [OfflineService, ClaimService],
})
export class OfflineModule {}
