<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { NButton, NIcon, NModal, NSpace, NTag } from 'naive-ui';
import { PhArrowSquareOut as RevealIcon, PhImage as ImageGlyph } from '@phosphor-icons/vue';
import { getFilePreviewKind } from '@/domain/files';
import { formatSize } from '@/utils/format';
import type { FileNode } from '@/types';

const props = defineProps<{
  node: FileNode | null;
  url: string;
}>();

const emit = defineEmits<{
  close: [];
  reveal: [node: FileNode];
}>();

const open = computed({
  get: () => props.node != null,
  set: (v: boolean) => {
    if (!v) emit('close');
  },
});

const failed = ref(false);
watch(() => props.node, () => { failed.value = false; });
const previewKind = computed(() => (props.node && !failed.value ? getFilePreviewKind(props.node) : 'unsupported'));
</script>

<template>
  <n-modal
    v-model:show="open"
    preset="card"
    :title="node?.name"
    :style="{ width: 'min(860px, 92vw)' }"
    @close="emit('close')"
  >
    <n-space v-if="node" size="small" align="center">
      <n-tag size="small" :bordered="false">{{ formatSize(node.size) }}</n-tag>
      <n-tag size="small" :bordered="false" type="info">
        <span class="preview-mime" :title="node.mime">{{ node.mime || '未知格式' }}</span>
      </n-tag>
    </n-space>
    <div class="preview-body">
      <template v-if="node">
        <img v-if="previewKind === 'image'" :src="url" class="preview-img" alt="图片预览" @error="failed = true" />
        <video
          v-else-if="previewKind === 'video'"
          :src="url"
          class="preview-media"
          @error="failed = true"
          controls
          autoplay
        />
        <audio v-else-if="previewKind === 'audio'" :src="url" class="preview-audio" controls @error="failed = true" />
        <iframe v-else-if="previewKind === 'text'" :src="url" class="preview-frame" />
        <div v-else class="preview-unavailable">
          <n-icon :component="ImageGlyph" size="44" color="var(--zinc-400)" />
          <p role="status">{{ failed ? '预览加载失败，请在本地打开文件' : '该格式暂不支持直接在线预览' }}</p>
          <n-button type="primary" secondary @click="emit('reveal', node)">
            <template #icon><n-icon :component="RevealIcon" /></template>
            在系统文件管理器中打开
          </n-button>
        </div>
      </template>
    </div>
    <template #footer>
      <n-space justify="space-between" align="center">
        <n-button v-if="node" secondary size="small" @click="emit('reveal', node)">
          <template #icon><n-icon :component="RevealIcon" /></template>
          打开所在目录
        </n-button>
        <div v-else></div>
        <n-button size="small" @click="emit('close')">关闭</n-button>
      </n-space>
    </template>
  </n-modal>
</template>

<style scoped>
.preview-mime {
  display: block;
  max-width: calc(100vw - 120px);
  overflow: hidden;
  text-overflow: ellipsis;
}
.preview-body {
  min-height: 240px;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 10px 0;
}
.preview-img {
  max-width: 100%;
  max-height: 70vh;
  border-radius: var(--radius-control);
  object-fit: contain;
  box-shadow: 0 4px 20px rgba(0, 0, 0, 0.08);
}
.preview-media {
  max-width: 100%;
  max-height: 70vh;
  border-radius: var(--radius-control);
}
.preview-audio {
  width: 100%;
}
.preview-frame {
  width: 100%;
  height: 62vh;
  border: 1px solid var(--zinc-200);
  border-radius: var(--radius-control);
  background: var(--zinc-100);
}
.preview-unavailable {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 12px;
  color: var(--zinc-500);
}
</style>
