import { watch } from 'vue';
import { useMessage } from 'naive-ui';
import { getTaskTitle } from '@/domain/tasks';
import { useTasksStore } from '@/stores/tasks';

export function useTaskNotifications() {
  const tasks = useTasksStore();
  const message = useMessage();

  watch(
    () => tasks.tasks,
    (next, previous) => {
      const statuses = new Map(previous.map((task) => [task.id, task.status]));
      for (const task of next) {
        const before = statuses.get(task.id);
        if (!before || before === task.status) continue;
        if (task.status !== 'done' && task.status !== 'cookie_expired') continue;
        const name = getTaskTitle(task);
        const title = task.status === 'done' ? '下载完成' : 'UC Cookie 已失效';
        try {
          if (typeof Notification !== 'undefined' && Notification.permission === 'granted') {
            new Notification(title, { body: name, silent: true });
          }
        } catch {
          /* 通知失败不影响下载 */
        }
        if (task.status === 'cookie_expired') {
          message.warning(`「${name}」下载失败：UC Cookie 已失效，请到设置中更新后重新下载`, {
            duration: 8000,
          });
        }
      }
    },
  );
}
