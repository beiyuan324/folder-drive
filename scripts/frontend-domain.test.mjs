import assert from 'node:assert/strict';
import { copyFile, mkdtemp, mkdir, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import test from 'node:test';
import { fileURLToPath, pathToFileURL } from 'node:url';
import ts from 'typescript';
import { resolveConfig } from 'vite';

const repoRoot = resolve(fileURLToPath(new URL('..', import.meta.url)));

async function loadCompiledFrontendModules() {
  const outRoot = await mkdtemp(join(tmpdir(), 'folder-drive-fe-test-'));
  const files = [
    'src/types/index.ts',
    'src/constants/index.ts',
    'src/utils/format.ts',
    'src/domain/files.ts',
    'src/domain/shares.ts',
    // 纯任务计算验证：提供轻量 api 替身即可测试 domain/tasks
  ];
  for (const rel of files) {
    const srcPath = join(repoRoot, rel);
    const raw = await readFile(srcPath, 'utf8');
    const rewritten = raw
      .replace(/from '@\/types'/g, `from '${pathToFileURL(join(outRoot, 'src/types/index.mjs')).href}'`)
      .replace(/from '@\/constants'/g, `from '${pathToFileURL(join(outRoot, 'src/constants/index.mjs')).href}'`)
      .replace(/from '@\/utils\/format'/g, `from '${pathToFileURL(join(outRoot, 'src/utils/format.mjs')).href}'`);
    const result = ts.transpileModule(rewritten, {
      compilerOptions: {
        target: ts.ScriptTarget.ES2022,
        module: ts.ModuleKind.ESNext,
      },
    });
    const outPath = join(outRoot, rel.replace(/\.ts$/, '.mjs'));
    await mkdir(dirname(outPath), { recursive: true });
    await writeFile(outPath, result.outputText, 'utf8');
  }

  await mkdir(join(outRoot, 'src-tauri'));
  await copyFile(join(repoRoot, 'src-tauri/backend-defaults.json'), join(outRoot, 'src-tauri/backend-defaults.json'));

  // 编译 domain/tasks.ts 并把 `@/api` 指向测试桩
  const apiStubPath = join(outRoot, 'src/api/index.mjs');
  await mkdir(dirname(apiStubPath), { recursive: true });
  await writeFile(apiStubPath, 'export const api = {};\n', 'utf8');

  const tasksRaw = await readFile(join(repoRoot, 'src/domain/tasks.ts'), 'utf8');
  const tasksRewritten = tasksRaw
    .replace(/from '@\/api'/g, `from '${pathToFileURL(apiStubPath).href}'`)
    .replace(/from '@\/constants'/g, `from '${pathToFileURL(join(outRoot, 'src/constants/index.mjs')).href}'`)
    .replace(/from '@\/types'/g, `from '${pathToFileURL(join(outRoot, 'src/types/index.mjs')).href}'`);
  const tasksOut = join(outRoot, 'src/domain/tasks.mjs');
  await writeFile(
    tasksOut,
    ts.transpileModule(tasksRewritten, {
      compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ESNext },
    }).outputText,
    'utf8',
  );

  return {
    outRoot,
    constants: await import(pathToFileURL(join(outRoot, 'src/constants/index.mjs')).href),
    format: await import(pathToFileURL(join(outRoot, 'src/utils/format.mjs')).href),
    files: await import(pathToFileURL(join(outRoot, 'src/domain/files.mjs')).href),
    shares: await import(pathToFileURL(join(outRoot, 'src/domain/shares.mjs')).href),
    tasks: await import(pathToFileURL(tasksOut).href),
  };
}

test('浏览器探测与 Vite 相对 API 代理使用同一默认回环端口', async () => {
  const mods = await loadCompiledFrontendModules();
  try {
    const { port, maxPortTries } = mods.constants.BACKEND_DEFAULTS;
    assert.deepEqual({ port, maxPortTries }, { port: 17210, maxPortTries: 20 });
    const vite = await resolveConfig({ root: repoRoot }, 'serve');
    assert.equal(vite.server.proxy['/api'].target, `http://127.0.0.1:${port}`);
  } finally {
    await rm(mods.outRoot, { recursive: true, force: true });
  }
});

