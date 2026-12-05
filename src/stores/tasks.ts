import { defineStore } from 'pinia';
import { ref } from 'vue';
import { api } from '@/api';
import type { TaskItem, TaskSource } from '@/types';

export const useTasksStore = defineStore('tasks', () => {
  const tasks = ref<TaskItem[]>([]);
  const loading = ref(false);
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
      loading.value = !initialized;
      try {
        let version: number;
        do {
          version = mutationVersion;
          try {
            const next = await api.listTasks();
            if (version === mutationVersion) {
              applyTasks(next);
              initialized = true;
            }
          } catch { /* 后端暂不可达，保留上次快照 */ }
        } while (version !== mutationVersion);
      } finally {
        loading.value = false;
        refreshPromise = null;
      }
    })();
    return refreshPromise;
  }

  // 已完成的写入使在途轮询失效，等待覆盖该写入的下一次读取。
  function refreshAfterWrite() {
    mutationVersion++;
    return refresh();
  }

  async function create(payload: { source: TaskSource; url?: string; torrentId?: number; torrentName?: string }) {
    const row = await api.createTask(payload);
    await refreshAfterWrite();
    return row;
  }

  async function pause(id: number) {
    await api.pauseTask(id);
    await refreshAfterWrite();
  }

  async function resume(id: number) {
    await api.resumeTask(id);
    await refreshAfterWrite();
  }

  async function remove(id: number, force = false) {
    await api.deleteTask(id, force);
    await refreshAfterWrite();
  }

  async function redownload(t: TaskItem): Promise<string> {
    if (t.source === 'quark' || t.source === 'baidu' || t.source === 'xunlei') {
      const task = await api.redownloadShare(t.id);
      await refreshAfterWrite();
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
      const task = await api.ucDownload({
        shareId: r.shareId,
        stoken: r.session.stoken,
        fid: f.fid,
        shareFidToken: f.share_fid_token,
        filename: f.name,
        size: f.size,
        ctoken: r.session.ctoken,
        cookies: r.session.cookies,
        shareLink: r.shareLink,
        parentFid,
      });
      await refreshAfterWrite();
      return task.gopeed_id ? '已创建重新下载任务' : '重新下载任务正在确认';
    }
    const task = await create({ source: t.source, url: t.source_url });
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

  return { tasks, loading, refresh, create, pause, resume, remove, redownload, startPolling, stopPolling };
});
