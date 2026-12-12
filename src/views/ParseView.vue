<script setup lang="ts">
import { computed, ref } from 'vue';
import { useRouter } from 'vue-router';
import { useMessage, useDialog, NButton, NIcon, NInput, NAlert, NEmpty, NSpin, NTable,
  NSpace, NBreadcrumb, NBreadcrumbItem, NCheckbox } from 'naive-ui';
import { PhPlay as ParseIcon, PhDownloadSimple as DownloadIcon,
  PhFolderOpen as FolderOpenIcon } from '@phosphor-icons/vue';
import { api } from '@/api';
import { useTasksStore } from '@/stores/tasks';
import { useShareDirectory } from '@/composables/useShareDirectory';
import { vFollowPath } from '@/utils/followPath';
import { DRIVE_NAMES as driveNames } from '@/constants';
import {
  flattenShareFiles,
  isCredentialExpiredError,
  makePendingKey,
} from '@/domain/shares';
import { formatSize } from '@/utils/format';
import type { DownloadDestination, DriveFile, DriveParseResult, DriveShare } from '@/types';
import DownloadDirectoryPicker from '@/components/downloads/DownloadDirectoryPicker.vue';
import FileIcon from '@/components/FileIcon.vue';

const message = useMessage();
const dialog = useDialog();
const router = useRouter();
const tasks = useTasksStore();
const shareText = ref('');
const parsing = ref(false);
const parseErrors = ref<string[]>([]);
const batchErrors = ref<string[]>([]);
const parsed = ref<DriveParseResult[]>([]);
const {
  active, crumbStack, currentFiles, folderLoading, selectedFids,
  openShare, enterFolder: openChild, goCrumb: openCrumb,
} = useShareDirectory();
const activeIdx = computed(() => active.value ? parsed.value.indexOf(active.value) : -1);
const pendingFids = ref(new Set<string>());
const batchBusy = ref<'' | 'selected' | 'all'>('');
const destination = ref<DownloadDestination | null>(null);
let parseVersion = 0;
const currentFileItems = computed(() => currentFiles.value.filter((f) => f.file));
const isAllSelected = computed(() => currentFileItems.value.length > 0
  && currentFileItems.value.every((f) => selectedFids.value.has(f.fid)));
const isIndeterminate = computed(() => {
  const count = currentFileItems.value.filter((f) => selectedFids.value.has(f.fid)).length;
  return count > 0 && count < currentFileItems.value.length;
});

const pendingKey = makePendingKey;

function setPending(share: DriveShare, files: DriveFile[], pending: boolean) {
  const next = new Set(pendingFids.value);
  for (const file of files) {
    const key = pendingKey(share, file.fid);
    if (pending) next.add(key);
    else next.delete(key);
  }
  pendingFids.value = next;
}

function toggleSelect(fid: string) {
  const next = new Set(selectedFids.value);
  if (next.has(fid)) next.delete(fid);
  else next.add(fid);
  selectedFids.value = next;
}

function toggleSelectAll(checked: boolean) {
  selectedFids.value = checked ? new Set(currentFileItems.value.map((f) => f.fid)) : new Set();
}

async function parseAll() {
  const links = shareText.value.split('\n').map((s) => s.trim()).filter(Boolean);
  if (!links.length) return message.warning('请输入分享链接');
  const request = ++parseVersion;
  parsing.value = true;
  batchErrors.value = [];
  parseErrors.value = [];
  parsed.value = [];
  openShare(null);
  try {
    for (const [index, link] of links.entries()) {
      try {
        const share = await api.parseShare(link);
        if (request !== parseVersion) return;
        parsed.value.push(share);
      } catch (e) {
        if (request !== parseVersion) return;
        parseErrors.value.push(`第 ${index + 1} 个链接：${(e as Error).message}`);
      }
    }
    if (parsed.value.length) {
      if (!parseErrors.value.length) message.success(`已解析 ${parsed.value.length} 个分享`);
      if (!active.value) switchLink(0);
    }
  } finally {
    if (request === parseVersion) parsing.value = false;
  }
}

function switchLink(idx: number) {
  openShare(parsed.value[idx]);
}

function showFolderError(e: unknown) {
  message.error((e as Error).message);
}

