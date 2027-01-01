# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.3.2-beta.2] - 2027-01-01

### Added
- Publish static Linux `musl` release archives (`clashtui-linux-amd64-musl-*.gz`, `clashtui-linux-arm64-musl-*.gz`) and automatically select `-musl` archives for `clashtui` and `sing-box` in the Unix installer on `musl`-based distributions such as Alpine Linux
- Add `Suspend` global action bound to `<C-z>` by default and bind `<C-c>` to dismiss active popups/help/pending chords or quit when no user command is running (yazi-style `Ctrl-Z` / `Ctrl-C` behavior)

### Changed
- Replace `dockers/manage.py` `update-bin` and passthrough `install` flags with opinionated `install [--is-user]` and `upgrade [--is-user] [--reset-config]` commands using local `./installs/install`, `./contrib`, and host-built `clashtui` binaries

### Fixed
- Keep `SIGHUP` handled across final TUI teardown until process exit so delayed or duplicate terminal hangup signals cannot kill `clashtui` after signal-guard cleanup
- Detach OpenRC `start` / `restart` into a new session (`setsid`) so ClashTui's process-group cleanup cannot kill `supervise-daemon` (`status: unsupervised`), handle OpenRC exit code `64` as `inactive`, omit system-only `need net` from `--is-user` init scripts, and require an active OpenRC user session (`pam_openrc` or `/etc/init.d/user.<user>`)
- Support user-mode `systemd` (`--is-user`) in the Debian Docker test target and boot native OpenRC user sessions (`openrc-user.sh`) alongside container network dependencies in the Alpine and Gentoo Docker test targets

### Removed
- Remove bundled `generating-sing-box-configs` and `migrating-sing-box-configs` agent skills from `.agents/skills/`

## [0.3.2-beta.1] - 2026-12-31

