# folder-drive 架构地图

folder-drive 是 Windows 单用户桌面应用。Vue 负责文件管理、离线任务、网盘分享与设置。Tauri 托管 UI、托盘和应用更新。Rust 程序内运行仅监听回环地址的 Axum，Gopeed 为唯一外部下载进程。

## 依赖方向

```mermaid
flowchart TD
  UI["Vue 页面和组件"] --> Store["Pinia 状态与应用操作"]
  UI --> Rules["前端领域规则与设计令牌"]
  Store --> Rules
  UI --> API["HTTP API 适配"]
  Store --> API
  API --> Desktop["Tauri 能力与后端发现"]
  API --> Routes["Axum 路由与中间件"]
  Shell["Tauri 外壳、更新器与开发后端"] --> Backend["后端装配与生命周期"]
  Backend --> Routes
  Routes --> Files["文件索引与磁盘操作"]
  Routes --> Tasks["任务服务与同步"]
  Routes --> Shares["官方网盘分享编排"]
  Routes --> Migration["存储迁移"]
  Shares --> Tasks
  Shares --> Cloud["UC、夸克、百度、迅雷适配器"]
  Tasks --> Cloud
  Cloud --> HTTP["出站 HTTP 构造与直连策略"]
  Engine --> HTTP
  Tasks --> Files
  Tasks --> Engine["Gopeed 进程与 HTTP 适配"]
  Migration --> Tasks
  Migration --> Files
  Routes --> Settings["设置与加密凭据"]
  Migration --> Settings
  Tasks --> Settings
  Shares --> Settings
  Settings --> Crypto["加密原语"]
  Files --> SQLite["SQLite 连接与 schema"]
  Tasks --> SQLite
  Settings --> SQLite
```

箭头指向依赖或调用对象。页面可直接读取无前端共享快照的 API，例如分享目录与历史查询。任务写入由任务 store 统一处理。Tauri JavaScript 调用归 `src/services/desktop.ts`，前端领域规则读取类型、常量与纯工具。

## 职责与状态所有权

| 概念 | 权威来源 | 入口及边界 |
| --- | --- | --- |
| 文件及文件树 | 磁盘内容与 `backend/files` 管理的 `files` 索引 | 文件 HTTP 路由。文件 `id` 是持久化索引标识，上传和下载登记协调磁盘与 SQLite。私有的 `files/registration.rs` 持有下载完成登记、恢复日志与失败恢复 |
| 存储根与迁移 | `backend/config.rs` 定义默认位置、离线暂存路径和内存句柄，`settings` 持久化选址 | `storage_migration` 独占写入并组织同一事务，文件、任务、设置各自操作所属表 |
| 下载任务 | `backend/tasks` 拥有 `tasks` 表和状态，Gopeed 提供引擎任务状态与传输数据 | `TaskService` 创建、暂停、继续、删除、查询和同步。Gopeed 启停与通信由 `gopeed.rs` 管理 |
| 前端任务快照 | `src/stores/tasks.ts` | 布局启动轮询，下载页和通知读取快照，分享页和历史页经 store 写入。历史查询有独立的后端筛选、排序及上限 |
| 分享与会话 | `backend/cloud` 拥有平台协议，`share_downloads` 持有解析、取链、建任务及重下编排 | 保留 UC 专用 HTTP 契约。分享页持有解析与下载交互，`useShareDirectory` 持有当前目录快照，平台凭据归后端设置 |
| 持久设置与凭据 | `backend/settings.rs` 拥有表、字段键名、默认值读取与凭据访问，下载默认值和范围定义在 `src-tauri/backend-defaults.json`，`crypto.rs` 拥有密文处理 | `.secret` 与数据库共同保存。Pinia 提供客户端副本，设置页保留编辑草稿 |
| 主题与视图偏好 | `src/constants` 定义既有本地存储键，`src/styles/tokens.ts` 提供主题令牌 | 浏览器偏好保留原键名。Vite 用令牌生成全局 CSS 的共用变量，Naive UI 读取同一套具体颜色。文件图标专用配色归图标组件 |
| 更新与写入互斥 | `updater.rs` 持有已验证更新与安装流程，`update_gate` 协调安装、迁移和数据写入 | Tauri 命令与频道承载状态和进度，`src/stores/updater.ts` 持有 UI 副本 |
| 回环通信配置 | `src-tauri/backend-defaults.json` 持有起始端口与尝试数，运行时由后端绑定实际端口 | Cargo、浏览器扫描和 Vite 读取同一份默认值。桌面从 Tauri 获取当前实例端口 |
| 请求与错误 | `backend/routes` 装配路由、回环检查与 CORS，`backend/error.rs` 统一 HTTP 错误，`backend/access_log.rs` 持有日志缓冲和批次写入 | `src/api/client.ts` 处理发现、请求与错误转换。`backend/http_client.rs` 定义出站 TLS 和直连构造，平台错误由适配器归类 |
| 发布与验证 | `.github/actions/windows-checks` 持有共享 Windows 检查，`build-deps/gopeed.json` 持有固定引擎清单 | CI 和发布共用检查，正式版本保留签名和发布的独立流程 |

框架与基础设施为 Vue、Pinia、Naive UI、Vite、TypeScript、Tauri、Axum、Tokio、reqwest、SQLite 及 Gopeed。验证分为 AST 架构检查、前端规则和状态测试、Rust 单元与本地 HTTP 契约、官方网盘 HTTPS 夹具与真实 Gopeed。实际账号、Windows 托盘与安装器仍需对应环境验收。
