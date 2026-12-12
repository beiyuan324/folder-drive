<script setup lang="ts">
import { ref } from 'vue';
import { NIcon, NModal, NSpin } from 'naive-ui';
import { PhUploadSimple as UploadIcon } from '@phosphor-icons/vue';

defineProps<{
  show: boolean;
  uploading: boolean;
}>();

const emit = defineEmits<{
  'update:show': [value: boolean];
  upload: [files: File[]];
}>();

const dragDepth = ref(0);
const fileInputRef = ref<HTMLInputElement | null>(null);

function triggerFileInput() {
  fileInputRef.value?.click();
}

function onDrop(e: DragEvent) {
  dragDepth.value = 0;
  const list = e.dataTransfer?.files;
  if (list && list.length) emit('upload', Array.from(list));
}

function onFileChange(e: Event) {
  const input = e.target as HTMLInputElement;
  const selected = Array.from(input.files || []);
  input.value = '';
  if (selected.length) emit('upload', selected);
}
</script>

<template>
  <n-modal
    :show="show"
    preset="card"
    title="上传文件"
    :style="{ width: '500px' }"
    @update:show="(v) => emit('update:show', v)"
  >
    <input
      ref="fileInputRef"
      type="file"
      multiple
      class="hidden-file-input"
      @change="onFileChange"
    />
    <button
      type="button"
      class="upload-dropzone"
      tabindex="0"
      :class="{ dragging: dragDepth > 0 }"
      @dragenter.prevent="$event.dataTransfer?.types.includes('Files') && dragDepth++"
      @dragover.prevent
      @dragleave.prevent="$event.dataTransfer?.types.includes('Files') && dragDepth--"
      @drop.prevent="onDrop"
      @click="triggerFileInput"
    >
      <n-icon :component="UploadIcon" size="32" color="var(--accent)" />
      <span class="dropzone-title">选择文件或拖到这里</span>
    </button>
    <div v-if="uploading" class="upload-progress-box">
      <n-spin size="small" />
      <span>正在上传中，请稍候…</span>
    </div>
  </n-modal>
</template>

<style scoped>
.upload-dropzone {
  width: 100%;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 8px;
  padding: 36px 20px;
  border: 2px dashed var(--zinc-300);
  border-radius: var(--radius-panel);
  background: var(--zinc-100);
  cursor: pointer;
  transition: all 0.15s ease;
}
.upload-dropzone:hover,
.upload-dropzone.dragging {
  border-color: var(--accent);
  background: color-mix(in srgb, var(--accent) 5%, var(--zinc-100));
}
.dropzone-title {
  font-size: 14px;
  font-weight: 600;
  color: var(--zinc-900);
}
.hidden-file-input {
  display: none;
}
.upload-progress-box {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 10px;
  margin-top: 14px;
  font-size: 13px;
  color: var(--zinc-600);
}
</style>