test('format 工具正确格式化大小、速度、日期与路径', async () => {
  const mods = await loadCompiledFrontendModules();
  try {
    assert.equal(mods.format.formatSize(0), '0 B');
    assert.equal(mods.format.formatSize(1024), '1.0 KB');
    assert.equal(mods.format.formatSpeed(0), '');
    assert.equal(mods.format.formatSpeed(2048), '2.0 KB/s');
    assert.equal(mods.format.formatDateTime(null), '—');
    assert.equal(mods.format.normalizePath('C:\\data\\drive\\\\'), 'C:/data/drive');
  } finally {
    await rm(mods.outRoot, { recursive: true, force: true });
  }
});

test('files 领域逻辑正确分类、排序、剪枝目录树与判断预览类型', async () => {
  const mods = await loadCompiledFrontendModules();
  try {
    const folder = { id: 1, name: 'dir', parent_id: null, is_dir: true, path: '/dir', size: 0, mime: '', created_at: '', updated_at: '2026-01-01T00:00:00Z' };
    const img = { id: 2, name: 'a.png', parent_id: null, is_dir: false, path: '/a.png', size: 500, mime: 'image/png', created_at: '', updated_at: '2026-01-02T00:00:00Z' };
    const doc = { id: 3, name: 'b.pdf', parent_id: null, is_dir: false, path: '/b.pdf', size: 900, mime: 'application/pdf', created_at: '', updated_at: '2026-01-03T00:00:00Z' };

    assert.equal(mods.files.getFileCategory(folder), 'folder');
    assert.equal(mods.files.getFileCategory(img), 'image');
    assert.equal(mods.files.getFileCategory(doc), 'document');
    assert.equal(mods.files.getFilePreviewKind(img), 'image');
    assert.equal(mods.files.getFilePreviewKind(doc), 'unsupported');

    const bySize = mods.files.filterAndSortFiles([img, doc, folder], 'all', 'size');
    assert.deepEqual(bySize.map((x) => x.id), [1, 3, 2]);

    const pruned = mods.files.pruneMoveTree([
      { id: 1, name: 'A', path: '/A', children: [{ id: 2, name: 'Sub', path: '/A/Sub', children: [] }] },
      { id: 3, name: 'B', path: '/B', children: [] },
    ], 1);
    assert.deepEqual(pruned[0].children.map((x) => x.key), [3]);
  } finally {
    await rm(mods.outRoot, { recursive: true, force: true });
  }
});

test('tasks 与 shares 领域函数正确解析标题、大小、ETA 与防循环展开', async () => {
  const mods = await loadCompiledFrontendModules();
  try {
    const task = {
      id: 7,
      gopeed_id: 'g1',
      source: 'quark',
      source_url: 'https://example.com/a.zip',
      status: 'running',
      progress: 50,
      speed: 1024,
      error: '',
      target_dir: '',
      metadata: { cloud: { filename: 'movie.mkv', size: 2048, shareLink: 'https://pan.quark.cn/s/abc' } },
      created_at: '',
      updated_at: '',
      finished_at: null,
    };
    assert.equal(mods.tasks.getTaskTitle(task), 'movie.mkv');
    assert.equal(mods.tasks.getTaskTotalBytes(task), 2048);
    assert.equal(mods.tasks.getTaskDownloadedBytes(task), 1024);
    assert.equal(mods.tasks.getTaskEta(task), '1 秒');
    assert.equal(mods.tasks.getTaskShareLink(task), 'https://pan.quark.cn/s/abc');

    const cyclicShare = { platform: 'uc', shareId: 's1', shareLink: 'https://drive.uc.cn/s/s1', session: {}, cookieUsed: true, pdirFid: null, files: [] };
    await assert.rejects(
      mods.shares.flattenShareFiles(cyclicShare, null, async () => ({
        files: [{ fid: 'loop', name: 'loop', size: 0, file: false, format_type: '', share_fid_token: '' }],
      })),
      /循环/,
    );
  } finally {
    await rm(mods.outRoot, { recursive: true, force: true });
  }
});
