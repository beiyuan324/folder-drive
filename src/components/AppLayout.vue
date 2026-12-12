<script setup lang="ts">
import { computed, watch, h, onMounted, onUnmounted, ref } from 'vue';
import { useRoute, useRouter } from 'vue-router';
import { NButton, NInput, NIcon, NPopover, NEmpty, NTooltip, NDropdown, NSpin, useMessage } from 'naive-ui';
import type { InputInst } from 'naive-ui';
import {
  PhFolderSimple,
  PhDownloadSimple,
  PhGearSix,
  PhLinkSimple,
  PhClockCounterClockwise,
  PhMagnifyingGlass,
  PhSun,
  PhMoon,
  PhMonitor,
  PhCaretRight,
  PhSidebarSimple,
  PhX,
  PhFile,
} from '@phosphor-icons/vue';
import { useSettingsStore } from '@/stores/settings';
import { useFilesStore } from '@/stores/files';
import { useTasksStore } from '@/stores/tasks';
import { useTaskNotifications } from '@/composables/useTaskNotifications';
import { isTaskActive } from '@/domain/tasks';
import { getServerPort, isDesktop } from '@/services/desktop';
import type { ThemeMode } from '@/types';
import WindowControls from './WindowControls.vue';

const route = useRoute();
const router = useRouter();
const settings = useSettingsStore();
const files = useFilesStore();
const tasks = useTasksStore();
const message = useMessage();
useTaskNotifications();
const searchInputRef = ref<InputInst | null>(null);
const searchOpen = ref(false);
const themeOpen = ref(false);
const focusHint = ref<{ label: string; x: number; y: number } | null>(null);

function showFocusHint(event: FocusEvent) {
  const button = event.target;
  if (!(button instanceof HTMLButtonElement) || !button.matches(':focus-visible') || button.textContent?.trim()) return;
  const label = button.getAttribute('aria-label');
  if (!label || button.matches(':hover')) return;
  const rect = button.getBoundingClientRect();
  focusHint.value = { label, x: rect.left + rect.width / 2, y: rect.bottom };
}
const sidebarOpen = ref(false);
const sidebarToggle = ref<InstanceType<typeof NButton> | null>(null);
const brand = ref<HTMLButtonElement | null>(null);
const compact = window.matchMedia('(max-width: 680px)');

function closeSidebar() {
  sidebarOpen.value = false;
}
watch(sidebarOpen, (open) => {
  if (open) brand.value?.focus();
  else if (compact.matches) sidebarToggle.value?.$el.focus();
}, { flush: 'post' });

function leaveSearch(event: FocusEvent) {
  if (!(event.currentTarget as HTMLElement).contains(event.relatedTarget as Node | null)) {
    searchOpen.value = false;
  }
}
const activeTasksCount = computed(
  () => tasks.tasks.filter(isTaskActive).length,
);
const navigation = [
  { label: '我的文件', key: '/files', icon: PhFolderSimple },
  { label: '离线下载', key: '/downloads', icon: PhDownloadSimple },
  { label: '链接解析', key: '/parse', icon: PhLinkSimple },
  { label: '历史记录', key: '/history', icon: PhClockCounterClockwise },
];
const themeOptions = [
  { label: '浅色外观', key: 'light', icon: () => h(PhSun) },
  { label: '深色外观', key: 'dark', icon: () => h(PhMoon) },
  { label: '跟随系统', key: 'auto', icon: () => h(PhMonitor) },
];
function navigate(path: string) {
  sidebarOpen.value = false;
  router.push(path);
}
function handleKeydown(e: KeyboardEvent) {
  if (e.key === 'Escape') sidebarOpen.value = false;
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
    e.preventDefault();
    if (document.querySelector('[aria-modal="true"], [role="dialog"]')) return;
    closeSidebar();
    router.push('/files').then(() => {
      searchInputRef.value?.focus();
      searchOpen.value = true;
    });
  }
}
watch(() => route.path, () => {
  closeSidebar();
  searchOpen.value = false;
});
onMounted(() => {
  if (isDesktop()) {
    void getServerPort().catch((error: Error) => message.error(error.message, { duration: 0, closable: true }));
  }
  settings.load();
  tasks.startPolling();
  compact.addEventListener('change', closeSidebar);
  window.addEventListener('keydown', handleKeydown);
});
onUnmounted(() => {
  tasks.stopPolling();
  compact.removeEventListener('change', closeSidebar);
  window.removeEventListener('keydown', handleKeydown);
});
</script>

