# Install Script (Install & Upgrade) Design

## Self-Contained Install Tree and Binary Isolation

The installers (`installs/install` on Linux / macOS and `installs/install.ps1` on Windows) place `clashtui`, `mihomo`, and `sing-box` under fixed subpaths inside a dedicated `<install_dir>` rather than writing into package-manager directories:

| Platform / Mode | `<install_dir>` | ClashTui Binary | Mihomo Core | sing-box Core | CLI Entry (Symlink / `PATH`) |
|---|---|---|---|---|---|
| Linux system mode (default) | `/opt/clashtui` | `<install_dir>/bin/clashtui` | `<install_dir>/mihomo/mihomo` | `<install_dir>/sing-box/sing-box` | Symlink `/usr/local/bin/clashtui` (created only if absent) |
| macOS system mode (default) | `/usr/local/opt/clashtui` | `<install_dir>/bin/clashtui` | `<install_dir>/mihomo/mihomo` | `<install_dir>/sing-box/sing-box` | Symlink `/usr/local/bin/clashtui` (created only if absent) |
| Linux / macOS user mode (`--is-user`) | `~/.local/clashtui` | `<install_dir>/bin/clashtui` | `<install_dir>/mihomo/mihomo` | `<install_dir>/sing-box/sing-box` | Symlink `~/.local/bin/clashtui` (created only if absent; prompts user to add `~/.local/bin` to `PATH`) |
| Windows (default or `-InstallDir`) | `%LOCALAPPDATA%\ClashTui` (must not be under `Program Files` / `Program Files (x86)`) | `<install_dir>\bin\clashtui.exe` | `<install_dir>\mihomo\mihomo.exe` | `<install_dir>\sing-box\sing-box.exe` | No symlink; prompts user with a command to add `<install_dir>\bin` to `PATH` manually |

**Design decision: binaries under `<install_dir>` are always independent regular files (copied, never symlinked)**

- **Copy on `PATH` reuse**: Even when binaries already exist in `PATH` via `apt`, `pacman`, `brew`, or `scoop`, the installer dereferences and **copies** them into `<install_dir>` as regular executables (on Windows, resolving the real `.exe` via `scoop which` rather than copying a Scoop shim).
- **CLI entry symlinks and `PATH` hints (no shell rc or registry edits)**:
  - **Unix**: System mode and user mode create `/usr/local/bin/clashtui` and `~/.local/bin/clashtui` pointing to `<install_dir>/bin/clashtui` only when the link path does not already exist (`! -e && ! -L`), leaving existing user binaries or Homebrew links untouched. User mode never edits `.bashrc` / `.zshrc`, instead prompting the user to add `~/.local/bin` to `PATH` themselves.
  - **Windows**: Creates no symlinks (avoiding Administrator or Developer Mode requirements) and never modifies registry `PATH` automatically. Because `<install_dir>\bin` contains only `clashtui.exe`, the installer simply prints a hint with the command for the user to add `<install_dir>\bin` to `PATH` themselves.
- **Decoupling from system package managers**:
  1. **Clean upgrade boundary**: Upgrading only replaces fixed paths inside `<install_dir>`. It never inspects or modifies `/usr/bin`, `/opt/homebrew/bin`, or other package-manager paths, avoiding broken package checksums or silent rollbacks on system upgrades (conversely, upgrading packages externally via `pacman` or `brew` does not alter the copies inside `<install_dir>`).
  2. **Deterministic core execution**: Unix service units (`systemd` / `openrc` / `launchd`) and `bin_path` in `config.yaml` bind to absolute paths under `<install_dir>`, so core execution and config validation are unaffected by `PATH` order. Only launching `clashtui` by bare name in a shell follows `PATH` precedence if an external directory precedes `/usr/local/bin` or `~/.local/bin` (or already occupies that link path).

## Stateless Install Directory and Core Resolution

The config directory (`$CLASHTUI_CONFIG_DIR`, defaulting to `${XDG_CONFIG_HOME:-$HOME/.config}/clashtui` on Unix and `%APPDATA%\clashtui` on Windows) **stores no `.install.json` or other install-location receipt**. Avoiding hidden installer state files that ClashTui itself never reads prevents state drift when users move directories or install manually.

- **Normal install (`install`)**:
  - Interactive runs prompt with defaults for install location, cores (`all` / `mihomo` / `sing-box`), templates, and `rules-dat`; `--no-prompt` / `-NoPrompt` applies defaults directly (`system` mode on Unix, `%LOCALAPPDATA%\ClashTui` or an explicit `-InstallDir` on Windows).
