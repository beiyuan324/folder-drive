# folder-drive 架构测绘与治理终版记录

> 治理分支：`refactor/arch-governance`（基线快照 `56fcf49` -> Batch 0~8 全部收敛落盘）  
> 适用范围：Tauri v2 + Vue 3 / TypeScript / Naive UI + Rust / axum + SQLite + Gopeed (`gopeed-web.exe`)

---

## 1. 模块依赖图（目标与现状对比）

### 1.1 现状问题概览

```mermaid
flowchart TD
  subgraph Frontend["前端（现状耦合点）"]
    Views["Views (FileManager 1136L / Downloads 772L / ParseView 521L / Settings 484L / HistoryView 351L)"]
    Comps["Components (AppLayout / WindowControls / AppUpdateSettings / DriveCredentialSettings / FileIcon / FileThumbnail)"]
    Stores["Stores (files / tasks / settings / updater)"]
    Api["api/index.ts (含 formatSize / formatSpeed / revealInFolder / Tauri invoke)"]
    Types["types/index.ts (含运行时对象 driveNames)"]
    Views --> Api
    Views --> Stores
    Views --> Types
    Views -->|直接 import dialog| TauriPlugin["@tauri-apps/plugin-dialog"]
    Comps -->|直接 import window| TauriApi["@tauri-apps/api"]
    Stores --> Api
    Stores -->|直接 import core| TauriApi
    Api -->|直接 import core| TauriApi
    Api --> Types
  end

  subgraph Backend["Rust 后端（现状耦合点）"]
    Lib["lib.rs (重复 TerminateProcess / strip_verbatim / port_file_path)"]
    Updater["updater.rs (直接 SQL 查询 tasks 表)"]
    Routes["routes.rs 1327L (HTTP + 迁移编排 + 凭据存储 + 云盘下载编排)"]
    Files["files.rs 809L (files 表 + 迁移复制 + 回收站)"]
    Tasks["tasks.rs 1132L (tasks 表 + 测速 + UC 刷新 + 跨层写 files 表)"]
    Cloud["cloud.rs 747L (3 平台混写) -> uc.rs (依赖反转)"]
    Uc["uc.rs 634L (独立体系 + Cookie 解析)"]
    Crypto["crypto.rs 145L (AES-GCM + settings 表 + uc_cookie)"]
    Lib --> BackendMod["backend/mod.rs"]
    Updater --> Tasks
    Updater -.->|跨层直查 tasks| DB[(SQLite)]
    Routes --> Files
    Routes --> Tasks
    Routes --> Cloud
    Routes --> Uc
    Routes --> Crypto
    Tasks -->|跨层写 files 表| Files
    Tasks --> Uc
    Cloud --> Uc
  end
```

### 1.2 目标演进架构

```mermaid
flowchart TD
  subgraph FE["前端单向分层"]
    FE_Types["types"] --> FE_Const["constants"]
    FE_Const --> FE_Utils["utils"]
    FE_Utils --> FE_Svc["services/desktop (唯一 @tauri-apps/* 入口)"]
    FE_Svc --> FE_Api["api (client + facade)"]
    FE_Api --> FE_Dom["domain (files / tasks / shares)"]
    FE_Dom --> FE_Stores["stores & composables"]
    FE_Stores --> FE_UI["components & views"]
  end

  subgraph BE["Rust 后端领域边界"]
    BE_Lib["lib.rs & updater.rs (Tauri 壳)"] --> BE_Routes["routes/{mod,system,files,tasks,shares} (薄 HTTP 适配)"]
    BE_Routes --> BE_Files["files/{mod,storage} (唯一拥有 files 表)"]
    BE_Routes --> BE_Tasks["tasks/{mod,store,sync} (唯一拥有 tasks 表)"]
    BE_Routes --> BE_Cloud["cloud/{mod,cookies,http,quark,baidu,xunlei,uc} (四平台统一)"]
    BE_Routes --> BE_Settings["settings.rs (唯一拥有 settings 表)"]
    BE_Tasks --> BE_Files
    BE_Tasks --> BE_Cloud
    BE_Tasks --> BE_Gopeed["gopeed.rs"]
    BE_Tasks --> BE_Settings
    BE_Files --> BE_Settings
    BE_Settings --> BE_Crypto["crypto.rs (纯 AES-256-GCM)"]
    BE_Files & BE_Tasks & BE_Gopeed & BE_Lib --> BE_Win["winutil.rs & config.rs & util.rs & db.rs"]
  end
```

