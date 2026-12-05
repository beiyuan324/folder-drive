# 架构决策记录（ADR）

---

> 状态：ADR-001 ~ ADR-007 已在 `refactor/arch-governance` 分支全面落地，并由 `scripts/arch-check.mjs` 与 CI 工作流持续守护。

## ADR-001：前端 tsconfig 与 Node 构建脚本隔离（零新增依赖）

- **背景**：在隔离 worktree 执行干净 `npm ci` 后，`npm run check`（`vue-tsc --noEmit`）因 `vite.config.ts` 使用 `node:path` 与 `__dirname` 而报错。原因是 `package-lock.json` 中 `@types/node` 仅为 `vite` 的可选 `peerDependency`，干净安装不会包含它。
- **决策**：将 `vite.config.ts` 移出浏览器前端 `tsconfig.json` 的 `include` 范围（保留 `src/**/*.ts`, `src/**/*.d.ts`, `src/**/*.vue`），不新增 `@types/node` 依赖。
- **后果**：干净 `npm ci` 环境下的 `vue-tsc` 检查不再受宿主可选 peerDependency 影响。

## ADR-002：统一数据路径真源与 Windows OS 原语

- **背景**：`data_dir` 内部子路径（`tmp/`、`torrents/`、`access.log`、`.secret`、`server.port`）分散在 `lib.rs`、`backend/mod.rs`、`crypto.rs`、`routes.rs`、`tasks.rs` 中各自 `.join(...)`；`TerminateProcess`、`CREATE_NO_WINDOW`、`strip_verbatim` 在 `lib.rs`、`util.rs`、`winutil.rs` 多处重复。
- **决策**：`backend/config.rs::Paths` 作为 `data_dir` 内部路径的唯一权威源；`backend/winutil.rs` 收口全部 Windows 进程、路径前缀清洗、重解析点检测、回收站和资源管理器定位原语。
- **后果**：新增或调整本地数据子目录只需修改 `Paths` 一处；Windows FFI 仅保留在 `winutil.rs`。

## ADR-003：分离纯加密原语与设置/凭据持久化

- **背景**：`backend/crypto.rs` 同时负责 AES-256-GCM 加解密和 SQLite `settings` 表 / `uc_cookie` 读写，而另外三家网盘凭据写在 `routes.rs`，下载配置读写写在 `tasks.rs`。
- **决策**：`crypto.rs` 回归纯加密原语模块（不依赖 `rusqlite`）；新建 `backend/settings.rs` 作为 `settings` 表、下载配置与四平台加密凭据的唯一权威模块。
- **后果**：`crypto.rs` 无数据库耦合；所有设置项键名和加解密访问路径收口。

## ADR-004：统一官方网盘四平台模块边界

- **背景**：`uc.rs`（634 行）与 `cloud.rs`（747 行）平行存在，且 `cloud.rs` 反向调用 `uc::merge_cookies`；同时 `routes.rs` 承载了约 300 行的云盘下载创建与历史重下编排。
- **决策**：建立 `backend/cloud/` 模块树（`mod.rs`, `cookies.rs`, `http.rs`, `quark.rs`, `baidu.rs`, `xunlei.rs`, `uc.rs`），删除旧 `uc.rs`；编排逻辑归口 `cloud/mod.rs`，`routes/shares.rs` 仅作 HTTP 适配。
- **后果**：保留 `/api/uc/*` 和 `/api/cloud/*` 全部既有 HTTP 契约，消除内部反向依赖和 3 平台混写分支。

## ADR-005：严格 SQLite 表所有权（`files` / `tasks` / `settings`）

- **背景**：`updater.rs`、`tasks.rs`、`files.rs`、`routes.rs` 存在跨模块直接读写其他表的情况。
- **决策**：确立单一表所有权并由 `arch-check` 强制守护：
  - `files` 表 SQL 仅允许存在于 `backend/files/` 与 `db.rs`；
  - `tasks` 表 SQL 仅允许存在于 `backend/tasks/` 与 `db.rs`；
  - `settings` 表 SQL 仅允许存在于 `backend/settings.rs` 与 `db.rs`。
  - 跨模块需求（如存储迁移需同事务更新 `tasks` 与 `settings`、任务完成需登记文件到 `files`、更新器需查询活跃任务数）均通过目标所有者的受控方法调用完成。
- **后果**：schema 变更局部化，消除隐式 SQL 耦合。

## ADR-006：前端单向分层与桌面能力隔离

- **背景**：`@tauri-apps/*` 散落在 `api/index.ts`、`stores/updater.ts`、`views/Settings.vue`、`components/WindowControls.vue`；纯领域逻辑和 UI 耦合在千行级 SFC 中；`types/index.ts` 混入运行时对象。
- **决策**：确立 `types → constants → utils → services/desktop → api → domain → stores/composables → components/views` 单向分层；`@tauri-apps/*` 仅允许由 `src/services/desktop.ts` 导入。
- **后果**：核心领域逻辑（`utils`、`domain`）完全脱离浏览器与 Tauri 运行时，可在 Node 测试中直接验证。

## ADR-007：零新增依赖的自动化架构守护

