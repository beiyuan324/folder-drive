import assert from 'node:assert/strict';
import { copyFile, mkdtemp, mkdir, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import test from 'node:test';
import { createPinia } from 'pinia';
import { fileURLToPath, pathToFileURL } from 'node:url';
import ts from 'typescript';
import { createServer, resolveConfig } from 'vite';

const repoRoot = resolve(fileURLToPath(new URL('..', import.meta.url)));

async function loadCompiledFrontendModules() {
  const outRoot = await mkdtemp(join(tmpdir(), 'folder-drive-fe-test-'));
  const files = [
    'src/types/index.ts',
    'src/constants/index.ts',
    'src/utils/format.ts',
    'src/domain/files.ts',
    'src/domain/shares.ts',
    'src/domain/tasks.ts',
    'src/composables/useShareDirectory.ts',
    'src/stores/tasks.ts',
  ];
  for (const rel of files) {
    const srcPath = join(repoRoot, rel);
    const raw = await readFile(srcPath, 'utf8');
    const rewritten = raw
      .replace(/from '@\/types'/g, `from '${pathToFileURL(join(outRoot, 'src/types/index.mjs')).href}'`)
      .replace(/from '@\/constants'/g, `from '${pathToFileURL(join(outRoot, 'src/constants/index.mjs')).href}'`)
      .replace(/from '@\/utils\/format'/g, `from '${pathToFileURL(join(outRoot, 'src/utils/format.mjs')).href}'`)
      .replace("from '@/domain/shares'", "from '../domain/shares.mjs'")
      .replace("from '@/api'", "from '../api/index.mjs'")
      .replace(/from '(pinia|vue)'/g, (_, name) =>
        `from '${import.meta.resolve(name)}'`);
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

  const apiStubPath = join(outRoot, 'src/api/index.mjs');
  await mkdir(dirname(apiStubPath), { recursive: true });
  await writeFile(apiStubPath, 'export const api = {};\n', 'utf8');

  return {
    outRoot,
    api: (await import(pathToFileURL(apiStubPath).href)).api,
    constants: await import(pathToFileURL(join(outRoot, 'src/constants/index.mjs')).href),
    format: await import(pathToFileURL(join(outRoot, 'src/utils/format.mjs')).href),
    files: await import(pathToFileURL(join(outRoot, 'src/domain/files.mjs')).href),
    shares: await import(pathToFileURL(join(outRoot, 'src/domain/shares.mjs')).href),
    tasks: await import(pathToFileURL(join(outRoot, 'src/domain/tasks.mjs')).href),
    useTasksStore: (await import(pathToFileURL(join(outRoot, 'src/stores/tasks.mjs')).href)).useTasksStore,
    useShareDirectory: (await import(pathToFileURL(join(outRoot, 'src/composables/useShareDirectory.mjs')).href)).useShareDirectory,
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

test('设置表单的下载默认值和输入范围来自后端配置', async () => {
  const mods = await loadCompiledFrontendModules();
  try {
    const { BACKEND_DEFAULTS, DEFAULT_DOWNLOAD_CONFIG, DOWNLOAD_CONFIG_LIMITS } = mods.constants;
    assert.deepEqual(DEFAULT_DOWNLOAD_CONFIG, { ucConnections: 300, httpConnections: 0, maxRunning: 3 });
    for (const key of Object.keys(DEFAULT_DOWNLOAD_CONFIG)) {
      assert.equal(DEFAULT_DOWNLOAD_CONFIG[key], BACKEND_DEFAULTS.download[key].default);
    }
    assert.equal(DOWNLOAD_CONFIG_LIMITS, BACKEND_DEFAULTS.download);
  } finally {
    await rm(mods.outRoot, { recursive: true, force: true });
  }
});

test('全局样式在 Vite 开发模式编译为明暗主题变量', async () => {
  const vite = await createServer({
    root: repoRoot,
    server: { middlewareMode: true, watch: { ignored: '**/src-tauri/target/**' }, ws: false },
    optimizeDeps: { noDiscovery: true, include: [] },
  });
  try {
    const result = await vite.transformRequest('/src/styles/global.css?direct');
    assert.ok(result);
    assert.doesNotMatch(result.code, /@theme-tokens/);
    assert.match(result.code, /:root\s*\{[^}]*--accent:\s*#047857/i);
    assert.match(result.code, /:root\[data-theme='dark'\]\s*\{[^}]*--accent:\s*#34d399/i);
  } finally {
    await vite.close();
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

test('任务写入完成后跳过旧轮询并合并后续刷新', async () => {
  const mods = await loadCompiledFrontendModules();
  try {
    const tasks = mods.useTasksStore(createPinia());
    const stale = Promise.withResolvers();
    let reads = 0;
    let statusBeforeFreshRead;
    Object.assign(mods.api, {
      listTasks: async () => {
        reads += 1;
        if (reads === 1) return stale.promise;
        statusBeforeFreshRead = tasks.tasks[0]?.status;
        return [{ id: 7, status: 'paused' }];
      },
      pauseTask: async () => {},
      deleteTask: async () => {},
    });
    const poll = tasks.refresh();
    const pause = tasks.pause(7);
    const remove = tasks.remove(8);
    await Promise.resolve();
    stale.resolve([{ id: 7, status: 'running' }, { id: 8, status: 'done' }]);
    await Promise.all([poll, pause, remove]);
    assert.equal(reads, 2);
    assert.equal(statusBeforeFreshRead, undefined);
    assert.deepEqual(tasks.tasks, [{ id: 7, status: 'paused' }]);
  } finally {
    await rm(mods.outRoot, { recursive: true, force: true });
  }
});

test('历史重下使用当前会话并保留旧 UC 记录的目录遍历', async () => {
  const mods = await loadCompiledFrontendModules();
  try {
    const store = mods.useTasksStore(createPinia());
    const { redownload } = store;
    const calls = [];
    let reads = 0;
    const shareLink = 'https://drive.uc.cn/s/history';
    const share = {
      platform: 'uc', shareId: 'history', shareLink, pdirFid: null,
      session: { stoken: 'new-share-token', ctoken: 'new-cookie-token', cookies: 'fixture=1' },
      files: [{ fid: 'dir', file: false }],
    };
    Object.assign(mods.api, {
      listTasks: async () => [{ id: ++reads, status: 'queued' }],
      ucParse: async (link) => { assert.equal(link, shareLink); return share; },
      listShareFolder: async (current, dir) => {
        assert.equal(current, share);
        calls.push(dir);
        return { files: dir === 'dir'
          ? [{ fid: 'dir', file: false }, { fid: 'child', file: false }]
          : [{ fid: 'file', name: 'new.bin', size: 20, file: true, share_fid_token: 'new-file-token' }] };
      },
      downloadShare: async (current, file, parentFid) => {
        assert.equal(current, share);
        calls.push({ file, parentFid });
        return { gopeed_id: 'g1' };
      },
      redownloadShare: async (id) => { calls.push(id); return { gopeed_id: 'g1' }; },
      createTask: async (body) => { calls.push(body); return { gopeed_id: 'g1' }; },
    });
    const oldUc = { source: 'uc', metadata: { uc: { shareLink, fid: 'file' } } };
    assert.equal(await redownload(oldUc), '已创建重新下载任务');
    assert.deepEqual(store.tasks, [{ id: 1, status: 'queued' }]);
    assert.deepEqual(calls.splice(0), ['dir', 'child', {
      file: { fid: 'file', name: 'new.bin', size: 20, file: true, share_fid_token: 'new-file-token' },
      parentFid: 'child',
    }]);
    await assert.rejects(redownload({ source: 'uc' }), /缺少原始分享链接/);
    await assert.rejects(redownload({
      source: 'uc', metadata: { uc: { shareLink, fid: 'missing' } },
    }), /分享中已找不到该文件/);
    assert.deepEqual(calls.splice(0), ['dir', 'child']);
    assert.equal(reads, 1);
    assert.equal(await redownload({ source: 'quark', id: 71 }), '已重新解析官方直链并创建任务');
    assert.deepEqual(store.tasks, [{ id: 2, status: 'queued' }]);
    await redownload({ source: 'url', source_url: 'https://example.test/file' });
    assert.deepEqual(store.tasks, [{ id: 3, status: 'queued' }]);
    assert.deepEqual(calls, [71, { source: 'url', url: 'https://example.test/file' }]);
  } finally {
    await rm(mods.outRoot, { recursive: true, force: true });
  }
});

test('下载分享与清空历史共用任务快照失效规则', async () => {
  const mods = await loadCompiledFrontendModules();
  try {
    const tasks = mods.useTasksStore(createPinia());
    const stale = Promise.withResolvers();
    const share = { platform: 'quark', shareId: 'fixture' };
    const file = { fid: 'file' };
    const created = { id: 9, status: 'queued' };
    let reads = 0;
    Object.assign(mods.api, {
      listTasks: async () => {
        if (++reads === 1) return stale.promise;
        assert.deepEqual(tasks.tasks, []);
        return [created];
      },
      downloadShare: async (current, target) => {
        assert.equal(current, share);
        assert.equal(target, file);
        return created;
      },
      clearHistory: async () => ({ deleted: 1 }),
    });
    const poll = tasks.refresh();
    const download = tasks.downloadShare(share, file);
    const clear = tasks.clearHistory();
    await new Promise(setImmediate);
    stale.resolve([{ id: 1, status: 'done' }]);
    assert.deepEqual(await Promise.all([poll, download, clear]), [undefined, created, { deleted: 1 }]);
    assert.equal(reads, 2);
    assert.deepEqual(tasks.tasks, [created]);
  } finally {
    await rm(mods.outRoot, { recursive: true, force: true });
  }
});

test('分享批次按顺序提交，凭据错误停止后只刷新一次', async () => {
  const mods = await loadCompiledFrontendModules();
  try {
    const tasks = mods.useTasksStore(createPinia());
    const files = ['one', 'two', 'expired', 'skipped'].map((fid) => ({ fid }));
    const snapshots = [{ id: 1, status: 'queued' }, { id: 2, status: 'queued' }];
    const errors = [];
    const calls = [];
    const expired = new Error('凭据失效');
    Object.assign(mods.api, {
      downloadShare: async (_, { fid }) => {
        calls.push(fid);
        if (fid === 'expired') throw expired;
        return { gopeed_id: fid === 'one' ? 'g1' : '' };
      },
      listTasks: async () => {
        calls.push('refresh');
        return snapshots;
      },
    });

    assert.deepEqual(await tasks.downloadShares({ platform: 'quark' }, files, (error, file) => {
      errors.push([error, file.fid]);
      return true;
    }), { created: 1, confirming: 1 });
    assert.deepEqual(calls, ['one', 'two', 'expired', 'refresh']);
    assert.deepEqual(errors, [[expired, 'expired']]);
    assert.deepEqual(tasks.tasks, snapshots);
  } finally {
    await rm(mods.outRoot, { recursive: true, force: true });
  }
});

test('并发历史重下完成后废弃旧轮询，并共用一次新读取', async () => {
  const mods = await loadCompiledFrontendModules();
  try {
    const store = mods.useTasksStore(createPinia());
    const stale = Promise.withResolvers();
    let reads = 0;
    Object.assign(mods.api, {
      listTasks: async () => {
        if (++reads === 1) return stale.promise;
        assert.deepEqual(store.tasks, []);
        return [{ id: 2, status: 'queued' }];
      },
      createTask: async () => ({}),
      redownloadShare: async () => ({}),
    });
    const poll = store.refresh();
    const url = store.redownload({ source: 'url' });
    const share = store.redownload({ id: 7, source: 'quark' });
    await new Promise(setImmediate);
    stale.resolve([{ id: 1, status: 'running' }]);
    await Promise.all([poll, url, share]);
    assert.equal(reads, 2);
    assert.deepEqual(store.tasks, [{ id: 2, status: 'queued' }]);
  } finally {
    await rm(mods.outRoot, { recursive: true, force: true });
  }
});

test('分享目录只提交当前导航的文件、面包屑和会话', async () => {
  const mods = await loadCompiledFrontendModules();
  try {
    const page = mods.useShareDirectory();
    const share = { shareId: 'one', pdirFid: null, files: [], session: { token: 'root' } };
    const older = Promise.withResolvers();
    const newer = Promise.withResolvers();
    mods.api.listShareFolder = (_, id) => ({ older, newer })[id].promise;
    page.openShare(share);
    const first = page.enterFolder({ name: '先点', fid: 'older' });
    const second = page.enterFolder({ name: '后点', fid: 'newer' });
    newer.resolve({ files: [{ fid: 'latest' }], session: { token: 'current' } });
    await second;
    page.selectedFids.value.add('latest');
    older.resolve({ files: [{ fid: 'stale' }], session: { token: 'stale' } });
    await first;
    assert.deepEqual(page.crumbStack.value.map((crumb) => crumb.pdirFid), [null, 'newer']);
    assert.deepEqual(page.currentFiles.value, [{ fid: 'latest', parent_id: 'newer' }]);
    assert.deepEqual([...page.selectedFids.value], ['latest']);
    assert.deepEqual(share.session, { token: 'current' });

    const pending = Promise.withResolvers();
    mods.api.listShareFolder = () => pending.promise;
    const closing = page.goCrumb(0);
    assert.equal(page.folderLoading.value, true);
    page.openShare(null);
    pending.reject(new Error('旧请求失败'));
    await closing;
    assert.equal(page.folderLoading.value, false);
    assert.equal(page.active.value, undefined);

    page.openShare(share);
    mods.api.listShareFolder = async () => { throw new Error('当前请求失败'); };
    await assert.rejects(page.enterFolder({ name: '失败', fid: 'fail' }), /当前请求失败/);
    assert.deepEqual(page.crumbStack.value.map((crumb) => crumb.pdirFid), [null]);
    assert.equal(page.folderLoading.value, false);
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
