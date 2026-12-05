import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync, statSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const tag = process.env.RELEASE_TAG;
const repo = process.env.GH_REPO;
const stableTag = /^v(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/;
if (!stableTag.test(tag)) throw new Error('仅允许正式版本标签 vX.Y.Z');
const version = tag.slice(1);
const notesPath = 'release-notes/' + tag + '.md';
const installerName = 'folder-drive_' + version + '_x64-setup.exe';
const installerUrl = 'https://github.com/' + repo + '/releases/download/' + tag + '/' + installerName;

function gh(...args) {
  return execFileSync('gh', args, {
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'inherit'],
    maxBuffer: 16 * 1024 * 1024,
  });
}

function listReleases() {
  return JSON.parse(gh('api', '--paginate', '--slurp', 'repos/' + repo + '/releases?per_page=100')).flat();
}

switch (process.argv[2]) {
  case 'preflight': {
    const pkg = JSON.parse(readFileSync('package.json', 'utf8'));
    const lock = JSON.parse(readFileSync('package-lock.json', 'utf8'));
    const config = JSON.parse(readFileSync('src-tauri/tauri.conf.json', 'utf8'));
    const cargo = readFileSync('src-tauri/Cargo.toml', 'utf8').match(/^version\s*=\s*"([^"]+)"/m)?.[1];
    const cargoLock = readFileSync('src-tauri/Cargo.lock', 'utf8')
      .match(/\[\[package\]\]\s+name = "folder-drive"\s+version = "([^"]+)"/)?.[1];
    for (const [name, actual] of Object.entries({
      package: pkg.version, packageLock: lock.version, packageLockRoot: lock.packages[''].version,
      tauri: config.version, cargo, cargoLock,
    })) {
      if (actual !== version) throw new Error(name + ' 版本与标签不一致');
    }
    if (!process.env.TAURI_SIGNING_PRIVATE_KEY || !process.env.TAURI_SIGNING_PRIVATE_KEY_PASSWORD) {
      throw new Error('缺少更新签名私钥或密码 Secret');
    }
    if (!config.bundle.createUpdaterArtifacts || !config.plugins?.updater?.pubkey) {
      throw new Error('缺少签名更新配置');
    }
    const release = listReleases().find(r => r.tag_name === tag);
    if (release && !release.draft) {
      throw new Error('此版本已公开发布，禁止覆盖；请使用新版本标签');
    }
    break;
  }
  case 'upload': {
    const bundleDir = 'src-tauri/target/x86_64-pc-windows-msvc/release/bundle/nsis';
    const installerPath = join(bundleDir, installerName);
    const signaturePath = installerPath + '.sig';
    if (statSync(installerPath).size === 0 || statSync(signaturePath).size === 0) {
      throw new Error('安装包或签名为空，停止上传');
    }
    const signature = readFileSync(signaturePath, 'utf8').trim();
    if (!signature) throw new Error('更新签名为空，停止上传');
    const existing = listReleases().find(r => r.tag_name === tag);
    if (existing && !existing.draft) {
      throw new Error('此版本已公开发布，禁止覆盖；请使用新版本标签');
    }
    if (!existing) {
      const args = [
        'release', 'create', tag, '--repo', repo, '--draft', '--verify-tag',
        '--latest=false', '--title', 'folder-drive ' + tag, '--generate-notes',
      ];
      if (existsSync(notesPath)) args.push('--notes-file', notesPath);
      gh(...args);
    }
    const release = JSON.parse(gh('release', 'view', tag, '--repo', repo, '--json', 'body,isDraft,tagName'));
    if (!release.isDraft || release.tagName !== tag) throw new Error('目标 Release 必须是对应版本的草稿');
    const platform = { signature, url: installerUrl };
    const manifestPath = join(bundleDir, 'latest.json');
    writeFileSync(manifestPath, JSON.stringify({
      version,
      notes: release.body,
      pub_date: new Date().toISOString(),
      platforms: { 'windows-x86_64': platform, 'windows-x86_64-nsis': platform },
    }, null, 2) + '\n');
    gh('release', 'upload', tag, installerPath, signaturePath, manifestPath, '--repo', repo, '--clobber');
    break;
  }
  case 'publish': {
    const release = JSON.parse(gh('release', 'view', tag, '--repo', repo, '--json', 'assets,isDraft,tagName'));
    if (!release.isDraft) throw new Error('目标 Release 必须是草稿');
    if (release.tagName !== tag) throw new Error('草稿版本与目标标签不一致');
    const installer = release.assets.find(a => a.name === installerName);
    const signature = release.assets.find(a => a.name === installerName + '.sig');
    const manifest = release.assets.find(a => a.name === 'latest.json');
    if (![installer, signature, manifest].every(a => a && a.size > 0)) {
      throw new Error('安装包、签名或 latest.json 缺失，保留草稿');
    }
    const update = JSON.parse(gh('release', 'download', tag, '--repo', repo, '--pattern', manifest.name, '--output', '-'));
    const platform = update.platforms?.['windows-x86_64-nsis'] || update.platforms?.['windows-x86_64'];
    const uploadedSignature = gh('release', 'download', tag, '--repo', repo, '--pattern', signature.name, '--output', '-').trim();
    if (String(update.version).replace(/^v/, '') !== version || !platform
      || platform.url !== installerUrl || !platform.signature
      || platform.signature.trim() !== uploadedSignature) {
      throw new Error('更新清单版本、平台、安装包地址或签名不一致，保留草稿');
    }
    const parts = value => value.replace(/^v/, '').split('.').map(BigInt);
    const isHigher = other => {
      const a = parts(version), b = parts(other);
      for (let i = 0; i < 3; i++) {
        if (a[i] !== b[i]) return a[i] > b[i];
      }
      return false;
    };
    const stable = listReleases().filter(r => r.tag_name !== tag && !r.draft && !r.prerelease && stableTag.test(r.tag_name));
    const latest = stable.every(r => isHigher(r.tag_name));
    gh('release', 'edit', tag, '--repo', repo, '--draft=false', '--prerelease=false', '--latest=' + latest);
    console.log('已公开 ' + tag + (latest ? '，设为 latest' : '，保留现有 latest'));
    break;
  }
  default:
    throw new Error('未知发布步骤：' + process.argv[2]);
}
