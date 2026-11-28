import { getBase, requestJson, resetBase, uploadFormData } from './client';
import type {
  CloudPlatform,
  DownloadConfig,
  DriveCredential,
  DriveFile,
  DriveParseResult,
  DriveSession,
  DriveShare,
  FileNode,
  HealthInfo,
  SettingsInfo,
  TaskItem,
  TaskSource,
  TreeNode,
  UcParseResult,
} from '@/types';

export { ApiRequestError, getBase, resetBase } from './client';

export const api = {
  // 文件
  listFiles: (parent: number | null) =>
    requestJson<FileNode[]>(
      'GET',
      '/api/files' + (parent == null ? '?parent=root' : `?parent=${parent}`),
    ),
  ancestors: (id: number) => requestJson<FileNode[]>('GET', `/api/files/${id}/ancestors`),
  mkdir: (name: string, parent: number | null) =>
    requestJson<FileNode>('POST', '/api/dirs', { name, parent: parent ?? 'root' }),
  rename: (id: number, patch: { name?: string; parent?: number | null }) =>
    requestJson<FileNode>('PATCH', `/api/files/${id}`, {
      ...(patch.name !== undefined ? { name: patch.name } : {}),
      ...(patch.parent !== undefined ? { parent: patch.parent ?? 'root' } : {}),
    }),
  remove: (id: number) => requestJson<{ ok: boolean }>('DELETE', `/api/files/${id}`),
  upload: (parent: number | null, files: File[]): Promise<FileNode[]> => {
    const form = new FormData();
    form.append('parent', parent == null ? 'root' : String(parent));
    for (const f of files) form.append('files', f, f.name);
    return uploadFormData<FileNode[]>('/api/files', form, '上传失败');
  },
  uploadTmp: (file: File): Promise<{ name: string }> => {
    const form = new FormData();
    form.append('file', file, file.name);
    return uploadFormData<{ name: string }>('/api/tmp-files', form, '临时上传失败');
  },
  downloadUrl: async (id: number, preview = false): Promise<string> => {
    const base = await getBase();
    return `${base}/api/files/${id}/download${preview ? '?preview=1' : ''}`;
  },
  search: (q: string) => requestJson<FileNode[]>('GET', `/api/search?q=${encodeURIComponent(q)}`),
  tree: () => requestJson<TreeNode[]>('GET', '/api/tree'),

  // 任务
  createTask: (payload: {
    source: TaskSource;
    url?: string;
    torrentId?: number;
    torrentName?: string;
    connections?: number;
  }) => requestJson<TaskItem>('POST', '/api/tasks', payload),
  listTasks: () => requestJson<TaskItem[]>('GET', '/api/tasks'),
  pauseTask: (id: number) => requestJson<TaskItem>('POST', `/api/tasks/${id}/pause`),
  resumeTask: (id: number) => requestJson<TaskItem>('POST', `/api/tasks/${id}/resume`),
  deleteTask: (id: number, force = false) =>
    requestJson<{ ok: boolean }>('POST', `/api/tasks/${id}/delete`, { force }),

  // 下载参数
  saveDownloadConfig: (patch: Partial<DownloadConfig>) =>
    requestJson<DownloadConfig>('PUT', '/api/tasks/config', patch),

  // UC 网盘解析
  ucParse: (shareLink: string, cookie?: string) =>
    requestJson<UcParseResult>('POST', '/api/uc/parse', { shareLink, cookie }),
  ucDownload: (payload: {
    shareId: string;
    stoken: string;
    fid: string;
    shareFidToken: string;
    filename: string;
    size: number;
    ctoken: string;
    cookies: string;
    shareLink: string;
    connections?: number;
    parentFid?: string | null;
  }) => requestJson<TaskItem>('POST', '/api/uc/download', payload),

  // 官方网盘分享：保留 UC 接口，其余平台仅由 Rust 请求各自官网。
  parseShare: (shareLink: string): Promise<DriveParseResult> =>
    /https?:\/\/(?:drive|fast)\.uc\.cn\//i.test(shareLink)
      ? requestJson<UcParseResult>('POST', '/api/uc/parse', { shareLink })
      : requestJson<DriveParseResult>('POST', '/api/cloud/parse', { shareLink }),
  listShareFolder: (
    share: DriveShare,
    pdirFid: string | null,
  ): Promise<{ files: DriveFile[]; session?: DriveSession }> =>
    share.platform === 'uc'
      ? requestJson('POST', '/api/uc/list-folder', {
          shareId: share.shareId,
          pdirFid,
          session: share.session,
        })
      : requestJson('POST', '/api/cloud/list-folder', {
          platform: share.platform,
          shareId: share.shareId,
          session: share.session,
          pdirFid,
        }),
  downloadShare: (
    share: DriveShare,
    file: DriveFile,
    connections?: number,
  ): Promise<TaskItem> =>
    share.platform === 'uc'
      ? requestJson('POST', '/api/uc/download', {
          shareId: share.shareId,
          shareLink: share.shareLink,
          stoken: share.session.stoken,
          ctoken: share.session.ctoken,
          cookies: share.session.cookies,
          fid: file.fid,
          shareFidToken: file.share_fid_token,
          filename: file.name,
          size: file.size,
          connections,
          parentFid: file.parent_id,
        })
      : requestJson('POST', '/api/cloud/download', {
          platform: share.platform,
          shareId: share.shareId,
          shareLink: share.shareLink,
          session: share.session,
          file,
        }),
  redownloadShare: (id: number) => requestJson<TaskItem>('POST', `/api/cloud/redownload/${id}`),
  driveCredentialStatus: (platform: CloudPlatform) =>
    requestJson<{ configured: boolean }>('GET', `/api/cloud/credentials/${platform}`),
  saveDriveCredential: (platform: CloudPlatform, credential: DriveCredential) =>
    requestJson<{ ok: boolean }>('PUT', `/api/cloud/credentials/${platform}`, credential),
  clearDriveCredential: (platform: CloudPlatform) =>
    requestJson<{ ok: boolean }>('DELETE', `/api/cloud/credentials/${platform}`),

  // UC Cookie
  cookieStatus: () => requestJson<{ hasCookie: boolean }>('GET', '/api/cookie'),
  saveCookie: (cookie: string) => requestJson<{ ok: boolean }>('PUT', '/api/cookie', { cookie }),
  clearCookie: () => requestJson<{ ok: boolean }>('DELETE', '/api/cookie'),

  // 历史
  history: () => requestJson<TaskItem[]>('GET', '/api/history'),
  clearHistory: () => requestJson<{ deleted: number }>('DELETE', '/api/history'),

  // 系统
  health: () => requestJson<HealthInfo>('GET', '/api/health'),
  settings: () => requestJson<SettingsInfo>('GET', '/api/settings'),
  /** 切换网盘存储目录（dir 为空 = 恢复默认；moveFiles 默认 true 迁移现有文件） */
  setStorageDir: (dir: string, moveFiles = true) =>
    requestJson<SettingsInfo>('PUT', '/api/settings/storage-dir', { dir, moveFiles }),
};
