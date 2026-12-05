import { computed, ref, shallowRef } from 'vue';
import { api } from '@/api';
import { attachParentId } from '@/domain/shares';
import type { DriveFile, DriveParseResult } from '@/types';

interface ShareCrumb {
  name: string;
  pdirFid: string | null;
}

interface ShareDirectory {
  share: DriveParseResult;
  crumbs: ShareCrumb[];
  files: DriveFile[];
}

export function useShareDirectory() {
  const directory = shallowRef<ShareDirectory | null>(null);
  const folderLoading = ref(false);
  const selectedFids = ref(new Set<string>());
  let navigation = 0;

  function openShare(share: DriveParseResult | null) {
    navigation++;
    directory.value = share ? {
      share,
      crumbs: [{ name: '分享根目录', pdirFid: share.pdirFid }],
      files: attachParentId(share.files, share.pdirFid),
    } : null;
    selectedFids.value = new Set();
    folderLoading.value = false;
  }

  async function openDirectory(share: DriveParseResult, crumbs: ShareCrumb[], parent: string | null) {
    const request = ++navigation;
    folderLoading.value = true;
    try {
      const result = await api.listShareFolder(share, parent);
      if (request !== navigation) return;
      if (result.session) share.session = result.session;
      directory.value = { share, crumbs, files: attachParentId(result.files, parent) };
      selectedFids.value = new Set();
    } catch (error) {
      if (request === navigation) throw error;
    } finally {
      if (request === navigation) folderLoading.value = false;
    }
  }

  function enterFolder(file: DriveFile) {
    const current = directory.value;
    if (!current) return;
    return openDirectory(current.share, [...current.crumbs, {
      name: file.name,
      pdirFid: file.fid,
    }], file.fid);
  }

  function goCrumb(index: number) {
    const current = directory.value;
    if (!current) return;
    return openDirectory(current.share, current.crumbs.slice(0, index + 1), current.crumbs[index].pdirFid);
  }

  return {
    active: computed(() => directory.value?.share),
    crumbStack: computed(() => directory.value?.crumbs ?? []),
    currentFiles: computed(() => directory.value?.files ?? []),
    folderLoading,
    selectedFids,
    openShare,
    enterFolder,
    goCrumb,
  };
}
