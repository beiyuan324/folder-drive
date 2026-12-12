<script setup lang="ts">
import { onDeactivated, ref } from 'vue';
import {
  NButton,
  NDropdown,
  NEmpty,
  NIcon,
  NSpace,
  NTable,
  NTooltip,
  type DropdownOption,
} from 'naive-ui';
import {
  PhDotsThreeVertical as MoreIcon,
  PhEye as EyeIcon,
  PhFolderOpen as FolderOpenIcon,
} from '@phosphor-icons/vue';
import FileIcon from '@/components/FileIcon.vue';
import { formatLocaleDateTime, formatSize } from '@/utils/format';
import type { FileNode } from '@/types';

const menuId = ref<number | null>(null);
onDeactivated(() => { menuId.value = null; });

defineProps<{
  items: FileNode[];
  selectedId: number | null;
  loading: boolean;
  error: string | null;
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
  <n-table class="list-table" :bordered="false" size="small">
    <thead>
      <tr>
        <th style="width: 44px"></th>
        <th>名称</th>
        <th style="width: 110px; text-align: right">大小</th>
        <th style="width: 170px; text-align: right">修改时间</th>
        <th style="width: 110px; text-align: right">操作</th>
      </tr>
    </thead>
    <tbody>
      <tr
        v-for="node in items"
        :key="node.id"
        :class="{ 'row-selected': selectedId === node.id }"
        tabindex="0"
        :aria-selected="selectedId === node.id"
        @keydown.space.self.prevent="emit('select', node)"
        @keydown.enter.self.prevent="emit('open', node)"
        @click="emit('select', node)"
        @dblclick="emit('open', node)"
      >
        <td class="cell-icon">
          <file-icon :name="node.name" :is-dir="node.is_dir" :mime="node.mime" :size="19" />
        </td>
        <td class="cell-name" @click.stop="emit('open', node)">
          <span class="file-name-text" :title="node.name">{{ node.name }}</span>
          <small class="compact-meta">{{ formatLocaleDateTime(node.updated_at) }}</small>
        </td>
        <td class="cell-size tabular-nums">{{ node.is_dir ? '—' : formatSize(node.size) }}</td>
        <td class="cell-muted tabular-nums">
          {{ formatLocaleDateTime(node.updated_at) }}
        </td>
        <td class="cell-actions" @dblclick.stop>
          <n-space size="small" justify="end" align="center">
            <n-tooltip trigger="hover">
              <template #trigger>
                <n-button
                  size="tiny"
                  quaternary
                  circle
                  :aria-label="node.is_dir ? '打开' : '预览'"
                  @click.stop="emit('open', node)"
                >
                  <template #icon>
                    <n-icon :component="node.is_dir ? FolderOpenIcon : EyeIcon" />
                  </template>
                </n-button>
              </template>
              {{ node.is_dir ? '进入' : '预览' }}
            </n-tooltip>
            <n-dropdown
              trigger="click"
              :options="actionOptions"
              :show="menuId === node.id"
              @update:show="(open) => menuId = open ? node.id : null"
              @select="(key: string) => emit('action', key, node)"
            >
              <n-button size="tiny" quaternary circle aria-label="更多操作" @keydown.tab="menuId = null" @click.stop>
                <template #icon><n-icon :component="MoreIcon" /></template>
              </n-button>
            </n-dropdown>
          </n-space>
        </td>
      </tr>
    </tbody>
  </n-table>
  <div v-if="!loading && !error && !items.length" class="empty-box">
    <n-empty :description="emptyDescription" />
  </div>
</template>

<style scoped>
.list-table {
  --n-th-color: transparent;
}
.list-table tbody tr {
  cursor: pointer;
  transition: background 0.1s ease;
}
.list-table tr:focus-visible {
  outline-offset: -3px;
}
.list-table tr:hover td {
  background: var(--hover);
}
.list-table tr.row-selected td {
  background: var(--selection);
  color: var(--zinc-900);
}
.list-table td {
  border-bottom: 1px solid var(--line);
  padding: 12px 10px;
  transition: background 0.12s ease;
}
.list-table th {
  border-bottom: 1px solid var(--line);
  padding: 10px;
  color: var(--zinc-500);
  font-weight: 550;
  font-size: 12px;
}
.cell-icon {
  text-align: center;
}
.cell-name {
  font-weight: 500;
}
.file-name-text {
  display: block;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  cursor: pointer;
  transition: color 0.12s ease;
}
.list-table tr:focus-visible .file-name-text {
  white-space: normal;
  overflow-wrap: anywhere;
}
.file-name-text:hover {
  color: var(--accent);
}
.cell-size {
  text-align: right;
  color: var(--zinc-600);
  font-size: 13px;
}
.cell-muted {
  text-align: right;
  color: var(--zinc-500);
  font-size: 12.5px;
}
.cell-actions {
  text-align: right;
}
@media (max-width: 800px) {
  .compact-meta {
    display: block;
  }
  .list-table th:nth-child(4),
  .list-table td:nth-child(4) {
    display: none;
  }
  .list-table th:nth-child(3) {
    width: 64px !important;
  }
  .list-table th:nth-child(5) {
    width: 68px !important;
  }
  .list-table td {
    padding: 10px 4px;
  }
  .list-table th:first-child {
    width: 28px !important;
  }
  .cell-actions :deep(.n-space) {
    gap: 0 !important;
  }
}
</style>
