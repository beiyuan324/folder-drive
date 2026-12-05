import type {
  FileCategory,
  FileNode,
  FilePreviewKind,
  FileSortBy,
  MoveTreeOption,
  TreeNode,
} from '@/types';

export const FILE_CATEGORIES: ReadonlyArray<{ key: FileCategory; label: string }> = [
  { key: 'all', label: '全部文件' },
  { key: 'folder', label: '文件夹' },
  { key: 'image', label: '图片' },
  { key: 'video', label: '视频' },
  { key: 'document', label: '文档' },
  { key: 'other', label: '其他' },
];

export const FILE_SORT_OPTIONS: ReadonlyArray<{ label: string; key: FileSortBy }> = [
  { label: '按名称排序', key: 'name' },
  { label: '最近修改优先', key: 'modified' },
  { label: '按大小排序', key: 'size' },
];

export type FileVisualKey =
  | 'folder'
  | 'image'
  | 'video'
  | 'audio'
  | 'zip'
  | 'pdf'
  | 'code'
  | 'csv'
  | 'xls'
  | 'ppt'
  | 'doc'
  | 'text'
  | 'file';

export function getFileExtension(name: string): string {
  const idx = name.lastIndexOf('.');
  return idx > 0 ? name.slice(idx + 1).toLowerCase() : '';
}

export function getFileCategory(node: Pick<FileNode, 'is_dir' | 'name' | 'mime'>): Exclude<FileCategory, 'all'> {
  if (node.is_dir) return 'folder';
  const ext = getFileExtension(node.name);
  if (node.mime.startsWith('image/') || /^(png|jpe?g|gif|webp|svg|heic|avif|bmp)$/.test(ext)) {
    return 'image';
  }
  if (node.mime.startsWith('video/') || /^(mp4|mov|mkv|avi|webm)$/.test(ext)) {
    return 'video';
  }
  if (node.mime.startsWith('text/') || /^(pdf|docx?|xlsx?|pptx?|txt|md|csv)$/.test(ext)) {
    return 'document';
  }
  return 'other';
}

export function isImageFile(node: Pick<FileNode, 'is_dir' | 'mime'>): boolean {
  return !node.is_dir && node.mime.startsWith('image/');
}

export function getFilePreviewKind(node: Pick<FileNode, 'mime'>): FilePreviewKind {
  if (node.mime.startsWith('image/')) return 'image';
  if (node.mime.startsWith('video/')) return 'video';
  if (node.mime.startsWith('audio/')) return 'audio';
  if (
    node.mime === 'text/plain' ||
    node.mime === 'text/markdown' ||
    node.mime === 'application/json'
  ) {
    return 'text';
  }
  return 'unsupported';
}

export function filterAndSortFiles(
  items: readonly FileNode[],
  category: FileCategory,
  sortBy: FileSortBy,
): FileNode[] {
  return items
    .filter((node) => category === 'all' || getFileCategory(node) === category)
    .slice()
    .sort((a, b) => {
      if (a.is_dir !== b.is_dir) return a.is_dir ? -1 : 1;
      if (sortBy === 'modified') {
        return new Date(b.updated_at).getTime() - new Date(a.updated_at).getTime();
      }
      if (sortBy === 'size') return b.size - a.size;
      return a.name.localeCompare(b.name, 'zh-CN', { numeric: true });
    });
}

export function pruneMoveTree(nodes: readonly TreeNode[], excludeId: number): MoveTreeOption[] {
  const prune = (list: readonly TreeNode[]): MoveTreeOption[] =>
    list
      .filter((n) => n.id !== excludeId)
      .map((n) => ({ label: n.name, key: n.id, children: prune(n.children) }));
  return [{ label: '（网盘根目录）', key: 'root', children: prune(nodes) }];
}

export function resolveFileVisualKey(name: string, isDir: boolean, mime: string): FileVisualKey {
  if (isDir) return 'folder';
  if (mime.startsWith('image/')) return 'image';
  if (mime.startsWith('video/')) return 'video';
  if (mime.startsWith('audio/')) return 'audio';
  const ext = getFileExtension(name);
  switch (ext) {
    case 'zip':
    case 'rar':
    case '7z':
    case 'tar':
    case 'gz':
      return 'zip';
    case 'pdf':
      return 'pdf';
    case 'js':
    case 'ts':
    case 'html':
    case 'css':
    case 'json':
    case 'xml':
    case 'vue':
    case 'py':
    case 'go':
    case 'rs':
    case 'java':
    case 'c':
    case 'cpp':
    case 'sh':
      return 'code';
    case 'csv':
      return 'csv';
    case 'xls':
    case 'xlsx':
      return 'xls';
    case 'ppt':
    case 'pptx':
      return 'ppt';
    case 'doc':
    case 'docx':
      return 'doc';
    case 'txt':
    case 'md':
    case 'log':
      return 'text';
    default:
      return 'file';
  }
}
