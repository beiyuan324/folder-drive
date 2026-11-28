# 架构治理进度追踪

- **隔离工作区**：`d:\alone\folder-drive-arch-governance`（分支 `refactor/arch-governance`）
- **基线提交**：`56fcf49`（主工作区 `d:\alone\folder-drive` 保持只读零改动）

## 基线验证数据（Batch 0）

| 检查项 | 基线结果 | 备注 |
| --- | --- | --- |
| `npm run check` (`vue-tsc`) | 失败（已于 Batch 0 修复） | `tsconfig.json` 误包含 `vite.config.ts`，干净 `npm ci` 不含可选 `@types/node` |
| `npm test` (`scripts/*.test.mjs`) | 5/5 通过 (1.98s) | dev 进程树管理测试 |
| `npm run build` (`vite build`) | 通过 (4.09s) | 4248 modules |
| `cargo test --lib --test dependency_replacements` | 2/2 通过 | 时间格式 + AES-GCM 兼容性 |
| `npm run test:cloud` | 12/12 通过 (9.99s) | 本地 HTTPS 夹具 + 真实 Gopeed (13 次文件请求) |
| `cargo fmt --check` | 未通过 | 存在多处格式差异 |
| `cargo clippy --all-targets -- -D warnings` | 4 处 error | `error.rs:3`、`files.rs:420`、`files.rs:589`、`tasks.rs:679` |

### 基线核心文件行数

| 后端文件 | 行数 | 前端文件 | 行数 |
| --- | ---: | --- | ---: |
| `backend/routes.rs` | 1327 | `views/FileManager.vue` | 1136 |
| `backend/tasks.rs` | 1132 | `views/Downloads.vue` | 772 |
| `backend/files.rs` | 809 | `views/ParseView.vue` | 521 |
| `backend/cloud.rs` | 747 | `views/Settings.vue` | 484 |
| `backend/uc.rs` | 634 | `components/AppLayout.vue` | 437 |
| `backend/gopeed.rs` | 519 | `views/HistoryView.vue` | 351 |
| `backend/util.rs` | 357 | `api/index.ts` | 226 |
| `backend/mod.rs` | 261 | `styles/global.css` | 215 |

---

## 任务池与批次状态

- [x] **Batch 0**：隔离 Worktree 初始化、基线验证、修复 `tsconfig.json`、落盘架构文档 (`ARCHITECTURE_MAP.md` / `ADR.md` / `PROGRESS.md`)
- [x] **Batch 1**：Rust 基础设施归一（`backend/{config,winutil,db,error,util,models,crypto,settings}.rs`；8 个 lib 测试 + 1 个替换测试 + 12 个 cloud 集成测试全部通过）
- [x] **Batch 2**：官方网盘模块归一与按平台拆分（`backend/cloud/*`，删除 `backend/uc.rs`；10 个 lib 测试 + 1 个替换测试 + 12 个 cloud 集成测试全部通过）
- [x] **Batch 3**：文件树与存储迁移收口（`backend/files/{mod,storage}.rs`，唯一拥有 `files` 表；12 个 lib 测试 + 1 个替换测试 + 12 个 cloud 集成测试全部通过）
- [x] **Batch 4**：任务调度拆分与解耦（`backend/tasks/{mod,store,sync}.rs`，`updater.rs` & `gopeed.rs`；15 个 lib 测试 + 1 个替换测试 + 12 个 cloud 集成测试全部通过）
- [x] **Batch 5**：HTTP 路由薄层拆分（`backend/routes/*`）+ `tests/http_api.rs`（16 个 lib 测试 + 1 个替换测试 + 3 个 `http_api` 测试 + 12 个 cloud 测试全部通过）
- [x] **Batch 6**：前端核心层归一与领域逻辑抽取（`types` / `constants` / `utils` / `services/desktop` / `api` / `domain` / `composables` + `frontend-domain.test.mjs`；`vue-tsc` 通过、`npm test` 8/8 通过、`vite build` 4256 模块构建成功）
- [x] **Batch 7**：前端设计系统归一与巨型视图拆分（`styles/tokens.ts` + `components/files/*` + `components/downloads/*` + 补全上传/操作错误反馈；`vue-tsc` 通过、`npm test` 8/8 通过、`vite build` 4277 模块构建成功）
- [x] **Batch 8**：自动化架构守护（`scripts/arch-check.mjs` + 7 项测试）、CI 接入（`.github/workflows/release.yml`）、文档终审与全量终验通过

