import { defineStore } from 'pinia';
import { computed, ref, watch } from 'vue';
import { getErrorMessage } from '@/utils/format';
import { api } from '@/api';
import type { FileNode } from '@/types';

export const useFilesStore = defineStore('files', () => {
  const currentDir = ref<number | null>(null);
  const items = ref<FileNode[]>([]);
  const breadcrumbs = ref<FileNode[]>([]);
  const loading = ref(false);
  const error = ref('');
  const activeUploads = ref(0);
  const uploading = computed(() => activeUploads.value > 0);
  const showUpload = ref(false);
  const searchQuery = ref('');
  const searchResults = ref<FileNode[]>([]);
  const searchTarget = ref<FileNode | null>(null);
  const searching = ref(false);
  const searchError = ref('');
  let directoryVersion = 0;

  watch(() => searchQuery.value.trim(), (query, _, onCleanup) => {
    searchResults.value = [];
    searchError.value = '';
    searching.value = !!query;
    if (!query) return;

    let cancelled = false;
    const timer = window.setTimeout(async () => {
      try {
        const results = await api.search(query);
        if (!cancelled) searchResults.value = results;
      } catch (e) {
        if (!cancelled) searchError.value = getErrorMessage(e, '搜索失败');
      } finally {
        if (!cancelled) searching.value = false;
      }
    }, 250);
    onCleanup(() => {
      cancelled = true;
      window.clearTimeout(timer);
    });
  });

  async function openSearchResult(node: FileNode) {
    searchQuery.value = '';
    const parent = node.is_dir ? node.id : node.parent_id;
    await enterDir(parent);
    if (!error.value && !loading.value && currentDir.value === parent) searchTarget.value = node;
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
    activeUploads.value++;
    try {
      await api.upload(currentDir.value, files);
      await refresh();
    } finally {
      activeUploads.value--;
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
    showUpload, searchQuery, searchResults, searching, searchError, searchTarget,
    refresh, enterDir, createDir, upload, rename, move, remove, openSearchResult,
  };
});
