<script setup lang="ts">
import { ref, watch } from 'vue';
import { NButton, NInput, NModal, NSpace, NTreeSelect } from 'naive-ui';
import type { MoveTreeOption } from '@/types';

const props = defineProps<{
  showNewDir: boolean;
  submitting: boolean;
  showRename: boolean;
  renameInitial: string;
  showMove: boolean;
  treeOptions: MoveTreeOption[];
}>();

const emit = defineEmits<{
  'update:showNewDir': [value: boolean];
  'update:showRename': [value: boolean];
  'update:showMove': [value: boolean];
  createDir: [name: string];
  rename: [name: string];
  move: [parentId: number | null];
  moveClosed: [];
}>();

const newDirName = ref('');
const renameValue = ref('');
const moveParent = ref<number | null>(null);

watch(
  () => props.showNewDir,
  (open) => {
    if (open) newDirName.value = '';
  },
);

watch(
  () => props.showRename,
  (open) => {
    if (open) renameValue.value = props.renameInitial;
  },
);

watch(
  () => props.showMove,
  (open) => {
    if (open) moveParent.value = null;
  },
);
</script>

<template>
  <!-- 新建目录 -->
  <n-modal
    :show="showNewDir"
    preset="card"
    title="新建目录"
    :style="{ width: '400px' }"
    @update:show="(v) => emit('update:showNewDir', v)"
  >
    <n-input
      v-model:value="newDirName"
      :readonly="submitting"
      placeholder="输入目录名"
      autofocus
      @keydown.enter="emit('createDir', newDirName)"
    />
    <template #footer>
      <n-space justify="end">
        <n-button @click="emit('update:showNewDir', false)">取消</n-button>
        <n-button type="primary" :loading="submitting" @click="emit('createDir', newDirName)">创建</n-button>
      </n-space>
    </template>
  </n-modal>

  <!-- 重命名 -->
  <n-modal
    :show="showRename"
    preset="card"
    title="重命名"
    :style="{ width: '400px' }"
    @update:show="(v) => emit('update:showRename', v)"
  >
    <n-input
      v-model:value="renameValue"
      :readonly="submitting"
      placeholder="新名称"
      @keydown.enter="emit('rename', renameValue)"
    />
    <template #footer>
      <n-space justify="end">
        <n-button @click="emit('update:showRename', false)">取消</n-button>
        <n-button type="primary" :loading="submitting" @click="emit('rename', renameValue)">确定</n-button>
      </n-space>
    </template>
  </n-modal>

  <!-- 移动 -->
  <n-modal
    :show="showMove"
    preset="card"
    title="移动到"
    @after-leave="emit('moveClosed')"
    :style="{ width: '420px' }"
    @update:show="(v) => emit('update:showMove', v)"
  >
    <n-tree-select
      v-model:value="moveParent"
      :disabled="submitting"
      :options="treeOptions"
      key-field="key"
      label-field="label"
      children-field="children"
      placeholder="选择目标目录"
      clearable
      style="width: 100%"
    />
    <template #footer>
      <n-space justify="end">
        <n-button @click="emit('update:showMove', false)">取消</n-button>
        <n-button type="primary" :loading="submitting" @click="emit('move', moveParent)">移动</n-button>
      </n-space>
    </template>
  </n-modal>
</template>
