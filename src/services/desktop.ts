import { Channel, invoke, isTauri } from '@tauri-apps/api/core';
import { getCurrentWindow } from '@tauri-apps/api/window';
import type { InstallResult, UpdateCheckResult, UpdateEvent } from '@/types';

/**
 * 桌面宿主的唯一权威隔离层：全前端仅允许本模块导入 `@tauri-apps/*`。
 */
export function isDesktop(): boolean {
  return isTauri();
}

export function isReleaseDesktop(): boolean {
  return isTauri() && !import.meta.env.DEV;
}

export async function getServerPort(): Promise<number | null> {
  if (!isTauri()) return null;
  try {
    const port = await invoke<number>('get_server_port');
    return port > 0 ? port : null;
  } catch (error) {
    throw new Error(String(error));
  }
}

export async function revealInFolder(path: string): Promise<boolean> {
  try {
    await invoke('reveal_in_folder', { path });
    return true;
  } catch {
    return false;
  }
}

export async function pickDirectory(title = '选择目录'): Promise<string | null> {
  try {
    const { open } = await import('@tauri-apps/plugin-dialog');
    const picked = await open({ directory: true, multiple: false, title });
    return typeof picked === 'string' && picked ? picked : null;
  } catch {
    return null;
  }
}

export function getDesktopWindow() {
  return isTauri() ? getCurrentWindow() : null;
}

export function checkAppUpdate(): Promise<UpdateCheckResult> {
  return invoke<UpdateCheckResult>('check_app_update');
}

export async function downloadAppUpdate(onEventHandler: (event: UpdateEvent) => void): Promise<void> {
  const onEvent = new Channel<UpdateEvent>();
  onEvent.onmessage = onEventHandler;
  await invoke('download_app_update', { onEvent });
}

export function installAppUpdate(): Promise<InstallResult> {
  return invoke<InstallResult>('install_app_update');
}
