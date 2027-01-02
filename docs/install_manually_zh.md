# ClashTui 手动安装指南

以 **Linux（`amd64`、`systemd`）** 为基准，可按 **System 模式**或 **User 模式**部署：

| 项目 | System 模式（支持 TUN） | User 模式（无需 root，不开 TUN） |
|------|-------------------------|----------------------------------|
| `<install_dir>` | `/opt/clashtui` | `~/.local/clashtui` |
| CLI 软链接 | `/usr/local/bin/clashtui` | `~/.local/bin/clashtui`（需将 `~/.local/bin` 加入 `PATH`） |
| 核心账号与权限 | 独立 `mihomo` / `sing-box` 系统用户与用户组 | 以当前用户直接运行，无需创建系统账号 |
| 默认 override 配置 | `core_override_config.{yaml,json}` | `core_override_config_no_tun.{yaml,json}` |
| `scripts.json` 的 `scope` | `"system"` | `"user"` |
| `systemd` 单元目录 | `/usr/lib/systemd/system/`（`WantedBy=multi-user.target`） | `~/.config/systemd/user/`（`WantedBy=default.target`） |

> **其他平台适配**：按实际环境替换架构后缀（`linux-arm64`、`darwin-amd64`、`darwin-arm64`）与服务后端（OpenRC 使用 `coresrvctrl/openrc`；macOS 系统目录为 `/usr/local/opt/clashtui` 并使用 `coresrvctrl/launchd`；Windows 使用 `%LOCALAPPDATA%\ClashTui`、`%APPDATA%\clashtui`、`scripts/windows.json` 与 `nssm`）。详见[功能设计](feature_design/README_ZH.md)。

## 目标目录结构

```text
<install_dir>/                      # System 为 /opt/clashtui，User 为 ~/.local/clashtui
├── bin/
│   └── clashtui
├── mihomo/
│   ├── mihomo
│   └── config/
│       ├── config.yaml
│       ├── geoip.metadb            # 可选
│       └── GeoSite.dat             # 可选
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

## 1. 下载二进制与 `contrib.tar.gz`

从同一 Release 标签下载 `clashtui` 与配套 `contrib.tar.gz`，并下载最新正式版 `mihomo` 与 `sing-box`：
- 若已通过系统包管理器安装了对应程序，可跳过下载，在第 2 步直接从 `PATH` 拷贝。
- Alpine 等 `musl` 发行版请将下方 `clashtui` 与 `sing-box` 文件名中的 `linux-amd64` 换为 `linux-amd64-musl`。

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

## 2. 安装二进制与可选规则数据

**System 模式（`/opt/clashtui`）：**

```sh
sudo mkdir -p /opt/clashtui/bin /opt/clashtui/mihomo/config /opt/clashtui/sing-box/config /usr/local/bin
sudo install -m 755 /tmp/clashtui-manual/clashtui /opt/clashtui/bin/clashtui
sudo install -m 755 /tmp/clashtui-manual/mihomo /opt/clashtui/mihomo/mihomo
sudo install -m 755 /tmp/clashtui-manual/sing-box /opt/clashtui/sing-box/sing-box
sudo ln -sf /opt/clashtui/bin/clashtui /usr/local/bin/clashtui

# 可选：下载 Mihomo GeoIP / GeoSite 规则数据
sudo curl -fLo /opt/clashtui/mihomo/config/geoip.metadb https://github.com/MetaCubeX/meta-rules-dat/releases/download/latest/geoip.metadb
sudo curl -fLo /opt/clashtui/mihomo/config/GeoSite.dat https://github.com/MetaCubeX/meta-rules-dat/releases/download/latest/geosite.dat
```

**User 模式（`~/.local/clashtui`）：**

```sh
mkdir -p ~/.local/clashtui/bin ~/.local/clashtui/mihomo/config ~/.local/clashtui/sing-box/config ~/.local/bin
install -m 755 /tmp/clashtui-manual/clashtui ~/.local/clashtui/bin/clashtui
install -m 755 /tmp/clashtui-manual/mihomo ~/.local/clashtui/mihomo/mihomo
install -m 755 /tmp/clashtui-manual/sing-box ~/.local/clashtui/sing-box/sing-box
ln -sf ~/.local/clashtui/bin/clashtui ~/.local/bin/clashtui

