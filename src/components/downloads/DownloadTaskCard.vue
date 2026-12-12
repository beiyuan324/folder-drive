<script setup lang="ts">
import { onBeforeUnmount, ref, type Component } from 'vue';
import { NButton, NIcon, NProgress, NSpin, NTag, NTooltip } from 'naive-ui';
import {
  PhArrowDown as ArrowDownIcon,
  PhCheckCircle as CheckIcon,
  PhClockClockwise as ClockIcon,
  PhHourglass as HourglassIcon,
  PhKey as KeyIcon,
  PhPause as PauseIcon,
  PhPlay as PlayIcon,
  PhTrash as TrashIcon,
  PhWarningCircle as WarnIcon,
} from '@phosphor-icons/vue';
import {
  DESTINATION_MISSING_NOTICE,
  TASK_STATUS_META,
  getTaskDownloadedBytes,
  getTaskEta,
  getTaskRemainingText,
  getTaskTitle,
  getTaskTotalBytes,
  isTaskFinishing,
} from '@/domain/tasks';
import { formatSize, formatSpeed } from '@/utils/format';
import type { TaskItem, TaskStatus } from '@/types';

defineProps<{
  task: TaskItem;
}>();

const emit = defineEmits<{
  togglePause: [task: TaskItem];
  delete: [task: TaskItem];
  goSettings: [];
  focusRemoved: [];
}>();

const card = ref<HTMLElement | null>(null);
onBeforeUnmount(() => {
  if (card.value?.contains(document.activeElement)) emit('focusRemoved');
});

const STATUS_ICONS: Partial<Record<TaskStatus, Component>> = {
  queued: ClockIcon,
  running: ArrowDownIcon,
  paused: PauseIcon,
  done: CheckIcon,
  error: WarnIcon,
  cookie_expired: KeyIcon,
};

function iconColor(status: TaskStatus): string | undefined {
  if (status === 'done') return 'var(--success)';
  if (status === 'error') return 'var(--danger)';
  if (status === 'cookie_expired') return 'var(--warning)';
  return undefined;
}
</script>

<template>
  <div ref="card" class="task-item">
    <div class="task-icon" :class="`icon-${task.status}`">
      <n-icon
        :component="STATUS_ICONS[task.status] || ClockIcon"
        size="20"
        :color="iconColor(task.status)"
      />
    </div>
    <div class="task-main">
      <div class="task-name" :title="getTaskTitle(task)">
        {{ getTaskTitle(task) }}
      </div>

      <!-- 详细状态与速度信息 -->
      <div class="task-sub">
        <n-tag size="small" :type="TASK_STATUS_META[task.status]?.tagType" :bordered="false">
          {{ TASK_STATUS_META[task.status]?.label || task.status }}
        </n-tag>
        <span v-if="task.status === 'running' && isTaskFinishing(task)" class="task-finishing">
          <n-icon :component="HourglassIcon" size="13" />
          正在合并收尾 · 剩余约 {{ getTaskRemainingText(task) }}
        </span>
        <span v-else-if="task.status === 'running'" class="task-speed-box">
          <span class="task-speed tabular-nums">{{ formatSpeed(task.speed) }}</span>
          <span v-if="getTaskEta(task)" class="task-eta tabular-nums">
            · 约剩 {{ getTaskEta(task) }}
          </span>
        </span>
        <span v-else-if="task.error && (task.status === 'error' || (task.status === 'queued' && !task.gopeed_id))" :title="task.error">
          {{ task.error }}
        </span>
        <span v-else-if="task.status === 'queued' && !task.gopeed_id">正在确认下载任务</span>
        <span v-else-if="task.metadata?.destinationMissing">{{ DESTINATION_MISSING_NOTICE }}</span>
      </div>

      <!-- Cookie 失效特别引导条 -->
      <div v-if="task.status === 'cookie_expired'" class="cookie-expired-banner">
        <div class="cookie-banner-text">
          <n-icon :component="KeyIcon" size="15" color="var(--warning)" />
          <span>UC 登录已失效</span>
        </div>
        <n-button size="tiny" type="warning" secondary @click="emit('goSettings')">更新凭据</n-button>
      </div>

      <!-- 进度条与数值 -->
      <div v-if="task.status === 'running' && !getTaskTotalBytes(task)" class="task-sub">
        <n-spin :size="14" /> 总大小未知
      </div>
      <template v-else-if="task.status !== 'done'">
        <div class="progress-info-row">
          <span class="progress-pct tabular-nums">{{ task.progress.toFixed(1) }}%</span>
          <span v-if="getTaskTotalBytes(task) > 0" class="progress-bytes tabular-nums">
            {{ formatSize(getTaskDownloadedBytes(task)) }} / {{ formatSize(getTaskTotalBytes(task)) }}
          </span>
        </div>
        <n-progress
          :percentage="task.progress"
          :show-indicator="false"
          :height="5"
          :border-radius="3"
          class="task-progress"
          :status="
            task.status === 'error'
              ? 'error'
              : task.status === 'cookie_expired'
                ? 'warning'
                : 'default'
          "
        />
      </template>
      <div v-else-if="getTaskTotalBytes(task) > 0" class="done-size tabular-nums">
        {{ formatSize(getTaskTotalBytes(task)) }}
      </div>
    </div>

    <div class="task-actions">
      <n-tooltip trigger="hover">
        <template #trigger>
          <n-button
            size="small"
            quaternary
            circle
            :disabled="
              task.status === 'done' || task.status === 'error' || task.status === 'cookie_expired' || !task.gopeed_id
            "
            :aria-label="task.status === 'paused' ? '继续下载' : '暂停下载'"
            @click="emit('togglePause', task)"
          >
            <template #icon>
              <n-icon :component="task.status === 'paused' ? PlayIcon : PauseIcon" />
            </template>
          </n-button>
        </template>
        {{ task.status === 'paused' ? '继续下载' : '暂停下载' }}
      </n-tooltip>
      <n-tooltip trigger="hover">
        <template #trigger>
          <n-button
            size="small"
            quaternary
            circle
            type="error"
            aria-label="删除任务"
            @click="emit('delete', task)"
          >
            <template #icon><n-icon :component="TrashIcon" /></template>
          </n-button>
        </template>
        删除任务记录
      </n-tooltip>
    </div>
  </div>
