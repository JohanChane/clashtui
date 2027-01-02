# ClashTui Manual Installation Guide

Using **Linux (`amd64`, `systemd`)** as the baseline, deploy ClashTui in either **System Mode** or **User Mode**:

| Item | System Mode (TUN supported) | User Mode (no root, no TUN) |
|------|-----------------------------|-----------------------------|
| `<install_dir>` | `/opt/clashtui` | `~/.local/clashtui` |
| CLI symlink | `/usr/local/bin/clashtui` | `~/.local/bin/clashtui` (ensure `~/.local/bin` is in `PATH`) |
| Core accounts & perms | Dedicated `mihomo` / `sing-box` system users & groups | Runs as current user (no system accounts) |
| Default core override | `core_override_config.{yaml,json}` | `core_override_config_no_tun.{yaml,json}` |
| `scripts.json` scope | `"system"` | `"user"` |
| `systemd` unit path | `/usr/lib/systemd/system/` (`WantedBy=multi-user.target`) | `~/.config/systemd/user/` (`WantedBy=default.target`) |

> **Other platforms**: Adjust the asset suffix (`linux-arm64`, `darwin-amd64`, `darwin-arm64`) and service backend (`coresrvctrl/openrc` on OpenRC; `/usr/local/opt/clashtui` + `coresrvctrl/launchd` on macOS; `%LOCALAPPDATA%\ClashTui` + `%APPDATA%\clashtui` + `scripts/windows.json` + `nssm` on Windows). See [Feature Design](feature_design/README.md) for platform specifics.

## Target Directory Layout

```text
<install_dir>/                      # /opt/clashtui (system) or ~/.local/clashtui (user)
├── bin/
│   └── clashtui
├── mihomo/
│   ├── mihomo
│   └── config/
│       ├── config.yaml
│       ├── geoip.metadb            # Optional
│       └── GeoSite.dat             # Optional
└── sing-box/
    ├── sing-box
    └── config/
        └── config.json

~/.config/clashtui/
├── config.yaml
├── scripts.json
├── scripts/
│   ├── lib/clashtui.sh
│   ├── coresrvctrl/systemd/service.sh
│   ├── clipboard/copy.sh
│   └── files/open.sh
├── mihomo/
│   ├── core_override_config.yaml
│   ├── template_proxy_providers.yaml
│   ├── profiles/
│   └── templates/
└── sing-box/
    ├── core_override_config.json
    ├── template_proxy_providers.yaml
    ├── profiles/
    └── templates/
```

## 1. Download Binaries and `contrib.tar.gz`

Download `clashtui` and its matching `contrib.tar.gz` from the same release tag, along with `mihomo` and `sing-box`:
- If a binary is already installed via your package manager, skip its download here and copy it from `PATH` in Step 2.
- On `musl` distributions (such as Alpine), replace `linux-amd64` below with `linux-amd64-musl` for `clashtui` and `sing-box`.

```sh
work=/tmp/clashtui-manual
mkdir -p "$work"

ct_ver=$(curl -fsSL https://api.github.com/repos/JohanChane/clashtui/releases/latest | grep -o '"tag_name"[[:space:]]*:[[:space:]]*"[^"]*"' | head -n 1 | sed 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/')
curl -fL "https://github.com/JohanChane/clashtui/releases/download/${ct_ver}/clashtui-linux-amd64-${ct_ver}.gz" | gzip -dc > "$work/clashtui"
curl -fL "https://github.com/JohanChane/clashtui/releases/download/${ct_ver}/contrib.tar.gz" -o "$work/contrib.tar.gz"
tar -xzf "$work/contrib.tar.gz" -C "$work"

mihomo_ver=$(curl -fsSL https://api.github.com/repos/MetaCubeX/mihomo/releases/latest | grep -o '"tag_name"[[:space:]]*:[[:space:]]*"[^"]*"' | head -n 1 | sed 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/')
curl -fL "https://github.com/MetaCubeX/mihomo/releases/download/${mihomo_ver}/mihomo-linux-amd64-v1-${mihomo_ver}.gz" | gzip -dc > "$work/mihomo"

sb_ver=$(curl -fsSL https://api.github.com/repos/SagerNet/sing-box/releases/latest | grep -o '"tag_name"[[:space:]]*:[[:space:]]*"[^"]*"' | head -n 1 | sed 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/')
curl -fL "https://github.com/SagerNet/sing-box/releases/download/${sb_ver}/sing-box-${sb_ver#v}-linux-amd64.tar.gz" | tar -xz -C "$work"
cp "$work/sing-box-${sb_ver#v}-linux-amd64/sing-box" "$work/sing-box"
```

