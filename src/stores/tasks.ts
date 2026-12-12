import { defineStore } from 'pinia';
import { ref } from 'vue';
import { api } from '@/api';
import type { DriveFile, DriveShare, TaskItem } from '@/types';

export const useTasksStore = defineStore('tasks', () => {
  const tasks = ref<TaskItem[]>([]);
  const loading = ref(false);
  const loadFailed = ref(false);
  const pollTimer = ref<number | null>(null);
  let refreshPromise: Promise<void> | null = null;
  let mutationVersion = 0;
  let polling = false;
  let initialized = false;
  let pollVersion = 0;

  /** 轮询合并：逐条比对关键字段，全等时保留旧数组引用（组件不重渲染）。
   *  后端仅在状态/进度/速度/错误实际变化时才更新行（updated_at 随之变化），
   *  因此字段全等 = 无变化，直接跳过赋值可避免轮询期间整页任务列表反复 patch。 */
  function applyTasks(next: TaskItem[]) {
    const cur = tasks.value;
    if (cur.length === next.length) {
      let same = true;
      for (let i = 0; i < next.length; i += 1) {
        const a = cur[i];
        const b = next[i];
        if (a.id !== b.id || a.status !== b.status || a.progress !== b.progress
          || a.speed !== b.speed || a.error !== b.error || a.updated_at !== b.updated_at) {
          same = false;
          break;
        }
      }
      if (same) return;
    }
    tasks.value = next;
  }

  function refresh(): Promise<void> {
    if (refreshPromise) return refreshPromise;
    refreshPromise = (async () => {
      loading.value = !initialized && !loadFailed.value;
      try {
        let version: number;
        do {
          version = mutationVersion;
          try {
            const next = await api.listTasks();
            if (version === mutationVersion) {
              applyTasks(next);
              initialized = true;
              loadFailed.value = false;
            }
          } catch {
            if (version === mutationVersion) loadFailed.value = true;
          }
        } while (version !== mutationVersion);
      } finally {
        loading.value = false;
        refreshPromise = null;
      }
    })();
    return refreshPromise;
  }

  // 已完成的写入使在途轮询失效。批量操作结束时统一刷新。
  async function writeTask<T>(request: Promise<T>, refreshNow = true): Promise<T> {
    const result = await request;
    mutationVersion++;
    if (refreshNow) await refresh();
    return result;
  }

  function create(payload: Parameters<typeof api.createTask>[0]) {
    return writeTask(api.createTask(payload));
  }

  function pause(id: number) {
    return writeTask(api.pauseTask(id));
  }

  function resume(id: number) {
    return writeTask(api.resumeTask(id));
  }

  function remove(id: number, force = false) {
    return writeTask(api.deleteTask(id, force));
  }

  function downloadShare(
    share: DriveShare,
    file: DriveFile,
    parentFid?: string | null,
    destinationId?: number,
  ) {
    return writeTask(api.downloadShare(share, file, parentFid, destinationId));
  }

  async function downloadShares(
    share: DriveShare,
    files: readonly DriveFile[],
    shouldStop: (error: unknown, file: DriveFile) => boolean,
    destinationId?: number,
  ) {
    let created = 0;
    let confirming = 0;
    try {
      for (const file of files) {
        try {
          const task = await writeTask(api.downloadShare(share, file, file.parent_id, destinationId), false);
          if (task.gopeed_id) created++;
          else confirming++;
        } catch (error) {
          if (shouldStop(error, file)) break;
        }
      }
      return { created, confirming };
    } finally {
      if (created || confirming) await refresh();
    }
  }

  function clearHistory() {
    return writeTask(api.clearHistory());
  }

  async function redownload(t: TaskItem): Promise<string> {
    const destinationId = t.metadata?.destinationId;
    if (t.source === 'quark' || t.source === 'baidu' || t.source === 'xunlei') {
      const task = await writeTask(api.redownloadShare(t.id));
      return task.gopeed_id ? '已重新解析官方直链并创建任务' : '重新下载任务正在确认';
    }
    if (t.source === 'uc') {
      const uc = t.metadata?.uc;
      if (!uc?.shareLink) throw new Error('缺少原始分享链接，无法重新下载');
      const r = await api.ucParse(uc.shareLink);
      let f = r.files.find((x) => x.fid === uc.fid);
      let parentFid = r.pdirFid;
      const pending = r.files.filter((x) => !x.file).map((x) => x.fid);
      if (uc.parentFid) pending.unshift(uc.parentFid);
      const visited = new Set<string>();
      while (!f && pending.length) {
        const parent = pending.shift()!;
        if (visited.has(parent)) continue;
        visited.add(parent);
        const result = await api.listShareFolder(r, parent);
        f = result.files.find((x) => x.fid === uc.fid);
        if (f) parentFid = parent;
        else pending.push(...result.files.filter((x) => !x.file).map((x) => x.fid));
      }
      if (!f) throw new Error('分享中已找不到该文件');
      const task = await downloadShare(r, f, parentFid, destinationId);
      return task.gopeed_id ? '已创建重新下载任务' : '重新下载任务正在确认';
    }
    const payload: Parameters<typeof create>[0] = { source: t.source, url: t.source_url };
    if (destinationId !== undefined) payload.destinationId = destinationId;
    const task = await create(payload);
    return task.gopeed_id ? '已创建重新下载任务' : '重新下载任务正在确认';
  }

  /** 应用级串行轮询：等待上次请求完成后再安排下一次。 */
  function startPolling(interval = 2000) {
    if (polling) return;
    polling = true;
    const version = ++pollVersion;
    const poll = async () => {
      await refresh();
      if (polling && version === pollVersion) {
        pollTimer.value = window.setTimeout(poll, interval);
      }
    };
    void poll();
  }

  function stopPolling() {
    polling = false;
    pollVersion++;
    if (pollTimer.value != null) {
      window.clearTimeout(pollTimer.value);
      pollTimer.value = null;
    }
  }

  return {
    tasks, loading, loadFailed, refresh, create, pause, resume, remove,
    downloadShare, downloadShares, redownload, clearHistory, startPolling, stopPolling,
  };
});
