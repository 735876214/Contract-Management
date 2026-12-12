import { Allow, IsArray, IsInt, IsOptional, IsString } from 'class-validator';

/**
 * 系统管理（用户 / 角色）写接口 DTO（2026-12-12 DTO 治理 · 第七批）。
 *
 * 只做入口类型/形状；语义（用户名必填/唯一、密码强度 checkPasswordStrength、超管角色授予拦截、
 * 目标账号级别保护、角色权限关联、乐观锁）全部保留在 system.service。
 * - password 字段：密码强度校验在 service（弱口令抛 400），DTO 只 @IsString 放行。
 * - roleIds / permissionIds：关联表数组，service 逐项 connect/create（含 SUPER_ADMIN 拦截）→ @IsArray 保留。
 * - status 用 @Allow（可能是数字/字符串，service 归一）。
 * - updateUser 不走 assertVersion（用 tokenVersion 失效），故不声明 version。
 */

/** 新建用户（USER_WRITABLE_FIELDS = username, realName, phone, email, status + password（单独哈希）+ roleIds（关联表）） */
export class CreateUserDto {
  @IsString() @IsOptional() username?: string;
  @IsString() @IsOptional() realName?: string;
  @IsString() @IsOptional() phone?: string;
  @IsString() @IsOptional() email?: string;
  @Allow() status?: any;
  /** 初始口令（service 用 checkPasswordStrength 校验强度，弱则 400） */
  @IsString() @IsOptional() password?: string;
  /** 角色 id 数组（关联表，service 拦截 SUPER_ADMIN 授予） */
  @IsArray() @IsOptional() roleIds?: string[];
}

/** 更新用户：字段同上（所有可写字段 + roleIds） */
export class UpdateUserDto extends CreateUserDto {}

/** 新建角色（ROLE_WRITABLE_FIELDS = code, name, remark, status + permissionIds 关联表） */
export class CreateRoleDto {
  @IsString() @IsOptional() code?: string;
  @IsString() @IsOptional() name?: string;
  @IsString() @IsOptional() remark?: string;
  @Allow() status?: any;
  @IsArray() @IsOptional() permissionIds?: string[];
}

/** 更新角色：同上（permissionIds 传了即重置关联） */
export class UpdateRoleDto extends CreateRoleDto {}
