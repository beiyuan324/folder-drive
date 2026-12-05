| `Downloads.vue`、`HistoryView.vue`、`AppLayout.vue` → 任务和历史 API | `tasks/store.rs` 写 SQLite 任务生命周期，Gopeed 持有引擎实时状态，`tasks/sync.rs` 合并状态并由 `files` 登记完成文件。`stores/tasks.ts` 持有前端轮询缓存，通知订阅实际状态变化。历史读取持久化任务 | Gopeed 夹具覆盖三个网盘的下载、暂停、恢复、登记和重下。UC 会话取链、探测、过期刷新需独立夹具 |
| `ParseView.vue`、`HistoryView.vue`、`DriveCredentialSettings.vue` → 分享及凭据 API | `share_downloads.rs` 编排分享、凭据读取和任务创建。`cloud/*` 持有平台协议。`settings.rs` 独占 `settings` 表，`crypto.rs` 持有 AES-GCM 编解码，数据目录 `.secret` 是密钥权威。解析 session 是视图本地状态，重下读取任务定位数据并重新解析 | 自动测试覆盖加密存储、外部来源拒绝、平台错误、官方契约夹具及 Gopeed。真实账号、验证码、权限及 UC 上游成功路径仍需验收 |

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


| 公共网盘 API 与 UC 专用 API | `api/index.ts` 按平台选择端点，`cloud::uc` 特有会话 Cookie、探测、重签和错误语义 | 保留独立端点及持久化格式。Batch 13 将历史重下移入 `stores/tasks.ts` 并验证旧 UC 记录仍能遍历目录。统一后端编排前须补 UC 协议夹具 |
| 发布前门禁与日常集成门禁 | 基线 `release.yml` 只由 tag 或手动调用 | Batch 11 将 Windows 验证收口到 `.github/actions/windows-checks/action.yml`，由 `ci.yml` 和 `release.yml` 调用。托管 runner 待首次执行 |
| 下载连接数的权威来源 | `settings.rs` 写入 SQLite 配置，`tasks/mod.rs::create_gopeed_task` 读取持久化值并保留请求级覆盖。下载页和分享页曾把 Pinia 缓存当作显式覆盖 | Batch 14 普通 UI 请求使用后端保存值，设置页仍显示配置投影。测试读取真实 Gopeed 的任务选项，覆盖 HTTP 与 UC 的默认值及显式覆盖 |
