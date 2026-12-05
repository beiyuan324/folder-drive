import type { CloudPlatform, DownloadConfig, DrivePlatform } from '@/types';
import BACKEND_DEFAULTS from '../../src-tauri/backend-defaults.json' with { type: 'json' };

export { BACKEND_DEFAULTS };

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

export const DOWNLOAD_CONFIG_LIMITS = BACKEND_DEFAULTS.download;

export const DEFAULT_DOWNLOAD_CONFIG: DownloadConfig = {
  ucConnections: DOWNLOAD_CONFIG_LIMITS.ucConnections.default,
  httpConnections: DOWNLOAD_CONFIG_LIMITS.httpConnections.default,
  maxRunning: DOWNLOAD_CONFIG_LIMITS.maxRunning.default,
};
