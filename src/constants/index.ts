import type { CloudPlatform, DownloadConfig, DrivePlatform } from '@/types';

/** 本地持久化存储键名（保持既有键名兼容已安装用户偏好） */
export const STORAGE_KEYS = {
  theme: 'ucd2-theme',
  autoUpdate: 'ucd2-auto-update',
  fileViewMode: 'ucd2-view',
} as const;

export const DRIVE_PLATFORMS: readonly DrivePlatform[] = ['uc', 'quark', 'baidu', 'xunlei'];
export const CLOUD_PLATFORMS: readonly CloudPlatform[] = ['quark', 'baidu', 'xunlei'];

export const DRIVE_NAMES: Record<DrivePlatform, string> = {
  uc: 'UC',
  quark: '夸克',
  baidu: '百度',
  xunlei: '迅雷',
};

export const DEFAULT_DOWNLOAD_CONFIG: DownloadConfig = {
  ucConnections: 300,
  httpConnections: 0,
  maxRunning: 3,
};

export const DOWNLOAD_CONFIG_LIMITS = {
  ucConnections: { min: 1, max: 1000, step: 50 },
  httpConnections: { min: 0, max: 1000, step: 20 },
  maxRunning: { min: 1, max: 10, step: 1 },
} as const;

export { default as BACKEND_DEFAULTS } from '../../src-tauri/backend-defaults.json' with { type: 'json' };
