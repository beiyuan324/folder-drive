<script setup lang="ts">
import { computed, onActivated, ref } from 'vue';
import { useMessage, useDialog } from 'naive-ui';
import { NButton, NIcon, NEmpty, NSpin, NTable, NSpace, NTag, NTooltip, NInput } from 'naive-ui';
import {
  PhTrash as TrashIcon,
  PhArrowClockwise as RedownloadIcon,
  PhCopy as CopyIcon,
  PhCheck as CheckIcon,
  PhMagnifyingGlass as SearchIcon,
} from '@phosphor-icons/vue';
import { api } from '@/api';
import { useClipboard } from '@/composables/useClipboard';
import { useTasksStore } from '@/stores/tasks';
import {
  DESTINATION_MISSING_NOTICE,
  TASK_STATUS_META,
  getTaskShareLink,
  getTaskSourceLabel,
  getTaskTitle,
} from '@/domain/tasks';
import { formatDateTime, getErrorMessage } from '@/utils/format';
import FileIcon from '@/components/FileIcon.vue';
import type { TaskItem } from '@/types';

const tasks = useTasksStore();
const message = useMessage();
const dialog = useDialog();
const { copiedKey: copiedId, copy } = useClipboard();

const history = ref<TaskItem[]>([]);
const loading = ref(false);
const loadError = ref('');
const searchQuery = ref('');
const searchInput = ref<InstanceType<typeof NInput> | null>(null);

const statusMeta = TASK_STATUS_META;
const fmtTime = formatDateTime;
const fileName = getTaskTitle;

const filteredHistory = computed(() => {
  const q = searchQuery.value.trim().toLowerCase();
  if (!q) return history.value;
  return history.value.filter((t) => {
    const name = fileName(t).toLowerCase();
    return name.includes(q) || t.source.toLowerCase().includes(q)
      || getTaskSourceLabel(t.source).toLowerCase().includes(q);
  });
});

async function load() {
  loading.value = true;
  loadError.value = '';
  try {
    history.value = await api.history();
  } catch (e) {
    loadError.value = getErrorMessage(e, '历史记录读取失败');
  } finally {
    loading.value = false;
  }
}

onActivated(load);

async function reDownload(t: TaskItem) {
  try {
    const result = await tasks.redownload(t);
    if (result.includes('正在确认')) message.warning(result);
    else message.success(result);
  } catch (e) {
    message.error(getErrorMessage(e));
  }
}

async function copyLink(t: TaskItem) {
  await copy(getTaskShareLink(t), t.id, '链接已复制到剪贴板');
}

function clearAll() {
  dialog.warning({
    title: '清空历史确认',
    onAfterLeave: () => {
      if (!history.value.length) searchInput.value?.focus();
    },
    content: '确定清空全部历史记录吗？此操作不可恢复。',
    positiveText: '清空',
    negativeText: '取消',
    onPositiveClick: async () => {
      try {
        const r = await tasks.clearHistory();
        history.value = [];
        message.success(`已清空 ${r.deleted} 条记录`);
      } catch (e) {
        message.error(getErrorMessage(e));
        return false;
      }
    },
  });
}
</script>