- **背景**：项目刚经历严格依赖精简（`DEPENDENCY_AUDIT.md`），应避免重新引入繁重工具链。
- **决策**：复用已安装的 `typescript` 编译器 AST 能力编写 `scripts/arch-check.mjs`，配合 `cargo clippy`、`cargo fmt` 和 `vue-tsc` 在 CI 中阻断架构熵回归。

---

## 待确认产品/破坏性变更事项（本轮严守向后兼容，仅记录决策备忘）

1. **HTTP API 合并空间**：当前 `/api/uc/*`（`/api/uc/parse`、`/api/uc/list-folder`、`/api/uc/download`、`/api/cookie`）与 `/api/cloud/*`（`/api/cloud/*`、`/api/cloud/credentials/{platform}`）功能平行。未来如确认无外部调用方依赖旧 `/api/uc/*` 路径，可统一收敛到 `/api/cloud/*`。
2. **`localStorage` 键名**：当前沿用历史键名 `ucd2-theme`、`ucd2-auto-update`、`ucd2-view` 以保留升级用户偏好；若未来需要重命名为 `folder-drive-*`，需配合一次性读取回退迁移。
3. **UC 历史重下接口**：当前夸克/百度/迅雷走后端 `POST /api/cloud/redownload/:id`，UC 仍由前端遍历子目录并调用 `ucParse`/`ucDownload`。后续可评估是否将 UC 也并入统一后端重下接口。
4. **原生托盘导航方式**：`lib.rs` 托盘菜单「下载管理」当前使用 `window.eval("location.hash = '#/downloads'")`，后续可考虑改为 Tauri 事件通知 Vue Router。

## ADR-008 分享应用编排与网盘适配器分离（2026-11-29）

`share_downloads` 持有分享请求、历史重下和任务创建的编排，`cloud` 持有外部会话及平台协议。保留现状会让 `settings` 和 `tasks` 与适配器形成循环。将编排塞进 Axum 路由会把服务流程移到 HTTP 边界。提取到现有后端的私有模块可保持路由薄层，并维持一个协议实现。

`/api/uc/*` 继续使用独立请求、会话和错误契约，`/api/cloud/*` 的通用入口继续拒绝 UC。两者仍由原前端调用。`cloud::{parse_link,parse,list_folder,resolve}` 由官方协议集成测试直接调用。现有架构脚本检查 `cloud/*` 对应用状态、设置、任务和编排的直接路径引用。增加 UC 成功和续签夹具后，再评估能否合并重下流程。

## ADR-009 存储迁移由应用层持有事务（2026-11-29）

`backend/storage_migration.rs` 持有写入许可、磁盘复制和清理、SQLite 事务与内存存储根切换。`files`、`tasks`、`settings` 各自实现本表的迁移动作，接收同一个事务。将编排留在文件域会依赖任务和全局状态。给三个领域分开提交则损失原子性。

继续保留 `PUT /api/settings/storage-dir` 的返回和失败行为。原 `files::storage` 在当前项目无外部消费者，路由及单元测试随模块迁移。架构规则禁止文件域依赖任务、全局状态和迁移编排，故障注入测试锁定数据库与磁盘回滚的行为。

## ADR-010 日常集成与发布共用 Windows 验证（2026-11-29）

Windows 复合动作持有依赖准备与验证命令。PR 和 `master` 推送使用只读权限执行同一套检查，再验证前端生产构建。正式发布保留标签源码、签名和发布动作。通过工作流提交的独立检出加载复合动作，手动选择旧标签时仍能使用当前验证步骤。按步骤传递 `GH_TOKEN`，签名密钥仅由既有发布预检和签名打包消费。

两份工作流经 `actionlint` 检查，并与基线逐项比较共享命令、发布触发器、检出引用和凭据作用域。GitHub 托管 runner 的首次运行是集成后的验收点。

## ADR-011 默认回环端口由一份配置定义（2026-11-29）

`src-tauri/backend-defaults.json` 同时供 Rust 服务启动、浏览器端口探测、设置页显示和 Vite 代理读取。沿用现有 Cargo 构建脚本生成编译期常量，配置无效时构建失败。浏览器探测在后端启动前就需要知道扫描范围，Vite 仍为相对 `/api` 请求提供默认端口代理。改变端口范围时，需要同时调整明确锁定兼容行为的前后端测试。

## ADR-012 任务领域与历史重下分层（2026-11-29）

任务 store 持有历史重下的请求编排，任务领域模块负责状态与显示计算。移动编排复用现有任务 action 边界，领域计算可单独测试。UC 的目录遍历和当前会话参数保持原调用顺序。架构检查禁止领域层直接导入 API，前端替身测试验证旧历史记录的兼容行为。

## ADR-013 下载连接数由任务服务解析（2026-11-29）

设置模块持久化默认连接数。普通 UI 创建依赖 `TaskService` 读取设置，Pinia 中的副本用于展示和编辑。HTTP 请求仍可传入 `connections` 覆盖，百度等平台的既有分支保持原语义。集成测试核对 HTTP 与 UC 的真实 Gopeed 参数。
