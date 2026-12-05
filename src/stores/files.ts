import { defineStore } from 'pinia';
import { ref } from 'vue';
import { api } from '@/api';
import type { FileNode } from '@/types';

export const useFilesStore = defineStore('files', () => {
  const currentDir = ref<number | null>(null);
  const items = ref<FileNode[]>([]);
  const breadcrumbs = ref<FileNode[]>([]);
  const loading = ref(false);
  const error = ref('');
  const uploading = ref(false);
  const showUpload = ref(false);
  const searchQuery = ref('');
  const searchResults = ref<FileNode[]>([]);
  const searching = ref(false);
  let searchVersion = 0;
  let directoryVersion = 0;

  async function doSearch() {
    const version = ++searchVersion;
    const q = searchQuery.value.trim();
    if (!q) {
      searchResults.value = [];
      searching.value = false;
      return;
    }
    searching.value = true;
    try {
      const results = await api.search(q);
      if (version === searchVersion && searchQuery.value.trim() === q) {
        searchResults.value = results;
      }
    } finally {
      if (version === searchVersion) searching.value = false;
    }
  }

  async function openSearchResult(node: FileNode) {
    if (node.is_dir) {
      searchQuery.value = '';
      searchResults.value = [];
      await enterDir(node.id);
    } else {
      // 文件：跳转到其所在目录并预览
      searchQuery.value = '';
      searchResults.value = [];
      await enterDir(node.parent_id);
    }
  }

  async function refresh() {
    const version = ++directoryVersion;
    const parent = currentDir.value;
    loading.value = true;
    error.value = '';
    try {
      const [nextItems, nextBreadcrumbs] = await Promise.all([
        api.listFiles(parent),
        parent == null ? Promise.resolve([]) : api.ancestors(parent),
      ]);
      if (version !== directoryVersion) return;
      items.value = nextItems;
      breadcrumbs.value = nextBreadcrumbs;
    } catch (e) {
      if (version === directoryVersion) error.value = (e as Error).message;
    } finally {
      if (version === directoryVersion) loading.value = false;
    }
  }

  async function enterDir(id: number | null) {
    currentDir.value = id;
    await refresh();
  }

  async function createDir(name: string) {
    await api.mkdir(name, currentDir.value);
    await refresh();
  }

  async function upload(files: File[]) {
    uploading.value = true;
    try {
      await api.upload(currentDir.value, files);
      await refresh();
    } finally {
      uploading.value = false;
    }
  }

  async function rename(id: number, name: string) {
    await api.rename(id, { name });
    await refresh();
  }

  async function move(id: number, parent: number | null) {
    await api.rename(id, { parent });
    await refresh();
  }

  async function remove(id: number) {
    await api.remove(id);
    await refresh();
  }

  return {
    currentDir, items, breadcrumbs, loading, error, uploading,
    showUpload, searchQuery, searchResults, searching,
    refresh, enterDir, createDir, upload, rename, move, remove, doSearch, openSearchResult,
  };
});
