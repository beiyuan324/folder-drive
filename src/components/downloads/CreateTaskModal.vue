<script setup lang="ts">
import { ref, watch } from 'vue';
import {
  NButton,
  NIcon,
  NInput,
  NModal,
  NRadioButton,
  NRadioGroup,
  NSpace,
  useMessage,
} from 'naive-ui';
import {
  PhLink as LinkIcon,
  PhMagnet as MagnetIcon,
  PhMagnetStraight as TorrentIcon,
} from '@phosphor-icons/vue';
import { formatSize } from '@/utils/format';
import type { DownloadDestination, TaskSource } from '@/types';
import DownloadDirectoryPicker from './DownloadDirectoryPicker.vue';

const props = defineProps<{
  show: boolean;
  creating: boolean;
}>();

const emit = defineEmits<{
  'update:show': [value: boolean];
  submit: [payload: { source: TaskSource; url: string; file: File | null; destinationId?: number }];
}>();

const message = useMessage();
const source = ref<TaskSource>('url');
const url = ref('');
const torrentFile = ref<File | null>(null);
const destination = ref<DownloadDestination | null>(null);

watch(
  () => props.show,
  (open) => {
    if (!open) {
      url.value = '';
      torrentFile.value = null;
      destination.value = null;
    }
  },
);

function submitForm() {
  if (props.creating) return;
  if ((source.value === 'url' || source.value === 'magnet') && !url.value.trim()) {
    message.warning('请输入下载链接');
    return;
  }
  if (source.value === 'torrent' && !torrentFile.value) {
    message.warning('请选择 torrent 文件');
    return;
  }
  emit('submit', {
    source: source.value,
    url: url.value.trim(),
    file: torrentFile.value,
    destinationId: destination.value?.id,
  });
}
</script>

<template>
  <n-modal
    :show="show"
    preset="card"
    title="新建任务"
    :style="{ width: '520px' }"
    @update:show="(v) => emit('update:show', v)"
  >
    <div class="source-segmented">
      <n-radio-group v-model:value="source" :disabled="creating" size="medium" class="source-group">
        <n-radio-button value="url">
          <n-icon :component="LinkIcon" /><span>普通链接</span>
        </n-radio-button>
        <n-radio-button value="magnet">
          <n-icon :component="MagnetIcon" /><span>磁力链接</span>
        </n-radio-button>
        <n-radio-button value="torrent">
          <n-icon :component="TorrentIcon" /><span>种子文件</span>
        </n-radio-button>
      </n-radio-group>
    </div>

    <template v-if="source === 'url' || source === 'magnet'">
      <n-input
        v-model:value="url"
        :readonly="creating"
        :placeholder="
          source === 'url' ? '粘贴 HTTP / HTTPS 下载链接' : '粘贴 magnet: 磁力链接'
        "
        :input-props="{ 'aria-label': source === 'url' ? '下载链接' : '磁力链接' }"
        autofocus
        @keydown.enter="submitForm"
      />
    </template>

    <template v-else>
      <label class="torrent-picker" :class="{ active: torrentFile, disabled: creating }">
        <input
          type="file"
          :disabled="creating"
          aria-label="选择种子文件"
          accept=".torrent"
          class="torrent-input"
          @change="(e: Event) => (torrentFile = (e.target as HTMLInputElement).files?.[0] || null)"
        />
        <template v-if="torrentFile">
          <div class="torrent-selected">
            <n-icon :component="TorrentIcon" size="32" color="var(--accent)" />
            <span class="torrent-name">{{ torrentFile.name }}</span>
            <span class="torrent-size tabular-nums">{{ formatSize(torrentFile.size) }}</span>
          </div>
        </template>
        <template v-else>
          <n-icon :component="TorrentIcon" size="32" />
          <span class="torrent-hint">选择种子文件</span>
        </template>
      </label>
    </template>

    <div class="destination-field">
      <download-directory-picker v-model="destination" :disabled="creating" />
    </div>

    <template #footer>
      <n-space justify="end">
        <n-button @click="emit('update:show', false)">{{ creating ? '后台创建' : '取消' }}</n-button>
        <n-button type="primary" :loading="creating" @click="submitForm">创建下载</n-button>
      </n-space>
    </template>
  </n-modal>
</template>

<style scoped>
.source-segmented {
  margin-bottom: 16px;
}
.source-group {
  width: 100%;
  display: flex;
}
.source-group :deep(.n-radio-button) {
  flex: 1;
  text-align: center;
}
.source-group :deep(.n-radio__label) {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 6px;
  white-space: nowrap;
}
.destination-field {
  margin-top: 12px;
}
.torrent-picker {
  position: relative;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 10px;
  padding: 32px 20px;
  border: 2px dashed var(--zinc-300);
  border-radius: var(--radius-panel);
  background: var(--zinc-100);
  color: var(--zinc-600);
  cursor: pointer;
  transition: all 0.15s ease;
}
.torrent-picker.disabled,
.torrent-input:disabled {
  cursor: not-allowed;
}
.torrent-picker:not(.disabled):hover,
.torrent-picker.active:not(.disabled) {
  border-color: var(--accent);
  background: color-mix(in srgb, var(--accent) 5%, var(--zinc-100));
  color: var(--accent);
}
.torrent-selected {
  max-width: 100%;
  overflow-wrap: anywhere;
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 4px;
}
.torrent-name {
  font-size: 13.5px;
  font-weight: 600;
  color: var(--zinc-900);
}
.torrent-size {
  font-size: 12px;
  color: var(--zinc-600);
}
.torrent-hint {
  font-size: 13px;
}
.torrent-input {
  position: absolute;
  inset: 0;
  width: 100%;
  height: 100%;
  opacity: 0;
  cursor: pointer;
}
.torrent-picker:focus-within {
  outline: 2px solid var(--accent);
  outline-offset: 2px;
}
@media (max-width: 680px) {
  .source-group :deep(.n-radio-button) {
    padding: 0 6px;
    font-size: 12px;
  }
}
@media (max-width: 360px) {
  .source-group :deep(.n-icon) {
    display: none;
  }
}
</style>
