# 架构治理进度追踪

- Batch 0–8 的历史基线为 `56fcf49`，当时使用分支 `refactor/arch-governance`。
- 当前治理从 `5fec7ba` 接续，详见下文的批次记录和任务池。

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

## 从当前主干接续（2026-11-29）

- 基线 `5fec7ba07249d23b9dbf89a14208541d7f8775c5` 已包含上面的九批。当前分支 `codex/architecture-governance` 位于 `C:/Users/Beiyuan324/.codex/worktrees/architecture-governance-0318/folder-drive`。从该 worktree 执行 `git log --reverse --oneline 5fec7ba..HEAD` 可核对提交及回退范围。
- 隔离 worktree 使用锁文件新装 npm 依赖，从本地复制匹配清单 SHA-256 的 Gopeed。基线 `npm run check`、`npm run check:arch`（40 个前端、32 个 Rust 文件）、`npm test`（15）、`npm run build`（4,277 模块）、`cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check`、`cargo clippy --manifest-path src-tauri/Cargo.toml --locked --all-targets -- -D warnings` 均通过。`cargo test --manifest-path src-tauri/Cargo.toml --locked --lib --test dependency_replacements --test http_api` 通过 20 项。`npm run test:cloud` 通过 12 项并观测 13 次文件请求。MSVC 链接信息产生 `linker_messages` 警告，退出正常。

### Batch 9 网盘适配器与应用编排 `1eecc1e`

- 增加平台专用错误的 HTTP 契约测试，移动实现前 1/1 通过（6 个请求）。迁移 7 个路由调用，移出 `cloud` 的编排实现，保留平台 API 和现有持久化。增设反向依赖守护的正反例。
- 独立复审使用基线抽取后的函数体和路由差异核对。修正了两处格式及一个移动后未使用的 import。验收 `fmt`、严格 Clippy、架构检查均通过，Node 16/16，Rust 单元/兼容/HTTP 21/21，网盘集成 12/12（13 次文件请求）。UC 的真实上游成功及重签不在当前夹具内。

### Batch 10 存储迁移事务边界 `fb84fe3`

- 设置写入失败的 HTTP 故障注入测试在改动前后均通过。测试覆盖文件索引、任务路径、设置与内存根的回滚，核对原文件字节和目标清理。既有测试覆盖迁移成功、拒绝非空目标和不迁移切换。
- 自审核对迁移模块移动前后的事务顺序，并检查生产调用方。将迁移对文件域的依赖收紧到索引事务操作，磁盘错误复用 `ApiError::from_io`。旧入口随唯一生产调用方迁移。新增文件域方向和跨层 SQL 的架构守护正反例。
- 验收 `fmt`、严格 Clippy、架构检查通过，Node 17/17、Rust 单元/兼容/HTTP 22/22、网盘集成 12/12（13 次文件请求）。

### Batch 11 日常 Windows 集成门禁 `e0786d6`

- PR 与 `master` 推送增加只读 Windows 检查。日常集成和带标签发布复用复合动作。应用源码继续从标签检出，复合动作从发布工作流提交加载，兼容手动选择早于本批的标签。发布预检、上传和发布恢复各自的 `GH_TOKEN`，签名密钥保留原步骤作用域。
- 复审核对了 YAML 解析后的共有步骤、触发器、检出引用、签名/发布命令和凭据作用域，并用 `gh` 确认固定 Gopeed Release 已公开。`actionlint` 1.7.7 检查两份工作流通过。等价命令在隔离环境重跑通过，包括类型、架构、Rust 格式/严格 Clippy、前端构建、Node 17/17、Rust 22/22、网盘集成 12/12（13 次文件请求）。托管 runner 首次执行留待集成。

### Batch 12 本地 HTTP 端口配置与冲突回退 `aa18731`

- 新测试在基线绑定占用的回环端口时捕获 Winsock 10013 和启动 HTTP 500。Windows 下将该错误纳入同一有限端口重试窗口。回归测试确认实际端口写入 `server.port`，`/api/health` 可用。
- `src-tauri/backend-defaults.json` 供 Cargo、浏览器和 Vite 使用。复审确认构建期校验范围、原 `BASE_PORT` Rust 常量、浏览器默认范围、Vite 固定代理和测试覆盖方式。JSON 解析复用已有锁定依赖，Cargo 锁文件无变更。
- 类型、架构、Rust 格式和严格 Clippy、前端生产构建均通过。Node 18/18、Rust 23/23、网盘集成 12/12（13 次文件请求）。