## 2. Install Binaries and Optional Mihomo Rules Data

**System mode (`/opt/clashtui`):**

```sh
sudo mkdir -p /opt/clashtui/bin /opt/clashtui/mihomo/config /opt/clashtui/sing-box/config /usr/local/bin
sudo install -m 755 /tmp/clashtui-manual/clashtui /opt/clashtui/bin/clashtui
sudo install -m 755 /tmp/clashtui-manual/mihomo /opt/clashtui/mihomo/mihomo
sudo install -m 755 /tmp/clashtui-manual/sing-box /opt/clashtui/sing-box/sing-box
sudo ln -sf /opt/clashtui/bin/clashtui /usr/local/bin/clashtui

# Optional: Mihomo GeoIP / GeoSite data
sudo curl -fLo /opt/clashtui/mihomo/config/geoip.metadb https://github.com/MetaCubeX/meta-rules-dat/releases/download/latest/geoip.metadb
sudo curl -fLo /opt/clashtui/mihomo/config/GeoSite.dat https://github.com/MetaCubeX/meta-rules-dat/releases/download/latest/geosite.dat
```

**User mode (`~/.local/clashtui`):**

```sh
mkdir -p ~/.local/clashtui/bin ~/.local/clashtui/mihomo/config ~/.local/clashtui/sing-box/config ~/.local/bin
install -m 755 /tmp/clashtui-manual/clashtui ~/.local/clashtui/bin/clashtui
install -m 755 /tmp/clashtui-manual/mihomo ~/.local/clashtui/mihomo/mihomo
install -m 755 /tmp/clashtui-manual/sing-box ~/.local/clashtui/sing-box/sing-box
ln -sf ~/.local/clashtui/bin/clashtui ~/.local/bin/clashtui

# Optional: Mihomo GeoIP / GeoSite data
curl -fLo ~/.local/clashtui/mihomo/config/geoip.metadb https://github.com/MetaCubeX/meta-rules-dat/releases/download/latest/geoip.metadb
curl -fLo ~/.local/clashtui/mihomo/config/GeoSite.dat https://github.com/MetaCubeX/meta-rules-dat/releases/download/latest/geosite.dat
```

## 3. Populate `~/.config/clashtui` and Initial Core Configs

1. Copy bundled scripts, `template_proxy_providers.yaml`, and templates (same for both modes):

```sh
contrib=/tmp/clashtui-manual/contrib
cfg=~/.config/clashtui

mkdir -p "$cfg/scripts/lib" "$cfg/scripts/coresrvctrl/systemd" "$cfg/scripts/clipboard" "$cfg/scripts/files"
install -m 644 "$contrib/scripts/lib/clashtui.sh" "$cfg/scripts/lib/clashtui.sh"
install -m 755 "$contrib/scripts/coresrvctrl/systemd/service.sh" "$cfg/scripts/coresrvctrl/systemd/service.sh"
install -m 755 "$contrib/scripts/clipboard/copy.sh" "$cfg/scripts/clipboard/copy.sh"
install -m 755 "$contrib/scripts/files/open.sh" "$cfg/scripts/files/open.sh"

for core in mihomo sing-box; do
  mkdir -p "$cfg/$core/profiles" "$cfg/$core/templates"
  install -m 644 "$contrib/default_configs/template_proxy_providers.yaml" "$cfg/$core/template_proxy_providers.yaml"
  install -m 644 "$contrib/templates/$core/"* "$cfg/$core/templates/"
done
```

