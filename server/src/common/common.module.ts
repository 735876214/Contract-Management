import { Global, Module } from '@nestjs/common';
import { PrismaClient } from '@prisma/client';
import { SysParamService } from './services/sys-param.service';
import { ExcelService } from './services/excel.service';
import { LogService } from './services/log.service';
import { StyledExcelService } from './services/styled-excel.service';
import { DictExportService } from './services/dict-export.service';
import { ImportTemplateService } from './services/import-template.service';
import { ImportRunnerService } from './services/import-runner.service';
import { ImportTaskService } from './services/import-task.service';
import { StorageService } from './services/storage.service';
import { ContractLockService } from './services/contract-lock.service';
import { ProjectAccessService } from './services/project-access.service';
import { ProjectScopeService } from './services/project-scope.service';
import { ImportTaskController } from './import-task.controller';
import { HealthController } from './health.controller';
import { NotificationModule } from '../modules/notification/notification.module';

@Global()
@Module({
  imports: [NotificationModule],
  controllers: [ImportTaskController, HealthController],
  providers: [
    SysParamService, ExcelService, LogService, StyledExcelService, ImportTemplateService,
    ImportRunnerService, ImportTaskService, StorageService,
    ContractLockService, ProjectAccessService, ProjectScopeService, DictExportService,
  ],
  exports: [
    SysParamService, ExcelService, LogService, StyledExcelService, ImportTemplateService,
    ImportRunnerService, ImportTaskService, StorageService, ContractLockService, ProjectAccessService,
    ProjectScopeService, DictExportService,
  ],
})
export class CommonModule {}

/** PrismaClient 由全局 PrismaModule 提供，此处仅做类型再导出，方便其它模块引用 */
export { PrismaClient };
