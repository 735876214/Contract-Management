import {
  Body,
  Controller,
  Delete,
  Get,
  Param,
  Post,
  Put,
  Query,
  Res,
  UploadedFile,
  UseGuards,
  UseInterceptors,
} from '@nestjs/common';
import { FileInterceptor } from '@nestjs/platform-express';
import { Response } from 'express';
import { ProcurementTaskService } from './procurement-task.service';
import { JwtAuthGuard } from '../auth/guards/jwt-auth.guard';
import { PermissionsGuard } from '../auth/guards/permissions.guard';
import { RequirePermissions } from '../../common/decorators/permissions.decorator';
import { CurrentUser, JwtUser, ProjectId } from '../../common/decorators/user.decorator';
import { IMPORT_UPLOAD_OPTIONS } from '../../common/utils/upload-rules';
import { sendFile } from '../../common/http/download';
import {
  SaveFrameworkExplanationDto,
  SavePreMeetingMinutesDto,
  SaveNoticeDto,
  SaveDocumentDto,
  SaveResultReportDto,
  SaveBiddersDto,
  SaveEvaluationsDto,
  SavePriceCompareDto,
  SaveTotalListDto,
  CreateProcurementTaskDto,
  UpdateProcurementTaskDto,
} from './procurement.dto';

/** 采购任务（批次二 · 任务 2.1 采购发起 + 工作流状态管理） */
@UseGuards(JwtAuthGuard, PermissionsGuard)
@Controller('procurement-tasks')
export class ProcurementTaskController {
  constructor(private service: ProcurementTaskService) {}

  @RequirePermissions('procurement:view')
  @Get()
  findAll(@Query() query: any, @ProjectId() projectId: string) {
    return this.service.findAll(query, projectId);
  }

  @RequirePermissions('procurement:view')
  @Get(':id')
  findOne(@Param('id') id: string) {
    return this.service.findOne(id);
  }

  /** 总采购清单明细（任务 2.2；frozen=true 表示已发布冻结） */
  @RequirePermissions('procurement:view')
  @Get(':id/total-list')
  totalList(@Param('id') id: string) {
    return this.service.totalList(id);
  }

  /** 框架协议事前说明（任务 3.1；仅 FRAMEWORK 类型，状态由阶段推导：编辑中/已完成） */
  @RequirePermissions('procurement:view')
  @Get(':id/framework-explanation')
  frameworkExplanation(@Param('id') id: string) {
    return this.service.frameworkExplanation(id);
  }

  /** 保存框架协议事前说明（发布后仍可重新编辑） */
  // @body: typed=inline
  @RequirePermissions('procurement:edit')
  @Put(':id/framework-explanation')
  saveFrameworkExplanation(@Param('id') id: string, @Body() body: SaveFrameworkExplanationDto) {
    return this.service.saveFrameworkExplanation(id, body);
  }

  /** 从采购价格对比表导入「价格对比表」明细到框架协议事前说明（任务 3.6） */
  @RequirePermissions('procurement:edit')
  @Post(':id/framework-explanation/import-price-compare')
  importPriceCompare(@Param('id') id: string) {
    return this.service.importPriceCompare(id);
  }

  /** 任务 7：成交报告「退回 → 重发」（纯状态回退） */
  @RequirePermissions('procurement:edit')
  @Post(':id/reject-result-report')
  rejectResultReport(@Param('id') id: string) {
    return this.service.rejectResultReport(id);
  }

  /** 采前会会议纪要（任务 3.2；仅单项采购且预计采购金额 ≥ 100 万时生成） */
  @RequirePermissions('procurement:view')
  @Get(':id/pre-meeting-minutes')
  preMeetingMinutes(@Param('id') id: string) {
    return this.service.preMeetingMinutes(id);
  }

  /** 保存采前会会议纪要（发布后仍可重新编辑） */
  // @body: typed=inline
  @RequirePermissions('procurement:edit')
  @Put(':id/pre-meeting-minutes')
  savePreMeetingMinutes(@Param('id') id: string, @Body() body: SavePreMeetingMinutesDto) {
    return this.service.savePreMeetingMinutes(id, body);
  }

  /** 采购公告（任务 3.3；仅单项采购，状态由阶段推导：编辑中/已完成） */
  @RequirePermissions('procurement:view')
  @Get(':id/notice')
  notice(@Param('id') id: string) {
    return this.service.notice(id);
  }

  /** 保存采购公告（发布后仍可重新编辑） */
  // @body: typed=inline
  @RequirePermissions('procurement:edit')
  @Put(':id/notice')
  saveNotice(@Param('id') id: string, @Body() body: SaveNoticeDto) {
    return this.service.saveNotice(id, body);
  }

  /** 采购文件（任务 3.4；仅单项采购，入口条件为采购公告已完成） */
  @RequirePermissions('procurement:view')
  @Get(':id/document')
  document(@Param('id') id: string) {
    return this.service.document(id);
  }

  /** 保存采购文件（发布后仍可重新编辑） */
  // @body: typed=inline
  @RequirePermissions('procurement:edit')
  @Put(':id/document')
  saveDocument(@Param('id') id: string, @Body() body: SaveDocumentDto) {
    return this.service.saveDocument(id, body);
  }

