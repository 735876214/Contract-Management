import { Body, Controller, Delete, Get, Param, Post, Put, Query, Res, UseGuards } from '@nestjs/common';
import { Response } from 'express';
import { RepaymentService } from './repayment.service';
import { CreateRepaymentDto, UpdateRepaymentDto } from './repayment.dto';
import { JwtAuthGuard } from '../auth/guards/jwt-auth.guard';
import { PermissionsGuard } from '../auth/guards/permissions.guard';
import { RequirePermissions } from '../../common/decorators/permissions.decorator';
import { ProjectId } from '../../common/decorators/user.decorator';
import { sendFile } from '../../common/http/download';

@UseGuards(JwtAuthGuard, PermissionsGuard)
@Controller('repayments')
export class RepaymentController {
  constructor(private service: RepaymentService) {}

  @RequirePermissions('repayment:view')
  @Get()
  findAll(@Query() query: any, @ProjectId() projectId: string) {
    return this.service.findAll(query, projectId);
  }

  @RequirePermissions('repayment:edit')
  @Get('suggest-code')
  suggestCode(@ProjectId() projectId: string) {
    return this.service.suggestCode(projectId).then((code) => ({ code }));
  }

  @RequirePermissions('repayment:edit')
  @Get('check-code')
  checkCode(@Query('code') code: string, @Query('excludeId') excludeId: string, @ProjectId() projectId: string) {
    return this.service.checkCode(code, projectId, excludeId);
  }

  @RequirePermissions('repayment:view')
  @Get('export')
  async export(@ProjectId() projectId: string, @Res() res: Response) {
    const buffer = await this.service.export(projectId);
    sendFile(res, 'repayments.xlsx', buffer, 'xlsx');
  }

  @RequirePermissions('repayment:view')
  @Get(':id')
  findOne(@Param('id') id: string, @ProjectId() projectId: string) {
    return this.service.findOne(id, projectId);
  }

  // @body: typed=inline
  @RequirePermissions('repayment:edit')
  @Post()
  create(@Body() body: CreateRepaymentDto, @ProjectId() projectId: string) {
    return this.service.create(body, projectId);
  }

  // @body: typed=inline
  @RequirePermissions('repayment:edit')
  @Put(':id')
  update(@Param('id') id: string, @Body() body: UpdateRepaymentDto, @ProjectId() projectId: string) {
    return this.service.update(id, body, projectId);
  }

  @RequirePermissions('repayment:edit')
  @Delete(':id')
  remove(@Param('id') id: string, @ProjectId() projectId: string) {
    return this.service.remove(id, projectId);
  }
}
