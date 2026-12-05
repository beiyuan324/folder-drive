import { DRIVE_NAMES } from '@/constants';
import type { DrivePlatform, TaskItem, TaskStatus, TaskStatusMeta } from '@/types';

export const DESTINATION_MISSING_NOTICE = '目标目录已不存在，文件已保存到网盘根目录';

export const TASK_STATUS_META: Record<TaskStatus, TaskStatusMeta> = {
  queued: { label: '排队中', tagType: 'default' },
  running: { label: '下载中', tagType: 'info' },
  paused: { label: '已暂停', tagType: 'warning' },
  done: { label: '已完成', tagType: 'success' },
  error: { label: '失败', tagType: 'error' },
  cookie_expired: { label: 'Cookie 失效', tagType: 'warning' },
  replaced: { label: '已替换', tagType: 'info' },
};

export function isTaskActive(task: Pick<TaskItem, 'status'>): boolean {
  return task.status === 'running' || task.status === 'queued';
}

export function isTaskFinishing(task: Pick<TaskItem, 'status' | 'progress'>): boolean {
  return task.status === 'running' && task.progress >= 98;
}

export function getTaskSourceLabel(source: string): string {
  return DRIVE_NAMES[source as DrivePlatform] || source.toUpperCase();
}

export function getTaskTitle(t: TaskItem): string {
  const drive = t.metadata?.uc || t.metadata?.cloud;
  if (drive?.filename) return drive.filename;
  if (t.source === 'magnet') {
    return t.source_url?.startsWith('magnet:') ? '磁力任务' : t.source_url || `任务 ${t.id}`;
  }
  if (t.source === 'torrent') {
    return t.metadata?.torrentInfo?.name || '种子任务';
  }
  const clean = t.source_url?.split('?')[0]?.split('/').filter(Boolean).pop();
  return clean || `任务 ${t.id}`;
}

export function getTaskTotalBytes(t: TaskItem): number {
  const drive = t.metadata?.uc || t.metadata?.cloud;
  if (typeof drive?.size === 'number' && drive.size > 0) return drive.size;
  if (typeof t.metadata?.total === 'number' && t.metadata.total > 0) return t.metadata.total;
  return 0;
}

export function getTaskDownloadedBytes(t: TaskItem): number {
  const total = getTaskTotalBytes(t);
  if (!total) return 0;
  return total * (t.progress / 100);
}

export function getTaskRemainingText(t: TaskItem): string {
  const total = getTaskTotalBytes(t);
  if (!total || t.status !== 'running') return '';
  const dl = (total * t.progress) / 100;
  const mb = Math.max(0, (total - dl) / 1048576);
  if (mb >= 1024) return `${(mb / 1024).toFixed(2)} GB`;
  if (mb >= 1) return `${mb.toFixed(1)} MB`;
  return `${Math.max(0, Math.round(mb * 1024))} KB`;
}

export function getTaskEta(t: TaskItem): string | null {
  const total = getTaskTotalBytes(t);
  if (!total || t.speed <= 0) return null;
  const dl = (total * t.progress) / 100;
  const sec = Math.max(0, total - dl) / t.speed;
  if (!Number.isFinite(sec) || sec <= 0 || sec > 3600 * 24) return null;
  if (sec < 60) return `${Math.ceil(sec)} 秒`;
  if (sec < 3600) return `${Math.floor(sec / 60)} 分 ${Math.ceil(sec % 60)} 秒`;
  return `${Math.floor(sec / 3600)} 时 ${Math.floor((sec % 3600) / 60)} 分`;
}

export function getTaskShareLink(t: TaskItem): string {
  return t.metadata?.cloud?.shareLink || t.metadata?.uc?.shareLink || t.source_url;
}