2. Generate `scripts.json` and initial core configs:

**System mode:**

```sh
sed -e 's|[$]{backend}|systemd|g' -e 's|"[$]{scope}"|"system"|g' \
  "$contrib/scripts/unix.json" > "$cfg/scripts.json"

install -m 644 "$contrib/default_configs/mihomo/core_override_config.yaml" "$cfg/mihomo/core_override_config.yaml"
install -m 644 "$contrib/default_configs/sing-box/core_override_config.json" "$cfg/sing-box/core_override_config.json"
sudo install -m 664 "$cfg/mihomo/core_override_config.yaml" /opt/clashtui/mihomo/config/config.yaml
sudo install -m 664 "$cfg/sing-box/core_override_config.json" /opt/clashtui/sing-box/config/config.json
```

**User mode (uses `*_no_tun` overrides):**

```sh
sed -e 's|[$]{backend}|systemd|g' -e 's|"[$]{scope}"|"user"|g' \
  "$contrib/scripts/unix.json" > "$cfg/scripts.json"

install -m 644 "$contrib/default_configs/mihomo/core_override_config_no_tun.yaml" "$cfg/mihomo/core_override_config.yaml"
install -m 644 "$contrib/default_configs/sing-box/core_override_config_no_tun.json" "$cfg/sing-box/core_override_config.json"
install -m 644 "$cfg/mihomo/core_override_config.yaml" ~/.local/clashtui/mihomo/config/config.yaml
install -m 644 "$cfg/sing-box/core_override_config.json" ~/.local/clashtui/sing-box/config/config.json
```

3. Write `~/.config/clashtui/config.yaml` (in **User mode**, replace `/opt/clashtui` with your literal home path such as `/home/alice/.local/clashtui` — do **not** use `~` or `$HOME` in YAML):

```yaml
mihomo:
  core:
    config_dir: /opt/clashtui/mihomo/config
    bin_path: /opt/clashtui/mihomo/mihomo
    config_path: /opt/clashtui/mihomo/config/config.yaml
  core_service:
    service_name: clashtui_mihomo
sing-box:
  core:
    config_dir: /opt/clashtui/sing-box/config
    bin_path: /opt/clashtui/sing-box/sing-box
    config_path: /opt/clashtui/sing-box/config/config.json
  core_service:
    service_name: clashtui_singbox
timeout: null
```

> Keymap and theme defaults are built in; create `~/.config/clashtui/keymap.yaml` or `theme.yaml` only if overriding specific entries (see `contrib/default_configs/default_keymap.yaml` and `contrib/themes/`).

## 4. Create System Accounts and Permissions (System Mode Only)

Skip this step in **User mode**.

```sh
for core in mihomo sing-box; do
  getent group "$core" >/dev/null || sudo groupadd --system "$core"
  id "$core" >/dev/null 2>&1 || sudo useradd --system --no-create-home --gid "$core" --shell /bin/false "$core"
  sudo usermod -a -G "$core" "$USER"
  sudo chown -R "$core:$core" "/opt/clashtui/$core/config"
  sudo chmod -R g+rwX "/opt/clashtui/$core/config"
  sudo chmod g+s "/opt/clashtui/$core/config"
done
```

Log out and back in (or run `su - "$USER"`) so the group memberships take effect.

## 5. Create `systemd` Services and Launch

### System Mode (`/usr/lib/systemd/system/`)

`/usr/lib/systemd/system/clashtui_mihomo.service`:

```ini
[Unit]
Description=ClashTui mihomo core
After=network.target

[Service]
Type=simple
ExecStart="/opt/clashtui/mihomo/mihomo" -d "/opt/clashtui/mihomo/config"
ExecReload=/bin/kill -HUP $MAINPID
Restart=always
RestartSec=5s
LimitNOFILE=1000000
User=mihomo
Group=mihomo
CapabilityBoundingSet=CAP_NET_ADMIN CAP_NET_RAW CAP_NET_BIND_SERVICE CAP_SYS_TIME CAP_SYS_PTRACE CAP_DAC_READ_SEARCH CAP_DAC_OVERRIDE
AmbientCapabilities=CAP_NET_ADMIN CAP_NET_RAW CAP_NET_BIND_SERVICE CAP_SYS_TIME CAP_SYS_PTRACE CAP_DAC_READ_SEARCH CAP_DAC_OVERRIDE

[Install]
WantedBy=multi-user.target
```

