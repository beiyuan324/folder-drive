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
