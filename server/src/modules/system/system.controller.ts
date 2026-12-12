import { Body, Controller, Delete, Get, Param, Post, Put, Query, UseGuards } from '@nestjs/common';
import { SystemService } from './system.service';
import { CreateUserDto, UpdateUserDto, CreateRoleDto, UpdateRoleDto } from './system.dto';
import { JwtAuthGuard } from '../auth/guards/jwt-auth.guard';
import { PermissionsGuard } from '../auth/guards/permissions.guard';
import { RequirePermissions } from '../../common/decorators/permissions.decorator';
import { CurrentUser, JwtUser } from '../../common/decorators/user.decorator';

@UseGuards(JwtAuthGuard, PermissionsGuard)
@Controller('system')
export class SystemController {
  constructor(private service: SystemService) {}

  // ---------- 用户 ----------
  @RequirePermissions('system:user')
  @Get('users')
  users(@Query() query: any) {
    return this.service.users(query);
  }

  // @body: typed=inline
  @RequirePermissions('system:user')
  @Post('users')
  createUser(@Body() body: CreateUserDto, @CurrentUser() operator: JwtUser) {
    return this.service.createUser(body, operator);
  }

  // @body: typed=inline
  @RequirePermissions('system:user')
  @Put('users/:id')
  updateUser(@Param('id') id: string, @Body() body: UpdateUserDto, @CurrentUser() operator: JwtUser) {
    return this.service.updateUser(id, body, operator);
  }

  @RequirePermissions('system:user')
  @Delete('users/:id')
  removeUser(@Param('id') id: string, @CurrentUser() operator: JwtUser) {
    return this.service.removeUser(id, operator);
  }

  // @body: typed=inline
  @RequirePermissions('system:user')
  @Post('users/:id/reset-password')
  resetPassword(@Param('id') id: string, @Body() body: { password: string }, @CurrentUser() operator: JwtUser) {
    return this.service.resetPassword(id, body.password, operator);
  }

  // ---------- 角色 / 权限 ----------
  @RequirePermissions('system:role', 'system:user')
  @Get('roles')
  roles() {
    return this.service.roles();
  }

  // @body: typed=inline
  @RequirePermissions('system:role', 'system:user')
  @Post('roles')
  createRole(@Body() body: CreateRoleDto) {
    return this.service.createRole(body);
  }

  // @body: typed=inline
  @RequirePermissions('system:role', 'system:user')
  @Put('roles/:id')
  updateRole(@Param('id') id: string, @Body() body: UpdateRoleDto) {
    return this.service.updateRole(id, body);
  }

  @RequirePermissions('system:role', 'system:user')
  @Delete('roles/:id')
  removeRole(@Param('id') id: string) {
    return this.service.removeRole(id);
  }

  @RequirePermissions('system:role', 'system:user')
  @Get('permissions')
  permissions() {
    return this.service.permissions();
  }

  // ---------- 参数 ----------
  @RequirePermissions('system:config')
  @Get('params')
  params() {
    return this.service.params();
  }

  // @body: typed=inline
  @RequirePermissions('system:config')
  @Put('params')
  saveParams(@Body() body: { key: string; value?: string }[]) {
    return this.service.saveParams(body);
  }

  // ---------- 日志 ----------
  @RequirePermissions('system:log', 'system:user')
  @Get('logs/operations')
  operationLogs(@Query() query: any) {
    return this.service.operationLogs(query);
  }

  @RequirePermissions('system:log', 'system:user')
  @Get('logs/logins')
  loginLogs(@Query() query: any) {
    return this.service.loginLogs(query);
  }
}
