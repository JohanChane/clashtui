# api 数据与当前 core 不匹配时

以 `clashtui.db` 中的 `core_type` 为准。若 api 返回的内核数据与配置不符，该数据无效，不得使用——否则用户会因面板展示的数据来源不明而困惑。

## 不匹配场景

- 用户在 clashtui 外部启动了另一内核的 service
- 两个内核恰好监听同一端口，API 请求返回的数据来自错误内核

## 检测方案

**通过 `/version` 的 `version` 字段识别内核**：

- sing-box 返回 `"version": "sing-box 1.13.11"` → 含 `"sing-box"` 子串
- mihomo 返回 `"version": "v1.18.10"` → 不含

> 注意：sing-box ≥ 1.13 在 clash API 模拟中也返回 `"meta": true`，该字段不可靠。

## 架构

`CoreMonitor` 在后台探测，并发布一个 `CoreStatus`：

| 值 | 含义 |
|----|------|
| `Unknown` | 还没有确认结果（启动时，或刚执行完服务命令） |
| `Stopped` | 配置的核心的服务没有运行，API 必然不可达 |
| `Unreachable` | 服务在运行或无法判断，但 API 不可达 |
| `Mismatch` | `/version` 属于另一个核心 |
| `Ready` | API 可用，且属于配置的核心 |

探测先请求 `GET /version`。成功就不再查服务，也不启动进程。失败时才查服务，用来区分 `Stopped` 和 `Unreachable`。

状态变化时，`CoreMonitor` 更新 `monitor::status()`，在 `Mismatch` 时设置 `CORE_MISMATCH`，并广播 `StatusChanged`。页面请求 API 前调用 `monitor::status().ready()`，不可用时清空旧数据。`request()` 在 `CORE_MISMATCH` 为真时仍拒绝非 `/version` 请求。唯一写入者是 `CoreMonitor`。

页面在第一次 `Ready` 之前不请求 API。之后再次 `Ready` 时页面会重新加载。

修改 `clashtui.db` 的 `core_type` 并重启 Clashtui，即可切换核心。CoreSrvCtl 执行该核心配置的脚本动作。

## 恢复正常

探测再次看到配置的核心时，`CoreMonitor` 清除 `CORE_MISMATCH` 并广播 `StatusChanged(Ready)`。当前显示的页面在此事件上立即重新加载，隐藏页面在切入（`Shown`）时重新加载。
