# ClashTui 功能设计

[English](README.md)

本目录记录 ClashTui 的关键功能设计，帮助开发者快速掌握核心设计思路。

阅读与编写约定：
- **聚焦关键设计**：只说明核心方案与决策理由，不写冗余铺垫，也不描述代码实现细节（代码结构与运行流程见 [框架文档](../framework/README_ZH.md)）。
- **容忍局部过时**：部分示例或细节可能随代码演进而过时，只要不影响理解关键设计就无妨。

## 目录索引

### 核心机制

- **[layout_and_config_zh.md](layout_and_config_zh.md)** — 功能划分、目录结构、`clashtui.db` / `config.yaml` 双内核隔离与 Unix 组权限设计
- **[install_script_zh.md](install_script_zh.md)** — 安装与升级脚本的独立安装树、实体二进制拷贝隔离、无状态目录定位、原子替换与配置保留契约
- **[script_zh.md](script_zh.md)** — 平台相关操作下放到 `scripts.json` 与外部脚本的设计动机、调度协议与例外边界
- **[profile_and_merge_zh.md](profile_and_merge_zh.md)** — Mihomo / sing-box 配置合并规则与 Profile 订阅管理
- **[template_zh.md](template_zh.md)** — Template 占位展开机制、双内核模板示例与同名节点消歧
- **[keymap_zh.md](keymap_zh.md)** — KeyEvent 跨平台归一化、Windows 字符回退、不支持的边缘情况与按键冲突检测
- **[core_mismatch_zh.md](core_mismatch_zh.md)** — API 数据与当前 core 不匹配时的检测与拦截

### 平台适配

- **[platform_macos_zh.md](platform_macos_zh.md)** — macOS `launchd` 服务特性与 `singbox-darwin-run` TUN DNS 包装器设计
- **[platform_windows_zh.md](platform_windows_zh.md)** — Windows `nssm` 服务包装、注册表系统代理与路径/引号/BOM 踩坑备忘
- **[platform_openrc_zh.md](platform_openrc_zh.md)** — Linux OpenRC 服务脚本与 `scope` 权限设计