</template>

<style scoped>
.task-item {
  display: flex;
  align-items: flex-start;
  gap: 16px;
  padding: 20px 0;
  border-bottom: 1px solid var(--line);
}
.task-icon {
  flex-shrink: 0;
  display: flex;
  align-items: center;
  justify-content: center;
  width: 40px;
  height: 40px;
  border-radius: 8px;
  background: var(--zinc-100);
  color: var(--zinc-500);
  margin-top: 2px;
  border: 1px solid var(--zinc-200);
}
.task-icon.icon-running {
  background: color-mix(in srgb, var(--accent) 12%, transparent);
  border-color: color-mix(in srgb, var(--accent) 25%, transparent);
  color: var(--accent);
}
.task-icon.icon-done {
  background: color-mix(in srgb, var(--success) 8%, transparent);
  border-color: color-mix(in srgb, var(--success) 15%, transparent);
}
.task-icon.icon-error {
  background: color-mix(in srgb, var(--danger) 10%, transparent);
  border-color: color-mix(in srgb, var(--danger) 20%, transparent);
}
.task-icon.icon-cookie_expired {
  background: color-mix(in srgb, var(--warning) 12%, transparent);
  border-color: color-mix(in srgb, var(--warning) 25%, transparent);
}
.task-main {
  flex: 1;
  min-width: 0;
}
.task-name {
  font-size: 14px;
  font-weight: 600;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.task-item:focus-within .task-name {
  white-space: normal;
  overflow-wrap: anywhere;
}
.task-sub {
  display: flex;
  overflow-wrap: anywhere;
  align-items: center;
  gap: 8px;
  margin-top: 6px;
  font-size: 12px;
  color: var(--zinc-500);
  flex-wrap: wrap;
}
.task-speed-box {
  display: inline-flex;
  align-items: center;
  color: var(--accent);
  font-weight: 500;
}
.task-speed {
  font-weight: 600;
}
.task-eta {
  color: var(--zinc-500);
  font-weight: 400;
  margin-left: 4px;
}
.task-finishing {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  color: var(--accent);
  font-weight: 500;
}
.cookie-expired-banner {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  margin-top: 8px;
  padding: 8px 12px;
  background: color-mix(in srgb, var(--warning) 10%, transparent);
  border: 1px solid color-mix(in srgb, var(--warning) 25%, transparent);
  border-radius: var(--radius-control);
  font-size: 12.5px;
  color: var(--zinc-800);
}
.cookie-banner-text {
  display: flex;
  align-items: center;
  gap: 6px;
}
.progress-info-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  margin-top: 10px;
  font-size: 12px;
}
.progress-pct {
  font-weight: 600;
  color: var(--accent);
}
.progress-bytes {
  color: var(--zinc-500);
}
.task-progress {
  margin-top: 4px;
}
.done-size {
  margin-top: 8px;
  font-size: 12px;
  color: var(--zinc-500);
}
.task-actions {
  display: flex;
  gap: 4px;
  flex-shrink: 0;
  align-items: center;
}
@media (max-width: 680px) {
  .task-item {
    gap: 10px;
    padding: 18px 0;
  }
  .task-icon {
    width: 32px;
    height: 32px;
  }
  .task-actions {
    gap: 0;
    flex-direction: column;
  }
  .cookie-expired-banner {
    flex-wrap: wrap;
  }
}
</style>
