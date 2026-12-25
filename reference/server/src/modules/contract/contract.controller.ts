import {
  BadRequestException,
  Body,
  Controller,
  Delete,
  Get,
  Headers,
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
import { ContractService } from './contract.service';
import { MilestoneService } from './milestone.service';
import { ContractFulfillmentService } from './contract-fulfillment.service';
import { JwtAuthGuard } from '../auth/guards/jwt-auth.guard';
import { PermissionsGuard } from '../auth/guards/permissions.guard';
import { RequirePermissions } from '../../common/decorators/permissions.decorator';
import { CurrentUser, JwtUser, ProjectId } from '../../common/decorators/user.decorator';
import { IMPORT_UPLOAD_OPTIONS } from '../../common/utils/upload-rules';
import { sendFile } from '../../common/http/download';
import { noFileImportResult, noFileImportResultLegacyNoUpdate } from '../../common/utils/import-result';
import { SetContractStatusDto, CreateContractDto, UpdateContractDto, CreateMilestoneDto, UpdateMilestoneDto, SaveContractExtDto } from './contract.dto';

@UseGuards(JwtAuthGuard, PermissionsGuard)
@Controller('contracts')
export class ContractController {
  constructor(
    private contractService: ContractService,
    private fulfillmentService: ContractFulfillmentService,
    private milestoneService: MilestoneService,
  ) {}

  @RequirePermissions('contract:view')
  @Get()
  findAll(@Query() query: any, @ProjectId() projectId: string) {
    return this.contractService.findAll(query, projectId);
  }

  @RequirePermissions('contract:view', 'daily:edit', 'settlement:edit', 'payment:edit', 'invoice:edit', 'repayment:edit')
  @Get('options')
  options(@ProjectId() projectId: string, @Query('keyword') keyword?: string) {
    return this.contractService.options(projectId, keyword);
  }

  @RequirePermissions('contract:view', 'contract:edit')
  @Get('check-code')
  checkCode(@Query('code') code: string, @Query('excludeId') excludeId: string, @ProjectId() projectId: string) {
    return this.contractService.checkCode(code, projectId, excludeId);
  }

  @RequirePermissions('contract:view')
  @Get('next-code')
  // 2026-12-12 安全审计 P3-2 / 复审补修：原实现读 query.projectId 查项目字母简称，任意登录用户
  // 传入他项目 id 即可推导对方项目简称（IDOR）。⚠️ 不能直接用 @ProjectId()——它会回落到
  // query.projectId，客户端仍能控制。这里**只认 x-project-id 请求头**（正常前端 XHR 必带），
  // 缺失即 fail-closed 400；query.projectId 一律忽略，不再参与 projectId 取值。
  nextCode(
    @Query() query: { typeCode?: string; subTypeCode?: string; codeAbbr?: string },
    @Headers('x-project-id') headerProjectId?: string,
  ) {
    const projectId = String(headerProjectId ?? '').trim();
    if (!projectId) {
      // 与 @ProjectId() 同口径的 fail-closed：无项目上下文直接 400，避免下游按 undefined 查库
      throw new BadRequestException('缺少项目上下文（x-project-id）');
    }
    return this.contractService.nextCode({ ...query, projectId });
  }

  /** 合同名称规则预览（需求 3.4） */
  @RequirePermissions('contract:view')
  @Get('name-preview')
  namePreview(@Query() query: any) {
    return this.contractService.namePreview(query);
  }

  /** 合同起草：当前用户草稿列表（需求 2.1/2.3，默认仅未完成草稿，须声明在 :id 通配路由之前） */
  @RequirePermissions('contract:view')
  @Get('drafts')
  drafts(@CurrentUser() user: JwtUser, @ProjectId() projectId: string, @Query('status') status?: string) {
    return this.contractService.findDrafts(user.userId, projectId, status);
  }

  /** 合同查询：已发布/正式合同列表（需求 2.2，须声明在 :id 通配路由之前） */
  @RequirePermissions('contract:view')
  @Get('published')
  published(@Query() query: any, @ProjectId() projectId: string) {
    return this.contractService.findPublished(query, projectId);
  }

  /** 合同查询：导出 Word（按创建时模板生成，含两张子表，需求 2.2） */
  @RequirePermissions('contract:view')
  @Get(':id/export-word')
  async exportWord(@Param('id') id: string, @ProjectId() projectId: string, @Res() res: Response) {
    const { buffer, filename } = await this.contractService.exportWord(id, projectId);
    sendFile(res, filename, buffer, 'docx');
  }

  /** 合同签章：上传签章合同文件 + 签订日期，状态置为「已签章」（需求修正4） */
  // @body: typed=inline
  @RequirePermissions('contract:edit')
  @Post(':id/sign')
  // 2026-12-12 安全审计 P2-3：签章上传原为裸 FileInterceptor 无 limits，大文件会先读满内存才到
  // service 的 20MB 校验。这里在 multer 层就限制 20MB + 单文件，与 service 层口径一致。
  @UseInterceptors(FileInterceptor('file', { limits: { fileSize: 20 * 1024 * 1024, files: 1 } }))
  sign(
    @Param('id') id: string,
    @UploadedFile() file: any,
    @Body() body: { signDate?: string; remark?: string },
    @ProjectId() projectId: string,
  ) {
    return this.contractService.sign(id, file, body?.signDate, body?.remark, projectId);
  }

  /** 合同签章：下载签章合同文件 */
  @RequirePermissions('contract:view')
  @Get(':id/signed-file')
  async signedFile(@Param('id') id: string, @Res() res: Response) {
    const { buffer, filename } = await this.contractService.signedFile(id);
    sendFile(res, filename, buffer, 'bin');
  }

  // ---------------- 合同起草：物料编码清单（Tab1） ----------------

  @RequirePermissions('contract:view')
  @Get(':id/material-pool')
  poolList(@Param('id') id: string) {
    return this.contractService.poolList(id);
  }

  // @body: typed=inline
  @RequirePermissions('contract:edit')
  @Post(':id/material-pool')
  poolAdd(@Param('id') id: string, @Body() body: { materialIds: string[] }) {
    return this.contractService.poolAdd(id, body?.materialIds || []);
  }

  @RequirePermissions('contract:edit')
  @Delete(':id/material-pool/:poolId')
  poolRemove(@Param('id') id: string, @Param('poolId') poolId: string) {
    return this.contractService.poolRemove(id, poolId);
  }

  // ---------------- 合同起草：合同清单（Tab2） ----------------

  @RequirePermissions('contract:view')
  @Get(':id/draft-materials')
  draftList(@Param('id') id: string) {
    return this.contractService.draftList(id);
  }

  // @body: typed=inline
  @RequirePermissions('contract:edit')
  @Post(':id/draft-materials')
  draftDerive(@Param('id') id: string, @Body() body: { materialBaseIds: string[] }) {
    return this.contractService.draftDerive(id, body?.materialBaseIds || []);
  }

  // @body: typed=inline
  @RequirePermissions('contract:edit')
  @Put(':id/draft-materials')
  draftSave(@Param('id') id: string, @Body() body: { rows: any[] }) {
    return this.contractService.draftSave(id, body?.rows || []);
  }

  @RequirePermissions('contract:edit')
  @Delete(':id/draft-materials/:rowId')
  draftRemove(@Param('id') id: string, @Param('rowId') rowId: string) {
    return this.contractService.draftRemove(id, rowId);
  }

  // ---------------- 合同起草：发布与状态流转 ----------------

  @RequirePermissions('contract:edit')
  @Post(':id/publish')
  publish(@Param('id') id: string) {
    return this.contractService.publish(id);
  }

  // @body: typed=inline
  @RequirePermissions('contract:edit')
  @Put(':id/status')
  setStatus(@Param('id') id: string, @Body() body: SetContractStatusDto, @ProjectId() projectId: string) {
    return this.contractService.setStatus(id, body?.status, projectId);
  }

  /** 任务 7：合同签章驳回 → 回退到「合同起草」 */
  @RequirePermissions('contract:edit')
  @Post(':id/reject')
  rejectToDraft(@Param('id') id: string, @ProjectId() projectId: string) {
    return this.contractService.rejectToDraft(id, projectId);
  }

  /** 删除草稿（仅本人创建且未提交，服务端二次校验） */
  // 2026-12-12 安全审计 P2-1：删除是写操作，权限应为 contract:edit（原挂 view，只读也能删草稿）；
  // service 内仍有「本人创建」二次校验兜底，但入口权限不应低于其它删除/写接口。
  @RequirePermissions('contract:edit')
  @Delete('drafts/:id')
  removeDraft(@Param('id') id: string, @CurrentUser() user: JwtUser) {
    return this.contractService.removeDraft(id, user.userId);
  }

  @RequirePermissions('contract:view')
  @Get(':id/next-supplement-code')
  nextSupplementCode(@Param('id') id: string) {
    return this.contractService.nextSupplementCode(id);
  }

  /** 下载填写模板（需求 3.3，须声明在 :id 通配路由之前） */
  @RequirePermissions('contract:view')
  @Get('template')
  async template(@ProjectId() projectId: string, @Res() res: Response) {
    const { buffer, filename } = await this.contractService.template(projectId);
    sendFile(res, filename, buffer, 'xlsx');
  }

  /** 归档前检查（下游完整性）：阻断项/提示项（业务口径 2026-10-18，单向归档） */
  @RequirePermissions('contract:view')
  @Get(':id/archive-check')
  archiveCheck(@Param('id') id: string, @ProjectId() projectId: string) {
    return this.contractService.archiveCheck(id, projectId);
  }

  /** 归档：检查通过后单向锁定（不提供解除归档） */
  @RequirePermissions('contract:edit')
  @Post(':id/archive')
  archive(@Param('id') id: string, @ProjectId() projectId: string, @CurrentUser() user: JwtUser) {
    return this.contractService.archive(id, projectId, user);
  }

  /** 合同履约派生进度（零表）：总日报/结算/付款/发票的汇总视角（业务 2026-10-18） */
  @RequirePermissions('contract:view')
  @Get(':id/fulfillment')
  fulfillment(@Param('id') id: string, @ProjectId() projectId: string) {
    return this.fulfillmentService.get(id, projectId);
  }

  /** 履约节点列表（四域扩展按需项 2026-10-18；逾期为派生字段 overdue） */
  @RequirePermissions('contract:view')
  @Get(':id/milestones')
  milestones(@Param('id') id: string, @ProjectId() projectId: string) {
    return this.milestoneService.list(id, projectId);
  }

  // @body: typed=inline
  @RequirePermissions('contract:edit')
  @Post(':id/milestones')
  createMilestone(
    @Param('id') id: string,
    @Body() body: CreateMilestoneDto,
    @ProjectId() projectId: string,
    @CurrentUser() user: JwtUser,
  ) {
    return this.milestoneService.create(id, body, projectId, user);
  }

  // @body: typed=inline
  @RequirePermissions('contract:edit')
  @Put(':id/milestones/:milestoneId')
  updateMilestone(
    @Param('id') id: string,
    @Param('milestoneId') milestoneId: string,
    @Body() body: UpdateMilestoneDto,
    @ProjectId() projectId: string,
  ) {
    return this.milestoneService.update(id, milestoneId, body, projectId);
  }

  @RequirePermissions('contract:edit')
  @Delete(':id/milestones/:milestoneId')
  removeMilestone(
    @Param('id') id: string,
    @Param('milestoneId') milestoneId: string,
    @ProjectId() projectId: string,
  ) {
    return this.milestoneService.remove(id, milestoneId, projectId);
  }

  @RequirePermissions('contract:view')
  @Get(':id')
  findOne(@Param('id') id: string) {
    return this.contractService.findOne(id);
  }

  @RequirePermissions('contract:view')
  @Get(':id/changes')
  changes(@Param('id') id: string) {
    return this.contractService.changes(id);
  }

  // @body: typed=inline
  @RequirePermissions('contract:edit')
  @Post()
  create(@Body() body: CreateContractDto, @ProjectId() projectId: string, @CurrentUser() user: JwtUser) {
    return this.contractService.create(body, projectId, user);
  }

  // @body: typed=inline
  @RequirePermissions('contract:edit')
  @Put(':id')
  update(
    @Param('id') id: string,
    @Body() body: UpdateContractDto,
    @CurrentUser() user: JwtUser,
    @ProjectId() projectId: string,
  ) {
    return this.contractService.update(id, body, user, projectId);
  }

  @RequirePermissions('contract:edit')
  @Delete(':id')
  remove(@Param('id') id: string, @ProjectId() projectId: string) {
    return this.contractService.remove(id, projectId);
  }

  // @body: typed=inline
  @RequirePermissions('contract:edit')
  @Put(':id/ext')
  saveExt(@Param('id') id: string, @Body() body: SaveContractExtDto) {
    return this.contractService.saveExt(id, body);
  }

  @RequirePermissions('contract:view')
  @Get(':id/ext')
  getExt(@Param('id') id: string) {
    return this.contractService.getExt(id);
  }

  @RequirePermissions('contract:edit')
  @Post('import')
  @UseInterceptors(FileInterceptor('file', IMPORT_UPLOAD_OPTIONS))
  import(@UploadedFile() file: any, @ProjectId() projectId: string, @CurrentUser() user: JwtUser) {
    if (!file) return noFileImportResultLegacyNoUpdate();
    return this.contractService.import(file.buffer, projectId, user);
  }

  @RequirePermissions('contract:edit')
  @Post('import/validate')
  @UseInterceptors(FileInterceptor('file', IMPORT_UPLOAD_OPTIONS))
  importValidate(@UploadedFile() file: any, @ProjectId() projectId: string, @CurrentUser() user: JwtUser) {
    if (!file) return noFileImportResult();
    return this.contractService.import(file.buffer, projectId, user, file?.originalname, true);
  }

}