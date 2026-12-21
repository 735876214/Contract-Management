/**
 * 离线同步 API（P1）：intents 回放 / 冲突中心 / 服务器时间。
 *
 * 约定：全站统一响应包（全局拦截器）；JwtAuthGuard 鉴权；项目上下文走 x-project-id（ProjectId 装饰器）。
 */
import { Body, Controller, Get, Param, Post, Query, UseGuards } from '@nestjs/common';
import { JwtAuthGuard } from '../auth/guards/jwt-auth.guard';
import { CurrentUser, JwtUser, ProjectId } from '../../common/decorators/user.decorator';
import { PermissionsGuard } from '../auth/guards/permissions.guard';
import { RequirePermissions } from '../../common/decorators/permissions.decorator';
import { OfflineService, type IntentInput } from './offline.service';

@Controller('offline')
export class OfflineController {
  constructor(private service: OfflineService) {}

  /** 回放一批变更单（离线写的批量提交） */
  // @body: typed=inline
  @UseGuards(JwtAuthGuard)
  @Post('intents')
  applyIntents(@Body() body: { intents: IntentInput[] }, @CurrentUser() user: JwtUser, @ProjectId() projectId: string) {
    return this.service.applyIntents(body?.intents ?? [], user, projectId);
  }

  /** 冲突列表（冲突中心页，权限 offline:view） */
  @UseGuards(JwtAuthGuard, PermissionsGuard)
  @RequirePermissions('offline:view')
  @Get('conflicts')
  listConflicts(@Query() query: any, @ProjectId() projectId: string) {
    return this.service.listConflicts(projectId, query);
  }

  /** 单个冲突详情（含默认推荐） */
  @UseGuards(JwtAuthGuard, PermissionsGuard)
  @RequirePermissions('offline:view')
  @Get('conflicts/:id')
  getConflict(@Param('id') id: string, @ProjectId() projectId: string) {
    return this.service.getConflict(id, projectId);
  }

  /** 解决冲突 */
  // @body: typed=inline
  @UseGuards(JwtAuthGuard, PermissionsGuard)
  @RequirePermissions('offline:view')
  @Post('conflicts/:id/resolve')
  resolveConflict(@Param('id') id: string, @Body() body: { decision: 'TAKE_MINE' | 'TAKE_THEIRS' }, @CurrentUser() user: JwtUser, @ProjectId() projectId: string) {
    return this.service.resolveConflict(id, projectId, body?.decision, user);
  }
}

/**
 * 服务器时间（客户端时钟校准用）—— 不需要登录（同 health）。
 */
@Controller('time')
export class ServerTimeController {
  constructor(private service: OfflineService) {}

  @Get()
  now() {
    return this.service.serverTime();
  }
}