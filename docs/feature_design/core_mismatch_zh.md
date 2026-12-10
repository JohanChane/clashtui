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
- **探测顺序**：先请求 `GET /version`，成功即结束，不查服务也不拉起子进程；仅在请求失败时查询一次服务状态，以区分 `Stopped` 与 `Unreachable`（非 `CoreSrvCtl` 页拿到结果后即进入 0 Hz 休眠，不再重复拉起状态子进程）。
- **状态同步与请求拦截**：`CoreMonitor` 将探测结果经 `UiBus` 发往 UI 主线程更新 `MonitorView` 快照；发生状态切换时广播 `StatusChanged`（含向隐藏页同步核心离线以立即断开 `Logs` 空闲 WebSocket）。TUI 各页面与 CLI REST 命令（`core_detect::ensure_core_matches`）分别显式校验核心匹配，不依赖进程级全局开关。
- **页面加载与恢复**：页面在首次 `Ready` 前不请求 API；请求前先查 `MonitorView::status().ready()`，未就绪或 `Mismatch { running, expected }` 时清空旧数据并展示原因。当探测恢复为配置内核时，`CoreMonitor` 广播 `StatusChanged(Ready)`，当前可见页立即重载，隐藏页在切入（`Shown`）时重载。
- **切换内核**：通过 CoreSrvCtl 的 `Switch Core` 调用 `scripts.json` 的 `stop_core` 停止源内核、更新 `clashtui.db` 中的 `core_type`，退出后重启 ClashTui 即可切换到目标内核。