- **Upgrade (`--upgrade` / `-Upgrade`), config reset (`--reset-config` / `-ResetConfig`), and uninstall (`--uninstall` / `-Uninstall`)**:
  - **Unix scope detection**: When `--is-user` is omitted, the script probes both the system directory and `~/.local/clashtui`. If only one contains an installed binary (`bin/clashtui`, `mihomo/mihomo`, or `sing-box/sing-box`), that scope is selected automatically. If both exist, interactive mode prompts for `system/user`, while `--no-prompt` defaults to `system` with a warning noting `--is-user`.
  - **Windows directory resolution**: When `-InstallDir` is omitted, the script checks the default `%LOCALAPPDATA%\ClashTui` directory and reuses it without prompting if an installation exists there and `config.yaml` references that directory (or when `-ResetConfig` is passed for an existing default installation). Otherwise, if `$CLASHTUI_CONFIG_DIR\config.yaml` already exists and does not reference the default directory, preflight aborts immediately and asks the user to pass `-InstallDir <PATH>` (or enter that directory when prompted in interactive mode).
  - **Installed core narrowing (both platforms)**: When `--core` / `-Core` is omitted, the script checks `<install_dir>` for existing `mihomo` and `sing-box` binaries. If only a single core is installed, operations automatically narrow to that core; if both exist, upgrade and config reset proceed with `all` without prompting (interactive uninstall still prompts for `all/mihomo/sing-box` so a single core can be removed); if neither exists, `all` is used.

## Binary and `contrib` Acquisition Rules

### 1. Binaries: Reuse on `install` vs Overwrite on `upgrade`

- **Normal install (reuse first, download only if missing)**: Resolves each binary in three tiers:
  1. Executable already present at the `<install_dir>` target path: keep as-is (`Keep binary`);
  2. Executable found in `PATH`: copy into `<install_dir>`;
  3. Download from GitHub Releases into the temp workspace and install: `clashtui` from `--repo` (default `JohanChane/clashtui`, `amd64` / `arm64`), and `mihomo` / `sing-box` from the latest stable releases (`latest`) of `MetaCubeX/mihomo` and `SagerNet/sing-box` (automatically selecting `-musl` archives for `clashtui` and `sing-box` on `musl` Linux systems, while `mihomo` is already statically linked).
  - **Explicit local binary or version override**: Passing `--clashtui-bin <PATH>` / `-ClashtuiBin <PATH>` validates and installs that local executable directly in both install and upgrade modes without downloading `clashtui` from GitHub. Otherwise, passing a non-`latest` `--version <TAG>` (`-Version <TAG>`) or `--prerelease` (`-Prerelease`) during normal install skips `PATH` reuse for `clashtui` and resolves the requested release directly (reusing `<install_dir>/bin/clashtui` only if `clashtui -V` is non-`dirty` and already matches `<TAG>`), while core binaries still follow three-tier reuse.
- **Upgrade (`--upgrade` / `-Upgrade`)**:
  - Skips `PATH` reuse and checks the target GitHub Release tags for `clashtui` (unless `--clashtui-bin` / `-ClashtuiBin` is set) and selected cores: if an installed binary already reports a matching version (`clashtui -V` without `dirty`, `mihomo -v`, or `sing-box version`), both installers keep it in place and skip downloading/extracting that archive.
  - Adding `--no-core-upgrade` / `-NoCoreUpgrade` (valid only with upgrade) upgrades `clashtui` alone while keeping existing core binaries (or falling back to normal install resolution if missing).

### 2. `contrib` Resolution Order (Both Platforms)

Bundled resources (`scripts/`, `default_configs/`, `templates/`) resolve in order:
1. Explicit `--contrib-dir <PATH>` / `-ContribDir <PATH>`: validated and used directly; missing or incomplete directories abort immediately without remote fallback.
2. Default (when `--contrib-dir` / `-ContribDir` is omitted): downloads `contrib.tar.gz` from the matching ClashTui GitHub release tag, guaranteeing `clashtui` and `contrib` always come from the same release even when running the script inside a local git checkout (on Windows, preferring `%SystemRoot%\System32\tar.exe` so Git/MSYS2 GNU `tar` does not misinterpret drive-letter colons as remote hosts).

## Two-Phase Staging, Atomic Replacement, and Config Preservation

### 1. Two-Phase Staging and File-Lock Preflight

