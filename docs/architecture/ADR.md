## ADR-006：前端单向分层与桌面能力隔离

- **背景**：`@tauri-apps/*` 散落在 `api/index.ts`、`stores/updater.ts`、`views/Settings.vue`、`components/WindowControls.vue`；纯领域逻辑和 UI 耦合在千行级 SFC 中；`types/index.ts` 混入运行时对象。
- **决策**：确立 `types → constants → utils → services/desktop → api → domain → stores/composables → components/views` 单向分层；`@tauri-apps/*` 仅允许由 `src/services/desktop.ts` 导入。
- **后果**：核心领域逻辑（`utils`、`domain`）完全脱离浏览器与 Tauri 运行时，可在 Node 测试中直接验证。

任务 store 持有历史重下的请求编排，任务领域模块负责状态与显示计算。移动编排复用现有任务 action 边界，领域计算可单独测试。UC 的目录遍历和当前会话参数保持原调用顺序。架构检查禁止领域层直接导入 API，前端替身测试验证旧历史记录的兼容行为。

## ADR-013 下载连接数由任务服务解析（2026-11-29）

设置模块持久化默认连接数。普通 UI 创建依赖 `TaskService` 读取设置，Pinia 中的副本用于展示和编辑。HTTP 请求仍可传入 `connections` 覆盖，百度等平台的既有分支保持原语义。集成测试核对 HTTP 与 UC 的真实 Gopeed 参数。
