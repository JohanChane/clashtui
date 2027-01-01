---
name: migrating-clashtui-configs
description: >-
  Use when migrating ClashTui configuration files, state database, scripts,
  keymaps, themes, service units, or CLI automation between versions, or when
  ClashTui fails to start or loses service, editor, directory-opener, or
  clipboard actions after an upgrade.
---

# Migrating ClashTui Configs

Migrate an existing ClashTui setup across versions without losing user profiles, templates, custom keybindings, themes, or editor/service settings.

## Core Workflow

1. **Locate `CONFIG_ROOT` and inspect existing files** before editing anything:
   - Explicit `--config-dir <path>` or `CLASHTUI_CONFIG_DIR` environment variable
   - Portable `<exe_dir>/data/` directory if present next to the `clashtui` binary
   - Default path: `$XDG_CONFIG_HOME/clashtui` (when non-empty) or `~/.config/clashtui` on Linux and macOS (`v0.3.1` on macOS ignored `$XDG_CONFIG_HOME` and always used `~/.config/clashtui`), `%APPDATA%\clashtui` on Windows
2. **Identify the source config version and target binary version**:
   - Check `clashtui --version` for the installed target version (ask the user if multiple binaries exist or the target version is not installed yet).
   - ClashTui config files have no `version` field. If the user is unsure of their source version, match `CONFIG_ROOT` against the **Version Fingerprints & Migration Routes** table below.
3. **Check whether an installer upgrade or config reset already ran**:
   - Running `install --upgrade` or `install.ps1 -Upgrade` updates binaries, built-in `scripts/*` (backing up modified scripts to `<file>.bak.N`), and Unix service units while **preserving** existing `config.yaml`, `scripts.json`, `core_override_config.*`, `clashtui.db`, `keymap.yaml`, and `theme.yaml`.
   - Passing `--reset-config` (`-ResetConfig` on Windows) backs up modified `config.yaml`, `scripts.json`, active core `config.*`, and `core_override_config.*` to `<file>.bak.1` (`.bak.2`, ...) and overwrites them with fresh defaults. Always check for `.bak.*` files in `CONFIG_ROOT` and port user customizations (editor/dir commands, `timeout`, custom paths, core overrides) into the active files rather than discarding them.
4. **Back up before modifying**:
   - Copy every file you are about to edit to `<file>.<source-version>.bak` (e.g. `keymap.yaml.v0.3.1.bak`).
   - Never delete `profiles/`, `templates/`, or `template_proxy_providers.yaml`.
5. **Apply version migrations sequentially**:
   - Read only the reference file(s) along the path from source to target (e.g. `v0.3.1 → v0.3.2`, then any newer hops in order). Do not skip intermediate hops.
6. **Run Mandatory Verification** after completing all hops.

> [!IMPORTANT]
> Core identifier spelling:
> - **With hyphen (`sing-box`)**: `config.yaml` (`sing-box:`), `clashtui.db` (`core_type: sing-box` and section key `sing-box:`), `scripts.json` (`cores: ["sing-box"]`), installer `--core sing-box` / `-Core sing-box`, subdirectory `CONFIG_ROOT/sing-box/`, core install directory `sing-box/`, and the core-specific override section in `keymap.yaml` (`theme.yaml` is core-agnostic).
> - **No hyphen (`singbox`)**: ONLY the default OS service name (`clashtui_singbox`) and the macOS TUN DNS wrapper subcommand (`singbox-darwin-run`).

## Version Fingerprints & Migration Routes

Read the matching reference guide(s) in chronological order:

| Migration Hop | Reference Guide | Source Config Fingerprints (any match indicates `<=` source version) |
|---|---|---|
| `v0.3.1` → `v0.3.2` | [v0.3.1-to-v0.3.2.md](./references/v0.3.1-to-v0.3.2.md) | • `CONFIG_ROOT/scripts.json` is missing (and no `config.yaml.bak.*` from installer)<br>• `config.yaml` (or `.bak.*`) has `singbox:`, `core_service.is_user`, or top-level `extra:`<br>• `clashtui.db` contains `core_type: singbox`, section `singbox:`, field `dtype:`, `Singbox` profile variant, bare scalar profile values, `!Generated`, or `proxy_provider_groups`<br>• `keymap.yaml` uses map-based sections, nested `action: { Action: ... }`, `singbox:`, or removed/renamed actions (`SortReset`, `Add`, `ImportFile`, `GoEnd`, `CopyUrl`, `TrafficNext`/`TrafficPrev`, `Test`, `ToggleSilent`, `Esc`, `file.template` `Select`)<br>• `theme.yaml` uses section palettes (`default`, `tabbar`, `popup`, `finder`, `status`, `file`, `proxies`, `connections`, `logs`, `settings`, `srvctl`), core sections (`mihomo`, `singbox`, `sing-box`), `title`, or pre-`v0.3.0` keys (`tab`, `bars`, `connection_tab`, `profile_tab`, `browser`) |

**If the user's `sing-box` core binary was also upgraded across minor versions**, validate `sing-box/profiles/*`, `sing-box/templates/*`, and `sing-box/core_override_config.json` against the target `sing-box` version (e.g. with `sing-box check`).

## Mandatory Verification

Run all three checks against the target `clashtui` binary after migrating:

1. **Validate `config.yaml` and `clashtui.db`**:
   ```sh
   clashtui profile list
   ```
   (Add `--config-dir <CONFIG_ROOT>` when using a non-default config root.) Must exit `0`.
2. **Validate `scripts.json` schema, variables, and `status_core` execution**:
   ```sh
   clashtui service status
   ```
   Must exit `0` and print `active`, `inactive`, or `missing`. If it prints `unknown`, inspect `<CONFIG_ROOT>/clashtui.log` and test the service script directly.
3. **Validate `keymap.yaml` and `theme.yaml` in an interactive terminal**:
   CLI subcommands (`profile`, `service`, `mode`) do **not** load `keymap.yaml` or `theme.yaml` — both are parsed only when launching the TUI. Have the user (or a real TTY session) run `clashtui`, press `?` to verify custom shortcuts, open `CoreSrvCtl` (`7`) to confirm actions load cleanly, and check `<CONFIG_ROOT>/clashtui.log` for warnings.

## Red Flags

- Editing files in `CONFIG_ROOT` before inspecting existing files, `.bak.*` backups, and backing up originals
- Skipping intermediate version hops when migrating across multiple releases
- Mixing `singbox` and `sing-box` identifiers across config files
- Assuming `clashtui profile list` or `clashtui service status` validates `keymap.yaml` or `theme.yaml`
- Distributing or copying `SKILL.md` alone without the `references/` directory
