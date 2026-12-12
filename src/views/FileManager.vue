<script setup lang="ts">
import { computed, nextTick, onActivated, onDeactivated, ref, watch } from 'vue';
import { NAlert, NButton, NDropdown, NIcon, NSpin, NTooltip, useDialog, useMessage } from 'naive-ui';
import {
  PhArrowClockwise as RefreshIcon,
  PhCaretDown as CaretDownIcon,
  PhCaretRight as CaretRightIcon,
  PhCloudArrowUp as CloudArrowUpIcon,
  PhFolderPlus as FolderPlusIcon,
  PhGridFour as GridIcon,
  PhHouse as HouseIcon,
  PhList as ListIcon,
  PhSortAscending as SortIcon,
  PhUploadSimple as UploadIcon,
} from '@phosphor-icons/vue';
import { useFilesStore } from '@/stores/files';
import { api } from '@/api';
import { STORAGE_KEYS } from '@/constants';
import {
  FILE_CATEGORIES,
  FILE_SORT_OPTIONS,
  filterAndSortFiles,
  pruneMoveTree,
} from '@/domain/files';
import { revealInFolder } from '@/services/desktop';
import { formatSize, getErrorMessage } from '@/utils/format';
import { vFollowPath } from '@/utils/followPath';
import FileActionModals from '@/components/files/FileActionModals.vue';
import FileGridView from '@/components/files/FileGridView.vue';
import FileListView from '@/components/files/FileListView.vue';
import FilePreviewModal from '@/components/files/FilePreviewModal.vue';
import FileUploadModal from '@/components/files/FileUploadModal.vue';
import type { FileCategory, FileNode, FileSortBy, MoveTreeOption, ViewMode } from '@/types';

const files = useFilesStore();
const message = useMessage();
const dialog = useDialog();

const viewMode = ref<ViewMode>((localStorage.getItem(STORAGE_KEYS.fileViewMode) as ViewMode) || 'grid');
watch(viewMode, (v) => localStorage.setItem(STORAGE_KEYS.fileViewMode, v));

const selectedId = ref<number | null>(null);
const category = ref<FileCategory>('all');
const sortBy = ref<FileSortBy>('name');
const categories = FILE_CATEGORIES;
const sortOptions = [...FILE_SORT_OPTIONS];
const sortOpen = ref(false);
const visibleItems = computed(() => filterAndSortFiles(files.items, category.value, sortBy.value));
const currentTitle = computed(() => files.breadcrumbs.at(-1)?.name || '我的文件');
const totalSize = computed(() =>
  visibleItems.value.reduce((total, node) => total + (node.is_dir ? 0 : node.size), 0),
);
const emptyDescription = computed(() =>
  category.value === 'all' ? '还没有文件' : '没有此类型的文件',
);

const filePage = ref<HTMLElement | null>(null);
const directoryTitle = ref<HTMLElement | null>(null);
watch(
  () => files.currentDir,
  () => {
    selectedId.value = null;
    category.value = 'all';
    filePage.value?.parentElement?.scrollTo(0, 0);
    directoryTitle.value?.focus({ preventScroll: true });
  },
);
watch(() => files.searchTarget, async (target) => {
  if (!target) return;
  files.searchTarget = null;
  category.value = 'all';
  selectedId.value = target.is_dir ? null : target.id;
  await nextTick();
  if (target.is_dir) {
    directoryTitle.value?.focus();
    return;
  }
  const match = filePage.value?.querySelector<HTMLElement>('.row-selected, .grid-item.selected');
  if (match) match.focus();
  else {
    selectedId.value = null;
    message.warning('当前目录中已找不到该文件');
  }
});
watch(
  () => files.items,
  (items) => {
    if (selectedId.value !== null && !items.some((node) => node.id === selectedId.value)) {
      selectedId.value = null;
    }
  },
);

