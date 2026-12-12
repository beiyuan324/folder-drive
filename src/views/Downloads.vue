<script setup lang="ts">
import { computed, onActivated, onDeactivated, ref } from 'vue';
import { useRouter } from 'vue-router';
import { NAlert, NButton, NEmpty, NIcon, NSpin, useDialog, useMessage } from 'naive-ui';
import {
  PhArrowDown as ArrowDownIcon,
  PhPlus as PlusIcon,
  PhTrash as TrashIcon,
} from '@phosphor-icons/vue';
import { useTasksStore } from '@/stores/tasks';
import { api } from '@/api';
import { isTaskActive } from '@/domain/tasks';
import { formatSpeed, getErrorMessage } from '@/utils/format';
import CreateTaskModal from '@/components/downloads/CreateTaskModal.vue';
import DownloadTaskCard from '@/components/downloads/DownloadTaskCard.vue';
import type { TaskFilterTab, TaskItem, TaskSource } from '@/types';

const router = useRouter();
const tasks = useTasksStore();
const message = useMessage();
const dialog = useDialog();

const currentTab = ref<TaskFilterTab>('all');
const totalSpeed = computed(() =>
  tasks.tasks.filter((t) => t.status === 'running').reduce((sum, t) => sum + t.speed, 0),
);

const runningTasks = computed(() => tasks.tasks.filter(isTaskActive));
const doneTasks = computed(() => tasks.tasks.filter((t) => t.status === 'done'));
const errorTasks = computed(() =>
  tasks.tasks.filter((t) => t.status === 'error' || t.status === 'cookie_expired'),
);

const filteredTasks = computed(() => {
  switch (currentTab.value) {
    case 'running':
      return runningTasks.value;
    case 'done':
      return doneTasks.value;
    case 'error':
      return errorTasks.value;
    default:
      return tasks.tasks;
  }
});

function goToSettings() {
  router.push('/settings');
}

const filterTabs = ref<HTMLElement | null>(null);

function focusCurrentFilter() {
  filterTabs.value?.querySelector<HTMLElement>('.active')?.focus();
}

function clearCompleted() {
  const list = doneTasks.value;
  if (!list.length) return;
  dialog.warning({
    title: '清空已完成记录',
    onAfterLeave: () => {
      if (!doneTasks.value.length) focusCurrentFilter();
    },
    content: `将从列表中清除 ${list.length} 个已完成的任务记录（文件依然保留在网盘中）。确定继续？`,
    positiveText: '清空',
    negativeText: '取消',
    onPositiveClick: async () => {
      try {
        for (const t of list) {
          await tasks.remove(t.id, false);
        }
        message.success('已清空完成任务');
      } catch (e) {
        message.error(getErrorMessage(e, '清空任务失败'));
      }
    },
  });
}

function requestNotifyPermission() {
  try {
    if (typeof Notification !== 'undefined' && Notification.permission === 'default') {
      Notification.requestPermission();
    }
  } catch {
    /* 非浏览器环境忽略 */
  }
}

const showNew = ref(false);
const creating = ref(false);

async function createTask(payload: {
  source: TaskSource;
  url: string;
  file: File | null;
  destinationId?: number;
}) {
  creating.value = true;
  try {
    let task: TaskItem;
    if (payload.source === 'torrent' && payload.file) {
      const tmp = await api.uploadTmp(payload.file);
      task = await tasks.create({
        source: 'torrent',
        torrentName: tmp.name,
        destinationId: payload.destinationId,
      });
    } else {
      task = await tasks.create({
        source: payload.source,
        url: payload.url,
        destinationId: payload.destinationId,
      });
    }
    if (task.gopeed_id) message.success('任务已创建');
    else message.warning('下载任务正在确认，请查看下载列表');
    showNew.value = false;
  } catch (e) {
    message.error(getErrorMessage(e, '创建下载失败'));
  } finally {
    creating.value = false;
  }
}

async function togglePause(t: TaskItem) {
  try {
    if (isTaskActive(t)) {
      const trigger = document.activeElement;
      await tasks.pause(t.id);
      if (currentTab.value === 'running' && !trigger?.isConnected && document.activeElement === document.body) {
        focusCurrentFilter();
      }
    } else if (t.status === 'paused') await tasks.resume(t.id);
  } catch (e) {
    message.error(getErrorMessage(e, '操作失败'));
  }
}

function confirmDelete(t: TaskItem) {
  const done = t.status === 'done';
  dialog.warning({
    title: '删除任务',
    onAfterLeave: () => {
      if (!filteredTasks.value.some((task) => task.id === t.id)) focusCurrentFilter();
    },
    content: done
      ? '任务已完成，文件已登记到网盘。删除任务记录？'
      : '删除任务将停止下载（已下载部分保留在临时目录）。',
    positiveText: '删除',
    negativeText: '取消',
    onPositiveClick: async () => {
      try {
        await tasks.remove(t.id, false);
        message.success('已删除');
      } catch (e) {
        message.error(getErrorMessage(e, '删除任务失败'));
      }
    },
  });
}