<template>
  <div class="history-view">
    <div class="page-head">
      <h1 class="page-title">历史记录</h1>
    </div>

    <div class="panel">
      <div class="panel-toolbar">
        <n-input
          ref="searchInput"
          v-model:value="searchQuery"
          placeholder="搜索文件名或来源"
          :input-props="{ 'aria-label': '搜索历史记录' }"
          clearable
          size="small"
          class="history-search"
        >
          <template #prefix><n-icon :component="SearchIcon" /></template>
        </n-input>
        <n-button size="small" type="error" secondary :disabled="loading || !!loadError || !history.length" @click="clearAll">
          <template #icon><n-icon :component="TrashIcon" /></template>
          清空历史
        </n-button>
      </div>

      <div v-if="loading" class="loading-box"><n-spin size="small" /></div>
      <n-empty v-else-if="loadError" :description="loadError" class="empty-box history-error">
        <template #extra><n-button size="small" @click="load">重试</n-button></template>
      </n-empty>
      <n-empty v-else-if="!history.length" description="暂无历史记录" class="empty-box" />
      <n-empty
        v-else-if="!filteredHistory.length"
        description="没有找到匹配的历史记录"
        class="empty-box"
      />

      <n-table v-else size="small" :bordered="false" class="data-table history-table">
        <thead>
          <tr>
            <th>文件名</th>
            <th style="width: 100px">来源</th>
            <th style="width: 110px">状态</th>
            <th style="width: 150px; text-align: right">时间</th>
            <th style="width: 140px; text-align: right">操作</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="t in filteredHistory" :key="t.id">
            <td>
              <div class="name-cell">
                <file-icon :name="fileName(t)" :is-dir="false" mime="" :size="18" />
                <span class="name" :title="fileName(t)">{{ fileName(t) }}</span>
              </div>
              <small class="compact-meta">{{ getTaskSourceLabel(t.source) }} · {{ fmtTime(t.finished_at || t.updated_at) }}</small>
            </td>
            <td>
              <span class="source-tag">{{ getTaskSourceLabel(t.source) }}</span>
            </td>
            <td>
              <n-tag size="small" :type="statusMeta[t.status]?.tagType || 'default'" :bordered="false">
                {{ statusMeta[t.status]?.label || t.status }}
              </n-tag>
              <div v-if="t.error" class="err muted">{{ t.error }}</div>
              <div v-else-if="t.metadata?.destinationMissing" class="muted">{{ DESTINATION_MISSING_NOTICE }}</div>
            </td>
            <td class="muted tabular-nums" style="text-align: right">
              {{ fmtTime(t.finished_at || t.updated_at) }}
            </td>
            <td style="text-align: right">
              <n-space size="small" justify="end" align="center">
                <n-tooltip trigger="hover">
                  <template #trigger>
                    <n-button size="tiny" secondary @click="reDownload(t)">
                      <template #icon><n-icon :component="RedownloadIcon" /></template>
                      重新下载
                    </n-button>
                  </template>
                  再次创建下载任务
                </n-tooltip>
                <n-tooltip trigger="hover">
                  <template #trigger>
                    <n-button
                      size="tiny"
                      quaternary
                      circle
                      @click="copyLink(t)"
                      aria-label="复制链接"
                    >
                      <template #icon>
                        <n-icon
                          :component="copiedId === t.id ? CheckIcon : CopyIcon"
                          :color="copiedId === t.id ? 'var(--accent)' : undefined"
                        />
                      </template>
                    </n-button>
                  </template>
                  {{ copiedId === t.id ? '已复制！' : '复制下载链接' }}
                </n-tooltip>
              </n-space>
            </td>
          </tr>
        </tbody>
      </n-table>
    </div>
  </div>
</template>

<style scoped>
.panel-toolbar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  margin-bottom: 16px;
}
.history-search {
  max-width: 320px;
}
.history-table :deep(td) {
  padding: 10px 12px;
}
.name-cell {
  display: flex;
  align-items: center;
  gap: 8px;
  max-width: 380px;
}
.name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-weight: 500;
}
.history-table tr:focus-within .name {
  white-space: normal;
  overflow-wrap: anywhere;
}
.source-tag {
  font-size: 11.5px;
  font-weight: 500;
  color: var(--zinc-500);
}
.muted {
  color: var(--zinc-500);
  font-size: 12.5px;
}
.err {
  margin-top: 2px;
  overflow-wrap: anywhere;
  font-size: 11.5px;
  color: color-mix(in srgb, var(--danger) 85%, var(--zinc-900));
}
.history-error {
  overflow-wrap: anywhere;
}
@media (max-width: 900px) {
  .compact-meta {
    display: block;
  }
  .history-table :deep(th:nth-child(2)),
  .history-table :deep(td:nth-child(2)),
  .history-table :deep(th:nth-child(4)),
  .history-table :deep(td:nth-child(4)) {
    display: none;
  }
  .history-table :deep(th:nth-child(3)) {
    width: 96px !important;
  }
  .history-table :deep(th:last-child) {
    width: 100px !important;
  }
  .history-table :deep(td) {
    padding-left: 4px;
    padding-right: 4px;
  }
  .history-table :deep(.n-space) {
    gap: 4px !important;
  }
  .history-table :deep(.n-button) {
    font-size: 11px;
  }
  .history-table :deep(.n-button:not([aria-label]) .n-button__icon) {
    display: none;
  }
}
</style>
