# ClashTui 代码框架

[English](README.md)

本目录以 **文件树职责说明 + Excalidraw 架构图集** 描述 ClashTui 的内部框架（`.excalidraw` 文件可用 VS Code Excalidraw 插件或 [excalidraw.com](https://excalidraw.com) 打开）。

## 目录索引

- **[filetree_zh.md](filetree_zh.md)** — 模块单向依赖规则、`src/` 全量文件职责与仓库配套目录

### Excalidraw 框架图集

1. **[overview.excalidraw](overview.excalidraw)** — 全局分层、启动模式分流与 TUI 核心骨架总览
2. **[action.excalidraw](action.excalidraw)** — TUI 按键优先级消费路由、`UiBus` 跨线程回流与事件驱动按需重绘
3. **[event.excalidraw](event.excalidraw)** — TUI 页面生命周期、固定延迟 `Tick` 与 `UiBus` 事件闭环
4. **[script.excalidraw](script.excalidraw)** — 命令与外部脚本三层封装（TUI / CLI / `scripts` / `command`）
5. **[terminal.excalidraw](terminal.excalidraw)** — 交互命令切出与回到 TUI（含 `ExecMode::Auto` 成功免回车）的终端交接时序
