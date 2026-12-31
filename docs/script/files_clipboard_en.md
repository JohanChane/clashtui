# Editing Files, Opening Directories, and Clipboard

Related guides: [Quick Start](overview_en.md) · [Core Services and Custom Menu](service_en.md) · [Configuration Fields and Script Reference](reference_en.md)

Editing configs on the `File` page, opening directories via shortcuts, and copying subscription URLs or file paths are controlled by `edit_file`, `open_dir`, and `copy` in `CONFIG_ROOT/scripts.json`.

---

## Editing Files and Opening Directories

### Where These Actions Are Used

- **`edit_file`**: invoked when pressing the edit key (`e` / `E`) on a selected Profile, Template, or provider on the `File` page.
- **`open_dir`**: invoked by global directory shortcuts to open the active core's data directory `CONFIG_ROOT/<core>` (`<C-g> c`) or the core runtime config directory (`<C-g> m`).

By default, both delegate to your desktop environment's default opener (`open` on macOS, `xdg-open` on Linux desktops, `Invoke-Item -LiteralPath` via PowerShell on Windows). Command completion only means the opener launched; Clashtui does not automatically reload or revalidate edited file contents when returning.

### Using Terminal Tools (`nvim`, `vim`, `yazi` for SSH Servers)

Over SSH on a headless Linux host, commands execute on the remote server. With no desktop environment available, the default opener script reports an error rather than guessing a terminal editor.

Edit `CONFIG_ROOT/scripts.json`, keep `"root"` and other actions unchanged, and replace `edit_file` and `open_dir` in `actions` as follows (restart Clashtui to apply):

```json
{
  "id": "edit_file",
  "cmd": {
    "program": "nvim",
    "args": ["${path}"],
    "mode": "interactive"
  }
},
{
  "id": "open_dir",
  "cmd": {
    "program": "yazi",
    "args": ["${path}"],
    "mode": "interactive"
  }
}
```

Key points:
1. **Set `"mode": "interactive"`**: Clashtui suspends the TUI and hands the terminal screen and keyboard to `nvim` or `yazi`; close the tool and press Enter to return.
2. **Pass `"${path}"` as its own argument**: Clashtui substitutes the exact absolute path without shell splitting (paths with spaces, non-ASCII characters, or parentheses work safely).
3. **Ensure the binary is resolvable**: `nvim` / `yazi` must be in `PATH`, or specify its full absolute path in `"program"`.

### Using a Specific Desktop App (VS Code, Notepad)

On a local desktop, GUI apps (or tools spawning their own terminal window) do not use Clashtui's terminal. Keep background mode (`"mode": "background"`, the default) and set `"keep_children_on_success": true` so the launched app window stays open after the launcher exits:

**Linux / macOS example (VS Code):**

```json
{
  "id": "edit_file",
  "cmd": {
    "program": "code",
    "args": ["${path}"],
    "mode": "background",
    "output": "error_only",
    "keep_children_on_success": true
  }
}
```

**Windows example (VS Code):**

> [!NOTE]
> On Windows, Clashtui spawns executables directly via `CreateProcessW` without `cmd.exe`, so specify the full path to `Code.exe` rather than the `code` / `code.cmd` batch wrapper.

```json
{
  "id": "edit_file",
  "cmd": {
    "program": "C:/Users/<YourUser>/AppData/Local/Programs/Microsoft VS Code/Code.exe",
    "args": ["${path}"],
    "mode": "background",
    "output": "error_only",
    "keep_children_on_success": true
  }
}
```

Notes:
- Default Unix configuration (`mode` defaults to `"background"` and `output` defaults to `"error_only"`, staying silent on success and showing diagnostics if launching fails):
  ```json
  {
    "id": "edit_file",
    "cmd": {
      "program": "/bin/sh",
      "args": ["${root}/files/open.sh", "--path", "${path}"],
      "keep_children_on_success": true
    }
  }
  ```
  (`open_dir` uses the same command by default; see `contrib/scripts/windows.json` for Windows defaults.)
- Avoid short `timeout_secs` on desktop launchers. Passing flags like `--wait` (blocking until the window closes) keeps Clashtui waiting on the command, and exiting Clashtui cancels any unfinished command.
- Never fall back to terminal tools like `vim` inside a `"mode": "background"` script, as background commands have no terminal keyboard input.

---

## Copying to Clipboard

### Shortcuts and What Can Be Copied