  /** 关联合同模板（补充四：采购文件「导出合同模板 / 预览合同模板」数据来源） */
  @RequirePermissions('procurement:view')
  @Get(':id/contract-template')
  contractTemplate(@Param('id') id: string) {
    return this.service.contractTemplate(id);
  }

  /** 成交报告（任务 3.5；仅单项采购，入口条件为采购文件已完成） */
  @RequirePermissions('procurement:view')
  @Get(':id/result-report')
  resultReport(@Param('id') id: string) {
    return this.service.resultReport(id);
  }

  /** 保存成交报告（发布后仍可重新编辑） */
  // @body: typed=inline
  @RequirePermissions('procurement:edit')
  @Put(':id/result-report')
  saveResultReport(@Param('id') id: string, @Body() body: SaveResultReportDto) {
    return this.service.saveResultReport(id, body);
  }

  /** 导入「响应单位情况汇总表」（Excel）；导入后自动重建四张表，并双写结构化投标单位 */
  @RequirePermissions('procurement:edit')
  @Post(':id/result-report/import')
  @UseInterceptors(FileInterceptor('file', IMPORT_UPLOAD_OPTIONS))
  importResultReport(@Param('id') id: string, @UploadedFile() file: any, @CurrentUser() user: JwtUser) {
    return this.service.importResultReport(id, file?.buffer, user);
  }

  /** 结构化投标单位 + 评标记录（招标域）：读取时对存量 JSON 快照做幂等回填 */
  @RequirePermissions('procurement:view')
  @Get(':id/bidders')
  bidders(@Param('id') id: string) {
    return this.service.bidders(id);
  }

  /** 保存结构化投标单位（状态 / 投标文件 / 最终确认价 / 备注；单位与报价来自导入表，不在此改） */
  // @body: typed=inline
  @RequirePermissions('procurement:edit')
  @Put(':id/bidders')
  saveBidders(@Param('id') id: string, @Body() body: SaveBiddersDto) {
    return this.service.saveBidders(id, body);
  }

  /** 保存评标记录（全量替换：评委 / 得分 / 排名 / 结论 / 备注 / 评标时间） */
  // @body: typed=inline
  @RequirePermissions('procurement:edit')
  @Put(':id/evaluations')
  saveEvaluations(@Param('id') id: string, @Body() body: SaveEvaluationsDto) {
    return this.service.saveEvaluations(id, body);
  }

  /** 下载「响应单位情况汇总表」导入模板 */
  @RequirePermissions('procurement:view')
  @Get(':id/result-report/template')
  async resultReportTemplate(@Param('id') id: string, @Res() res: Response) {
    const { buffer, filename } = await this.service.resultReportTemplate();
    sendFile(res, filename, buffer, 'xlsx');
  }

  /** 采购价格对比表（任务 3.6；仅单项采购，入口条件为成交报告已完成） */
  @RequirePermissions('procurement:view')
  @Get(':id/price-compare')
  priceCompare(@Param('id') id: string) {
    return this.service.priceCompare(id);
  }

  /** 保存采购价格对比表（发布后仍可重新编辑） */
  // @body: typed=inline
  @RequirePermissions('procurement:edit')
  @Put(':id/price-compare')
  savePriceCompare(@Param('id') id: string, @Body() body: SavePriceCompareDto) {
    return this.service.savePriceCompare(id, body);
  }

  /** 保存总采购清单（全量替换；含基础库/字典/控制价校验与单位同步） */
  // @body: typed=inline
  @RequirePermissions('procurement:edit')
  @Put(':id/total-list')
  saveTotalList(@Param('id') id: string, @Body() body: SaveTotalListDto) {
    return this.service.saveTotalList(id, body?.items ?? []);
  }

  // @body: typed=inline
  @RequirePermissions('procurement:edit')
  @Post()
  create(@Body() body: CreateProcurementTaskDto, @ProjectId() projectId: string) {
    return this.service.create(body, projectId);
  }

  // @body: typed=inline
  @RequirePermissions('procurement:edit')
  @Put(':id')
  update(@Param('id') id: string, @Body() body: UpdateProcurementTaskDto) {
    return this.service.update(id, body);
  }

  /** 发布当前阶段子任务，状态自动流转 */
  @RequirePermissions('procurement:edit')
  @Post(':id/publish')
  publish(@Param('id') id: string, @CurrentUser() user: JwtUser) {
    return this.service.publish(id, user);
  }

  /** 合同阶段状态同步（生成合同后由合同模块回调） */
  @RequirePermissions('procurement:edit')
  @Post(':id/sync-contract-status')
  syncContractStatus(@Param('id') id: string) {
    return this.service.syncContractStatus(id);
  }

  @RequirePermissions('procurement:edit')
  @Delete(':id')
  remove(@Param('id') id: string) {
    return this.service.remove(id);
  }

  /** 删除子模块记录并回退流程（问题二：仅流程最末端模块可删，删除后上一阶段恢复可编辑） */
  @RequirePermissions('procurement:edit')
  @Delete(':id/modules/:moduleKey')
  deleteModule(@Param('id') id: string, @Param('moduleKey') moduleKey: string) {
    return this.service.deleteModule(id, moduleKey);
  }
}