<template>
  <div
    class="app-shell"
    @focusin="showFocusHint"
    @focusout="focusHint = null"
    @keydown="focusHint = null"
    @pointerdown="focusHint = null"
    @pointermove="focusHint = null"
    @scroll.capture="focusHint = null"
  >
    <n-tooltip v-if="focusHint" trigger="manual" placement="bottom" :show="true" :x="focusHint.x" :y="focusHint.y">
      {{ focusHint.label }}
    </n-tooltip>
    <button
      v-if="sidebarOpen"
      class="sidebar-scrim"
      tabindex="-1"
      aria-label="关闭导航"
      @click="sidebarOpen = false"
    />
    <aside class="app-sider" :class="{ 'is-open': sidebarOpen }" aria-label="主导航">
      <button ref="brand" class="brand" aria-label="folder-drive，打开我的文件" @click="navigate('/files')">
        <img class="brand-mark" src="@/assets/app-icon.png" alt="" />
        <strong>folder-drive</strong>
      </button>
      <nav class="sidebar-nav">
        <button
          v-for="item in navigation"
          :key="item.key"
          class="nav-item"
          :class="{ active: route.path === item.key }"
          :aria-current="route.path === item.key ? 'page' : undefined"
          @click="navigate(item.key)"
        >
          <n-icon :component="item.icon" :size="19" /><span>{{ item.label }}</span>
          <span v-if="item.key === '/downloads' && activeTasksCount" class="nav-count">{{
            activeTasksCount
          }}</span>
        </button>
      </nav>
      <div class="sidebar-bottom">
        <button
          class="nav-item"
          :class="{ active: route.path === '/settings' }"
          :aria-current="route.path === '/settings' ? 'page' : undefined"
          @click="navigate('/settings')"
        >
          <n-icon :component="PhGearSix" :size="19" /><span>设置</span>
        </button>
      </div>
    </aside>
    <div class="app-main" :inert="sidebarOpen">
      <header class="app-header" data-tauri-drag-region>
        <div class="header-location" data-tauri-drag-region>
          <n-tooltip
            ><template #trigger
              ><n-button
                quaternary
                ref="sidebarToggle"
                class="sidebar-toggle"
                aria-label="切换导航"
                :aria-expanded="sidebarOpen"
                @click="sidebarOpen = !sidebarOpen"
                ><template #icon
                  ><n-icon
                    :component="sidebarOpen ? PhX : PhSidebarSimple"
                    :size="20" /></template></n-button></template
            >切换导航</n-tooltip
          >
        </div>
        <div class="header-right">
          <div
            v-if="route.path === '/files'"
            class="search-box"
            @focusin="searchOpen = true"
            @focusout="leaveSearch"
            @keydown.esc="searchInputRef?.focus(); searchOpen = false"
          >
            <n-popover
              trigger="manual"
              :to="false"
              :show="searchOpen && !!files.searchQuery.trim()"
              placement="bottom-end"
            >
              <template #trigger
                ><n-input
                  ref="searchInputRef"
                  v-model:value="files.searchQuery"
                  class="search-input"
                  @click="searchOpen = true"
                  @update:value="searchOpen = true"
                  placeholder="搜索文件"
                  :input-props="{ 'aria-label': '搜索文件' }"
                  clearable
                  ><template #prefix
                    ><n-icon :component="PhMagnifyingGlass" :size="16" /></template></n-input
              ></template>
              <div class="search-panel">
                <n-spin v-if="files.searching" size="small" />
                <div v-else-if="files.searchError" role="alert">{{ files.searchError }}</div>
                <n-empty
                  v-else-if="!files.searchResults.length"
                  description="没有找到相关文件"
                  size="small"
                />
                <button
                  v-for="result in files.searchResults"
                  :key="result.id"
                  class="search-item"
                  :title="result.name"
                  @click="searchInputRef?.focus(); files.openSearchResult(result)"
                >
                  <n-icon :component="result.is_dir ? PhFolderSimple : PhFile" :size="18" /><span
                    class="search-item-name"
                    >{{ result.name }}</span
                  ><n-icon :component="PhCaretRight" :size="12" />
                </button>
              </div>
            </n-popover>
          </div>
          <n-dropdown
            trigger="click"
            v-model:show="themeOpen"
            :options="themeOptions"
            @select="(key) => settings.applyTheme(key as ThemeMode)"
          >
            <n-tooltip
              ><template #trigger
                ><n-button quaternary circle aria-label="切换外观" @keydown.tab="themeOpen = false"
                  ><template #icon
                    ><n-icon
                      :component="
                        settings.themeMode === 'dark'
                          ? PhMoon
                          : settings.themeMode === 'light'
                            ? PhSun
                            : PhMonitor
                      "
                      :size="19" /></template></n-button></template
              >切换外观</n-tooltip
            >
          </n-dropdown>
          <WindowControls />
        </div>
      </header>
      <main class="app-content">
        <router-view v-slot="{ Component }"
          ><transition name="fade" mode="out-in"
            ><keep-alive><component :is="Component" /></keep-alive></transition
        ></router-view>
      </main>
    </div>
  </div>
