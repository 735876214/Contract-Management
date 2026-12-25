import { Global, Module } from '@nestjs/common';
import { ConfigModule, ConfigService } from '@nestjs/config';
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
import { MinioStorageService } from './services/storage.minio';
import { ContractLockService } from './services/contract-lock.service';
import { ProjectAccessService } from './services/project-access.service';
import { ProjectScopeService } from './services/project-scope.service';
import { ImportTaskController } from './import-task.controller';
import { HealthController } from './health.controller';
import { NotificationModule } from '../modules/notification/notification.module';

@Global()
@Module({
  imports: [NotificationModule, ConfigModule],
  controllers: [ImportTaskController, HealthController],
  providers: [
    SysParamService, ExcelService, LogService, StyledExcelService, ImportTemplateService,
    ImportRunnerService, ImportTaskService,
    /**
     * 存储 provider 按 STORAGE_DRIVER 选实现（2026-12-20）：
     * - 缺省 / local → 本地磁盘 StorageService（与切换前完全一致）；
     * - minio → MinioStorageService（S3 兼容对象存储，键/URL 口径不变）。
     * 用 useFactory 而不是顶层常量：模块装饰器在导入期求值，那时 ConfigModule 还没加载 .env。
     * 注入令牌仍是 StorageService（类），所有调用方零改动。
     */
    {
      provide: StorageService,
      inject: [ConfigService],
      useFactory: (cfg: ConfigService) => {
        const driver = String(cfg.get<string>('STORAGE_DRIVER') ?? '').trim().toLowerCase();
        if (driver === 'minio') return new MinioStorageService();
        if (driver && driver !== 'local') {
          throw new Error('STORAGE_DRIVER 只支持 local / minio，收到：' + driver);
        }
        return new StorageService();
      },
    },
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
