import { execFileSync } from 'node:child_process';
import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs';
import { dirname, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import ts from 'typescript';

const ALLOWED_LAYERS = {
  types: new Set(['types']),
  constants: new Set(['types', 'constants']),
  utils: new Set(['types', 'constants', 'utils']),
  styles: new Set(['types', 'constants', 'styles']),
  services: new Set(['types', 'constants', 'utils', 'services']),
  api: new Set(['types', 'constants', 'utils', 'services', 'api']),
  domain: new Set(['types', 'constants', 'utils', 'domain']),
  stores: new Set(['types', 'constants', 'utils', 'services', 'api', 'domain', 'stores']),
  composables: new Set([
    'types',
    'constants',
    'utils',
    'services',
    'api',
    'domain',
    'stores',
    'composables',
  ]),
  components: new Set([
    'types',
    'constants',
    'utils',
    'styles',
    'services',
    'api',
    'domain',
    'stores',
    'composables',
    'components',
  ]),
  views: new Set([
    'types',
    'constants',
    'utils',
    'styles',
    'services',
    'api',
    'domain',
    'stores',
    'composables',
    'components',
    'views',
  ]),
  router: new Set([
    'types',
    'constants',
    'utils',
    'styles',
    'services',
    'api',
    'domain',
    'stores',
    'composables',
    'components',
    'views',
    'router',
  ]),
  root: new Set([
    'types',
    'constants',
    'utils',
    'styles',
    'services',
    'api',
    'domain',
    'stores',
    'composables',
    'components',
    'views',
    'router',
    'root',
  ]),
};

const FORBIDDEN_API_EXPORTS = new Set(['formatSize', 'formatSpeed', 'revealInFolder']);
const TASK_WRITE_METHODS = new Set([
  'createTask', 'pauseTask', 'resumeTask', 'deleteTask', 'downloadShare', 'redownloadShare', 'clearHistory',
]);
const IGNORED_TRACKED_FILES = ['AGENTS.md', 'AGENT.md', 'HANDOVER.md', 'ucAuth.txt'];

function toPosix(pathValue) {
  return pathValue.replace(/\\/g, '/');
}

function collectFiles(dir, extensions) {
  if (!existsSync(dir)) return [];
  const results = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name);
    if (entry.isDirectory()) {
      results.push(...collectFiles(full, extensions));
    } else if (extensions.some((ext) => entry.name.endsWith(ext))) {
      results.push(full);
    }
  }
  return results.sort();
}

function getFrontendLayer(relPath) {
  const normalized = toPosix(relPath);
  if (!normalized.startsWith('src/')) return null;
  const rest = normalized.slice('src/'.length);
  const slashIdx = rest.indexOf('/');
  if (slashIdx === -1) return 'root';
  const top = rest.slice(0, slashIdx);
  return Object.prototype.hasOwnProperty.call(ALLOWED_LAYERS, top) ? top : 'root';
}

function extractScriptBlocks(filePath, content) {
  if (!filePath.endsWith('.vue')) return [content];
  const blocks = [];
  const regex = /<script\b[^>]*>([\s\S]*?)<\/script>/gi;
  let match;
  while ((match = regex.exec(content)) !== null) {
    blocks.push(match[1]);
  }
  return blocks;
}

function collectSpecifiersFromSource(sourceFile) {
  const specifiers = [];
  function visit(node) {
    if (
      (ts.isImportDeclaration(node) || ts.isExportDeclaration(node)) &&
      node.moduleSpecifier &&
      ts.isStringLiteral(node.moduleSpecifier)
    ) {
      specifiers.push(node.moduleSpecifier.text);
    } else if (
      ts.isCallExpression(node) &&
      node.expression.kind === ts.SyntaxKind.ImportKeyword &&
      node.arguments.length === 1 &&
      ts.isStringLiteral(node.arguments[0])
    ) {
      specifiers.push(node.arguments[0].text);
    }
    ts.forEachChild(node, visit);
  }
  visit(sourceFile);
  return specifiers;
}

function resolveInternalModule(rootDir, fromAbs, specifier, existingSet) {
  let candidateBase = null;
  if (specifier.startsWith('@/')) {
    candidateBase = join(rootDir, 'src', specifier.slice(2));
  } else if (specifier.startsWith('./') || specifier.startsWith('../')) {
    candidateBase = resolve(dirname(fromAbs), specifier);
  } else {
    return null;
  }

  const candidates = [
    candidateBase,
    `${candidateBase}.ts`,
    join(candidateBase, 'index.ts'),
    `${candidateBase}.vue`,
  ];
  for (const candidate of candidates) {
    const rel = toPosix(relative(rootDir, candidate));
    if (existingSet.has(rel)) return rel;
  }
  return null;
}