const fileActionOptions = computed(() => [
  { label: '打开所在目录', key: 'reveal' },
  { label: '重命名', key: 'rename', disabled: submitting.value },
  { label: '移动', key: 'move', disabled: submitting.value },
  { label: '删除', key: 'delete' },
]);

function selectNode(node: FileNode) {
  selectedId.value = node.id;
}

function goRoot() {
  selectedId.value = null;
  files.enterDir(null);
}

// 新建目录、重命名与移动
const showNewDir = ref(false);
const submitting = ref(false);
const showRename = ref(false);
const renameTarget = ref<FileNode | null>(null);
const showMove = ref(false);
const moveTarget = ref<FileNode | null>(null);
const treeOptions = ref<MoveTreeOption[]>([]);

async function confirmNewDir(rawName: string) {
  if (submitting.value) return;
  const name = rawName.trim();
  if (!name) return message.warning('请输入目录名');
  submitting.value = true;
  try {
    await files.createDir(name);
    showNewDir.value = false;
  } catch (e) {
    message.error(getErrorMessage(e, '新建目录失败'));
  } finally {
    submitting.value = false;
  }
}

function openRename(node: FileNode) {
  renameTarget.value = node;
  showRename.value = true;
}

async function confirmRename(rawName: string) {
  const name = rawName.trim();
  if (!name) return message.warning('请输入新名称');
  if (submitting.value || !renameTarget.value) return;
  submitting.value = true;
  try {
    await files.rename(renameTarget.value.id, name);
    showRename.value = false;
  } catch (e) {
    message.error(getErrorMessage(e, '重命名失败'));
  } finally {
    submitting.value = false;
  }
}

let dialogRequest = 0;
async function openMove(node: FileNode) {
  const request = ++dialogRequest;
  try {
    const tree = await api.tree();
    if (request !== dialogRequest) return;
    moveTarget.value = node;
    treeOptions.value = pruneMoveTree(tree, node.id);
    showMove.value = true;
  } catch (e) {
    if (request === dialogRequest) message.error(getErrorMessage(e, '加载目录树失败'));
  }
}

async function confirmMove(parentId: number | null) {
  if (submitting.value || !moveTarget.value) return;
  submitting.value = true;
  try {
    await files.move(moveTarget.value.id, parentId);
    showMove.value = false;
  } catch (e) {
    message.error(getErrorMessage(e, '移动失败'));
  } finally {
    submitting.value = false;
  }
}

function restoreFileFocus(node: FileNode | null) {
  if (node && !visibleItems.value.some((item) => item.id === node.id)) directoryTitle.value?.focus();
}

function confirmDelete(node: FileNode) {
  dialog.warning({
    title: '删除确认',
    onAfterLeave: () => restoreFileFocus(node),
    content: node.is_dir
      ? `将删除目录「${node.name}」及其全部内容，优先移入回收站，失败时永久删除。`
      : `将删除文件「${node.name}」，优先移入回收站，失败时永久删除。`,
    positiveText: '删除',
    negativeText: '取消',
    onPositiveClick: async () => {
      try {
        await files.remove(node.id);
        message.success('已删除');
      } catch (e) {
        message.error(getErrorMessage(e, '删除失败'));
        return false;
      }
    },
  });
}

// 预览与打开
const previewNode = ref<FileNode | null>(null);
const previewUrl = ref('');

async function openPreview(node: FileNode) {
  const request = ++dialogRequest;
  try {
    const url = await api.downloadUrl(node.id, true);
    if (request !== dialogRequest) return;
    previewUrl.value = url;
    previewNode.value = node;
  } catch (e) {
    if (request === dialogRequest) message.error(getErrorMessage(e, '加载预览失败'));
  }
}

function closePreview() {
  previewNode.value = null;
  previewUrl.value = '';
}

async function reveal(node: FileNode) {
  const ok = await revealInFolder(node.path);
  if (!ok) message.info('当前环境不支持打开系统文件管理器，请手动访问目录');
}