</template>

<style scoped>
.app-shell {
  display: flex;
  height: 100dvh;
  overflow: hidden;
  background: var(--surface);
}
.app-sider {
  width: 208px;
  overflow-y: auto;
  flex-shrink: 0;
  display: flex;
  flex-direction: column;
  background: var(--sidebar);
  border-right: 1px solid var(--line);
  padding: 0 12px;
}
.brand {
  display: flex;
  align-items: center;
  gap: 10px;
  min-height: 72px;
  padding: 16px 10px;
  border: 0;
  background: transparent;
  text-align: left;
  color: var(--zinc-900);
  cursor: pointer;
}
.brand-mark {
  width: 30px;
  height: 30px;
  object-fit: contain;
  border-radius: 7px;
}
.brand strong {
  font-size: 16px;
  font-weight: 600;
}
.sidebar-nav {
  display: flex;
  flex-direction: column;
  gap: 4px;
}
.nav-item {
  width: 100%;
  min-height: 38px;
  display: flex;
  align-items: center;
  gap: 10px;
  background: transparent;
  border: 0;
  border-radius: 6px;
  padding: 0 10px;
  color: var(--zinc-700);
  font-size: 13px;
  cursor: pointer;
  text-align: left;
  transition: background 150ms ease, color 150ms ease;
}
.nav-item > .n-icon {
  color: var(--zinc-500);
}
.nav-item:hover {
  background: var(--hover);
  color: var(--zinc-900);
}
.nav-item.active {
  background: var(--selection);
  color: var(--accent);
  font-weight: 600;
}
.nav-item.active > .n-icon {
  color: inherit;
}
.nav-count {
  margin-left: auto;
  font-size: 12px;
  font-variant-numeric: tabular-nums;
}
.sidebar-bottom {
  margin-top: auto;
  padding: 16px 0;
}
.app-main {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
}
.app-header {
  height: 52px;
  flex-shrink: 0;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 16px;
  padding: 0 24px;
  border-bottom: 1px solid var(--line);
  background: var(--surface);
  user-select: none;
}
.header-location,
.header-right {
  display: flex;
  align-items: center;
  gap: 12px;
  min-width: 0;
}
.search-input {
  width: 240px;
  font-size: 13px;
}
.sidebar-toggle {
  display: none;
}
.app-content {
  flex: 1;
  overflow: auto;
  padding: 24px;
}
.search-panel {
  width: min(320px, 75vw);
  max-height: min(340px, calc(100dvh - 100px));
  overflow-wrap: anywhere;
  overflow: auto;
  padding: 8px 0;
}
.search-item {
  display: flex;
  align-items: center;
  gap: 10px;
  width: 100%;
  padding: 10px;
  border: 0;
  border-radius: 5px;
  background: transparent;
  color: var(--accent);
  text-align: left;
  cursor: pointer;
}
.search-item:focus-visible {
  outline-offset: -3px;
}
.search-item:hover {
  background: var(--hover);
}
.search-item-name {
  flex: 1;
  color: var(--zinc-900);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.search-item:focus-visible .search-item-name {
  white-space: normal;
  overflow-wrap: anywhere;
}
.sidebar-scrim {
  display: none;
}
@media (min-width: 1600px) {
  .app-content {
    padding: 32px;
  }
  .app-header {
    padding: 0 32px;
  }
}
@media (max-width: 900px) {
  .app-sider {
    width: 184px;
  }
}
@media (max-width: 680px) {
  .app-sider {
    position: fixed;
    inset: 0 auto 0 0;
    width: 208px;
    z-index: 102;
    visibility: hidden;
    transform: translateX(-100%);
    transition: transform 180ms ease, visibility 180ms;
  }
  .app-sider.is-open {
    visibility: visible;
    transform: translateX(0);
  }
  .sidebar-scrim {
    display: block;
    position: fixed;
    inset: 0;
    background: rgba(0, 0, 0, 0.25);
    border: 0;
    z-index: 101;
  }
  .sidebar-toggle {
    display: inline-flex;
  }
  .app-header {
    padding: 0 12px;
    gap: 8px;
  }
  .header-location,
  .header-right {
    gap: 4px;
  }
  .header-location {
    flex-shrink: 0;
  }
  .search-box {
    width: 240px;
    min-width: 0;
  }
  .search-input {
    width: 100%;
  }
  .app-content {
    padding: 20px 16px;
  }
}
</style>
