# Clashtui Feature Design

[中文](README_ZH.md)

This directory documents Clashtui's key feature designs so developers can quickly grasp the core design ideas.

Reading and writing notes:
- **Focus on key design**: Capture core mechanisms and design rationale without redundant prose or code-level implementation details (see [Framework Docs (中文)](../framework/README_ZH.md) for module responsibilities and runtime flows).
- **Outdated examples are fine**: Some examples or minor details may be outdated as the codebase evolves; that is acceptable as long as the core design remains clear.

## Index

### Core Design

- **[layout_and_config_en.md](layout_and_config_en.md)** — Feature classification, directory layout, `clashtui.db` / `config.yaml` dual-core isolation, and Unix group permissions
- **[install_script_en.md](install_script_en.md)** — Installer & upgrade design: isolated binary copies, stateless directory resolution, atomic replacement, and config preservation
- **[script_en.md](script_en.md)** — Rationale, action protocol, and boundaries for delegating platform operations to `scripts.json` and external scripts
- **[profile_and_merge_en.md](profile_and_merge_en.md)** — Mihomo / sing-box config merge rules and profile subscription management
- **[template_en.md](template_en.md)** — Template placeholder expansion, template examples, and duplicate proxy name handling
- **[keymap_en.md](keymap_en.md)** — KeyEvent normalization, Windows character fallback, unsupported edge cases, and key conflict detection
- **[core_mismatch_en.md](core_mismatch_en.md)** — Detecting and gating mismatches between Clash API data and the active core config

### Platform Support

- **[platform_macos_en.md](platform_macos_en.md)** — macOS `launchd` specifics and the `singbox-darwin-run` TUN DNS wrapper
- **[platform_windows_en.md](platform_windows_en.md)** — Windows `nssm` service wrapper, registry system proxy, and path/quote/BOM pitfalls
- **[platform_openrc_en.md](platform_openrc_en.md)** — Linux OpenRC service scripts and `scope` privileges