function openNode(node: FileNode) {
  if (node.is_dir) {
    selectedId.value = null;
    files.enterDir(node.id);
  } else {
    openPreview(node);
  }
}

function handleFileAction(key: string, node: FileNode) {
  if (key === 'reveal') return reveal(node);
  if (key === 'rename') return openRename(node);
  if (key === 'move') return openMove(node);
  return confirmDelete(node);
}

// 统一上传逻辑（页面拖拽 / 弹窗拖拽 / 文件选择共用）
const dragDepth = ref(0);
watch(() => files.uploading && !files.showUpload, (show, _, onCleanup) => {
  if (!show) return;
  const notice = message.loading('正在上传文件…', { duration: 0 });
  onCleanup(() => notice.destroy());
});

async function handleUpload(selected: File[], closeModal = false) {
  if (!selected.length) return;
  try {
    await files.upload(selected);
    message.success(`已上传 ${selected.length} 个文件`);
    if (closeModal && !files.uploading) files.showUpload = false;
  } catch (e) {
    message.error(getErrorMessage(e, '上传失败'));
  }
}

function onDrop(e: DragEvent) {
  dragDepth.value = 0;
  const list = e.dataTransfer?.files;
  if (list && list.length) void handleUpload(Array.from(list));
}

onActivated(() => files.refresh());
onDeactivated(() => {
  dialogRequest++;
  sortOpen.value = false;
  files.showUpload = false;
  showNewDir.value = false;
  showRename.value = false;
  showMove.value = false;
  closePreview();
  dragDepth.value = 0;
});
</script>