---

## 2. 状态所有权地图（State Ownership Map）

| 状态/存储载体 | 权威位置（基线） | 越界访问（基线） | 目标唯一所有者 |
| --- | --- | --- | --- |
| SQLite `files` 表 | `backend/files.rs` | `tasks.rs`（`register_into_tree` / `unique_dir` 直写 `files`） | `backend/files/{mod,storage}.rs` |
| SQLite `tasks` 表 | `backend/tasks.rs` | `updater.rs`（直查活跃任务数）；`routes.rs`（`set_storage_dir` 直查未完成任务）；`files.rs`（迁移更新 `target_dir`） | `backend/tasks/store.rs`（迁移通过事务辅助方法受控暴露） |
| SQLite `settings` 表 | `backend/crypto.rs` | `tasks.rs`（自写 `get_setting_locked`）；`files.rs`、`routes.rs`（迁移事务内直写 `settings`） | `backend/settings.rs` |
| `.secret` 密钥与加解密 | `backend/crypto.rs` | 无（但 `crypto.rs` 混入了数据库读写） | `backend/crypto.rs`（纯加密原语） |
| `data_dir` 子路径拼装 | `backend/config.rs` (`Paths`) | `lib.rs`、`backend/mod.rs`、`crypto.rs`、`routes.rs`、`tasks.rs` 各处 `.join(...)` | `backend/config.rs` (`Paths`) |
| 运行时 `storage_dir` | `backend/config.rs` (`Storage`) | 仅 `files.rs` / `routes.rs` 切换 | `backend/config.rs` + `backend/files/storage.rs` |
| 安装与迁移独占锁 | `backend/update_gate.rs` (`UpdateGate`) | 无 | `backend/update_gate.rs` |
| Gopeed 进程与 REST | `backend/gopeed.rs` (`GopeedManager`) | `lib.rs` 另保留 `gopeed_pid` 兜底强杀 | `backend/gopeed.rs` + `backend/winutil.rs` |
| 前端持久化键 (`ucd2-*`) | 分散在 `settings.ts`、`updater.ts`、`FileManager.vue` | 3 处各自硬编码字符串 | `src/constants/index.ts` (`STORAGE_KEYS`) |
| 前端分享解析状态 | `ParseView.vue` 组件本地 `ref` | 仅在 `ParseView.vue` 内使用 | `ParseView.vue` + `src/domain/shares.ts` |
| 前端文件/任务/设置/更新全局态 | Pinia stores (`files` / `tasks` / `settings` / `updater`) | 无 | `src/stores/*` |

---

## 3. 重复实现清单

| 语义 | 现有平行/重复实现 | 计划收敛方案 |
| --- | --- | --- |
| Windows `TerminateProcess` / `CREATE_NO_WINDOW` | `lib.rs` 与 `backend/winutil.rs` 各定义一套 FFI 与常量 | 统一收口到 `backend/winutil.rs` |
| 去除 `\\?\` verbatim 前缀 | `lib.rs::strip_verbatim` 与 `backend/util.rs::canonical_path` | 统一到 `winutil::strip_verbatim` |
| 文件名非法字符集与清洗 | `files.rs::valid_name`、`tasks.rs::register_into_tree`、`routes.rs::create_cloud_download` | `util::is_valid_filename` / `util::sanitize_filename`（保持各处既有语义） |
| JSON 标量提取 | `cloud::text`/`cloud::size`、`tasks::value_string`/`value_u64`、`util::value_i64`、`uc::normalize_item` | 统一到 `util::json_*` 系列函数 |
| `OsRng` 随机数/hex 后缀生成 | `gopeed.rs`、`routes.rs::random_suffix`、`tasks.rs` | 统一到 `util::random_u64` / `util::random_hex` |
| `ParentRef` 解析 | `models.rs::ParentRef::parse`、`routes.rs::parent_from_query`、`routes.rs::parse_parent_string` | 统一到 `models.rs::ParentRef` |
| `files` / `tasks` 列清单 | `files.rs` 4 处 9 列；`tasks.rs` 5 处 13 列 | `FILE_COLUMNS` / `TASK_COLUMNS` 常量 |
| 网盘解析/目录/下载 | `uc.rs` 一套 + `cloud.rs` 另一套（且 `cloud.rs` 反向依赖 `uc::merge_cookies`） | `backend/cloud/{mod,cookies,http,quark,baidu,xunlei,uc}.rs` |
| `gopeed.rs` 清理运行态 | `mark_exited`、`child_exited`、`stop` 三处重复清 `pid`/`base`/`pid_sink` | 内部 `clear_runtime_state()` |
| 前端任务标题与大小提取 | `Downloads.vue` (`taskTitle`/`taskTotal`) 与 `HistoryView.vue` (`fileName`) | `src/domain/tasks.ts` |
| 前端剪贴板复制 + 1.8s 反馈 | `HistoryView.vue::copyLink` 与 `Settings.vue::copyStoragePath` | `src/composables/useClipboard.ts` |
| 前端上传逻辑与错误弹窗 | `FileManager.vue` 中 `onDrop`、`onModalDrop`、`onModalFileChange` 3 处重复 | 合并为单一 `handleUpload` |
| 前端设计色板与表格样式 | `styles/theme.ts`、`styles/global.css`、视图内硬编码 hex (`#ef4444`/`#f59e0b`/`#c42b1c`) 与 `.n-table` 覆写 | `src/styles/tokens.ts` + `src/styles/global.css` |