### Batch 13 前端任务领域与 HTTP 编排 `6e8c3d9`

- 历史重下迁入 `stores/tasks.ts`，历史页调用该 action，任务领域计算可独立加载。用原实现建立调用基线，包含 UC 旧记录目录遍历和防循环、新会话参数、缺链接和找不到文件、通用网盘及普通 URL。迁移后用相同断言验证 Pinia action。
- 复审核对唯一视图调用方和重下函数体。架构 AST 守护增加领域层禁用 HTTP 导入的正反例。UC 成功路径的结果来自前端替身，官方协议仍待隔离夹具。
- 类型、架构、前端生产构建通过，Node 20/20。

### Batch 14 下载连接数以持久化设置为准 `777426f`

- 下载页和 UC 分享页创建任务时交给后端读取已保存的连接数。删除 UI 层带入缓存值的入口参数，保留 HTTP 调用方显式 `connections` 覆盖的兼容行为。
- 复审核对单件、批量链接、历史重下和任务创建入口。用真实 Gopeed 核对普通 HTTP 和 UC 的默认配置及显式覆盖。UC 使用本地 HTTPS 模拟直链接口，实际传输仍由 Gopeed 执行。
- 类型、架构、前端生产构建、Rust 格式和严格 Clippy 通过。Node 20/20、Rust 23/23、网盘及 Gopeed 集成 13/13（23 次文件请求）。

### Batch 15 任务列表写入后的刷新

- 基线复现暂停及删除已完成后仍复用写入前的轮询。测试观察到只读取一次，结果仍包含运行中状态与已删除记录。任务 store 现在按写入版本丢弃过期响应，再合并发起一轮读取。
- 对照检查创建、暂停、继续和删除四条调用链。保留串行请求、失败时保留快照及后台轮询。回归测试覆盖并发写完后只追加一次读取，以及过期快照未写入。
- Node 22.22.3 上类型、架构、21 项测试和前端生产构建通过。此批提交可用 `git log --oneline --grep='写入后刷新'` 定位。

### 接续任务池

| 优先级 | 证据与收益 | 状态及依赖 |
| --- | --- | --- |
| 高 | `files/storage.rs` 经 `AppState.tasks` 读写任务，任务又查询/登记文件 | Batch 10 已完成。迁移编排在 `storage_migration`，各领域持有本表操作 |
| 高 | 旧发布工作流只在标签或手动发布时运行检查 | Batch 11 已完成本地验收。集成后观察首个托管 Windows CI |
| 中 | Rust、浏览器和开发代理使用同一个默认回环端口 | Batch 12 已完成。Vite 代理仍提供相对 `/api` 调试，移除前需确认仓库外消费者 |
| 待补证 | UC 的会话、探测和重签与通用网盘有真实行为差异 | Batch 13 已锁定旧记录的前端重下调用，Batch 14 已覆盖从有效 UC 会话取链、预检及真实 Gopeed 下载。统一入口前需覆盖会话建立、目录、重签和失效分类。先为手动重定向客户端补隔离夹具 |
| 待产品决策 | ADR 中列出的破坏性变更及兼容接口移除 | 保留已建立的入口和历史字段 |
| 待桌面和联机验收 | 真实账号权限与验证码、Tauri 托盘与更新安装、GitHub 托管 CI | 本地自动检查、前端模拟和 HTTPS 夹具已通过。按正式发布验收场景逐项核对 |

### 本轮收尾验收

- Batch 9–15 分别通过各自的行为基线和迁移后检查。Batch 15 提交为 `d7ab1fb`。HTTP 路由、SQLite 表结构、加密载荷和历史记录格式沿用原契约，业务改动锁定在 Windows 端口回退、下载连接数取值和任务缓存刷新。
- Node 22.22.3 上 `npm run check`、`npm run check:arch`、`npm test`（21 项）和 `npm run build` 通过。Rust 格式与严格 Clippy 通过，Rust 单元、兼容和 HTTP 契约测试通过 23 项。HTTPS 夹具和真实 Gopeed 集成通过 13 项，观测 23 次文件请求。`actionlint` 通过两个 workflow 的静态检查。
- `npm run tauri -- build --debug --no-bundle --ci -- --locked` 成功生成 Windows 应用 `src-tauri/target/debug/folder-drive.exe`。安装器签名、实际安装、真实账号以及托管 Windows runner 的首次执行仍是集成后的验收项。
- 接续顺序以本页任务池为准。UC 后端协议补证先于合并专用入口，已知调用方继续使用现有协议。分支提交可逐批审查和回退。