<template>
  <div
    ref="filePage"
    class="file-page"
    @dragenter.prevent="$event.dataTransfer?.types.includes('Files') && dragDepth++"
    @dragover.prevent
    @dragleave.prevent="$event.dataTransfer?.types.includes('Files') && dragDepth--"
    @drop.prevent="onDrop"
  >
    <div class="page-head">
      <h1 ref="directoryTitle" class="page-title" tabindex="-1">{{ currentTitle }}</h1>
      <n-button type="primary" :loading="files.uploading" @click="files.showUpload = true">
        <template #icon><n-icon :component="UploadIcon" /></template>上传文件
      </n-button>
    </div>

    <div class="file-categories" role="group" aria-label="文件类型">
      <button
        v-for="item in categories"
        :key="item.key"
        :aria-pressed="category === item.key"
        :class="{ active: category === item.key }"
        @click="
          category = item.key;
          selectedId = null;
        "
      >
        {{ item.label }}
      </button>
    </div>

    <!-- 工具条 -->
    <div class="toolbar">
      <div v-if="files.currentDir !== null" class="toolbar-left">
        <nav v-follow-path="files.breadcrumbs.at(-1)?.id" class="path-bar" aria-label="文件路径">
          <button
            class="path-btn root-btn"
            :class="{ active: files.currentDir == null }"
            aria-label="网盘根目录"
            @click="goRoot"
          >
            <n-icon :component="HouseIcon" size="15" />
            <span>我的文件</span>
          </button>
          <template v-for="(b, i) in files.breadcrumbs" :key="b.id">
            <n-icon :component="CaretRightIcon" size="13" class="path-sep" />
            <button
              class="path-btn"
              :class="{ active: i === files.breadcrumbs.length - 1 }"
              @click="files.enterDir(b.id)"
            >
              {{ b.name }}
            </button>
          </template>
        </nav>
      </div>
      <div class="toolbar-right">
        <n-tooltip trigger="hover">
          <template #trigger>
            <n-button quaternary circle size="small" aria-label="刷新" :loading="files.loading" @click="files.refresh()">
              <template #icon><n-icon :component="RefreshIcon" /></template>
            </n-button>
          </template>
          刷新列表
        </n-tooltip>
        <n-tooltip trigger="hover">
          <template #trigger>
            <n-button
              quaternary
              circle
              size="small"
              aria-label="新建目录"
              :disabled="files.loading || submitting"
              @click="showNewDir = true"
            >
              <template #icon><n-icon :component="FolderPlusIcon" /></template>
            </n-button>
          </template>
          新建目录
        </n-tooltip>
        <n-dropdown
          trigger="click"
          v-model:show="sortOpen"
          :options="sortOptions"
          :value="sortBy"
          @select="(key: string) => (sortBy = key as FileSortBy)"
        >
          <n-tooltip>
            <template #trigger>
              <n-button quaternary size="small" aria-label="排序" @keydown.tab="sortOpen = false">
                <template #icon><n-icon :component="SortIcon" /></template>
                <span class="sort-label">{{
                  sortOptions.find((option) => option.key === sortBy)?.label
                }}</span>
                <n-icon :component="CaretDownIcon" size="11" class="sort-caret" />
              </n-button>
            </template>
            文件排序
          </n-tooltip>
        </n-dropdown>
        <div class="view-switch" role="group" aria-label="显示方式">
          <n-tooltip>
            <template #trigger>
              <button
                :class="{ active: viewMode === 'grid' }"
                :aria-pressed="viewMode === 'grid'"
                aria-label="网格视图"
                @click="viewMode = 'grid'"
              >
                <n-icon :component="GridIcon" size="16" />
              </button>
            </template>
            网格视图
          </n-tooltip>
          <n-tooltip>
            <template #trigger>
              <button
                :class="{ active: viewMode === 'list' }"
                :aria-pressed="viewMode === 'list'"
                aria-label="列表视图"
                @click="viewMode = 'list'"
              >
                <n-icon :component="ListIcon" size="16" />
              </button>
            </template>
            列表视图
          </n-tooltip>
        </div>
      </div>
    </div>

    <div v-if="dragDepth > 0" class="drop-mask">
      <div class="drop-hint">
        <n-icon :component="CloudArrowUpIcon" size="48" />
        <p class="drop-mask-title">松开立即上传到当前目录</p>
      </div>
    </div>

    <!-- 内容区 -->
    <n-spin :show="files.loading" :inert="files.loading">
      <div v-if="files.error" class="error-box">
        <n-alert type="error" :title="files.error">
          <div class="error-row">
            <span>读取失败，仍停留在原目录。</span>
            <n-button size="small" secondary @click="files.refresh()">刷新当前目录</n-button>
          </div>
        </n-alert>
      </div>
      <file-grid-view
        v-else-if="viewMode === 'grid'"
        :items="visibleItems"
        :selected-id="selectedId"
        :loading="files.loading"
        :empty-description="emptyDescription"
        :action-options="fileActionOptions"
        @select="selectNode"
        @open="openNode"
        @action="handleFileAction"
      />
      <file-list-view
        v-else
        :items="visibleItems"
        :selected-id="selectedId"
        :loading="files.loading"
        :error="files.error"
        :empty-description="emptyDescription"
        :action-options="fileActionOptions"
        @select="selectNode"
        @open="openNode"
        @action="handleFileAction"
      />
    </n-spin>

    <div v-if="!files.error" class="file-summary">
      <span>
        {{ visibleItems.length }} 个项目<span v-if="selectedId !== null">，已选中 1 项</span>
      </span>
      <span v-if="totalSize">{{ formatSize(totalSize) }}</span>
    </div>

    <file-upload-modal
      v-model:show="files.showUpload"
      :uploading="files.uploading"
      @upload="(list) => handleUpload(list, true)"
    />
    <file-action-modals
      v-model:show-new-dir="showNewDir"
      :submitting="submitting"
      v-model:show-rename="showRename"
      v-model:show-move="showMove"
      :rename-initial="renameTarget?.name || ''"
      :tree-options="treeOptions"
      @create-dir="confirmNewDir"
      @rename="confirmRename"
      @move="confirmMove"
      @move-closed="restoreFileFocus(moveTarget)"
    />
    <file-preview-modal :node="previewNode" :url="previewUrl" @close="closePreview" @reveal="reveal" />
  </div>