const resultsHeader = ref<HTMLElement | null>(null);
const selectedDownload = ref<InstanceType<typeof NButton> | null>(null);

async function enterFolder(file: DriveFile) {
  resultsHeader.value?.focus();
  await openChild(file)?.catch(showFolderError);
}

async function goCrumb(idx: number) {
  resultsHeader.value?.focus();
  await openCrumb(idx)?.catch(showFolderError);
}

function handleDownloadError(e: unknown, share: DriveShare, name = '') {
  if (isCredentialExpiredError(e)) {
    message.warning(`${driveNames[share.platform]}凭据或校验令牌已失效，请到设置中更新后重新解析`, { duration: 8000 });
    return true;
  }
  const err = e as Error;
  message.error(`${name ? name + '：' : ''}${err.message || '下载失败'}`);
  return false;
}

async function downloadOne(file: DriveFile) {
  const share = active.value;
  if (!share || pendingFids.value.has(pendingKey(share, file.fid))) return;
  setPending(share, [file], true);
  try {
    const task = await tasks.downloadShare(share, file, file.parent_id, destination.value?.id);
    if (task.gopeed_id) message.success(`已创建任务：${file.name}`);
    else message.warning(`下载任务正在确认：${file.name}`);
  } catch (e) {
    handleDownloadError(e, share, file.name);
  } finally {
    setPending(share, [file], false);
  }
}

async function downloadBatch(kind: 'selected' | 'all') {
  const share = active.value;
  if (!share || batchBusy.value) return;
  batchBusy.value = kind;
  const crumbs = crumbStack.value;
  const selectedDestination = destination.value;
  let targets: DriveFile[] = [];
  try {
    if (kind === 'all') {
      const confirmed = await new Promise<boolean>((resolve) => {
        dialog.warning({
          title: '全部下载确认',
          content: `当前目录及子文件夹中的文件将下载到${selectedDestination?.label ?? '网盘根目录'}。`,
          positiveText: '开始下载', negativeText: '取消',
          onPositiveClick: () => resolve(true), onNegativeClick: () => resolve(false),
          onClose: () => resolve(false), onMaskClick: () => resolve(false),
          onEsc: () => resolve(false),
        });
      });
      if (!confirmed) return;
      const parent = crumbs.at(-1)?.pdirFid ?? null;
      targets = await flattenShareFiles(share, parent, api.listShareFolder);
    } else {
      targets = currentFiles.value.filter((f) => f.file && selectedFids.value.has(f.fid));
    }
    targets = targets.filter((f) => !pendingFids.value.has(pendingKey(share, f.fid)));
    if (!targets.length) return message.info('没有可创建的下载任务');
    setPending(share, targets, true);
    batchErrors.value = [];
    const errors = batchErrors.value;
    const { created, confirming } = await tasks.downloadShares(
      share, targets, (error, file) => {
        if (isCredentialExpiredError(error)) return handleDownloadError(error, share, file.name);
        errors.push(`${file.name}：${(error as Error).message || '下载失败'}`);
        return false;
      },
      selectedDestination?.id,
    );
    message.info(`已创建 ${created}/${targets.length} 个下载任务${confirming ? `，${confirming} 个待确认` : ''}`);
    if (crumbStack.value === crumbs) {
      if (document.activeElement === selectedDownload.value?.$el) resultsHeader.value?.focus();
      selectedFids.value = new Set();
    }
  } catch (e) {
    message.error((e as Error).message);
  } finally {
    setPending(share, targets, false);
    batchBusy.value = '';
  }
}

const downloadSelected = () => downloadBatch('selected');
const downloadAll = () => downloadBatch('all');

function clearAll() {
  parseVersion++;
  parsing.value = false;
  shareText.value = '';
  batchErrors.value = [];
  parseErrors.value = [];
  destination.value = null;
  parsed.value = [];
  openShare(null);
}
</script>