---

## 4. 技术方案清单（Tech Stack）

- **桌面宿主与原生壳**：Tauri v2 (`tauri`, `tauri-plugin-dialog`, `tauri-plugin-updater`, Windows `tray-icon` & Win32 `kernel32` FFI)
- **后端 HTTP & 异步运行时**：`axum 0.8` + `tokio 1` + `tokio-util`（流式下载/Range）
- **本地存储**：SQLite (`rusqlite 0.37 bundled`, WAL + 外键) + 本机文件系统事实源 + AES-256-GCM (`aes-gcm` + `base64` + `rand_core::OsRng`)
- **外部下载引擎与网络**：`gopeed-web.exe`（本地随机端口 + 随机 token REST API）+ `reqwest 0.13` (`rustls` + `ring`)
- **前端界面栈**：Vue 3.5 + TypeScript 5.9 (`vue-tsc 3.1`) + Vite 7 + Pinia 3 + Vue Router 4 + Naive UI 2.42 + Phosphor Icons
- **测试与工具链**：`node --test`、Rust 内置单元测试与集成测试、`scripts/test-cloud.mjs`（Node 本地 TLS/HTTP 夹具 + 真实 Gopeed）

---

## 5. 规范偏离清单（基线发现）

1. **构建基线偏离**：`tsconfig.json` 将 `vite.config.ts` 包含在应用编译范围内，但 `package-lock.json` 中 `@types/node` 为可选 peer 依赖，导致全新 `npm ci` 下 `npm run check` 失败（已于 Batch 0 修复）。
2. **Clippy 与格式偏离**：基线 `cargo fmt --check` 未通过；`cargo clippy --all-targets -- -D warnings` 有 4 处报错（`error.rs:3`、`files.rs:420`、`files.rs:589`、`tasks.rs:679`）。
3. **跨层与大文件熵增**：`routes.rs`（1,327 行）、`tasks.rs`（1,132 行）、`FileManager.vue`（1,136 行）、`Downloads.vue`（772 行）、`cloud.rs`（747 行）、`files.rs`（809 行）承担过多职责。
4. **前端静默异常与事务缺失**：`FileManager.vue` 多处操作（新建目录、重命名、移动、拖拽上传）及 `Downloads.vue`（暂停、继续、删除、清空已完成）缺少 `try/catch` 错误提示；`files.rs::rename` 修改父子多行路径未使用 SQLite 事务。
5. **路由上传临时文件残留**：`routes.rs::upload_files` 在批量注册中途失败时，未清理已写入 `tmp/` 的其余临时文件。

## 6. 当前主干复勘（基线 `5fec7ba`，2026-11-29）

前五节保留上一轮的历史对照。本节记录从现有入口重新核对的运行边界及后续目标。模块所有者为职责归属，交叉修改以公开契约和集成测试为准。