onActivated(requestNotifyPermission);
onDeactivated(() => { showNew.value = false; });
</script>

<template>
  <div class="downloads-page">
    <div class="page-head">
      <h1 class="page-title">离线下载</h1>
      <div class="page-actions">
        <span
          v-if="runningTasks.length"
          class="transfer-speed tabular-nums"
          aria-label="总下载速度"
          title="总下载速度"
        >
          {{ totalSpeed ? formatSpeed(totalSpeed) : '0 KB/s' }}
        </span>
        <n-button type="primary" :loading="creating" @click="showNew = true">
          <template #icon><n-icon :component="PlusIcon" /></template>
          新建任务
        </n-button>
      </div>
    </div>

    <!-- 任务过滤分段栏与快捷操作 -->
    <div class="filter-bar">
      <div ref="filterTabs" class="filter-tabs" role="group" aria-label="下载状态">
        <button
          class="filter-tab"
          :class="{ active: currentTab === 'all' }"
          :aria-pressed="currentTab === 'all'"
          @click="currentTab = 'all'"
        >
          全部 <span class="tab-count tabular-nums">{{ tasks.tasks.length }}</span>
        </button>
        <button
          class="filter-tab"
          :class="{ active: currentTab === 'running' }"
          :aria-pressed="currentTab === 'running'"
          @click="currentTab = 'running'"
        >
          下载中 <span class="tab-count tabular-nums">{{ runningTasks.length }}</span>
        </button>
        <button
          class="filter-tab"
          :class="{ active: currentTab === 'done' }"
          :aria-pressed="currentTab === 'done'"
          @click="currentTab = 'done'"
        >
          已完成 <span class="tab-count tabular-nums">{{ doneTasks.length }}</span>
        </button>
        <button
          class="filter-tab"
          :class="{ active: currentTab === 'error' }"
          :aria-pressed="currentTab === 'error'"
          @click="currentTab = 'error'"
        >
          失败 <span class="tab-count tabular-nums">{{ errorTasks.length }}</span>
        </button>
      </div>
      <div class="filter-actions">
        <n-button v-if="doneTasks.length > 0" size="small" quaternary @click="clearCompleted">
          <template #icon><n-icon :component="TrashIcon" /></template>
          清空已完成
        </n-button>
      </div>
    </div>

    <n-alert v-if="tasks.loadFailed" type="warning">
      下载任务读取失败，正在自动重试。{{ tasks.tasks.length ? '当前显示上次读取的记录。' : '' }}
    </n-alert>
    <div v-if="tasks.loading" class="loading-box"><n-spin size="small" /></div>
    <template v-else>
      <div v-if="!tasks.loadFailed && filteredTasks.length === 0" class="empty-box">
        <n-empty
          :description="
            currentTab === 'all'
              ? '暂无任何下载任务'
              : currentTab === 'running'
                ? '暂无正在下载的任务'
                : currentTab === 'done'
                  ? '暂无已完成的下载任务'
                  : '暂无异常任务'
          "
        >
          <template #icon><n-icon :component="ArrowDownIcon" size="48" color="var(--zinc-300)" /></template>
        </n-empty>
      </div>

      <div v-else class="task-list">
        <download-task-card
          v-for="t in filteredTasks"
          :key="t.id"
          :task="t"
          @toggle-pause="togglePause"
          @delete="confirmDelete"
          @go-settings="goToSettings"
        />
      </div>
    </template>

    <create-task-modal v-model:show="showNew" :creating="creating" @submit="createTask" />
  </div>
</template>

<style scoped>
.page-actions {
  display: flex;
  align-items: center;
  gap: 16px;
}
.transfer-speed {
  color: var(--zinc-500);
  font-size: 13px;
}
.filter-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  margin-bottom: 16px;
  flex-wrap: wrap;
}
.filter-tabs {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  max-width: 100%;
  overflow-x: auto;
}
.filter-tab {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  background: transparent;
  border: none;
  font-size: 13px;
  font-weight: 500;
  color: var(--zinc-600);
  cursor: pointer;
  padding: 5px 12px;
  border-radius: 6px;
  transition: background 0.12s ease, color 0.12s ease;
}
.filter-tab:focus-visible {
  outline-offset: -3px;
}
.filter-tab:hover {
  color: var(--zinc-900);
}
.filter-tab.active {
  background: var(--selection);
  color: var(--accent);
  font-weight: 600;
}
.tab-count {
  font-size: 11px;
  color: var(--zinc-500);
  line-height: 1.2;
}
.filter-tab.active .tab-count {
  color: inherit;
}
.task-list {
  display: flex;
  flex-direction: column;
}
@media (max-width: 680px) {
  .page-actions {
    gap: 12px;
  }
  .filter-tab {
    padding: 6px 8px;
    white-space: nowrap;
    font-size: 12px;
  }
}
</style>
