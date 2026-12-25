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
import { FileInterceptor, FilesInterceptor } from '@nestjs/platform-express';
import { UploadedFiles } from '@nestjs/common';
import { Response } from 'express';
import { InvoiceService } from './invoice.service';
import { JwtAuthGuard } from '../auth/guards/jwt-auth.guard';
import { PermissionsGuard } from '../auth/guards/permissions.guard';
import { RequirePermissions } from '../../common/decorators/permissions.decorator';
import { CurrentUser, JwtUser, ProjectId } from '../../common/decorators/user.decorator';
import { IMPORT_UPLOAD_OPTIONS } from '../../common/utils/upload-rules';
import { sendFile } from '../../common/http/download';
import { noFileImportResult, noFileImportResultLegacyNoUpdate } from '../../common/utils/import-result';
import { CreateInvoiceDto, UpdateInvoiceDto, InvoiceBatchDto } from './invoice.dto';

@UseGuards(JwtAuthGuard, PermissionsGuard)
@Controller('invoices')
export class InvoiceController {
  constructor(private service: InvoiceService) {}

  @RequirePermissions('invoice:view')
  @Get()
  findAll(@Query() query: any, @ProjectId() projectId: string) {
    return this.service.findAll(query, projectId);
  }

  @RequirePermissions('invoice:view', 'invoice:edit')
  @Get('check-no')
  checkNo(@Query('no') no: string, @Query('excludeId') excludeId: string, @ProjectId() projectId: string) {
    return this.service.checkNo(no, projectId, excludeId);
  }

  @RequirePermissions('invoice:view')
  @Get('export')
  async export(@ProjectId() projectId: string, @Res() res: Response) {
    const buffer = await this.service.export(projectId);
    sendFile(res, 'invoices.xlsx', buffer, 'xlsx');
  }

  /** 下载填写模板（需求 3.3） */
  @RequirePermissions('invoice:view')
  @Get('template')
  async template(@ProjectId() projectId: string, @Res() res: Response) {
    const { buffer, filename } = await this.service.template(projectId);
    sendFile(res, filename, buffer, 'xlsx');
  }

  @RequirePermissions('invoice:view')
  @Get(':id')
  findOne(@Param('id') id: string, @ProjectId() projectId: string) {
    return this.service.findOne(id, projectId);
  }

  // @body: typed=inline
  @RequirePermissions('invoice:edit')
  @Post()
  create(@Body() body: CreateInvoiceDto, @ProjectId() projectId: string) {
    return this.service.create(body, projectId);
  }

  // @body: typed=inline
  @RequirePermissions('invoice:edit')
  @Put(':id')
  update(@Param('id') id: string, @Body() body: UpdateInvoiceDto, @ProjectId() projectId: string) {
    return this.service.update(id, body, projectId);
  }

  @RequirePermissions('invoice:edit')
  @Delete(':id')
  remove(@Param('id') id: string, @ProjectId() projectId: string) {
    return this.service.remove(id, projectId);
  }

  @RequirePermissions('invoice:edit')
  @Post(':id/verify')
  verify(@Param('id') id: string, @ProjectId() projectId: string) {
    return this.service.verify(id, projectId);
  }

  /** 作废（终态）：保留结算单关联，不计入任何金额口径。通用 PUT 拒绝状态进出终态 */
  @RequirePermissions('invoice:edit')
  @Post(':id/cancel')
  cancel(@Param('id') id: string, @ProjectId() projectId: string) {
    return this.service.cancel(id, projectId);
  }

  /** 红冲（终态）：保留结算单关联，不计入任何金额口径 */
  @RequirePermissions('invoice:edit')
  @Post(':id/red')
  red(@Param('id') id: string, @ProjectId() projectId: string) {
    return this.service.red(id, projectId);
  }

  @RequirePermissions('invoice:edit')
  @Post('recognize')
  @UseInterceptors(FilesInterceptor('files', 20))
  recognize(@UploadedFiles() files: any[]) {
    return this.service.recognize(files || []);
  }

  // @body: typed=inline
  @RequirePermissions('invoice:edit')
  @Post('batch')
  batchCreate(@Body() body: InvoiceBatchDto, @ProjectId() projectId: string, @CurrentUser() user: JwtUser) {
    return this.service.batchCreate(body?.items || [], projectId, user);
  }

  @RequirePermissions('invoice:edit')
  @Post('import')
  @UseInterceptors(FileInterceptor('file', IMPORT_UPLOAD_OPTIONS))
  import(@UploadedFile() file: any, @ProjectId() projectId: string, @CurrentUser() user: any) {
    if (!file) return noFileImportResultLegacyNoUpdate();
    return this.service.import(file.buffer, projectId, { fileName: file?.originalname, user });
  }

  @RequirePermissions('invoice:edit')
  @Post('import/validate')
  @UseInterceptors(FileInterceptor('file', IMPORT_UPLOAD_OPTIONS))
  importValidate(@UploadedFile() file: any, @ProjectId() projectId: string, @CurrentUser() user: any) {
    if (!file) return noFileImportResult();
    return this.service.import(file.buffer, projectId, { fileName: file?.originalname, user, validateOnly: true });
  }
}