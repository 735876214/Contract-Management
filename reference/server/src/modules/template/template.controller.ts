import { Body, Controller, Delete, Get, Param, Post, Put, Query, UploadedFile, UseGuards, UseInterceptors } from '@nestjs/common';
import { FileInterceptor } from '@nestjs/platform-express';
import { TemplateService } from './template.service';
import { CreateTemplateDto, UpdateTemplateDto, CreateClauseDto, UpdateClauseDto } from './template.dto';
import { JwtAuthGuard } from '../auth/guards/jwt-auth.guard';
import { PermissionsGuard } from '../auth/guards/permissions.guard';
import { RequirePermissions } from '../../common/decorators/permissions.decorator';
import { CurrentUser, JwtUser, ProjectId } from '../../common/decorators/user.decorator';
import { IMPORT_UPLOAD_OPTIONS } from '../../common/utils/upload-rules';

@UseGuards(JwtAuthGuard, PermissionsGuard)
@Controller('templates')
export class TemplateController {
  constructor(private templateService: TemplateService) {}

  @RequirePermissions('template:view')
  @Get()
  findAll(@Query() query: any, @ProjectId() projectId: string) {
    return this.templateService.findAll(query, projectId);
  }

  @RequirePermissions('template:view')
  @Get('guide/categories')
  guideCategories(@Query() query: any) {
    return this.templateService.guideCategories(query);
  }

  @RequirePermissions('template:view')
  @Get('clauses')
  clauses(@Query() query: any) {
    return this.templateService.clauses(query);
  }

  // @body: typed=inline
  @RequirePermissions('template:edit')
  @Post('clauses')
  createClause(@Body() body: CreateClauseDto, @CurrentUser() user: JwtUser) {
    return this.templateService.createClause(body, user);
  }

  // @body: typed=inline
  @RequirePermissions('template:edit')
  @Put('clauses/:id')
  updateClause(@Param('id') id: string, @Body() body: UpdateClauseDto) {
    return this.templateService.updateClause(id, body);
  }

  @RequirePermissions('template:edit')
  @Delete('clauses/:id')
  removeClause(@Param('id') id: string) {
    return this.templateService.removeClause(id);
  }

  @RequirePermissions('template:view')
  @Get(':id')
  findOne(@Param('id') id: string) {
    return this.templateService.findOne(id);
  }

  /** 上传/替换合同模板的 Word(.docx) 模板文件（docxtemplater 迁移后合同导出依赖） */
  @RequirePermissions('template:edit')
  @Post(':id/word-template')
  @UseInterceptors(FileInterceptor('file', IMPORT_UPLOAD_OPTIONS))
  setWordTemplate(@Param('id') id: string, @UploadedFile() file: any, @CurrentUser() user: JwtUser) {
    return this.templateService.setWordTemplate(id, file, user);
  }

  @RequirePermissions('template:view')
  @Get(':id/versions')
  versions(@Param('id') id: string) {
    return this.templateService.versions(id);
  }

  // @body: typed=inline
  @RequirePermissions('template:edit')
  @Post()
  create(@Body() body: CreateTemplateDto, @CurrentUser() user: JwtUser) {
    return this.templateService.create(body, user);
  }

  // @body: typed=inline
  @RequirePermissions('template:edit')
  @Put(':id')
  update(@Param('id') id: string, @Body() body: UpdateTemplateDto, @CurrentUser() user: JwtUser) {
    return this.templateService.update(id, body, user);
  }

  @RequirePermissions('template:edit')
  @Delete(':id')
  remove(@Param('id') id: string) {
    return this.templateService.remove(id);
  }

  @RequirePermissions('template:edit')
  @Post(':id/toggle')
  toggle(@Param('id') id: string) {
    return this.templateService.toggle(id);
  }

  // @body: typed=inline
  @RequirePermissions('template:edit')
  @Post(':id/rollback')
  rollback(@Param('id') id: string, @Body() body: { targetId: string }, @CurrentUser() user: JwtUser) {
    return this.templateService.rollback(id, body.targetId, user);
  }

  // @body: typed=inline
  @RequirePermissions('template:edit')
  @Post('guide/generate')
  generate(@Body() body: { templateId: string; contractId: string; manual?: any }, @ProjectId() projectId: string) {
    return this.templateService.generate(body, projectId);
  }
}
