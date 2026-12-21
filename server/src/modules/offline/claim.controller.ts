/**
 * 离线同步（P2）—— EditClaim 编辑占位锁 API。
 *
 * 约定同 offline.controller：JwtAuthGuard + 项目上下文 x-project-id。
 * 路由（前缀 /api）：
 * - POST   /claims                           认领占位锁
 * - POST   /claims/heartbeat                 心跳续期（body: entityType, entityId）
 * - POST   /claims/release                   释放（body: entityType, entityId, reason?）
 * - GET    /claims/state?entityType&entityId 当前锁状态
 * - GET    /claims/mine                      我持有的锁列表
 * - POST   /claims/purge-expired             清理过期锁
 */
import { Body, Controller, Get, Post, Query, UseGuards } from '@nestjs/common';
import { JwtAuthGuard } from '../auth/guards/jwt-auth.guard';
import { CurrentUser, JwtUser, ProjectId } from '../../common/decorators/user.decorator';
import { ClaimService, type ClaimInput } from './claim.service';

@Controller('claims')
export class ClaimController {
  constructor(private service: ClaimService) {}

  /** 认领占位锁 */
  // @body: typed=inline
  @UseGuards(JwtAuthGuard)
  @Post()
  claim(@Body() body: ClaimInput, @CurrentUser() user: JwtUser, @ProjectId() projectId: string) {
    return this.service.claim(body, user, projectId);
  }

  /** 心跳续期 */
  // @body: typed=inline
  @UseGuards(JwtAuthGuard)
  @Post('heartbeat')
  heartbeat(@Body() body: { entityType: string; entityId: string; ttlMs?: number }, @CurrentUser() user: JwtUser) {
    return this.service.heartbeat(body?.entityType, body?.entityId, user, body?.ttlMs);
  }

  /** 释放占位锁 */
  // @body: typed=inline
  @UseGuards(JwtAuthGuard)
  @Post('release')
  release(@Body() body: { entityType: string; entityId: string; reason?: any }, @CurrentUser() user: JwtUser) {
    return this.service.release(body?.entityType, body?.entityId, user, body?.reason);
  }

  /** 当前锁状态 */
  @UseGuards(JwtAuthGuard)
  @Get('state')
  state(@Query('entityType') entityType: string, @Query('entityId') entityId: string) {
    return this.service.getClaim(entityType, entityId);
  }

  /** 我持有的锁列表 */
  @UseGuards(JwtAuthGuard)
  @Get('mine')
  mine(@Query() query: any, @CurrentUser() user: JwtUser, @ProjectId() projectId: string) {
    return this.service.myClaims(projectId, user, query);
  }

  /** 清理过期锁 */
  @UseGuards(JwtAuthGuard)
  @Post('purge-expired')
  purge() {
    return this.service.purgeExpired();
  }
}