function findCycles(graph) {
  const state = new Map(); // 0=unvisited, 1=visiting, 2=done
  const stack = [];
  const cycles = [];
  const seenSignatures = new Set();

  function dfs(node) {
    state.set(node, 1);
    stack.push(node);
    const neighbors = graph.get(node) || [];
    for (const next of neighbors) {
      const nextState = state.get(next) || 0;
      if (nextState === 1) {
        const idx = stack.indexOf(next);
        const cyclePath = [...stack.slice(idx), next];
        const minNode = cyclePath.slice(0, -1).reduce((a, b) => (a < b ? a : b));
        const minIdx = cyclePath.indexOf(minNode);
        const canonical = [
          ...cyclePath.slice(minIdx, -1),
          ...cyclePath.slice(0, minIdx),
          minNode,
        ].join(' -> ');
        if (!seenSignatures.has(canonical)) {
          seenSignatures.add(canonical);
          cycles.push(cyclePath.join(' -> '));
        }
      } else if (nextState === 0) {
        dfs(next);
      }
    }
    stack.pop();
    state.set(node, 2);
  }

  for (const node of [...graph.keys()].sort()) {
    if ((state.get(node) || 0) === 0) {
      dfs(node);
    }
  }
  return cycles;
}

// 剥离 Rust 行注释和块注释，保留字符串字面量不被误判。
function stripRustComments(source) {
  let out = '';
  let i = 0;
  const len = source.length;
  while (i < len) {
    const ch = source[i];
    const next = source[i + 1];
    // 行注释
    if (ch === '/' && next === '/') {
      i += 2;
      while (i < len && source[i] !== '\n') i += 1;
      continue;
    }
    // 块注释（支持简单嵌套）
    if (ch === '/' && next === '*') {
      let depth = 1;
      i += 2;
      while (i < len && depth > 0) {
        if (source[i] === '/' && source[i + 1] === '*') {
          depth += 1;
          i += 2;
        } else if (source[i] === '*' && source[i + 1] === '/') {
          depth -= 1;
          i += 2;
        } else {
          if (source[i] === '\n') out += '\n';
          i += 1;
        }
      }
      out += ' ';
      continue;
    }
    // 普通字符串字面量
    if (ch === '"') {
      out += ch;
      i += 1;
      while (i < len) {
        const c = source[i];
        out += c;
        i += 1;
        if (c === '\\' && i < len) {
          out += source[i];
          i += 1;
        } else if (c === '"') {
          break;
        }
      }
      continue;
    }
    // 原始字符串 r#"..."#
    if (ch === 'r' && (next === '#' || next === '"')) {
      let hashes = 0;
      let j = i + 1;
      while (j < len && source[j] === '#') {
        hashes += 1;
        j += 1;
      }
      if (j < len && source[j] === '"') {
        out += source.slice(i, j + 1);
        i = j + 1;
        while (i < len) {
          if (source[i] === '"') {
            let match = true;
            for (let k = 1; k <= hashes; k += 1) {
              if (source[i + k] !== '#') {
                match = false;
                break;
              }
            }
            if (match) {
              out += source.slice(i, i + hashes + 1);
              i += hashes + 1;
              break;
            }
          }
          out += source[i];
          i += 1;
        }
        continue;
      }
    }
    out += ch;
    i += 1;
  }
  return out;
}