All external inputs (`contrib` archive extraction and validation, binary downloads and stream-extracted executables, optional Mihomo `geoip.metadb` / `GeoSite.dat` downloads, and rendered `config.yaml`) are staged inside a temporary workspace (`$work` under the system temp dir on Unix, or `<install_dir>\.staging` guarded by `.staging.lock` on Windows and cleaned up on exit) before mutating `<install_dir>` or `$CONFIG_DIR`, so network or validation failures leave existing installations intact.

Because Windows locks running `.exe` files (and memory-mapped core data files such as `geoip.metadb`) against in-place overwrite while the proxy core service itself is often needed to reach GitHub during downloads, `install.ps1` splits lock handling and service restarts across the two phases:
- **Preflight**: Checks immediately that `clashtui.exe` is not held open when it needs replacement (skipping the lock failure when local non-`dirty` `clashtui -V` already matches the target release tag), and checks core binaries / Mihomo `rules-dat` files only when the corresponding Windows service (`clashtui_mihomo` / `clashtui_singbox`) is absent or `Stopped` (catching standalone unmanaged core processes early). Active core services stay running throughout Phase 1 downloads (under `-NoPrompt`, preflight also verifies the caller has `SERVICE_START | SERVICE_STOP` access so Phase 2 will not block on UAC).
- **Publish (Phase 2)**: After staging completes, if a selected core has actual binary or `rules-dat` changes and its Windows service is running, `install.ps1` stops the service via `service.ps1`, waits for handles on the executable and data files to release, atomically publishes the updated files, and restarts the service via `service.ps1` in a `finally` block (services that were not running remain stopped).

### 2. Sibling Temp-File Atomic Replacement

Every file write stages a sibling temporary file in the destination directory (`.tmp.XXXXXX` on Unix, `.<name>.tmp` on Windows), applies permissions, and atomically renames it into place via `mv -f` / `Move-Item -Force` (skipping writes when contents are identical):
- On Linux and macOS, overwriting an executing binary in place with `cp` fails with `Text file busy` (`ETXTBSY`). Atomic `mv -f` swaps the directory entry to a new inode so upgrades succeed even while `clashtui` or a core is running (running core services still require a restart afterward to pick up the new binary).

### 3. File Overwrite vs Config Preservation Boundaries

Reinstalls and upgrades **refresh binaries and bundled scripts while preserving existing user configs** by default; only `--reset-config` / `-ResetConfig` resets config files to installer defaults:

| File Category | Normal Install / Reinstall (`install`) | Upgrade (`--upgrade` / `-Upgrade`) | With `--reset-config` / `-ResetConfig` | `.bak.N` Backup |
|---|---|---|---|---|
| Binaries under `<install_dir>` | Kept if present (except `clashtui` with explicit `--version` / `--prerelease`) | Updated to target release (kept when version/content matches, or cores under `--no-core-upgrade`) | Follows install vs upgrade mode | Never |
| Bundled scripts (`$CONFIG_DIR/scripts/*`) | Updated in place | Updated in place | Updated in place | Backed up when content differs |
| Unix service units | Updated in place | Updated in place | Updated in place | Never |
| Mihomo `rules-dat` (when enabled) | Kept if present; downloaded if missing | Re-downloaded and overwritten | Follows install vs upgrade mode | Never |
| `config.yaml`, `scripts.json`, `<install_dir>/<core>/config/config.*`, `$CONFIG_DIR/<core>/core_override_config.*` | Written if missing; **kept if present** | **Kept if present** | **Reset to defaults** | Backed up on reset when content differs |
| `template_proxy_providers.yaml`, `templates/*` | Only missing files added; existing kept | Only missing files added; existing kept | Kept (not reset) | N/A |
| `profiles/*`, `clashtui.db`, `keymap.yaml`, `theme.yaml` | Kept | Kept | Kept (not reset) | N/A |

- **Path mismatch warning**: When an existing `config.yaml` is preserved without `--reset-config` and does not reference the target `<install_dir>` (for example, after switching install directories), the installer emits a warning advising `--reset-config` / `-ResetConfig` to rewrite paths.
- **Service lifecycle boundary**: Unix installs/upgrades write unit files (`daemon-reload` on systemd), system accounts, and core config group permissions (using `core_override_config_no_tun.*` in user mode), while Windows leaves `nssm` service registration to `CoreSrvCtl`; neither platform enables autostart or starts stopped services during install or upgrade (Windows only restarts an already-running core service when replacing its binary or `rules-dat`).