# 可选：下载 Mihomo GeoIP / GeoSite 规则数据
curl -fLo ~/.local/clashtui/mihomo/config/geoip.metadb https://github.com/MetaCubeX/meta-rules-dat/releases/download/latest/geoip.metadb
curl -fLo ~/.local/clashtui/mihomo/config/GeoSite.dat https://github.com/MetaCubeX/meta-rules-dat/releases/download/latest/geosite.dat
```

## 3. 初始化 `~/.config/clashtui` 与核心默认配置

1. 复制内置脚本、`template_proxy_providers.yaml` 与模板文件（两种模式相同）：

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

2. 生成 `scripts.json` 与核心初始配置：

**System 模式：**

```sh
sed -e 's|[$]{backend}|systemd|g' -e 's|"[$]{scope}"|"system"|g' \
  "$contrib/scripts/unix.json" > "$cfg/scripts.json"

install -m 644 "$contrib/default_configs/mihomo/core_override_config.yaml" "$cfg/mihomo/core_override_config.yaml"
install -m 644 "$contrib/default_configs/sing-box/core_override_config.json" "$cfg/sing-box/core_override_config.json"
sudo install -m 664 "$cfg/mihomo/core_override_config.yaml" /opt/clashtui/mihomo/config/config.yaml
sudo install -m 664 "$cfg/sing-box/core_override_config.json" /opt/clashtui/sing-box/config/config.json
```

**User 模式（使用无 TUN 的 `*_no_tun` 配置）：**

```sh
sed -e 's|[$]{backend}|systemd|g' -e 's|"[$]{scope}"|"user"|g' \
  "$contrib/scripts/unix.json" > "$cfg/scripts.json"

install -m 644 "$contrib/default_configs/mihomo/core_override_config_no_tun.yaml" "$cfg/mihomo/core_override_config.yaml"
install -m 644 "$contrib/default_configs/sing-box/core_override_config_no_tun.json" "$cfg/sing-box/core_override_config.json"
install -m 644 "$cfg/mihomo/core_override_config.yaml" ~/.local/clashtui/mihomo/config/config.yaml
install -m 644 "$cfg/sing-box/core_override_config.json" ~/.local/clashtui/sing-box/config/config.json
```

3. 写入 `~/.config/clashtui/config.yaml`（**User 模式**请将 `/opt/clashtui` 替换为完整的家目录绝对路径，如 `/home/alice/.local/clashtui`，YAML 中**不能**写 `~` 或 `$HOME`）：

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

> 默认快捷键与主题已内置在程序中；仅当需要覆盖特定项时才创建 `~/.config/clashtui/keymap.yaml` 或 `theme.yaml`（参考 `contrib/default_configs/default_keymap.yaml` 与 `contrib/themes/`）。

## 4. 创建系统账号与目录组权限（仅 System 模式）

**User 模式跳过本步。**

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

执行后请重新登录（或运行 `su - "$USER"`），使新增的用户组权限生效。

## 5. 创建 `systemd` 服务并启动

### System 模式（`/usr/lib/systemd/system/`）

`/usr/lib/systemd/system/clashtui_mihomo.service`：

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

`/usr/lib/systemd/system/clashtui_singbox.service`：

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

重载并只启动**其中一个**核心（双核共用 `9090` 控制端口与 TUN，切勿同时启动）：

```sh
sudo systemctl daemon-reload
sudo systemctl enable --now clashtui_mihomo   # 或 clashtui_singbox
```

### User 模式（`~/.config/systemd/user/`）

创建 `~/.config/systemd/user/`，将下方 `<HOME>` 替换为家目录绝对路径（如 `/home/alice`；User 模式不配置 `User=`、`Group=` 及 `Capability*`）：

`~/.config/systemd/user/clashtui_mihomo.service`：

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

`~/.config/systemd/user/clashtui_singbox.service`：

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

重载并只启动**其中一个**核心（若希望注销后服务继续运行，执行 `sudo loginctl enable-linger "$USER"`）：

```sh
systemctl --user daemon-reload
systemctl --user enable --now clashtui_mihomo   # 或 clashtui_singbox
```

### 清理临时目录并启动 TUI

```sh
rm -rf /tmp/clashtui-manual
clashtui
```

## 手动卸载

**System 模式：**

```sh
sudo systemctl disable --now clashtui_mihomo clashtui_singbox
sudo rm -f /usr/lib/systemd/system/clashtui_mihomo.service /usr/lib/systemd/system/clashtui_singbox.service
sudo systemctl daemon-reload
sudo rm -f /usr/local/bin/clashtui
sudo rm -rf /opt/clashtui
# 可选：删除用户配置与系统账号
rm -rf ~/.config/clashtui
sudo userdel mihomo && sudo userdel sing-box
```

**User 模式：**

```sh
systemctl --user disable --now clashtui_mihomo clashtui_singbox
rm -f ~/.config/systemd/user/clashtui_mihomo.service ~/.config/systemd/user/clashtui_singbox.service
systemctl --user daemon-reload
rm -f ~/.local/bin/clashtui
rm -rf ~/.local/clashtui
# 可选：删除用户配置
rm -rf ~/.config/clashtui
```