<template>
  <div class="parse-view">
    <div class="page-head">
      <h1 class="page-title">链接解析</h1>
    </div>

    <div class="panel">
      <n-input
        v-model:value="shareText"
        type="textarea"
        :rows="3"
        placeholder="UC / 夸克 / 百度 / 迅雷分享链接，每行一个"
        :input-props="{ 'aria-label': '分享链接和提取码' }"
      />
      <n-space class="parse-actions" :size="10">
        <n-button type="primary" :loading="parsing" @click="parseAll">
          <template #icon
            ><n-icon><parse-icon /></n-icon
          ></template>
          开始解析
        </n-button>
        <n-button secondary @click="clearAll">清空</n-button>
      </n-space>
      <n-alert v-if="parseErrors.length" type="error" :title="`解析失败 ${parseErrors.length} 个，成功 ${parsed.length} 个`">
        <div class="parse-errors" tabindex="0">
          <div v-for="error in parseErrors" :key="error">{{ error }}</div>
        </div>
      </n-alert>
      <n-alert
        v-if="active?.cookieUsed === false"
        type="warning"
        :show-icon="false"
        class="cookie-tip"
      >
        <div class="cookie-tip-content">
          <span>此分享未使用登录凭据</span>
          <n-button text type="warning" @click="router.push('/settings')"
            >设置凭据</n-button
          >
        </div>
      </n-alert>
    </div>

    <n-alert v-if="active?.platform === 'xunlei'" type="info" :show-icon="false">迅雷分享可能先转存到你的云盘，转存文件会保留。</n-alert>

    <div v-if="parsed.length > 1" class="links-bar" role="group" aria-label="切换分享">
      <button
        v-for="(p, i) in parsed"
        :key="p.shareId + i"
        class="link-tab"
        :class="{ active: i === activeIdx }"
        :aria-pressed="i === activeIdx"
        :title="p.shareLink"
        @click="switchLink(i)"
      >
        {{ driveNames[p.platform] }} · {{ i + 1 }}
      </button>
    </div>

    <div v-if="active" class="panel">
      <div ref="resultsHeader" class="results-header" tabindex="-1" role="group" aria-label="分享目录和下载操作">
        <n-breadcrumb v-follow-path="crumbStack">
          <n-breadcrumb-item v-for="(c, i) in crumbStack" :key="i">
            <button v-if="i < crumbStack.length - 1" class="crumb-link" @click="goCrumb(i)">{{ c.name }}</button>
            <span v-else class="crumb-current">{{ c.name }}</span>
          </n-breadcrumb-item>
        </n-breadcrumb>
        <n-space class="result-actions" size="small" align="center">
          <download-directory-picker v-model="destination" :disabled="!!batchBusy" />
          <n-button
            v-if="selectedFids.size > 0"
            ref="selectedDownload"
            size="small"
            type="primary"
            :disabled="folderLoading || batchBusy === 'all'"
            :loading="batchBusy === 'selected'"
            @click="downloadSelected"
          >
            <template #icon
              ><n-icon><download-icon /></n-icon
            ></template>
            下载所选 ({{ selectedFids.size }})
          </n-button>
          <n-button
            size="small"
            secondary
            :disabled="folderLoading || batchBusy === 'selected'"
            :loading="batchBusy === 'all'"
            @click="downloadAll"
          >
            <template #icon
              ><n-icon><download-icon /></n-icon
            ></template>
            全部下载
          </n-button>
        </n-space>
      </div>

      <n-alert v-if="batchErrors.length" type="error" :title="`批量下载失败 ${batchErrors.length} 项`">
        <div class="parse-errors" tabindex="0">
          <div v-for="(error, index) in batchErrors" :key="index">{{ error }}</div>
        </div>
      </n-alert>
      <div v-if="folderLoading" class="loading-box">
        <n-spin size="small" />
      </div>
      <n-empty v-else-if="currentFiles.length === 0" description="此目录为空" class="empty-box" />
      <n-table v-else size="small" :bordered="false" class="data-table uc-table">
        <thead>
          <tr>
            <th style="width: 44px; text-align: center">
              <n-checkbox
                aria-label="选择全部文件"
                :checked="isAllSelected"
                :indeterminate="isIndeterminate"
                :disabled="currentFileItems.length === 0"
                @update:checked="toggleSelectAll"
              />
            </th>
            <th>名称</th>
            <th style="width: 18%; text-align: right">大小</th>
            <th style="width: 24%; text-align: right">操作</th>
          </tr>
        </thead>
        <tbody>
          <tr
            v-for="f in currentFiles"
            :key="f.fid"
            :class="{ 'row-checked': f.file && selectedFids.has(f.fid) }"
          >
            <td style="text-align: center">
              <n-checkbox
                v-if="f.file"
                :aria-label="`选择 ${f.name}`"
                :checked="selectedFids.has(f.fid)"
                @update:checked="toggleSelect(f.fid)"
              />
            </td>
            <td>
              <button
                class="file-cell"
                :aria-pressed="f.file ? selectedFids.has(f.fid) : undefined"
                @click="f.file ? toggleSelect(f.fid) : enterFolder(f)"
              >
                <file-icon
                  :name="f.name"
                  :is-dir="!f.file"
                  :mime="f.file ? '' : 'folder'"
                  :size="19"
                />
                <span class="file-name" :title="f.name">{{ f.name }}</span>
              </button>
              <small v-if="f.file" class="compact-meta">{{ formatSize(f.size) }}</small>
            </td>
            <td class="muted tabular-nums" style="text-align: right">
              {{ f.file ? formatSize(f.size) : '—' }}
            </td>
            <td style="text-align: right">
              <n-space size="small" justify="end" align="center">
                <n-button
                  v-if="f.file"
                  size="tiny"
                  type="primary"
                  secondary
                  :loading="pendingFids.has(pendingKey(active, f.fid))"
                  @click="downloadOne(f)"
                >
                  <template #icon><n-icon :component="DownloadIcon" /></template>
                  下载
                </n-button>
                <n-button v-else size="tiny" secondary @click="enterFolder(f)">
                  <template #icon><n-icon :component="FolderOpenIcon" /></template>
                  打开
                </n-button>
              </n-space>
            </td>
          </tr>
        </tbody>
      </n-table>
    </div>
  </div>