</template>

<style scoped>
.file-page {
  position: relative;
  min-height: 100%;
  max-width: 1400px;
  margin: 0 auto;
}
.file-categories {
  display: flex;
  gap: 26px;
  border-bottom: 1px solid var(--line);
  margin-bottom: 17px;
  overflow-x: auto;
}
.file-categories button {
  position: relative;
  flex-shrink: 0;
  height: 42px;
  padding: 0 1px 13px;
  border: 0;
  background: transparent;
  color: var(--zinc-500);
  font-size: 12px;
  cursor: pointer;
}
.file-categories button:focus-visible,
.path-btn:focus-visible {
  outline-offset: -3px;
}
.file-categories button:hover {
  color: var(--zinc-900);
}
.file-categories button.active {
  color: var(--accent);
  font-weight: 600;
}
.file-categories button.active::after {
  content: '';
  position: absolute;
  bottom: 0;
  left: 0;
  right: 0;
  height: 2px;
  background: var(--accent);
  border-radius: 2px;
}
.view-switch {
  display: flex;
  align-items: center;
  padding: 2px;
  gap: 2px;
  background: var(--zinc-100);
  border-radius: 6px;
}
.view-switch button {
  display: flex;
  align-items: center;
  justify-content: center;
  width: 30px;
  height: 26px;
  border: 0;
  border-radius: 4px;
  background: transparent;
  color: var(--zinc-500);
  cursor: pointer;
}
.view-switch button.active {
  background: var(--surface);
  color: var(--zinc-900);
  box-shadow: 0 1px 4px rgba(0, 0, 0, 0.08);
}
.sort-label {
  font-size: 11px;
  color: var(--zinc-500);
}
.sort-caret {
  margin-left: 8px;
  color: var(--zinc-500);
}
.file-summary {
  display: flex;
  justify-content: space-between;
  gap: 12px;
  padding: 18px 0;
  margin-top: 24px;
  border-top: 1px solid var(--line);
  font-size: 11px;
  color: var(--zinc-500);
}
.toolbar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  margin-bottom: 24px;
  flex-wrap: wrap;
}
.toolbar-left {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
}
.path-bar {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 3px 0;
  max-width: 440px;
  overflow-x: auto;
}
.path-btn {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  background: transparent;
  border: none;
  font-size: 11px;
  font-weight: 500;
  color: var(--zinc-700);
  cursor: pointer;
  padding: 2px 6px;
  border-radius: 4px;
  transition: background 0.12s ease, color 0.12s ease;
  white-space: nowrap;
}
.path-btn:hover {
  background: var(--zinc-200);
  color: var(--zinc-900);
}
.path-btn.active {
  color: var(--zinc-600);
  font-weight: 600;
}
.path-sep {
  color: var(--zinc-400);
  flex-shrink: 0;
}
.toolbar-right {
  margin-left: auto;
  display: flex;
  align-items: center;
  gap: 8px;
}
.drop-mask {
  position: absolute;
  inset: 0;
  z-index: 1;
  background: color-mix(in srgb, var(--accent) 12%, rgba(0, 0, 0, 0.68));
  backdrop-filter: blur(4px);
  border: 2px dashed var(--accent);
  color: #ffffff;
  pointer-events: none;
}
.drop-hint {
  position: sticky;
  top: 40dvh;
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 10px;
}
.drop-mask-title {
  font-size: 18px;
  font-weight: 600;
  margin: 0;
}
.error-box {
  margin-bottom: 16px;
}
.error-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
}
@media (max-width: 900px) {
  .sort-label,
  .sort-caret {
    display: none;
  }
}
@media (max-width: 680px) {
  .file-categories {
    gap: 23px;
  }
  .toolbar {
    gap: 8px;
  }
  .toolbar-right {
    gap: 3px;
    margin-left: auto;
  }
  .path-bar {
    max-width: 170px;
  }
  .error-row {
    flex-wrap: wrap;
  }
}
</style>
