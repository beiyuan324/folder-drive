import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import test from 'node:test';
import ts from 'typescript';

test('桌面后端未就绪时不误连其他本地服务，恢复后可重新发现', async () => {
  const source = await readFile(new URL('../src/api/client.ts', import.meta.url), 'utf8');
  const defaults = JSON.parse(await readFile(new URL('../src-tauri/backend-defaults.json', import.meta.url), 'utf8'));
  const rewritten = source
    .replace("import { BACKEND_DEFAULTS } from '@/constants';", `const BACKEND_DEFAULTS = ${JSON.stringify({ port: defaults.port, maxPortTries: defaults.maxPortTries })};`)
    .replace(/import \{[^}]+\} from '@\/services\/desktop';/, 'const { getServerPort, isDesktop } = globalThis.__folderDriveDesktopTest;');
  const js = ts.transpileModule(rewritten, { compilerOptions: {
    target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ESNext,
  } }).outputText;
  const original = { window: globalThis.window, fetch: globalThis.fetch };
  const probes = [];
  let port = null;
  globalThis.window = {};
  globalThis.__folderDriveDesktopTest = { isDesktop: () => true, getServerPort: async () => port };
  globalThis.fetch = async (url) => { probes.push(url); return { ok: true }; };
  try {
    const client = await import('data:text/javascript;base64,' + Buffer.from(js).toString('base64'));
    await assert.rejects(client.getBase(), /后端/);
    assert.deepEqual(probes, []);
    port = 17211;
    assert.equal(await client.getBase(), 'http://127.0.0.1:17211');
    assert.deepEqual(probes, ['http://127.0.0.1:17211/api/health']);
  } finally {
    globalThis.window = original.window;
    globalThis.fetch = original.fetch;
    delete globalThis.__folderDriveDesktopTest;
  }
});
