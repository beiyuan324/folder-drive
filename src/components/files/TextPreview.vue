<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from 'vue';
import { NButton } from 'naive-ui';

const props = defineProps<{ url: string }>();
const emit = defineEmits<{ error: [] }>();
const region = ref<HTMLElement | null>(null);
const text = ref('');
const loading = ref(false);
const done = ref(false);
const controller = new AbortController();
const decoder = new TextDecoder();
const chunkSize = 256 * 1024;
let offset = 0;

async function loadMore() {
  if (offset) region.value?.focus({ preventScroll: true });
  loading.value = true;
  try {
    const response = await fetch(props.url, {
      headers: { Range: `bytes=${offset}-${offset + chunkSize - 1}` },
      signal: controller.signal,
    });
    if (response.status === 416 && response.headers.get('Content-Range') === 'bytes */0') {
      done.value = true;
      return;
    }
    if (!response.ok) throw new Error(`读取文本失败 (${response.status})`);
    const data = await response.arrayBuffer();
    offset += data.byteLength;
    done.value = response.status === 200 || offset >= Number(response.headers.get('Content-Range')?.split('/')[1]);
    text.value += decoder.decode(data, { stream: !done.value });
  } catch {
    if (!controller.signal.aborted) emit('error');
  } finally {
    loading.value = false;
  }
}

onMounted(loadMore);
onBeforeUnmount(() => controller.abort());
</script>

<template>
  <div ref="region" class="preview-text" tabindex="0" role="region" aria-label="文本预览">
    <pre>{{ done && !text ? '文件内容为空' : text }}</pre>
    <n-button v-if="!done" size="small" :loading="loading" @click="loadMore">
      {{ loading ? '读取中' : '加载更多' }}
    </n-button>
  </div>
</template>

<style scoped>
.preview-text {
  width: 100%;
  min-width: 0;
  height: 62vh;
  overflow: auto;
  overflow-anchor: none;
  padding: 12px;
  border: 1px solid var(--zinc-200);
  border-radius: var(--radius-control);
  background: var(--zinc-100);
}
pre {
  margin: 0 0 12px;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}
</style>
