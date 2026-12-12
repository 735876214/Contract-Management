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
import { DictService } from './dict.service';
import { CreateDictTypeDto, UpdateDictTypeDto, CreateDictItemDto, UpdateDictItemDto } from './dict.dto';
import { JwtAuthGuard } from '../auth/guards/jwt-auth.guard';
import { PermissionsGuard } from '../auth/guards/permissions.guard';
import { RequirePermissions } from '../../common/decorators/permissions.decorator';
import { CurrentUser } from '../../common/decorators/user.decorator';
import { IMPORT_UPLOAD_OPTIONS } from '../../common/utils/upload-rules';
import { noFileImportResult } from '../../common/utils/import-result';
import { sendFile } from '../../common/http/download';

@UseGuards(JwtAuthGuard, PermissionsGuard)
@Controller('dict')
export class DictController {
  constructor(private dictService: DictService) {}

  // ---------- 类型 ----------
  @RequirePermissions('dict:view', 'system:config')
  @Get('types')
  findTypes(@Query() query: any) {
    return this.dictService.findTypes(query);
  }

  // @body: typed=inline
  @RequirePermissions('dict:edit', 'system:config')
  @Post('types')
  createType(@Body() body: CreateDictTypeDto) {
    return this.dictService.createType(body);
  }

  // @body: typed=inline
  @RequirePermissions('dict:edit', 'system:config')
  @Put('types/:id')
  updateType(@Param('id') id: string, @Body() body: UpdateDictTypeDto) {
    return this.dictService.updateType(id, body);
  }

  @RequirePermissions('dict:edit', 'system:config')
  @Delete('types/:id')
  removeType(@Param('id') id: string) {
    return this.dictService.removeType(id);
  }

  // ---------- 字典项 ----------
  @RequirePermissions('dict:view', 'system:config')
  @Get('items')
  findItems(@Query() query: any) {
    return this.dictService.findItems(query);
  }

  // 前端统一下拉数据源。
  // 2026-12-12 安全审计 P3-1：原为「登录即可枚举字典」，无权限码。改为与 types/items/export 一致的
  // OR 语义 dict:view / system:config；STAFF/PROJECT_MANAGER/ADMIN 种子角色都含 :view（见 prisma/seed.ts），
  // MCP 的字典资源也声明了 dict:view/system:config，故此改动不会打断普通用户下拉或 MCP。
  @RequirePermissions('dict:view', 'system:config')
  @Get('options/:typeCode')
  async options(@Param('typeCode') typeCode: string, @Query('extValue') extValue?: string) {
    const list = await this.dictService.options(typeCode, extValue);
    return list.map((i: any) => ({
      value: i.itemCode,
      label: i.itemName,
      color: i.color,
      extField1: i.extField1,
    }));
  }

  /** 批量获取多个字典类型 */
  // 2026-12-12 安全审计 P3-1：同 options/:typeCode，补权限码（OR：dict:view / system:config）
  @RequirePermissions('dict:view', 'system:config')
  @Get('options')
  async optionsBatch(@Query('types') types: string) {
    const codes = (types || '').split(',').filter(Boolean);
    const result: Record<string, any[]> = {};
    for (const code of codes) {
      const list = await this.dictService.options(code);
      result[code] = list.map((i: any) => ({ value: i.itemCode, label: i.itemName, color: i.color, extField1: i.extField1 }));
    }
    return result;
  }

  // @body: typed=inline
  @RequirePermissions('dict:edit', 'system:config')
  @Post('items')
  createItem(@Body() body: CreateDictItemDto) {
    return this.dictService.createItem(body);
  }

  // @body: typed=inline
  @RequirePermissions('dict:edit', 'system:config')
  @Put('items/:id')
  updateItem(@Param('id') id: string, @Body() body: UpdateDictItemDto) {
    return this.dictService.updateItem(id, body);
  }

  @RequirePermissions('dict:edit', 'system:config')
  @Delete('items/:id')
  removeItem(@Param('id') id: string) {
    return this.dictService.removeItem(id);
  }

  @RequirePermissions('dict:edit', 'system:config')
  @Post('items/:id/toggle')
  toggleItem(@Param('id') id: string) {
    return this.dictService.toggleItem(id);
  }

  // @body: typed=inline
  @RequirePermissions('dict:edit', 'system:config')
  @Post('items/sort')
  sortItems(@Body() body: { typeCode: string; ids: string[] }) {
    return this.dictService.sortItems(body);
  }

  @RequirePermissions('dict:edit', 'system:config')
  @Get('items/usage/:id')
  async itemUsage(@Param('id') id: string) {
    return this.dictService.itemUsageById(id);
  }

  @RequirePermissions('dict:view', 'system:config')
  @Get('export')
  async export(@Query('typeCode') typeCode: string, @Res() res: Response) {
    const buffer = await this.dictService.exportItems(typeCode);
    // 文件名统一由 sendFile 生成（ASCII 兜底 + RFC 5987），typeCode 里的引号/控制字符不再能撑爆 setHeader
    sendFile(res, `dict-${typeCode || 'dict'}.xlsx`, buffer, 'xlsx');
  }

  @RequirePermissions('dict:edit', 'system:config')
  @Post('import')
  @UseInterceptors(FileInterceptor('file', IMPORT_UPLOAD_OPTIONS))
  async import(@Query('typeCode') typeCode: string, @UploadedFile() file: any, @CurrentUser() user: any) {
    if (!file) return { created: 0, updated: 0 };
    return this.dictService.importItems(typeCode, file.buffer, { fileName: file?.originalname, user });
  }

  @RequirePermissions('dict:edit', 'system:config')
  @Post('import/validate')
  @UseInterceptors(FileInterceptor('file', IMPORT_UPLOAD_OPTIONS))
  async importValidate(@Query('typeCode') typeCode: string, @UploadedFile() file: any, @CurrentUser() user: any) {
    if (!file) return noFileImportResult();
    return this.dictService.importItems(typeCode, file.buffer, { fileName: file?.originalname, user, validateOnly: true });
  }

  // @body: typed=inline
  @RequirePermissions('dict:edit', 'system:config')
  @Post('cache/refresh')
  async refresh(@Body() body: { typeCode?: string }) {
    await this.dictService.refreshCache(body?.typeCode);
    return true;
  }
}