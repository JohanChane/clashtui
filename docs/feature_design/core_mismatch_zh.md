# API 数据与当前 Core 不匹配检测

当前内核以 `clashtui.db` 的 `core_type` 为准。当 ClashTui 外部启动了另一内核且监听同一 API 端口时，API 会返回错误内核的数据；此类数据必须丢弃，避免界面展示来源不明的状态。

## 内核识别

通过 `GET /version` 返回的 `version` 字段区分内核：
- **sing-box**：含 `"sing-box"` 子串（如 `"sing-box 1.13.11"`）。
- **mihomo**：不含该子串（如 `"v1.18.10"`）。

> sing-box ≥ 1.13 在 Clash API 兼容层同样返回 `"meta": true`，不能用 `meta` 字段判断。

## 状态探测与拦截

`CoreMonitor` 在后台探测，并作为唯一写入者发布 `CoreStatus`：

| 状态 | 含义 |
|---|---|
| `Unknown` | 尚未确认（启动初期，或刚执行完服务命令） |
| `Stopped` | 配置内核的服务未运行，API 必然不可达 |
| `Unreachable` | 服务在运行或状态未知，但 API 不可达 |
| `Mismatch` | `/version` 属于另一内核 |
| `Ready` | API 可用，且属于配置内核 |

探测与消费规则：
- **探测顺序**：先请求 `GET /version`，成功即结束，不查服务也不拉起子进程；仅在请求失败时查询服务状态，以区分 `Stopped` 与 `Unreachable`。
- **状态同步与请求拦截**：状态变化时，`CoreMonitor` 更新 `monitor::status()`，`Mismatch` 时置位 `CORE_MISMATCH` 并广播 `StatusChanged`。`CORE_MISMATCH` 为真时，`request()` 拒绝除 `/version` 外的所有请求。
- **页面加载与恢复**：页面在首次 `Ready` 前不请求 API；请求前先查 `monitor::status().ready()`，未就绪则清空旧数据。当探测恢复为配置内核时，`CoreMonitor` 清除 `CORE_MISMATCH` 并广播 `StatusChanged(Ready)`，当前可见页立即重载，隐藏页在切入（`Shown`）时重载。
- **切换内核**：修改 `clashtui.db` 的 `core_type` 并重启 ClashTui；CoreSrvCtl 执行该内核配置的脚本动作。
