import type { DriveFile, DriveParseResult, DriveShare } from '@/types';

export function makePendingKey(share: Pick<DriveShare, 'platform' | 'shareId'> | undefined, fid: string): string {
  return `${share?.platform}:${share?.shareId}:${fid}`;
}

export function attachParentId(files: readonly DriveFile[], parentId: string | null): DriveFile[] {
  return files.map((file) => ({
    ...file,
    parent_id: file.parent_id ?? parentId ?? undefined,
  }));
}

export async function flattenShareFiles(
  share: DriveParseResult,
  parent: string | null,
  listFolder: (
    share: DriveShare,
    pdirFid: string | null,
  ) => Promise<{ files: DriveFile[]; session?: DriveParseResult['session'] }>,
  visited = new Set<string>(),
): Promise<DriveFile[]> {
  const key = parent ?? '';
  if (visited.has(key)) throw new Error('分享目录出现循环，已停止展开');
  visited.add(key);
  const result = await listFolder(share, parent);
  if (result.session) share.session = result.session;
  const files: DriveFile[] = [];
  for (const file of result.files) {
    if (file.file) {
      files.push({ ...file, parent_id: file.parent_id ?? parent ?? undefined });
    } else {
      files.push(...(await flattenShareFiles(share, file.fid, listFolder, visited)));
    }
  }
  return files;
}

export function isCredentialExpiredError(err: unknown): boolean {
  const kind = (err as { kind?: string } | null)?.kind;
  return kind === 'cookie_expired' || kind === 'credential_expired';
}