### Added
- External `scripts.json` action system for service control, file editing, directory opening, clipboard copying, Windows service/system-proxy actions, and custom `CoreSrvCtl` menu items, supporting `background`, `interactive`, and on-demand `auto` (`sudo` exit-77) modes with a shared Unix POSIX shell library `scripts/lib/clashtui.sh` (#119, #137, #152, #154)
- Built-in fuzzy finder (`FzfFind` / `GroupSelect`) with fzf-style scoring across proxies, profiles, templates, connections, and logs without requiring an external `fzf` binary (#117, #138, #147)
- Clipboard shortcuts on `Files` (`y s` to copy subscription URL, `y p` to copy file path) with automatic local (`pbcopy`, `Set-Clipboard`, `wl-copy`, `xclip`, `xsel`) and SSH `osc52` backend selection (#135, #137)
- Batch profile update (`U`), per-profile proxy-update toggle (`O`), and offline profile selection/persistence (#137, #143, #154)
- CLI `service` subcommands (`start`, `stop`, `restart [--soft]`, `reload`, `status`) and custom proxy mode names in `clashtui mode <MODE>` (#137, #154)
- `Mips` preset and `Custom...` prompt for `TUN Stack` in `Settings` (#149)
- macOS `singbox-darwin-run` wrapper to register temporary `SystemConfiguration` DNS for `sing-box` TUN services under `launchd` (#137)
- Non-destructive installer maintenance flags (`--upgrade` / `-Upgrade`, `--no-core-upgrade` / `-NoCoreUpgrade`, `--reset-config` / `-ResetConfig` with `.bak.N` backups, `--prerelease` / `-Prerelease`, `--version` / `-Version`) and automatic install-directory detection (#137, #151)
- Startup breaking-change hint linking to GitHub Releases when local config files or `clashtui.db` fail validation
- Semantic 3-tier proxy latency coloring (`<= 250ms`, `251..=600ms`, `> 600ms` / `FAIL`), 4-level log coloring (`debug`, `info`, `warning`, `error`), error-bordered modal dialogs, and bundled theme presets under `contrib/themes/` (`default`, `ansi`, `classic`, `dracula`, `gruvbox_dark`, `catppuccin_latte`)
- Bilingual English/Chinese user guides (`docs/script/`, `docs/getting_started_*`, `docs/install_manually_*`), architecture docs and English Excalidraw framework diagrams (`docs/feature_design/`, `docs/framework/`), agent skills for migrating ClashTui configs and generating/migrating sing-box configs (#150), Docker `manage.py` `install` / `update-bin` commands (#104, #148), and Git hook installer (`tools/githook`)

### Changed
- **Breaking (`config.yaml` & `scripts.json`)**: Enforce `deny_unknown_fields`, rename `singbox:` to `sing-box:`, replace `core_service.is_user` and `extra.{edit_cmd,open_dir_cmd}` with mandatory `CONFIG_ROOT/scripts.json`, and resolve relative core paths against `CONFIG_ROOT` without shell `~` expansion; re-run the installer with `--reset-config` (`-ResetConfig` on Windows) or see `.agents/skills/migrating-clashtui-configs/` to migrate (#137, #154)
- **Breaking (`clashtui.db`)**: Enforce `deny_unknown_fields`, rename `singbox` to `sing-box`, rename profile `dtype` to `kind` (`File`, `!Url`, `!Template`), and store template `proxy_provider_groups` in template files or `template_proxy_providers.yaml` (#137, #154)
- **Breaking (`keymap.yaml` & `theme.yaml`)**: Require flat `{on, action, desc}` list entries in `keymap.yaml` with startup conflict detection (updating `f`/`F` finder keys, symmetric `s d`/`D` and `s u`/`U` connection sort keys, and renamed actions), and replace section/core palettes in `theme.yaml` with 9 flat semantic tokens (`text`, `muted`, `accent`, `border`, `selection`, `ok`, `warn`, `error`, `info`) under `deny_unknown_fields` (#130, #135, #137, #154)
- **Breaking (CLI)**: Require `--all` or `--name <NAME>` for `clashtui profile update`, scope `--type` to `file|url|template` on the active core, and unify `-V` and `--version` output to `<version> (<build_info>)` (#137, #154)
- Refresh built-in `sing-box` templates (`v1.12-tun_common_tpl.json`, `v1.12-tun_bypass_tpl.json`) and override configs for sing-box 1.12+ compatibility (#137, #154)
- Refactor TUI into a single-threaded event-driven redraw loop with centralized `CoreMonitor` (0Hz offline polling), on-demand WebSocket log streaming, and unified block-footer badges (#137, #138, #142, #147, #154)
- Grant per-user SCM start/stop permissions when installing Windows core services via `nssm` so daily start, stop, restart, and profile reloads require no UAC prompts (#137)
- Honor `$XDG_CONFIG_HOME` on macOS as well as Linux when locating the default config directory (#154)
- Unify CI checks, cross-platform builds, and tag-verified release publishing workflows (#120, #128)

### Fixed
- Exit cleanly without aborting or panicking when the terminal disconnects or CLI stdout hits a broken pipe (#155)
- Prevent terminal freezes and input races during interactive command handover, drain queued popup input, and handle bracketed paste cleanly (#125, #143, #145, #154)
- Automatically create missing `templates/`, `profiles/`, and `proxy-providers/` subdirectories during config initialization (#137, #140)
- Accept `"Mips"` and arbitrary `tun.stack` / `log-level` strings from Mihomo 1.19+ `/configs` (#141, #149)
- Resolve proxy-provider nodes accurately, route health checks per provider, reuse provider caches, and fix latency display (#101, #136)
- Improve Alpine OpenRC support (`--user` mode, BusyBox user management, `reload`) and macOS `launchd` service lifecycle (`launchctl load -F` / `bootout`) (#121, #137, #154)
- Keep running Windows core services online while downloading upgrade assets (#151)

### Removed
- **Breaking**: Remove `clashtui update` subcommand (use `install --upgrade` / `install.ps1 -Upgrade` instead) and `--load-theme-realtime` CLI flag (#137)
- External `fzf` binary runtime requirement (#117)

## [0.3.2-alpha.2] - 2026-06-01

### Added
- Real install testing with verify_install.py (#97)

### Changed
- Consolidate install testing workflows (#99)

### Fixed
- sing-box download URL (#99)
- BOM handling in install scripts (#99)

## [0.3.2-alpha.1] - 2026-05-31

### Added
- OpenRC service controller support + manual install docs (#92)
- Traffic display in profile popup (#94)

### Changed
- Improve h/l help descriptions and simplify h behavior (#91)
- Update issue templates

### Fixed
- Resolve three Windows cmd string generation issues and support irm|iex remote install (#96)

## [0.3.1] - 2026-05-26

### Added
- Update GEO data in Settings panel (#84)

### Changed
- Clean up default shortcut hints in UI (#84)
- Remove `migration_v0_3_0` feature flag, enable all-features in CI (#83)
- Auto-generate release body in release workflow

## [0.3.0] - 2026-05-23

### Added
- Cross-platform support: Windows, macOS, and Linux
- Windows: TUI, CLI, and CoreSrvCtl (Windows Service management via SCM API) (#71)
- Windows install script (`install.ps1`) for automated deployment (#72)
- Dual core support: sing-box alongside Mihomo
- Template system for auto-generating config files with variable expansion
- Custom themes via `theme.yaml`
- Custom key bindings via `keymap.yaml` with yazi-style multi-key and chord support (#48)
- fzf integration for group-select and fzf-find on proxies page (#62)
- In-program download and update
- Connection management: view and close individual or all connections
- Protocol type display on proxy nodes (#43)
- Settings panel: flush cache, Allow LAN, TUN controls (#49)
- sing-box v1.12 templates: TUN IPv4/IPv6 + FakeIP bypass (#50)
- Profile preview in profile tab
- Clash info display (version, mode, etc.)
- CLI `profile list --name-only` argument
- Environment variable templates
- Systemd timer documentation

### Changed
- **Complete TUI rewrite** with async frontend/backend architecture
- Replaced `clashcli` with integrated CLI subsystem
- Merged lib into single binary
- Configurable install script with user-mode support (#35)
- Install scripts moved to `installs/` directory
- README: macOS/Windows install instructions, aligned EN/ZH structure (#52, #68)
- Mihomo template improvements: better proxy group and rule organization (#73)
- Updated sing-box configs and templates (v1.12)
- Renamed theme fields: secondary/accent → muted/title (#46)
- Simplified version format to `{semver}-{short_hash}[-dirty]` (#44)
- Switched serialization: `serde_yaml` → `serde_yml`, `encoding` → `encoding_rs`
- Migrated HTTP from `reqwest` to `minreq`
- Separated config: `data.yaml` for data, `config.yaml` for user config
- CI: matrix strategy with cross-platform builds and tests (#65)
- Unified prerelease binary naming: `-prerelease` suffix
- Enabled release build optimization (`opt = "s"`)
- Profile list maintains stable sort order
- Database state persists to disk

### Fixed
- macOS: services no longer auto-start at boot (#69)
- Windows build (#71, #81)
- Template generation regression (#78)
- sniffer configuration missing for TUN mode core override configs
- `edit_cmd` and `open_dir_cmd` documentation
- Service message display (now multi-line)
- `SetPermission` not working
- Terminate connection support in TUI (#39)
- TUN status display error
- Config reload and profile update issues
- Deadlock during profile refresh
- Tab bar foreground color
- Permission issues with config directory files
- YAML validation (must be mapping)
- Various CI and build issues

### Removed
- `clashcli` standalone CLI tool
- Geo data update (deprecated; cores handle natively)

## [0.3.0-beta.2] - 2026-05-22

### Added
- Windows support: TUI, CLI, and CoreSrvCtl (Windows Service management via SCM API) (#71)
- Windows install script (`install.ps1`) for automated deployment (#72)
- Install script test suite: bats (18 tests) for bash, Pester (16 tests) for PowerShell (#80)
- CI workflow `install_testing.yml` — cross-platform (Linux/macOS/Windows), path-filtered + `workflow_dispatch`
- `--is-test` flag on both install scripts: skips downloads/prompts/sudo, uses temp directories
- Sourcing guard on install scripts so test frameworks can load functions without executing main
- Contributor file validation test: all 14 contrib files referenced by install scripts are verified to exist
- Clashtui binary release for Windows (exe)
- Windows aarch64 CI build (#81)
- Unit tests: app, connections, settings, srvctl, proxies/content modules (#82)

### Changed
- Install scripts moved from repo root to `installs/` directory
- README: added macOS and Windows install instructions, aligned EN/ZH structure, added `--repo`/`--branch`/`--core` to all install commands
- Mihomo template improvements: better proxy group and rule organization (#73)
- Updated sing-box configs and templates (v1.12)
- Unified prerelease binary naming: `-prerelease` suffix for GitHub Releases
- CI: fixed macOS runner labels

### Fixed
- Template generating regression (#78)
- sniffer configuration missing for TUN mode core override configs
- `edit_cmd` and `open_dir_cmd` documentation
- sing-box template reference: `v1.12-common_tpl.json` → `v1.12-tun_common_tpl.json`
- Contrib detection in install scripts: now checks `SCRIPT_DIR/../contrib` after move to `installs/`

### Dependencies
- md5: 0.7.0 → 0.8.0 (#79)

## [0.3.0-beta.1] - 2026-05-17

### Changed
- Unified prerelease binary naming
- CI: fixed macOS runner labels (#69)

### Fixed
- macOS: services no longer auto-start at boot; `launchctl load -w` removed from install script and TUI (#69)

## [0.3.0-alpha.2] - 2026-05-17

### Added
- macOS support (#64)
- Windows support documentation (#68)

### Changed
- CI: matrix strategy with platform tests (#65)
- CI: unified release file naming
- Updated demo recording and shields badges

### Fixed
- macOS CI builds (#65)
- macOS: services no longer auto-start at boot after install; `launchctl load -w` removed from install script and TUI (#69)
- Mihomo template generation

## [0.3.0-reborn] - 2024-10-06

### Added
- Dual core support: sing-box alongside Mihomo
- Template system for auto-generating config files with variable expansion
- Custom themes via `theme.yaml`
- Custom key bindings via `keymap.yaml`
- fzf integration for selection
- In-program download and update
- Connection management: view and close individual or all connections
- Profile preview in profile tab
- Clash info display (version, mode, etc.)
- CLI `profile list --name-only` argument
- Environment variable templates
- Systemd timer documentation

### Changed
- **Complete TUI rewrite** with async frontend/backend architecture
- Merged `clashcli` functionality into `clashtui`
- Reimplemented CLI subsystem
- Combined lib into single binary
- Switched serialization from `serde_yaml` to `serde_yml`
- Switched encoding from `encoding` to `encoding_rs`
- Profile list now maintains stable sort order
- Left/right navigation enabled for all list-based popups
- Database state persists to disk
- Uses `LazyLock` for home directory initialization
- Updated mihomo dependency version

### Fixed
- Terminate connection support in TUI (#39)
- Service message display (now multi-line)
- `SetPermission` not working
- Cannot get version from mihomo
- Cursor cannot move at profile tab
- TUN status display error
- Config reload issues
- Current profile cannot update
- Deadlock during profile refresh
- Tab bar foreground color
- Windows build
- Various CI and build issues

### Removed
- `clashcli` standalone CLI tool

## [0.2.3] - 2025-01-05

### Added
- "No proxy provider" download option
- Profile Info display (last modify time, extra info)
- Timeout configuration field
- `--config` CLI parameter
- User mode service support (systemctl `--user`)
- ARM64 Linux build in CI
- Profile update interval configuration
- Rolling log (auto-remove old logs when too large)
- Scrollbar for HelpPopUp
- Version display via InfoPopUp
- Warning for profiles not updated in over 24 hours
- Config reload after profile update via CLI

### Changed
- Rewrote profile management: all profiles now under `profiles/` directory
- Replaced `anyhow` with structured error handling
- Moved CLI argument handling to `clap`
- Migrated from `reqwest` to `minreq`
- Reduced dependency count
- Enabled release build optimization (`opt = "s"`)
- Separated config file: `data.yaml` for data, `config.yaml` as user-friendly config
- Bit flags replace `HashSet` for internal flags

### Fixed
- User mode service status check
- Real-time state refresh after service operations
- Always downloading files through proxy (now prompts)
- Profile deletion not working
- New config not saving
- YAML validation (must be mapping)
- `SwitchMode` bug
- Windows build
- Permission issues with clash config directory files

### Removed
- Geo data update (deprecated; mihomo handles it natively)
- `ClashSrvOp`, `TestClashConfig`, `UpdateGeoData` operations
- Config tab (deprecated)
- `dependabot` integration

## [0.2.1] - 2024-04-14

### Added
- User mode service support
- Config file tests
- Upgrade without rewriting config

### Fixed
- Profile deletion not working
- `is_yaml` validation (must be mapping)
- New config not saving
- SwitchMode bug

### Changed
- Auto include `/usr/sbin` to PATH for setcap
- Using local static values instead of `Rc`

## [0.2.0] - 2024-03-24

### Added
- Mode Control: switch between Direct, Global, Rule within app
- User themes support (preparation)
- Flag system (`Flags[FirstInit]`)
- Cron job support (untested)
- Clash version display
- Help info rewrite
- Config Tab
- Status bar displaying current mode
- CI pipeline and artifact uploads
- `.deb` package build

### Changed
- Upgraded ratatui from 0.23.0 to 0.25.0
- Replaced `anyhow` with structured errors in UI
- Reduced dependencies
- Using enums instead of strings for key bindings
- Config directory init moved to `main.rs`

### Fixed
- First init config error
- Config tab popup event bug
- TUN status display in status bar

## [0.1.0] - 2023-12-29

### Added
- Profile list auto-selects currently used profile on startup
- REST API integration for Clash backend
- Soft restart order
- Mocked client for testing

### Changed
- Renamed Clash.Meta references to Mihomo
- Standalone clash interface module

### Fixed
- Undefined behavior when API is not properly set
- Config error catching

## [0.0.3] - 2023-12-17

### Added
- Flexible configuration support
- Template system (initial)
- Scoop package manager support

### Changed
- Renamed Clash.Meta to Mihomo throughout

## [0.0.2] - 2023-11-22

### Added
- Template generation support
- Basic configuration structure

## [0.0.1] - 2023-11-18

### Added
- Initial release
- Basic TUI for Clash proxy management
- Profile switching
- Service start/stop control

[Unreleased]: https://github.com/JohanChane/clashtui/compare/v0.3.2-beta.2...HEAD
[0.3.2-beta.2]: https://github.com/JohanChane/clashtui/compare/v0.3.2-beta.1...v0.3.2-beta.2
[0.3.2-beta.1]: https://github.com/JohanChane/clashtui/compare/v0.3.2-alpha.2...v0.3.2-beta.1
[0.3.2-alpha.2]: https://github.com/JohanChane/clashtui/compare/v0.3.2-alpha.1...v0.3.2-alpha.2
[0.3.2-alpha.1]: https://github.com/JohanChane/clashtui/compare/v0.3.1...v0.3.2-alpha.1
[0.3.1]: https://github.com/JohanChane/clashtui/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/JohanChane/clashtui/compare/v0.2.3...v0.3.0
[0.3.0-beta.2]: https://github.com/JohanChane/clashtui/compare/v0.3.0-beta.1...v0.3.0-beta.2
[0.3.0-beta.1]: https://github.com/JohanChane/clashtui/compare/v0.3.0-alpha.2...v0.3.0-beta.1
[0.3.0-alpha.2]: https://github.com/JohanChane/clashtui/compare/v0.3.0-reborn...v0.3.0-alpha.2
[0.3.0-reborn]: https://github.com/JohanChane/clashtui/compare/v0.2.3...v0.3.0-reborn
[0.2.3]: https://github.com/JohanChane/clashtui/compare/v0.2.1...v0.2.3
[0.2.1]: https://github.com/JohanChane/clashtui/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/JohanChane/clashtui/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/JohanChane/clashtui/compare/v0.0.3...v0.1.0
[0.0.3]: https://github.com/JohanChane/clashtui/compare/v0.0.2...v0.0.3
[0.0.2]: https://github.com/JohanChane/clashtui/compare/v0.0.1...v0.0.2
[0.0.1]: https://github.com/JohanChane/clashtui/releases/tag/v0.0.1