`/usr/lib/systemd/system/clashtui_singbox.service`:

```ini
[Unit]
Description=ClashTui sing-box core
After=network.target

[Service]
Type=simple
ExecStart="/opt/clashtui/sing-box/sing-box" -D "/opt/clashtui/sing-box/config" -c "/opt/clashtui/sing-box/config/config.json" run
ExecReload=/bin/kill -HUP $MAINPID
Restart=on-failure
RestartSec=5s
LimitNOFILE=1000000
User=sing-box
Group=sing-box
CapabilityBoundingSet=CAP_NET_ADMIN CAP_NET_RAW CAP_NET_BIND_SERVICE CAP_SYS_PTRACE CAP_DAC_READ_SEARCH
AmbientCapabilities=CAP_NET_ADMIN CAP_NET_RAW CAP_NET_BIND_SERVICE CAP_SYS_PTRACE CAP_DAC_READ_SEARCH

[Install]
WantedBy=multi-user.target
```

Reload units and enable **at most one** core (never run both simultaneously, as both share Clash API port `9090` and TUN):

```sh
sudo systemctl daemon-reload
sudo systemctl enable --now clashtui_mihomo   # or clashtui_singbox
```

### User Mode (`~/.config/systemd/user/`)

Create `~/.config/systemd/user/` and replace `<HOME>` below with your literal home directory (e.g. `/home/alice`; omit `User=`, `Group=`, and `Capability*`):

`~/.config/systemd/user/clashtui_mihomo.service`:

```ini
[Unit]
Description=ClashTui mihomo core
After=network.target

[Service]
Type=simple
ExecStart="<HOME>/.local/clashtui/mihomo/mihomo" -d "<HOME>/.local/clashtui/mihomo/config"
ExecReload=/bin/kill -HUP $MAINPID
Restart=always
RestartSec=5s
LimitNOFILE=1000000

[Install]
WantedBy=default.target
```

`~/.config/systemd/user/clashtui_singbox.service`:

```ini
[Unit]
Description=ClashTui sing-box core
After=network.target

[Service]
Type=simple
ExecStart="<HOME>/.local/clashtui/sing-box/sing-box" -D "<HOME>/.local/clashtui/sing-box/config" -c "<HOME>/.local/clashtui/sing-box/config/config.json" run
ExecReload=/bin/kill -HUP $MAINPID
Restart=on-failure
RestartSec=5s
LimitNOFILE=1000000

[Install]
WantedBy=default.target
```

Reload and enable **one** core (run `sudo loginctl enable-linger "$USER"` if user services should keep running after logout):

```sh
systemctl --user daemon-reload
systemctl --user enable --now clashtui_mihomo   # or clashtui_singbox
```

### Clean Up and Start TUI

```sh
rm -rf /tmp/clashtui-manual
clashtui
```

## Manual Uninstall

**System mode:**

```sh
sudo systemctl disable --now clashtui_mihomo clashtui_singbox
sudo rm -f /usr/lib/systemd/system/clashtui_mihomo.service /usr/lib/systemd/system/clashtui_singbox.service
sudo systemctl daemon-reload
sudo rm -f /usr/local/bin/clashtui
sudo rm -rf /opt/clashtui
# Optional: remove user configs and system accounts
rm -rf ~/.config/clashtui
sudo userdel mihomo && sudo userdel sing-box
```

**User mode:**

```sh
systemctl --user disable --now clashtui_mihomo clashtui_singbox
rm -f ~/.config/systemd/user/clashtui_mihomo.service ~/.config/systemd/user/clashtui_singbox.service
systemctl --user daemon-reload
rm -f ~/.local/bin/clashtui
rm -rf ~/.local/clashtui
# Optional: remove user configs
rm -rf ~/.config/clashtui
```
