//! 云端原生模块（直接面向 Prisma PostgreSQL schema 与 NestJS 行为契约）。

pub mod business;
pub mod core;
pub mod extra;
pub mod extra_system;
pub mod files;
pub mod generic_crud;
pub mod generic_mutate;
pub mod guard;
pub mod import_worker;
pub mod schema;
pub mod static_web;
