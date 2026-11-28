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
- [ ] **Batch 8**：自动化架构守护（`scripts/arch-check.mjs` + 自测）+ CI 接入 + 全量终审
