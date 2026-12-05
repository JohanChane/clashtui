# Clashtui 代码框架

本目录以 **文件树职责说明 + Excalidraw 架构图集** 描述 Clashtui 的内部框架（`.excalidraw` 文件可用 VS Code Excalidraw 插件或 [excalidraw.com](https://excalidraw.com) 打开）。

## 目录索引

- **[filetree_zh.md](filetree_zh.md)** — 模块单向依赖规则、`src/` 全量文件职责与仓库配套目录

### Excalidraw 框架图集

1. **[overview_zh.excalidraw](overview_zh.excalidraw)** — 全局分层、启动模式分流与 TUI 核心骨架总览
2. **[action_zh.excalidraw](action_zh.excalidraw)** — TUI 按键优先级消费路由、`UiBus` 跨线程回流与事件驱动按需重绘
3. **[event_zh.excalidraw](event_zh.excalidraw)** — TUI 页面生命周期、固定延迟 `Tick` 与 `UiBus` 事件闭环
4. **[script_zh.excalidraw](script_zh.excalidraw)** — 命令与外部脚本三层封装（TUI / CLI / `scripts` / `command`）
5. **[terminal_zh.excalidraw](terminal_zh.excalidraw)** — 交互命令切出与回到 TUI（含 `ExecMode::Auto` 成功免回车）的终端交接时序
