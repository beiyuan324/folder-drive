<script setup lang="ts">
import { onDeactivated, ref, watch } from 'vue';
import { NBreadcrumb, NBreadcrumbItem, NButton, NIcon, NPopover, NSpin } from 'naive-ui';
import { PhFolderSimple as FolderIcon } from '@phosphor-icons/vue';
import { api } from '@/api';
import { getErrorMessage } from '@/utils/format';
import { vFollowPath } from '@/utils/followPath';
import type { DownloadDestination, FileNode } from '@/types';

const props = defineProps<{ disabled?: boolean }>();
const destination = defineModel<DownloadDestination | null>({ required: true });

const rootLabel = '网盘根目录';
const show = ref(false);
const browser = ref<HTMLDivElement | null>(null);
const popover = ref<InstanceType<typeof NPopover> | null>(null);
const breadcrumbs = ref<FileNode[]>([]);
const folders = ref<FileNode[]>([]);
const loading = ref(false);
const error = ref('');
let request = 0;

async function browse(path: FileNode[]) {
  const version = ++request;
  browser.value?.focus({ preventScroll: true });
  breadcrumbs.value = path;
  folders.value = [];
  error.value = '';
  loading.value = true;
  try {
    const entries = await api.listFiles(path.at(-1)?.id ?? null);
    if (version === request) folders.value = entries.filter((entry) => entry.is_dir);
  } catch (e) {
    if (version === request) error.value = getErrorMessage(e, '读取目录失败');
  } finally {
    if (version === request) loading.value = false;
  }
}

watch(loading, () => {
  if (show.value) popover.value?.syncPosition();
}, { flush: 'post' });

function toggle(open: boolean) {
  show.value = open;
  if (open) void browse([]);
  else request++;
}

onDeactivated(() => {
  if (show.value) toggle(false);
});

watch(() => props.disabled, (disabled) => {
  if (disabled && show.value) toggle(false);
});

function selectCurrent() {
  const folder = breadcrumbs.value.at(-1);
  destination.value = folder
    ? { id: folder.id, label: breadcrumbs.value.map((entry) => entry.name).join(' / ') }
    : null;
  toggle(false);
}
</script>

<template>
  <n-popover ref="popover" :show="show" trigger="click" internal-trap-focus placement="bottom-start" @update:show="toggle">
    <template #trigger>
      <n-button secondary class="directory-trigger" :disabled="disabled" :title="destination?.label ?? rootLabel">
        <template #icon><n-icon :component="FolderIcon" /></template>
        <span class="destination-label">下载到 {{ destination?.label ?? rootLabel }}</span>
      </n-button>
    </template>

    <div ref="browser" class="directory-browser" tabindex="-1" role="dialog" aria-modal="true" aria-label="选择下载目录">
      <n-breadcrumb v-follow-path="breadcrumbs">
        <n-breadcrumb-item>
          <n-button v-if="breadcrumbs.length" text @click="browse([])">{{ rootLabel }}</n-button>
          <span v-else>{{ rootLabel }}</span>
        </n-breadcrumb-item>
        <n-breadcrumb-item
          v-for="(folder, index) in breadcrumbs"
          :key="folder.id"
        >
          <n-button v-if="index < breadcrumbs.length - 1" text @click="browse(breadcrumbs.slice(0, index + 1))">
            {{ folder.name }}
          </n-button>
          <span v-else>{{ folder.name }}</span>
        </n-breadcrumb-item>
      </n-breadcrumb>

      <div class="directory-list" aria-live="polite">
        <n-spin v-if="loading" size="small" />
        <div v-else-if="error" class="directory-status" role="alert">{{ error }}</div>
        <div v-else-if="!folders.length" class="directory-status">没有子文件夹</div>
        <n-button
          v-for="folder in folders"
          :key="folder.id"
          text
          class="directory-entry"
          @focus="($event.target as HTMLElement).scrollIntoView({ block: 'nearest', inline: 'nearest' })"
          @click="browse([...breadcrumbs, folder])"
        >
          <template #icon><n-icon :component="FolderIcon" /></template>
          <span class="destination-label" :title="folder.name">{{ folder.name }}</span>
        </n-button>
      </div>

      <n-button
        size="small"
        type="primary"
        :disabled="breadcrumbs.length > 0 && (loading || !!error)"
        @click="selectCurrent"
      >
        选择当前目录
      </n-button>
    </div>
  </n-popover>
</template>

<style scoped>
.destination-label {
  max-width: 245px;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}
.directory-browser {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  width: min(290px, calc(100vw - 88px));
  max-height: calc(50dvh - 56px);
  overflow: auto;
  overflow-wrap: anywhere;
}
.directory-browser:focus-visible {
  outline-offset: -2px;
}
.directory-browser :deep(.n-breadcrumb) {
  flex-shrink: 0;
}
.directory-list {
  width: 100%;
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 10px;
  min-height: 32px;
  max-height: 210px;
  overflow: auto;
  margin: 12px 0;
}
.directory-status {
  color: var(--zinc-500);
}
.directory-trigger,
.directory-entry {
  max-width: 100%;
}
.directory-trigger:focus-visible {
  min-height: var(--n-height);
  height: auto;
}
.directory-entry:focus-visible {
  outline-offset: -2px;
}
.directory-trigger:focus-visible .destination-label,
.directory-entry:focus-visible .destination-label {
  white-space: normal;
  overflow-wrap: anywhere;
  line-height: 1.5;
}
</style>