function checkFrontend(rootDir, violations) {
  const srcDir = join(rootDir, 'src');
  const absFiles = collectFiles(srcDir, ['.ts', '.vue']);
  const relFiles = absFiles.map((f) => toPosix(relative(rootDir, f)));
  const existingSet = new Set(relFiles);
  const graph = new Map();

  for (const absPath of absFiles) {
    const relPath = toPosix(relative(rootDir, absPath));
    const layer = getFrontendLayer(relPath);
    const content = readFileSync(absPath, 'utf8');
    const neighbors = new Set();

    // ucd2- 字面量仅允许在 src/constants/index.ts
    if (relPath !== 'src/constants/index.ts' && content.includes('ucd2-')) {
      violations.push(
        `[frontend-storage-keys] ${relPath}: 持久化键名 "ucd2-*" 仅允许定义在 src/constants/index.ts`,
      );
    }

    const blocks = extractScriptBlocks(absPath, content);
    for (const block of blocks) {
      const sourceFile = ts.createSourceFile(
        absPath.endsWith('.vue') ? `${absPath}.ts` : absPath,
        block,
        ts.ScriptTarget.ES2022,
        true,
      );

      // src/types/index.ts 禁止顶层运行时声明
      if (relPath === 'src/types/index.ts') {
        for (const stmt of sourceFile.statements) {
          if (
            ts.isVariableStatement(stmt) ||
            ts.isFunctionDeclaration(stmt) ||
            ts.isClassDeclaration(stmt) ||
            ts.isEnumDeclaration(stmt)
          ) {
            violations.push(
              `[frontend-pure-types] ${relPath}: 禁止顶层运行时声明 (${ts.SyntaxKind[stmt.kind]})`,
            );
          }
        }
      }

      // src/api/ 禁止重新定义或导出 formatSize/formatSpeed/revealInFolder
      if (relPath.startsWith('src/api/')) {
        for (const stmt of sourceFile.statements) {
          if (ts.isFunctionDeclaration(stmt) && stmt.name && FORBIDDEN_API_EXPORTS.has(stmt.name.text)) {
            violations.push(
              `[frontend-api-boundary] ${relPath}: 禁止重新定义工具函数 ${stmt.name.text}`,
            );
          } else if (ts.isVariableStatement(stmt)) {
            for (const decl of stmt.declarationList.declarations) {
              if (ts.isIdentifier(decl.name) && FORBIDDEN_API_EXPORTS.has(decl.name.text)) {
                violations.push(
                  `[frontend-api-boundary] ${relPath}: 禁止重新定义工具函数 ${decl.name.text}`,
                );
              }
            }
          } else if (
            ts.isExportDeclaration(stmt) &&
            stmt.exportClause &&
            ts.isNamedExports(stmt.exportClause)
          ) {
            for (const el of stmt.exportClause.elements) {
              if (FORBIDDEN_API_EXPORTS.has(el.name.text)) {
                violations.push(
                  `[frontend-api-boundary] ${relPath}: 禁止重导出工具函数 ${el.name.text}`,
                );
              }
            }
          }
        }
      }

      if (relPath !== 'src/stores/tasks.ts' && layer !== 'api') {
        const apiNames = new Set();
        for (const statement of sourceFile.statements) {
          if (!ts.isImportDeclaration(statement) || !ts.isStringLiteral(statement.moduleSpecifier)
            || resolveInternalModule(rootDir, absPath, statement.moduleSpecifier.text, existingSet) !== 'src/api/index.ts') {
            continue;
          }
          const bindings = statement.importClause?.namedBindings;
          if (bindings && ts.isNamedImports(bindings)) {
            for (const binding of bindings.elements) {
              if ((binding.propertyName ?? binding.name).text === 'api') apiNames.add(binding.name.text);
            }
          }
        }
        function checkTaskWrite(node) {
          if ((ts.isPropertyAccessExpression(node) || ts.isElementAccessExpression(node))
            && ts.isIdentifier(node.expression) && apiNames.has(node.expression.text)) {
            const method = ts.isPropertyAccessExpression(node) ? node.name.text
              : ts.isStringLiteral(node.argumentExpression) ? node.argumentExpression.text : null;
            if (TASK_WRITE_METHODS.has(method)) {
              violations.push(`[frontend-task-writes] ${relPath}: ${method} 必须经由 src/stores/tasks.ts`);
            }
          }
          ts.forEachChild(node, checkTaskWrite);
        }
        if (apiNames.size) checkTaskWrite(sourceFile);
      }

      const specifiers = collectSpecifiersFromSource(sourceFile);
      for (const spec of specifiers) {
        if (spec.startsWith('@tauri-apps/')) {
          if (relPath !== 'src/services/desktop.ts') {
            violations.push(
              `[frontend-desktop-boundary] ${relPath}: 禁止直接导入 "${spec}"，请改用 @/services/desktop`,
            );
          }
          continue;
        }
        const targetRel = resolveInternalModule(rootDir, absPath, spec, existingSet);
        if (!targetRel) continue;
        neighbors.add(targetRel);

        const targetLayer = getFrontendLayer(targetRel);
        if (layer && targetLayer && !ALLOWED_LAYERS[layer].has(targetLayer)) {
          violations.push(
            `[frontend-layering] ${relPath} (${layer} 层) 禁止反向/跨层依赖 ${targetRel} (${targetLayer} 层)`,
          );
        }
      }
    }

    graph.set(relPath, [...neighbors].sort());
  }

  for (const cycle of findCycles(graph)) {
    violations.push(`[frontend-cycle] 检测到模块循环依赖: ${cycle}`);
  }

  return absFiles.length;
}