Clipboard actions exist only on the `File` page (Proxies, Connections, and Logs tabs have no copy action):

| Panel | Keys | Action | Copied Content |
| --- | --- | --- | --- |
| `File` → `Profile` | `y` then `s` | `CopySubscription` | Full subscription URL of the highlighted profile (preserving all query parameters after `?`) |
| `File` → `Profile` | `y` then `p` | `CopyPath` | Full local path of the highlighted profile file |
| `File` → `Template` | `y` then `p` | `CopyPath` | Full local path of the highlighted template file |

Behavior details:
- When a search filter is active, copying targets the currently highlighted item in the filtered list. An empty list or a local profile without a subscription URL reports an error immediately without running the copy script.
- `CopyPath` copies only the path string without reading file contents; on Windows, it strips the `\\?\` verbatim prefix and normalizes separators to `/`.
- Pressing `y` once displays chord hints (`Esc` cancels). Repeated copy triggers are ignored while a previous copy is still running.

### Customizing Copy Shortcuts

Remap copy bindings in `CONFIG_ROOT/keymap.yaml`—for example, changing `CopyPath` in the `Profile` panel from `y p` to `Ctrl-y`:

```yaml
file:
  profile:
    - {on: [y, p], action: null}
    - {on: "<C-y>", action: CopyPath}
```

> [!IMPORTANT]
> Within the same file panel, you cannot bind both single-key `y` and a `y`-prefixed chord (such as `y s`); Clashtui rejects conflicting prefix bindings at startup.

### Clipboard Tool Selection (Local vs. SSH)

The installer configures `copy` and its bundled script out of the box (`scripts/clipboard/copy.sh` with `"--backend", "auto"` on Unix; `scripts/clipboard/copy.ps1` with `"-Backend", "auto"` on Windows; omitting the flag also defaults to `auto`):

1. **SSH session detected** (`SSH_TTY`, `SSH_CONNECTION`, or `SSH_CLIENT` is non-empty): automatically uses `osc52` to send copied text over SSH to your local machine's clipboard.
2. **Local session**:
   - **macOS**: uses `pbcopy`
   - **Windows**: uses the system clipboard (`Set-Clipboard`)
   - **Linux**: prefers Wayland `wl-copy`, then X11 `xclip` or `xsel` when the matching desktop session and tool are available; falls back to `osc52` otherwise

To bypass auto-detection and pin a specific backend, change `--backend` (Unix) or `-Backend` (Windows) in `scripts.json` from `"auto"` to the desired backend name (pinned backends fail immediately on error without trying other tools):
- `copy.sh` `--backend` values (also accepts `--backend=<value>`; defaults to `auto` when omitted): `auto`, `osc52`, `pbcopy`, `wl-copy`, `xclip`, `xsel`
- `copy.ps1` `-Backend` values (defaults to `auto` when omitted): `auto`, `native`, `osc52`

### Troubleshooting SSH (`osc52`) Copy

With `osc52`, the footer notice `Copy output sent to terminal` only confirms that Clashtui wrote the OSC 52 sequence to your terminal—**not that the terminal allowed clipboard write access**. If pasting produces nothing, check:
1. Your local terminal emulator supports **OSC 52** and has clipboard write permission enabled in its settings.
2. Terminal multiplexers (`tmux`, `screen`) on the remote host have clipboard passthrough enabled in their configuration.
3. Clashtui caps copied text at `1 MiB`, whereas some terminal emulators or `tmux` enforce lower per-sequence OSC 52 size limits.

### Appendix: Adding the Default `copy` Action Manually

If you upgraded from an older version or installed manually without a `copy` entry in `CONFIG_ROOT/scripts.json`, copy the `clipboard/` script first and append the matching entry below to `actions` (keeping your existing `"root"` and other actions):

**Linux / macOS:**
```json
{
  "id": "copy",
  "cmd": {
    "program": "/bin/sh",
    "args": ["${root}/clipboard/copy.sh", "--backend", "auto"],
    "output": "raw_stdout",
    "keep_children_on_success": true,
    "timeout_secs": 5
  }
}
```

**Windows:**
```json
{
  "id": "copy",
  "cmd": {
    "program": "powershell.exe",
    "args": ["-NoProfile", "-NonInteractive", "-STA", "-ExecutionPolicy", "Bypass", "-File", "${root}/clipboard/copy.ps1", "-Backend", "auto"],
    "output": "raw_stdout",
    "timeout_secs": 5
  }
}
```