| 入口及实际调用方 | 权威模块、公开契约和派生状态 | 证据边界 |
| --- | --- | --- |
| `src-tauri/src/main.rs` → `lib.rs::run/start_backend`，以及浏览器开发的 `scripts/dev.mjs` → `examples/folder-drive-server.rs` | `backend/mod.rs::start` 装配轴，监听回环端口并写 `server.port`，预热 Gopeed，启动同步任务。`config.rs::{Paths,Storage}` 管理数据路径与活动存储根。`FOLDER_DRIVE_DATA_DIR`、`FOLDER_DRIVE_STORAGE_DIR`、`GOPEED_PATH` 在各自边界读取 | 核对了启动代码和开发进程退出测试。单实例本地契约有自动测试，真实托盘生命周期仍需桌面验收 |
| `src/main.ts` → `App.vue` → `router/index.ts` 和 `components/AppLayout.vue` | `styles/{tokens,theme,global.css}` 持有 Naive UI 主题与全局样式。路由装载五个视图，`domain/*` 持有可独立验证的前端规则，`services/desktop.ts` 封装 Tauri 调用 | 类型、构建、领域测试已运行。键盘、拖放、托盘和主题切换需人工验收 |
| `src/api/{index,client}.ts` → Axum `routes/mod.rs` → `routes/{system,files,tasks,shares}.rs` | Rust `models.rs` 与路由响应定义线协议，`src/types/index.ts` 是消费端投影。`api/client.ts` 持有 API 地址缓存、只读请求的网络重试，写入只尝试一次。注入地址 → Tauri 端口 → 回环探测 | `tests/http_api.rs` 锁定状态码、字段、Range 和错误。仅以类型检查约束 TS 投影，尚无完整线协议生成或全量比对 |
| `FileManager.vue` → `stores/files.ts` → `/api/files`、`/api/tree`、`/api/search` | 磁盘持有文件内容，`files` 模块持有 SQLite 文件树视图与文件定位。前端列表与搜索是可刷新投影，store 丢弃已经过期的请求结果。切换存储根时 SQLite 保持跨表原子提交 | 本地测试覆盖文件创建、读写、树、搜索、下载和部分迁移。占用文件、真实用户目录和进程中断恢复需单独验收 |
| `Downloads.vue`、`HistoryView.vue`、`AppLayout.vue` → 任务和历史 API | `tasks/store.rs` 写 SQLite 任务生命周期，Gopeed 持有引擎实时状态，`tasks/sync.rs` 合并状态并由 `files` 登记完成文件。`stores/tasks.ts` 持有前端轮询缓存，通知订阅实际状态变化。历史读取持久化任务 | Gopeed 夹具覆盖三个网盘的下载、暂停、恢复、登记和重下。UC 会话取链、探测、过期刷新需独立夹具 |
| `ParseView.vue`、`HistoryView.vue`、`DriveCredentialSettings.vue` → 分享及凭据 API | `share_downloads.rs` 编排分享、凭据读取和任务创建。`cloud/*` 持有平台协议。`settings.rs` 独占 `settings` 表，`crypto.rs` 持有 AES-GCM 编解码，数据目录 `.secret` 是密钥权威。解析 session 是视图本地状态，重下读取任务定位数据并重新解析 | 自动测试覆盖加密存储、外部来源拒绝、平台错误、官方契约夹具及 Gopeed。真实账号、验证码、权限及 UC 上游成功路径仍需验收 |
| `AppUpdateSettings.vue`、`AppUpdateNotice.vue` → `stores/updater.ts` → `services/desktop.ts` → `updater.rs` | Tauri 更新插件负责签名校验和安装，`updater.rs` 持有下载/安装状态，与任务和存储迁移共用 `update_gate.rs`。用户的自动检查偏好在本机浏览器存储中 | HTTP 写锁有契约测试。UAC、安装失败恢复和首次运行的数据接续仍需桌面验收 |
| Axum 请求、Gopeed 退出、网盘/SQLite 失败 | `routes/mod.rs` 持有 Origin、Host、CORS 与写入守卫。API 无独立账号会话，凭据用于访问网盘。`error.rs` 定义 HTTP 错误载荷。`access_log.rs` 缓冲批写本地访问日志，Gopeed、启动和更新另有各自错误出口 | 本地夹具覆盖回环契约与外部来源拒绝，访问日志尚无保留周期或统一追踪需求 |
| `package.json`、`Cargo.toml`、`tauri.conf.json`、`build-deps/gopeed.json`、`.github/workflows/release.yml` | npm/Cargo 锁文件控制依赖。Tauri 管 Windows 资源和更新配置，Gopeed 清单固定附件和内容哈希，CI 发布前运行架构、构建和契约检查 | 本机执行了各语言检查。签名打包、发布与真实安装分别在发布环境验收 |

