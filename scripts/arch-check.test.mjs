import assert from 'node:assert/strict';
import { mkdtemp, mkdir, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { runArchChecks } from './arch-check.mjs';

const repoRoot = resolve(fileURLToPath(new URL('..', import.meta.url)));

const gopeedDestination = 'bin/gopeed/gopeed-web.exe';
const gopeedBundle = { resources: { ['../' + gopeedDestination]: 'gopeed-web.exe' } };

async function createFixtureRepo(files = {}) {
  const dir = await mkdtemp(join(tmpdir(), 'folder-drive-arch-'));
  const baseFiles = {
    'package.json': JSON.stringify({ name: 'folder-drive', version: '2.3.3' }),
    'src-tauri/tauri.conf.json': JSON.stringify({ version: '2.3.3', bundle: gopeedBundle }),
    'build-deps/gopeed.json': JSON.stringify({ destination: gopeedDestination }),
    'src-tauri/Cargo.toml': '[package]\nname = "folder-drive"\nversion = "2.3.3"\n',
    'src/types/index.ts': 'export interface Item { id: number }\n',
    'src/constants/index.ts': "export const KEY = 'ucd2-theme';\n",
    ...files,
  };
  for (const [rel, content] of Object.entries(baseFiles)) {
    const abs = join(dir, rel);
    await mkdir(dirname(abs), { recursive: true });
    await writeFile(abs, content, 'utf8');
  }
  return dir;
}

test('当前仓库通过全部架构守护检查且 0 违例', () => {
  const result = runArchChecks(repoRoot);
  assert.deepEqual(result.violations, []);
  assert.equal(result.ok, true);
  assert.ok(result.stats.tsFiles > 0);
  assert.ok(result.stats.rustFiles > 0);
});

test('检出视图层直接导入 @tauri-apps/api', async () => {
  const dir = await createFixtureRepo({
    'src/views/BadView.vue': `<script setup lang="ts">\nimport { invoke } from '@tauri-apps/api/core';\nvoid invoke;\n</script>\n<template><div /></template>\n`,
  });
  try {
    const result = runArchChecks(dir);
    assert.equal(result.ok, false);
    assert.ok(result.violations.some((v) => v.includes('[frontend-desktop-boundary]')));
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test('检出 utils 反向导入 stores 跨层依赖', async () => {
  const dir = await createFixtureRepo({
    'src/stores/app.ts': 'export const appStore = {};\n',
    'src/utils/bad.ts': "import { appStore } from '@/stores/app';\nexport { appStore };\n",
  });
  try {
    const result = runArchChecks(dir);
    assert.equal(result.ok, false);
    assert.ok(result.violations.some((v) => v.includes('[frontend-layering]')));
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test('领域规则不能直接依赖 HTTP 接口', async () => {
  const dir = await createFixtureRepo({
    'src/api/index.ts': 'export const api = {};\n',
    'src/domain/tasks.ts': "import { api } from '@/api';\nvoid api;\n",
    'src/stores/tasks.ts': "import { api } from '@/api';\nvoid api;\n",
  });
  try {
    const { violations } = runArchChecks(dir);
    assert.equal(violations.length, 1);
    assert.match(violations[0], /^\[frontend-layering\] src\/domain\/tasks\.ts/);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test('任务写入由任务 store 持有，任务读取可直连 API', async () => {
  const dir = await createFixtureRepo({
    'src/api/index.ts': 'export const api = {};',
    'src/stores/tasks.ts': "import { api } from '@/api'; void api.createTask;",
    'src/views/BadWrite.vue': "<script setup>import { api as localApi } from '../api'; void localApi['clearHistory'];</script>",
    'src/views/History.vue': "<script setup>import { api } from '@/api'; void api.history;</script>",
  });
  try {
    assert.deepEqual(runArchChecks(dir).violations, [
      '[frontend-task-writes] src/views/BadWrite.vue: clearHistory 必须经由 src/stores/tasks.ts',
    ]);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test('检出前端同层模块循环依赖', async () => {
  const dir = await createFixtureRepo({
    'src/utils/a.ts': "import { b } from './b';\nexport const a = () => b();\n",
    'src/utils/b.ts': "import { a } from './a';\nexport const b = () => a();\n",
  });
  try {
    const result = runArchChecks(dir);
    assert.equal(result.ok, false);
    assert.ok(result.violations.some((v) => v.includes('[frontend-cycle]')));
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test('检出 types 运行时声明、硬编码 ucd2-* 及 api 禁止导出', async () => {
  const dir = await createFixtureRepo({
    'src/types/index.ts': "export const badRuntime = { a: 1 };\nexport interface Ok { id: number }\n",
    'src/views/Hardcoded.vue': `<script setup lang="ts">\nconst k = localStorage.getItem('ucd2-theme');\nvoid k;\n</script>\n`,
    'src/api/index.ts': 'export function formatSize(n: number) { return String(n); }\n',
  });
  try {
    const result = runArchChecks(dir);
    assert.equal(result.ok, false);
    assert.ok(result.violations.some((v) => v.includes('[frontend-pure-types]')));
    assert.ok(result.violations.some((v) => v.includes('[frontend-storage-keys]')));
    assert.ok(result.violations.some((v) => v.includes('[frontend-api-boundary]')));
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test('检出 Rust 跨层 SQL 表访问与底层原语越界', async () => {
  const dir = await createFixtureRepo({
    'src-tauri/src/backend/routes/bad.rs': 'fn f() { let _ = "SELECT * FROM tasks"; }\n',
    'src-tauri/src/backend/http_client.rs': 'fn mk() { let _ = reqwest::Client::builder(); }\n',
    'src-tauri/src/backend/bad.rs': `
      use aes_gcm::Aes256Gcm;
      fn mk() { let _ = reqwest::Client::new(); }
      fn kill() { unsafe { TerminateProcess(0 as _, 1); } }
    `,
  });
  try {
    const result = runArchChecks(dir);
    assert.equal(result.ok, false);
    assert.ok(result.violations.some((v) => v.includes('[rust-table-ownership]') && v.includes('tasks')));
    assert.ok(result.violations.some((v) => v.includes('[rust-primitive-boundary]') && v.includes('aes_gcm')));
    const clients = result.violations.filter((v) => v.includes('直接构造 reqwest::Client'));
    assert.equal(clients.length, 1);
    assert.match(clients[0], /backend\/bad\.rs/);
    assert.ok(result.violations.some((v) => v.includes('[rust-primitive-boundary]') && v.includes('winutil.rs')));
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test('检出网盘适配器对任务和应用状态的反向依赖', async () => {
  const dir = await createFixtureRepo({
    'src-tauri/src/backend/cloud/mod.rs': 'use crate::backend::{AppState, tasks::TaskService};\n',
    'src-tauri/src/backend/cloud/quark.rs': 'use super::super::settings;\n',
    'src-tauri/src/backend/cloud/uc.rs': 'use super::cookies;\n',
    'src-tauri/src/backend/share_downloads.rs': 'use super::{cloud, settings, tasks};\n',
  });
  try {
    const violations = runArchChecks(dir).violations;
    assert.deepEqual(violations.map((v) => v.split(':')[0]).sort(), [
      '[rust-cloud-boundary] src-tauri/src/backend/cloud/mod.rs',
      '[rust-cloud-boundary] src-tauri/src/backend/cloud/quark.rs',
    ]);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test('检出文件域反向依赖和迁移编排跨层访问文件表', async () => {
  const dir = await createFixtureRepo({
    'src-tauri/src/backend/files/mod.rs': 'use crate::backend::tasks;\n',
    'src-tauri/src/backend/files/index.rs': 'fn f() { let _ = "UPDATE files SET path = ?1"; }\n',
    'src-tauri/src/backend/storage_migration.rs': 'fn f() { let _ = "DELETE FROM files"; }\n',
  });
  try {
    const violations = runArchChecks(dir).violations;
    assert.deepEqual(violations.map((v) => v.split(':')[0]).sort(), [
      '[rust-files-boundary] src-tauri/src/backend/files/mod.rs',
      '[rust-table-ownership] src-tauri/src/backend/storage_migration.rs',
    ]);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test('打包仅允许清单中的 Gopeed 资源', async () => {
  for (const bundle of [
    { resources: { ...gopeedBundle.resources, '../server-dist': 'server' } },
    { ...gopeedBundle, externalBin: ['bin/node'] },
    { resources: { '../bin/stale/gopeed-web.exe': 'gopeed-web.exe' } },
    { resources: {} },
  ]) {
    const dir = await createFixtureRepo({
      'src-tauri/tauri.conf.json': JSON.stringify({ version: '2.3.3', bundle }),
    });
    try {
      assert.match(runArchChecks(dir).violations.join('\n'), /^\[tauri-resources\]/);
    } finally {
      await rm(dir, { recursive: true, force: true });
    }
  }
});

test('检出 package.json 与 tauri.conf.json 版本号不一致', async () => {
  const dir = await createFixtureRepo({
    'src-tauri/tauri.conf.json': JSON.stringify({ version: '2.3.4', bundle: gopeedBundle }),
  });
  try {
    const result = runArchChecks(dir);
    assert.equal(result.ok, false);
    assert.ok(result.violations.some((v) => v.includes('[version-sync]')));
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});
