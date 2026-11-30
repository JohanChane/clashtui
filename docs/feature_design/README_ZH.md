# Clashtui 功能设计

[English](README.md)

本目录记录 Clashtui 的关键功能设计，帮助开发者快速掌握核心设计思路。

阅读与编写约定：
- **聚焦关键设计**：只说明核心方案与决策理由，不写冗余铺垫，也不描述代码实现细节（代码结构与运行流程见 [框架文档](../framework/README_ZH.md)）。
- **容忍局部过时**：部分示例或细节可能随代码演进而过时，只要不影响理解关键设计就无妨。

## 目录索引

### 核心机制

- **[layout_and_config_zh.md](layout_and_config_zh.md)** — 功能划分、配置目录结构、`clashtui.db`、配置分层与组权限设计
- **[profile_and_merge_zh.md](profile_and_merge_zh.md)** — Mihomo / sing-box 配置合并规则与 Profile 订阅管理
- **[template_zh.md](template_zh.md)** — Template 占位展开机制、双内核模板示例与 proxy 重名处理
- **[keymap_zh.md](keymap_zh.md)** — 按键冲突检测规则
- **[core_mismatch_zh.md](core_mismatch_zh.md)** — API 数据与当前 core 不匹配时的检测与提示

### 平台适配

- **[platform_macos_zh.md](platform_macos_zh.md)** — macOS 目录布局、launchd 服务编排与权限设计
- **[platform_windows_zh.md](platform_windows_zh.md)** — Windows 权限与任务计划、命令行转义、`\\?\` 路径及 BOM 处理
- **[platform_openrc_zh.md](platform_openrc_zh.md)** — Linux OpenRC 服务脚本设计