function checkRust(rootDir, violations) {
  const rustRoot = join(rootDir, 'src-tauri', 'src');
  const rustFiles = collectFiles(rustRoot, ['.rs']);
  const tableRegex = /\b(?:FROM|INTO|UPDATE|TABLE(?:\s+IF\s+NOT\s+EXISTS)?)\s+(files|tasks|settings)\b/g;

  for (const absPath of rustFiles) {
    const relPath = toPosix(relative(rootDir, absPath));
    const code = stripRustComments(readFileSync(absPath, 'utf8'));

    if (relPath.startsWith('src-tauri/src/backend/cloud/') &&
        /\b(?:backend|super)\s*::\s*(?:\{[^;]*?\b)?(?:AppState|settings|tasks|share_downloads)\b/.test(code)) {
      violations.push(
        `[rust-cloud-boundary] ${relPath}: 网盘适配器不能依赖应用状态、设置、任务或分享编排`,
      );
    }

    if (relPath.startsWith('src-tauri/src/backend/files/') &&
        /\b(?:backend|super)\s*::\s*(?:\{[^;]*?\b)?(?:AppState|tasks|storage_migration)\b/.test(code)) {
      violations.push(
        `[rust-files-boundary] ${relPath}: 文件域不能依赖应用状态、任务或存储迁移编排`,
      );
    }

    // 1. SQL 表所有权
    for (const match of code.matchAll(tableRegex)) {
      const table = match[1];
      if (table === 'files') {
        const allowed =
          relPath === 'src-tauri/src/backend/db.rs' ||
          relPath.startsWith('src-tauri/src/backend/files/');
        if (!allowed) {
          violations.push(
            `[rust-table-ownership] ${relPath}: 跨层访问 SQL 表 "files"（仅允许 db.rs 与 backend/files/*）`,
          );
        }
      } else if (table === 'tasks') {
        const allowed =
          relPath === 'src-tauri/src/backend/db.rs' ||
          relPath === 'src-tauri/src/backend/tasks/store.rs';
        if (!allowed) {
          violations.push(
            `[rust-table-ownership] ${relPath}: 跨层访问 SQL 表 "tasks"（仅允许 db.rs 与 backend/tasks/store.rs）`,
          );
        }
      } else if (table === 'settings') {
        const allowed =
          relPath === 'src-tauri/src/backend/db.rs' ||
          relPath === 'src-tauri/src/backend/settings.rs';
        if (!allowed) {
          violations.push(
            `[rust-table-ownership] ${relPath}: 跨层访问 SQL 表 "settings"（仅允许 db.rs 与 backend/settings.rs）`,
          );
        }
      }
    }

    // 2. 底层原语边界
    if (/\baes_gcm\b/.test(code) && relPath !== 'src-tauri/src/backend/crypto.rs') {
      violations.push(
        `[rust-primitive-boundary] ${relPath}: aes_gcm 仅允许使用在 src-tauri/src/backend/crypto.rs`,
      );
    }
    if (/\breqwest::Client::(new|builder)\b/.test(code) && relPath !== 'src-tauri/src/backend/http_client.rs') {
      violations.push(
        `[rust-primitive-boundary] ${relPath}: 禁止直接构造 reqwest::Client，请使用 backend/http_client.rs 的构造入口`,
      );
    }
    if (
      relPath !== 'src-tauri/src/backend/winutil.rs' &&
      (/\b(TerminateProcess|GetCurrentProcess|OpenProcess)\b/.test(code) ||
        /\bconst\s+CREATE_NO_WINDOW\b/.test(code) ||
        /\bextern\s+"system"/.test(code))
    ) {
      violations.push(
        `[rust-primitive-boundary] ${relPath}: Windows 进程/FFI 原语仅允许定义在 src-tauri/src/backend/winutil.rs`,
      );
    }
  }

  return rustFiles.length;
}

function readCargoPackageVersion(cargoTomlPath) {
  const content = readFileSync(cargoTomlPath, 'utf8');
  const pkgMatch = content.match(/\[package\][\s\S]*?(?=\n\[|$)/);
  if (!pkgMatch) return null;
  const verMatch = pkgMatch[0].match(/^\s*version\s*=\s*"([^"]+)"/m);
  return verMatch ? verMatch[1] : null;
}

function checkEngineeringBaseline(rootDir, violations) {
  const pkgPath = join(rootDir, 'package.json');
  const tauriConfPath = join(rootDir, 'src-tauri', 'tauri.conf.json');
  const cargoTomlPath = join(rootDir, 'src-tauri', 'Cargo.toml');

  const versions = {};
  if (existsSync(pkgPath)) {
    versions['package.json'] = JSON.parse(readFileSync(pkgPath, 'utf8')).version;
  } else {
    violations.push('[version-sync] 缺少 package.json');
  }
  if (existsSync(tauriConfPath)) {
    const config = JSON.parse(readFileSync(tauriConfPath, 'utf8'));
    versions['src-tauri/tauri.conf.json'] = config.version;
    const manifestPath = join(rootDir, 'build-deps/gopeed.json');
    if (!existsSync(manifestPath)) {
      violations.push('[tauri-resources] 缺少 build-deps/gopeed.json');
    } else {
      const { destination } = JSON.parse(readFileSync(manifestPath, 'utf8'));
      const resources = Object.entries(config.bundle?.resources ?? {});
      const [source, target] = resources[0] ?? [];
      if (!destination || resources.length !== 1 || source !== '../' + destination
        || target !== 'gopeed-web.exe' || config.bundle?.externalBin?.length) {
        violations.push('[tauri-resources] 安装包只允许清单指定的 Gopeed 资源，禁止配置 sidecar');
      }
    }
  } else {
    violations.push('[version-sync] 缺少 src-tauri/tauri.conf.json');
  }
  if (existsSync(cargoTomlPath)) {
    versions['src-tauri/Cargo.toml'] = readCargoPackageVersion(cargoTomlPath);
  } else {
    violations.push('[version-sync] 缺少 src-tauri/Cargo.toml');
  }

  const versionValues = Object.values(versions).filter(Boolean);
  if (versionValues.length >= 2 && new Set(versionValues).size > 1) {
    const summary = Object.entries(versions)
      .map(([file, ver]) => `${file}=${ver}`)
      .join(', ');
    violations.push(`[version-sync] 项目版本号不一致: ${summary}`);
  }

  const gitMarker = join(rootDir, '.git');
  if (existsSync(gitMarker) && (statSync(gitMarker).isDirectory() || statSync(gitMarker).isFile())) {
    try {
      const tracked = execFileSync('git', ['ls-files', '--', ...IGNORED_TRACKED_FILES], {
        cwd: rootDir,
        encoding: 'utf8',
      }).trim();
      if (tracked) {
        violations.push(
          `[git-local-only] 本地专属文件不应纳入 Git 跟踪: ${tracked.split(/\r?\n/).join(', ')}`,
        );
      }
    } catch (err) {
      violations.push(`[git-local-only] 检查 Git 跟踪文件失败: ${err.message}`);
    }
  }
}

export function runArchChecks(rootDir) {
  const resolvedRoot = resolve(rootDir);
  const violations = [];
  const tsFiles = checkFrontend(resolvedRoot, violations);
  const rustFiles = checkRust(resolvedRoot, violations);
  checkEngineeringBaseline(resolvedRoot, violations);
  return {
    ok: violations.length === 0,
    violations,
    stats: { tsFiles, rustFiles },
  };
}

if (fileURLToPath(import.meta.url) === resolve(process.argv[1] || '')) {
  const rootDir = resolve(fileURLToPath(new URL('..', import.meta.url)));
  const result = runArchChecks(rootDir);
  if (result.ok) {
    console.log(
      `[arch-check] 通过：共检查 ${result.stats.tsFiles} 个前端文件与 ${result.stats.rustFiles} 个 Rust 文件，0 项违例。`,
    );
  } else {
    console.error(`[arch-check] 失败：发现 ${result.violations.length} 项架构违例：`);
    for (const v of result.violations) {
      console.error(`  - ${v}`);
    }
    process.exitCode = 1;
  }
}
