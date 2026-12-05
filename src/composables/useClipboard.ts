import { onUnmounted, ref } from 'vue';
import { useMessage } from 'naive-ui';

export function useClipboard(resetDelay = 1800) {
  const message = useMessage();
  const copiedKey = ref<string | number | null>(null);
  let timer: number | undefined;

  async function copy(text: string, key: string | number = 'default', successText = '已复制到剪贴板') {
    if (!text) return false;
    try {
      await navigator.clipboard.writeText(text);
      copiedKey.value = key;
      window.clearTimeout(timer);
      timer = window.setTimeout(() => {
        if (copiedKey.value === key) copiedKey.value = null;
      }, resetDelay);
      message.success(successText);
      return true;
    } catch {
      message.warning('复制失败，请手动复制');
      return false;
    }
  }

  onUnmounted(() => {
    window.clearTimeout(timer);
  });

  return { copiedKey, copy };
}
