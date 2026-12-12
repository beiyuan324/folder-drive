<script setup lang="ts">
import { onDeactivated, ref } from 'vue';
import { NButton, NDropdown, NEmpty, NIcon, NTooltip, type DropdownOption } from 'naive-ui';
import {
  PhDotsThreeVertical as MoreIcon,
  PhEye as EyeIcon,
  PhFolderOpen as FolderOpenIcon,
  PhFolderSimple as FolderIcon,
} from '@phosphor-icons/vue';
import FileThumbnail from '@/components/FileThumbnail.vue';
import { formatSize } from '@/utils/format';
import type { FileNode } from '@/types';

const menuId = ref<number | null>(null);
onDeactivated(() => { menuId.value = null; });

defineProps<{
  items: FileNode[];
  selectedId: number | null;
  loading: boolean;
  emptyDescription: string;
  actionOptions: DropdownOption[];
}>();

const emit = defineEmits<{
  select: [node: FileNode];
  open: [node: FileNode];
  action: [key: string, node: FileNode];
}>();
</script>

<template>
  <div class="grid-view">
    <div
      v-for="node in items"
      :key="node.id"
      class="grid-item"
      :class="{ selected: selectedId === node.id }"
      tabindex="0"
      role="button"
      :aria-label="node.name"
      :aria-pressed="selectedId === node.id"
      @click="emit('select', node)"
      @dblclick="emit('open', node)"
      @keydown.enter.self.prevent="emit('open', node)"
      @keydown.space.self.prevent="emit('select', node)"
    >
      <div class="grid-icon">
        <file-thumbnail :node="node" />
      </div>
      <div class="grid-name" :title="node.name" @click.stop="emit('open', node)">
        {{ node.name }}
      </div>
      <div v-if="!node.is_dir" class="grid-meta tabular-nums">
        {{ formatSize(node.size) }}
      </div>
      <div class="grid-actions" @click.stop @dblclick.stop>
        <n-tooltip trigger="hover">
          <template #trigger>
            <n-button
              quaternary
              circle
              size="tiny"
              class="grid-action-btn"
              :aria-label="node.is_dir ? '打开' : '预览'"
              @click="emit('open', node)"
            >
              <template #icon>
                <n-icon :component="node.is_dir ? FolderOpenIcon : EyeIcon" size="14" />
              </template>
            </n-button>
          </template>
          {{ node.is_dir ? '打开' : '预览' }}
        </n-tooltip>
        <n-dropdown
          trigger="click"
          :options="actionOptions"
          :show="menuId === node.id"
          @update:show="(open) => menuId = open ? node.id : null"
          @select="(key: string) => emit('action', key, node)"
        >
          <n-button quaternary circle size="tiny" class="grid-action-btn" aria-label="更多操作" @keydown.tab="menuId = null">
            <template #icon><n-icon :component="MoreIcon" size="14" /></template>
          </n-button>
        </n-dropdown>
      </div>
    </div>
    <div v-if="!loading && !items.length" class="empty-box">
      <n-empty :description="emptyDescription">
        <template #icon><n-icon :component="FolderIcon" size="54" color="var(--zinc-300)" /></template>
      </n-empty>
    </div>
  </div>
</template>

<style scoped>
.grid-view {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(138px, 1fr));
  gap: 20px 16px;
}
.grid-item {
  position: relative;
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 8px;
  padding: 32px 10px 12px;
  min-width: 0;
  min-height: 168px;
  background: var(--surface);
  border: 1px solid var(--grid-item-border);
  border-radius: var(--radius-card);
  cursor: pointer;
  user-select: none;
  transition: background 0.15s ease, border-color 0.15s ease;
}
.grid-item:hover {
  background: var(--hover);
  border-color: var(--zinc-300);
}
.grid-item.selected {
  border-color: var(--accent);
  background: var(--selection);
  box-shadow: 0 0 0 1px var(--accent);
}
.grid-icon {
  display: flex;
  align-items: center;
  justify-content: center;
  height: 88px;
}
.grid-name {
  width: 100%;
  text-align: center;
  font-size: 12px;
  font-weight: 500;
  line-height: 1.5;
  display: -webkit-box;
  -webkit-line-clamp: 2;
  -webkit-box-orient: vertical;
  overflow: hidden;
  text-overflow: ellipsis;
  word-break: break-all;
  height: 36px;
}
.grid-item:focus-visible .grid-name {
  display: block;
  height: auto;
  min-height: 36px;
}
.grid-meta {
  font-size: 10px;
  color: var(--zinc-500);
}
.grid-actions {
  position: absolute;
  top: 6px;
  right: 6px;
  display: flex;
  gap: 2px;
  opacity: 0;
  transition: opacity 0.12s ease;
}
.grid-item:hover .grid-actions,
.grid-item.selected .grid-actions,
.grid-item:focus-within .grid-actions {
  opacity: 1;
}
.grid-action-btn {
  background: var(--zinc-100);
  box-shadow: 0 1px 3px rgba(0, 0, 0, 0.1);
}
.empty-box {
  grid-column: 1 / -1;
}
@media (max-width: 680px) {
  .grid-view {
    grid-template-columns: repeat(auto-fill, minmax(128px, 1fr));
    gap: 12px 6px;
  }
}
@media (max-width: 680px), (hover: none) {
  .grid-actions {
    opacity: 1;
  }
}
</style>