</template>

<style scoped>
.parse-view {
  display: flex;
  flex-direction: column;
  gap: 24px;
}
.page-head {
  margin-bottom: 0;
}
.panel {
  display: flex;
  flex-direction: column;
  gap: 14px;
  background: transparent;
}
.parse-actions {
  margin-top: 2px;
}
.parse-errors {
  max-height: 25dvh;
  overflow: auto;
  overflow-wrap: anywhere;
}
.cookie-tip {
  font-size: 13px;
}
.cookie-tip-content {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}
.links-bar {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px;
}
.link-tab {
  padding: 6px 10px;
  border: 0;
  border-radius: 6px;
  background: transparent;
  color: var(--zinc-600);
  font-size: 13px;
  cursor: pointer;
}
.link-tab:hover {
  background: var(--hover);
}
.link-tab.active {
  background: var(--selection);
  color: var(--accent);
}
.results-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
}
.result-actions {
  min-width: 0;
  max-width: 100%;
}
.crumb-link {
  border: 0;
  padding: 0;
  background: transparent;
  outline-offset: 0;
  color: var(--accent);
  cursor: pointer;
}
.crumb-current {
  color: var(--zinc-500);
  font-weight: 500;
}
.file-cell {
  width: 100%;
  border: 0;
  padding: 0;
  background: transparent;
  color: inherit;
  text-align: left;
  display: flex;
  align-items: center;
  gap: 8px;
  cursor: pointer;
}
.file-name {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-weight: 500;
}
.file-cell:focus-visible .file-name {
  white-space: normal;
  overflow-wrap: anywhere;
}
.muted {
  color: var(--zinc-500);
  font-size: 13px;
}
.uc-table :deep(tr.row-checked td) {
  background: color-mix(in srgb, var(--accent) 6%, var(--zinc-50));
}
.uc-table :deep(td) {
  padding: 8px 12px;
}
@media (max-width: 680px) {
  .compact-meta {
    display: block;
    margin-left: 27px;
  }
  .uc-table :deep(th:first-child) {
    width: 32px !important;
  }
  .uc-table :deep(th:nth-child(3)),
  .uc-table :deep(td:nth-child(3)) {
    display: none;
  }
  .uc-table :deep(th:last-child) {
    width: 80px !important;
  }
  .uc-table :deep(td) {
    padding: 8px 4px;
  }
}
</style>
