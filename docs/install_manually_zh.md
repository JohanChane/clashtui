# ClashTui 手动安装指南

以 Arch Linux, amd64, systemd 为例。下面分别给出 system 模式和 user 模式的步骤。

---

# System 模式

## 目录布局

安装后的目录结构:

```
/opt/clashtui/
├── bin/
│   └── clashtui
├── mihomo/
│   ├── mihomo
│   └── config/
│       └── config.yaml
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

## 1. 下载 ClashTui

```sh
curl -LO "https://github.com/JohanChane/clashtui/releases/latest/download/clashtui-linux-amd64-$(curl -s https://api.github.com/repos/JohanChane/clashtui/releases/latest | grep '"tag_name":' | sed -E 's/.*"([^"]+)".*/\1/').gz"
gunzip clashtui-linux-amd64-*.gz
chmod +x clashtui-linux-amd64-*
sudo mkdir -p /opt/clashtui/bin
sudo install -m 755 clashtui-linux-amd64-* /opt/clashtui/bin/clashtui
sudo ln -sf /opt/clashtui/bin/clashtui /usr/local/bin/clashtui
```

## 2. 下载 Mihomo

```sh
mihomo_ver=$(curl -s https://api.github.com/repos/MetaCubeX/mihomo/releases/latest | grep '"tag_name":' | sed -E 's/.*"([^"]+)".*/\1/')
curl -L "https://github.com/MetaCubeX/mihomo/releases/latest/download/mihomo-linux-amd64-v1-${mihomo_ver}.gz" -o /tmp/mihomo.gz
gunzip -c /tmp/mihomo.gz > /tmp/mihomo
sudo mkdir -p /opt/clashtui/mihomo
sudo install -m 755 /tmp/mihomo /opt/clashtui/mihomo/mihomo
```

## 3. 下载 sing-box

```sh
sb_ver=$(curl -s https://api.github.com/repos/SagerNet/sing-box/releases/latest | grep '"tag_name":' | sed -E 's/.*"([^"]+)".*/\1/')
curl -L "https://github.com/SagerNet/sing-box/releases/latest/download/sing-box-${sb_ver#v}-linux-amd64.tar.gz" -o /tmp/sing-box.tar.gz
tar -xzf /tmp/sing-box.tar.gz -C /tmp/
sudo mkdir -p /opt/clashtui/sing-box
sudo install -m 755 /tmp/sing-box-*/sing-box /opt/clashtui/sing-box/sing-box
```

## 4. 创建 ClashTui 主配置

```sh
mkdir -p ~/.config/clashtui
```

`~/.config/clashtui/config.yaml`:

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
    bin_path: /opt/clashtui/sing-box/sing-box
    config_dir: /opt/clashtui/sing-box/config
    config_path: /opt/clashtui/sing-box/config/config.json
  core_service:
    service_name: clashtui_singbox
timeout: null
```

安装服务控制脚本，并生成命令配置：

```sh
mkdir -p ~/.config/clashtui/scripts/lib ~/.config/clashtui/scripts/coresrvctrl/systemd ~/.config/clashtui/scripts/clipboard ~/.config/clashtui/scripts/files
curl -fL https://raw.githubusercontent.com/JohanChane/clashtui/refs/heads/main/contrib/scripts/lib/clashtui.sh -o ~/.config/clashtui/scripts/lib/clashtui.sh
curl -fL https://raw.githubusercontent.com/JohanChane/clashtui/refs/heads/main/contrib/scripts/clipboard/copy.sh -o ~/.config/clashtui/scripts/clipboard/copy.sh
curl -fL https://raw.githubusercontent.com/JohanChane/clashtui/refs/heads/main/contrib/scripts/files/open.sh -o ~/.config/clashtui/scripts/files/open.sh
curl -fL https://raw.githubusercontent.com/JohanChane/clashtui/refs/heads/main/contrib/scripts/coresrvctrl/systemd/service.sh -o ~/.config/clashtui/scripts/coresrvctrl/systemd/service.sh
chmod 755 ~/.config/clashtui/scripts/coresrvctrl/systemd/service.sh \
  ~/.config/clashtui/scripts/clipboard/copy.sh \
  ~/.config/clashtui/scripts/files/open.sh
curl -fL https://raw.githubusercontent.com/JohanChane/clashtui/refs/heads/main/contrib/scripts/unix.json -o /tmp/clashtui-scripts-template.json
sed -e 's|[$]{backend}|systemd|g' -e 's|"[$]{scope}"|"system"|g' /tmp/clashtui-scripts-template.json > ~/.config/clashtui/scripts.json
```

## 5. 创建 Core 配置

```sh
sudo mkdir -p /opt/clashtui/mihomo/config
sudo mkdir -p /opt/clashtui/sing-box/config
mkdir -p ~/.config/clashtui/mihomo
mkdir -p ~/.config/clashtui/sing-box
```

从 GitHub 下载 core override 配置:

```sh
base="https://raw.githubusercontent.com/JohanChane/clashtui/main/contrib/default_configs"

# Mihomo
curl -o ~/.config/clashtui/mihomo/core_override_config.yaml \
  "${base}/mihomo/core_override_config.yaml"
sudo cp ~/.config/clashtui/mihomo/core_override_config.yaml \
  /opt/clashtui/mihomo/config/config.yaml

# sing-box
curl -o ~/.config/clashtui/sing-box/core_override_config.json \
  "${base}/sing-box/core_override_config.json"
sudo cp ~/.config/clashtui/sing-box/core_override_config.json \
  /opt/clashtui/sing-box/config/config.json
```

## 6. 自定义按键与主题（可选）

ClashTui 已内置默认按键与主题配色。仅当你需要覆盖特定快捷键或配色时，才需手动创建 `~/.config/clashtui/keymap.yaml` 或 `~/.config/clashtui/theme.yaml`（参考仓库 `contrib/default_configs/default_keymap.yaml` 与 `contrib/default_configs/default_theme.yaml`）。

## 7. 创建用户、权限

```sh
sudo groupadd --system mihomo
sudo useradd --system --no-create-home --gid mihomo --shell /bin/false mihomo
sudo groupadd --system sing-box
sudo useradd --system --no-create-home --gid sing-box --shell /bin/false sing-box

sudo gpasswd -a $USER mihomo
sudo gpasswd -a $USER sing-box

# 将用户加入组后, 需要重新登录才能生效

sudo chown -R mihomo:mihomo /opt/clashtui/mihomo
sudo chmod g+rwxs /opt/clashtui/mihomo/config
sudo chown -R sing-box:sing-box /opt/clashtui/sing-box
sudo chmod g+rwxs /opt/clashtui/sing-box/config
```

## 8. 创建 systemd 服务

**clashtui_mihomo** — 直接写入 `/usr/lib/systemd/system/clashtui_mihomo.service`:

```ini
[Unit]
Description=ClashTui mihomo core
After=network.target

[Service]
Type=simple
User=mihomo
Group=mihomo
LimitNOFILE=1000000
CapabilityBoundingSet=CAP_NET_ADMIN CAP_NET_RAW CAP_NET_BIND_SERVICE CAP_SYS_TIME CAP_SYS_PTRACE CAP_DAC_READ_SEARCH CAP_DAC_OVERRIDE
AmbientCapabilities=CAP_NET_ADMIN CAP_NET_RAW CAP_NET_BIND_SERVICE CAP_SYS_TIME CAP_SYS_PTRACE CAP_DAC_READ_SEARCH CAP_DAC_OVERRIDE
Restart=always
RestartSec=5s
ExecStart="/opt/clashtui/mihomo/mihomo" -d "/opt/clashtui/mihomo/config"
ExecReload=/bin/kill -HUP $MAINPID

[Install]
WantedBy=multi-user.target
```

**clashtui_singbox** — 直接写入 `/usr/lib/systemd/system/clashtui_singbox.service`:

```ini
[Unit]
Description=ClashTui sing-box core
After=network.target

[Service]
Type=simple
User=sing-box
Group=sing-box
CapabilityBoundingSet=CAP_NET_ADMIN CAP_NET_RAW CAP_NET_BIND_SERVICE CAP_SYS_PTRACE CAP_DAC_READ_SEARCH
AmbientCapabilities=CAP_NET_ADMIN CAP_NET_RAW CAP_NET_BIND_SERVICE CAP_SYS_PTRACE CAP_DAC_READ_SEARCH
ExecStart="/opt/clashtui/sing-box/sing-box" -D "/opt/clashtui/sing-box/config" -c "/opt/clashtui/sing-box/config/config.json" run
ExecReload=/bin/kill -HUP $MAINPID
Restart=on-failure
RestartSec=5s
LimitNOFILE=1000000

[Install]
WantedBy=multi-user.target
```

重载并启用**其中一个**核心服务（两个核心共用 `9090` 控制端口与 TUN，**切勿同时启用启动两个核心**）：

```sh
sudo systemctl daemon-reload
sudo systemctl enable --now clashtui_mihomo
# 或二选一：
# sudo systemctl enable --now clashtui_singbox
```

## 9. 创建订阅配置

`~/.config/clashtui/mihomo/template_proxy_providers.yaml`:

```yaml
# 定义代理提供者的订阅 URL
# pvd:
#   pvd0: "https://example.com/sub.yaml"
```

`~/.config/clashtui/sing-box/template_proxy_providers.yaml` 同理。

创建必要的目录:

```sh
mkdir -p ~/.config/clashtui/mihomo/{profiles,templates}
mkdir -p ~/.config/clashtui/sing-box/{profiles,templates}
```

## 10. 下载规则文件 (可选)

```sh
sudo curl -fLo /opt/clashtui/mihomo/config/geoip.metadb \
  https://github.com/MetaCubeX/meta-rules-dat/releases/download/latest/geoip.metadb
sudo curl -fLo /opt/clashtui/mihomo/config/GeoSite.dat \
  https://github.com/MetaCubeX/meta-rules-dat/releases/download/latest/geosite.dat
sudo chown mihomo:mihomo /opt/clashtui/mihomo/config/geoip.metadb /opt/clashtui/mihomo/config/GeoSite.dat
sudo chmod 664 /opt/clashtui/mihomo/config/geoip.metadb /opt/clashtui/mihomo/config/GeoSite.dat
```

## 11. 启动

```sh
clashtui
```

## 卸载

```sh
sudo systemctl stop clashtui_mihomo clashtui_singbox
sudo rm -f /usr/lib/systemd/system/clashtui_mihomo.service
sudo rm -f /usr/lib/systemd/system/clashtui_singbox.service
sudo systemctl daemon-reload
sudo rm -rf /opt/clashtui
rm -rf ~/.config/clashtui
sudo userdel mihomo
sudo userdel sing-box
```

---

# User 模式

无需 root 权限安装到 `~/.local/clashtui/`，服务以当前用户身份运行。

## 目录布局

```
~/.local/clashtui/
├── bin/
│   └── clashtui
├── mihomo/
│   ├── mihomo
│   └── config/
│       └── config.yaml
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

## 1. 下载 ClashTui

```sh
curl -LO "https://github.com/JohanChane/clashtui/releases/latest/download/clashtui-linux-amd64-$(curl -s https://api.github.com/repos/JohanChane/clashtui/releases/latest | grep '"tag_name":' | sed -E 's/.*"([^"]+)".*/\1/').gz"
gunzip clashtui-linux-amd64-*.gz
chmod +x clashtui-linux-amd64-*
mkdir -p ~/.local/clashtui/bin
install -m 755 clashtui-linux-amd64-* ~/.local/clashtui/bin/clashtui
ln -sf ~/.local/clashtui/bin/clashtui ~/.local/bin/clashtui
```

## 2. 下载 Mihomo

```sh
mihomo_ver=$(curl -s https://api.github.com/repos/MetaCubeX/mihomo/releases/latest | grep '"tag_name":' | sed -E 's/.*"([^"]+)".*/\1/')
curl -L "https://github.com/MetaCubeX/mihomo/releases/latest/download/mihomo-linux-amd64-v1-${mihomo_ver}.gz" -o /tmp/mihomo.gz
gunzip -c /tmp/mihomo.gz > /tmp/mihomo
mkdir -p ~/.local/clashtui/mihomo
install -m 755 /tmp/mihomo ~/.local/clashtui/mihomo/mihomo
```

## 3. 下载 sing-box

```sh
sb_ver=$(curl -s https://api.github.com/repos/SagerNet/sing-box/releases/latest | grep '"tag_name":' | sed -E 's/.*"([^"]+)".*/\1/')
curl -L "https://github.com/SagerNet/sing-box/releases/latest/download/sing-box-${sb_ver#v}-linux-amd64.tar.gz" -o /tmp/sing-box.tar.gz
tar -xzf /tmp/sing-box.tar.gz -C /tmp/
mkdir -p ~/.local/clashtui/sing-box
install -m 755 /tmp/sing-box-*/sing-box ~/.local/clashtui/sing-box/sing-box
```

## 4. 创建 ClashTui 主配置

```sh
mkdir -p ~/.config/clashtui
```

`~/.config/clashtui/config.yaml`:

```yaml
mihomo:
  core:
    config_dir: <HOME_REPLACE>/.local/clashtui/mihomo/config
    bin_path: <HOME_REPLACE>/.local/clashtui/mihomo/mihomo
    config_path: <HOME_REPLACE>/.local/clashtui/mihomo/config/config.yaml
  core_service:
    service_name: clashtui_mihomo
sing-box:
  core:
    bin_path: <HOME_REPLACE>/.local/clashtui/sing-box/sing-box
    config_dir: <HOME_REPLACE>/.local/clashtui/sing-box/config
    config_path: <HOME_REPLACE>/.local/clashtui/sing-box/config/config.json
  core_service:
    service_name: clashtui_singbox
timeout: null
```

> 将 `<HOME_REPLACE>` 替换为你的 home 目录路径, 如 `/home/johan`。不能使用 `~` 或 `$HOME`。

安装服务控制脚本，并生成命令配置：

```sh
mkdir -p ~/.config/clashtui/scripts/lib ~/.config/clashtui/scripts/coresrvctrl/systemd ~/.config/clashtui/scripts/clipboard ~/.config/clashtui/scripts/files
curl -fL https://raw.githubusercontent.com/JohanChane/clashtui/refs/heads/main/contrib/scripts/lib/clashtui.sh -o ~/.config/clashtui/scripts/lib/clashtui.sh
curl -fL https://raw.githubusercontent.com/JohanChane/clashtui/refs/heads/main/contrib/scripts/clipboard/copy.sh -o ~/.config/clashtui/scripts/clipboard/copy.sh
curl -fL https://raw.githubusercontent.com/JohanChane/clashtui/refs/heads/main/contrib/scripts/files/open.sh -o ~/.config/clashtui/scripts/files/open.sh
curl -fL https://raw.githubusercontent.com/JohanChane/clashtui/refs/heads/main/contrib/scripts/coresrvctrl/systemd/service.sh -o ~/.config/clashtui/scripts/coresrvctrl/systemd/service.sh
chmod 755 ~/.config/clashtui/scripts/coresrvctrl/systemd/service.sh \
  ~/.config/clashtui/scripts/clipboard/copy.sh \
  ~/.config/clashtui/scripts/files/open.sh
curl -fL https://raw.githubusercontent.com/JohanChane/clashtui/refs/heads/main/contrib/scripts/unix.json -o /tmp/clashtui-scripts-template.json
sed -e 's|[$]{backend}|systemd|g' -e 's|"[$]{scope}"|"user"|g' /tmp/clashtui-scripts-template.json > ~/.config/clashtui/scripts.json
```

## 5. 创建 Core 配置

```sh
mkdir -p ~/.local/clashtui/mihomo/config
mkdir -p ~/.local/clashtui/sing-box/config
mkdir -p ~/.config/clashtui/mihomo
mkdir -p ~/.config/clashtui/sing-box
```

从 GitHub 下载 User 模式（无 TUN）的 core override 配置:

```sh
base="https://raw.githubusercontent.com/JohanChane/clashtui/main/contrib/default_configs"

# Mihomo (no TUN)
curl -fL -o ~/.config/clashtui/mihomo/core_override_config.yaml \
  "${base}/mihomo/core_override_config_no_tun.yaml"
cp ~/.config/clashtui/mihomo/core_override_config.yaml \
  ~/.local/clashtui/mihomo/config/config.yaml

# sing-box (no TUN)
curl -fL -o ~/.config/clashtui/sing-box/core_override_config.json \
  "${base}/sing-box/core_override_config_no_tun.json"
cp ~/.config/clashtui/sing-box/core_override_config.json \
  ~/.local/clashtui/sing-box/config/config.json
```

## 6. 自定义按键与主题（可选）

ClashTui 已内置默认按键与主题配色。仅当你需要覆盖特定快捷键或配色时，才需手动创建 `~/.config/clashtui/keymap.yaml` 或 `~/.config/clashtui/theme.yaml`（参考仓库 `contrib/default_configs/default_keymap.yaml` 与 `contrib/default_configs/default_theme.yaml`）。

> User 模式**不需要**创建系统用户和组。服务以当前用户身份运行。

## 7. 创建 systemd user 服务

**clashtui_mihomo** — 写入 `~/.config/systemd/user/clashtui_mihomo.service`:

```sh
mkdir -p ~/.config/systemd/user
```

```ini
[Unit]
Description=mihomo Daemon, Another Clash Kernel.
After=network.target NetworkManager.service systemd-networkd.service iwd.service

[Service]
Type=simple
LimitNPROC=500
LimitNOFILE=1000000
Restart=always
ExecStartPre=/usr/bin/sleep 1s
ExecStart=<HOME_REPLACE>/.local/clashtui/mihomo/mihomo -d <HOME_REPLACE>/.local/clashtui/mihomo/config
ExecReload=/bin/kill -HUP $MAINPID

[Install]
WantedBy=default.target
```

**clashtui_singbox** — 写入 `~/.config/systemd/user/clashtui_singbox.service`:

```ini
[Unit]
Description=sing-box Daemon, The universal proxy platform.
After=network.target NetworkManager.service systemd-networkd.service iwd.service

[Service]
Type=simple
ExecStartPre=/usr/bin/sleep 1s
ExecStart=<HOME_REPLACE>/.local/clashtui/sing-box/sing-box -D <HOME_REPLACE>/.local/clashtui/sing-box/config -c <HOME_REPLACE>/.local/clashtui/sing-box/config/config.json run
ExecReload=/bin/kill -HUP $MAINPID
Restart=on-failure
RestartSec=10s
LimitNOFILE=infinity

[Install]
WantedBy=default.target
```

> 将 `<HOME_REPLACE>` 替换为你的 home 目录路径。User 模式下**不填** `User=` 和 `Group=`, 也不需要 `CapabilityBoundingSet` 和 `AmbientCapabilities`（这些需要 root 权限才生效）。

重载并启用**其中一个**核心服务（**切勿同时启用启动两个核心**）：

```sh
systemctl --user daemon-reload
systemctl --user enable --now clashtui_mihomo
# 或二选一：
# systemctl --user enable --now clashtui_singbox
```

> 默认情况下, user 服务在注销后会停止。如果需要保持运行, 执行: `sudo loginctl enable-linger`

## 8. 创建订阅配置

`~/.config/clashtui/mihomo/template_proxy_providers.yaml`:

```yaml
# 定义代理提供者的订阅 URL
# pvd:
#   pvd0: "https://example.com/sub.yaml"
```

`~/.config/clashtui/sing-box/template_proxy_providers.yaml` 同理。

创建必要的目录:

```sh
mkdir -p ~/.config/clashtui/mihomo/{profiles,templates}
mkdir -p ~/.config/clashtui/sing-box/{profiles,templates}
```

## 9. 下载规则文件 (可选)

```sh
curl -fLo ~/.local/clashtui/mihomo/config/geoip.metadb \
  https://github.com/MetaCubeX/meta-rules-dat/releases/download/latest/geoip.metadb
curl -fLo ~/.local/clashtui/mihomo/config/GeoSite.dat \
  https://github.com/MetaCubeX/meta-rules-dat/releases/download/latest/geosite.dat
```

## 10. 启动

```sh
clashtui
```

## 卸载

```sh
systemctl --user stop clashtui_mihomo clashtui_singbox
rm -f ~/.config/systemd/user/clashtui_mihomo.service
rm -f ~/.config/systemd/user/clashtui_singbox.service
systemctl --user daemon-reload
rm -rf ~/.local/clashtui
rm -rf ~/.config/clashtui
```