### 6.1 依赖方向与并行修改边界

```text
桌面宿主 / 浏览器开发入口 → backend 装配 → HTTP 路由
  shares → share_downloads → cloud、settings、tasks
  tasks → cloud::uc、settings、gopeed、files
  files → 文件系统、SQLite 文件索引
  settings → cloud 的平台校验、SQLite 设置、crypto
  存储迁移编排 → files、tasks、settings、UpdateGate
  updater → UpdateGate、任务活动状态、Gopeed 生命周期
前端视图 → Pinia / 组件组合逻辑 → API 或桌面适配
任务列表 → stores/tasks 持有缓存和写入版本，丢弃写入前发出的轮询响应
前端视图与 store → 纯领域规则 / 类型 / 格式和设计令牌
任务历史视图 → stores/tasks::redownload → HTTP API（领域层禁用 HTTP 导入）
```

平台协议、任务调度/登记、文件树/磁盘、设置/加密、UI 与工具链可按上述路径分派独立修改。共享接缝为 HTTP 路由及 DTO、`AppState` 装配、迁移事务、入口配置和设计令牌。涉及接缝时由契约所属模块先提交接口或契约测试，调用方再接入，避免并发修改共享文件。Rust 检查守住已经修复的依赖边界，其他 Rust 引用以源码和编译接口核查。

### 6.2 已证实的重复、例外与补证项

| 事项 | 真实调用方与行为差异 | 处理与证据 |
| --- | --- | --- |
| 网盘适配与应用编排同模块，造成两个依赖环 | `routes/shares.rs` 既经 `cloud/mod.rs` 调用 `tasks.create`，任务同步又调用 `cloud::uc`。`settings.rs` 调用 `cloud::platform_name`，原网盘编排又读 settings | Batch 9 拆出 `share_downloads`。保留 `/api/uc/*` 与 `/api/cloud/*` 两组协议和请求格式，以及被 `tests/cloud_downloads.rs` 使用的适配器接口 |
| 文件域和迁移编排同目录 | 基线 `files/storage.rs` 通过 `AppState.tasks` 判断并迁移任务。`tasks/{mod,sync}.rs` 又消费 `files` 查询和登记能力 | Batch 10 将跨领域迁移上移，由各表所有者参与同一事务 |
| 端口发现和 Vite 固定代理并存 | `api/client.ts::detectBase` 探测实际服务，Vite 相对 `/api` 代理到默认端口。仓库内正常调用使用绝对地址。代理的仓库外调试消费者待确认 | Batch 12 将默认端口范围归入 `src-tauri/backend-defaults.json`。Rust 契约测试覆盖冲突回退及 `server.port`，前端测试核对探测范围及代理目标 |
| 公共网盘 API 与 UC 专用 API | `api/index.ts` 按平台选择端点，`cloud::uc` 特有会话 Cookie、探测、重签和错误语义 | 保留独立端点及持久化格式。Batch 13 将历史重下移入 `stores/tasks.ts` 并验证旧 UC 记录仍能遍历目录。统一后端编排前须补 UC 协议夹具 |
| 发布前门禁与日常集成门禁 | 基线 `release.yml` 只由 tag 或手动调用 | Batch 11 将 Windows 验证收口到 `.github/actions/windows-checks/action.yml`，由 `ci.yml` 和 `release.yml` 调用。托管 runner 待首次执行 |
| 下载连接数的权威来源 | `settings.rs` 写入 SQLite 配置，`tasks/mod.rs::create_gopeed_task` 读取持久化值并保留请求级覆盖。下载页和分享页曾把 Pinia 缓存当作显式覆盖 | Batch 14 普通 UI 请求使用后端保存值，设置页仍显示配置投影。测试读取真实 Gopeed 的任务选项，覆盖 HTTP 与 UC 的默认值及显式覆盖 |