---

## 终版收敛对比与验证结果（Batch 8 实测）

### 核心模块重构前后对比

| 维度 | 基线状态 (`56fcf49`) | 治理后终版状态 |
| --- | --- | --- |
| HTTP 路由入口 | `backend/routes.rs`（1,327 行单体） | `backend/routes/{mod(233),system(80),files(457),tasks(120),shares(135)}.rs`（单文件 <= 457 行） |
| 任务管理域 | `backend/tasks.rs`（1,132 行，跨写 `files` 表） | `backend/tasks/{mod(479),store(384),sync(392)}.rs`（唯一拥有 `tasks` 表） |
| 文件管理域 | `backend/files.rs`（809 行，`rename` 无事务） | `backend/files/{mod(739),storage(357)}.rs`（唯一拥有 `files` 表，事务化重命名与迁移） |
| 网盘下载域 | `cloud.rs` (747L) 与 `uc.rs` (634L) 平行并存、反向依赖 | `cloud/{mod(598),uc(487),xunlei(258),baidu(223),quark(149),cookies(139),http(97)}.rs` |
| 加密与设置持久化 | `crypto.rs` (145L) 混入 DB 读写；设置与凭据分散在 3 处 | `crypto.rs` (91L 纯原语) + `settings.rs` (295L 唯一拥有 `settings` 表) |
| 文件管理视图 | `views/FileManager.vue`（1,136 行，3 处上传重复） | `FileManager.vue`（612 行）+ `components/files/*`（5 个高内聚组件）+ `domain/files.ts` (152L) |
| 离线下载视图 | `views/Downloads.vue`（772 行） | `Downloads.vue`（305 行）+ `components/downloads/*`（2 个高内聚组件）+ `domain/tasks.ts` (118L) |
| 历史与解析视图 | `HistoryView.vue` (351L) / `ParseView.vue` (521L) | `HistoryView.vue` (264L) / `ParseView.vue` (489L) + `useClipboard.ts` + `domain/shares.ts` |
| API 与桌面适配 | `api/index.ts` (226L) 混入 Tauri invoke / UI 格式化 | `api/client.ts` (106L) + `api/index.ts` (160L) + `services/desktop.ts` (60L) + `utils/format.ts` (34L) |

### 最终全量验证实测清单

| 验证项 | 命令 | 实测结果 |
| --- | --- | --- |
| 前端类型检查 | `npm run check` | 通过（exit 0，干净 `npm ci` 环境无 `@types/node` 报错） |
| 自动化架构守护 | `npm run check:arch` | 通过（检查 40 个前端文件与 32 个 Rust 文件，0 项违例） |
| 前端与工具链测试 | `npm test` | 15/15 全部通过（`arch-check` 7 + `dev` 5 + `frontend-domain` 3，2.05s） |
| 前端生产构建 | `npm run build` | 通过（4,277 模块编译完成，3.98s） |
| Rust 代码格式检查 | `cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check` | 通过（exit 0） |
| Rust 静态检查 | `cargo clippy --manifest-path src-tauri/Cargo.toml --locked --all-targets -- -D warnings` | 通过（exit 0，基线 4 处 error 已全清零） |
| Rust 单元与 HTTP 契约测试 | `cargo test --manifest-path src-tauri/Cargo.toml --locked --lib --test dependency_replacements --test http_api` | 通过（16 lib + 1 dependency_replacements + 3 http_api，共 20 项全过） |
| 官方网盘与 Gopeed 集成测试 | `npm run test:cloud` | 12/12 全部通过（真实 `gopeed-web.exe`，13 次文件请求，10.00s） |
