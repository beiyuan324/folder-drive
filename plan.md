# folder-drive 架构与 Rust 后端集成

## 目标

将原本独立的本地 HTTP 后端改为 Rust 实现并集成到 Tauri 主进程，移除 Node 后端运行时和 sidecar，保留 Vue 前端、HTTP API、SQLite 数据和 Gopeed 下载引擎；统一支持 UC、夸克、百度、迅雷官方分享下载。

## 最终架构

```text
folder-drive.exe
  ├─ Tauri v2 壳
  ├─ Rust axum HTTP 后端（进程内，127.0.0.1:17210 起步）
  └─ gopeed-web.exe（唯一外部下载子进程）
```

端口冲突时最多尝试 20 个连续端口。Rust 后端绑定成功后写入 `%APPDATA%/folder-drive/server.port`，前端继续使用 Tauri `get_server_port` 和浏览器端口扫描逻辑。

## Rust 模块

- `backend/config.rs`：数据目录（`Paths` 统一内部路径）、默认/运行时存储目录句柄
- `backend/winutil.rs`：Windows 进程管理（`CREATE_NO_WINDOW` / `terminate_pid`）、路径前缀清洗、重解析点检测、回收站删除与资源管理器定位
- `backend/db.rs`：SQLite WAL、外键、表结构初始化、旧表 `metadata` 迁移与锁辅助
- `backend/crypto.rs`：纯 AES-256-GCM 密钥与加解密原语（`v1:{iv}:{tag}:{data}`）
- `backend/settings.rs`：唯一拥有 `settings` 表，负责设置项、下载配置与四平台加密凭据持久化
- `backend/files/{mod,storage}.rs`：唯一拥有 `files` 表，负责文件树 CRUD、事务化重命名/移动、上传、Range/HEAD 下载、完成文件登记及存储目录迁移
- `backend/gopeed.rs`：gopeed 子进程、随机端口/token、REST 客户端、健康检查和自动重启
- `backend/tasks/{mod,store,sync}.rs`：唯一拥有 `tasks` 表，负责任务调度创建、生命周期、轮询同步、进度/速度计算和直链刷新
- `backend/cloud/{mod,cookies,http,quark,baidu,xunlei,uc}.rs`：四平台官方网盘统一解析、目录列表、直链取链与下载编排
- `updater.rs`、`backend/update_gate.rs`：签名更新和安装写入互斥
- `backend/routes/{mod,system,files,tasks,shares}.rs`：薄 `/api/*` HTTP 适配层、CORS、multipart 清理和错误映射
- `backend/access_log.rs`：批量写入访问日志

## API 兼容要求

保留健康检查、设置、存储目录迁移、文件 CRUD、目录树、搜索、祖先链、Range/HEAD 下载、临时 torrent 上传、任务配置和生命周期、UC 与通用 cloud parse/list-folder/download、cloud redownload/credentials、Cookie、history 全部接口。

响应字段继续使用前端现有的 snake_case 文件/任务字段和 camelCase 设置/UC 字段。仅允许 Tauri 和回环网页来源，校验回环 Host；保留 OPTIONS 预检、Range 响应头及中文错误消息。

## 数据兼容

- 数据库为 `%APPDATA%/folder-drive/data/folder-drive.db`。
- 文件树和任务表结构不变；旧 tasks 表缺失 `metadata` 时自动迁移。
- 存储根默认为 `%APPDATA%/folder-drive/storage`，设置接口支持迁移并同步 DB 路径。
- Cookie 密钥仍为 `.secret` 的 32 字节内容，密文格式为 `v1:{iv_b64}:{tag_b64}:{data_b64}`。
- `storage/offline/` 用于 gopeed 任务临时文件，完成后登记到文件树。

## 构建与运行

- `npm run dev` 同时启动 `folder-drive-server` Rust 开发入口和 Vite。
- `npx tauri dev` 使用 Tauri 主进程内的 Rust 后端。
- `npm run tauri:build` 只构建 Vue 前端，再构建 Release Tauri/NSIS 包。
- 包内保留 `gopeed-web.exe` 资源，不再配置 Node sidecar 或旧后端资源。

## 稳定版本维护

现有 `npm run test:cloud` 通过本地 HTTPS 官方接口契约夹具和真实 Gopeed 覆盖多网盘下载。项目检查、构建和验证命令仅在用户明确要求时执行。
