# Template 管理与展开设计

## 设计目的与核心概念

- **立即展开落盘**：在 `Template` 面板执行生成（`Generate`）时，ClashTui 会立即解析模板占位符并将展开后的完整配置写入 `profiles/<name>.tpl`（`clashtui.db` 中以 `kind: !Template { template: ... }` 记录关联模板名，见 [profile_and_merge_zh.md](profile_and_merge_zh.md)）。
- **设计目的**：按订阅将各 `proxy-provider` 分组管理，避免不同订阅节点混在一起。模板文件不包含具体节点名称，只需在 `template_proxy_providers.yaml` 中维护组名（如 `pvd`）、订阅名（`pvd0, pvd1, ...`）与 URL，即可自动展开完整配置。

## 占位符域与展开规则

`template_proxy_providers.yaml` 示例：

```yaml
pvd:
  pvd0: https://example.com/sub0
  pvd1: https://example.com/sub1
```

占位符分两个域：
- **`PPG`（proxy-provider group）**：`"${PPG.pvd}"` 展开 `pvd` 组全部 provider 或节点；`"${PPG.pvd.pvd0}"` 仅针对 `pvd0`。
- **`PGG`（proxy-group group）**：`"${PGG.auto}"` 展开为批量生成的策略组名列表 `auto-pvd0, auto-pvd1, ...`；`"${PGG.auto.pvd0}"` 指代单个 `auto-pvd0`。

模板支持三类构造：
1. 生成 `proxy-provider` 组（Mihomo 通过 `tpl_param:` 将 `pvd` 展开为 `pvd0, pvd1, ...`）。
2. 为每个 `proxy-provider` 各自生成一个策略组（`expand_group_with` 展开为 `At-pvd0, At-pvd1, ...`）：

```yaml
- name: "At"
  expand_group_with: ["${PPG.pvd}"]
  type: url-test
  <<: *pa_dt
```

3. 在策略组或出站列表中引用整组（如 Mihomo `use: ["${PPG.pvd}"]`，或 sing-box `"outbounds": ["${PGG.auto-proxy}", "${PPG.pvd.pvd0}"]`）：

```json
{
  "outbounds": [
    {
      "type": "urltest",
      "tag": "auto-proxy",
      "expand_group_with": ["${PPG.pvd}"],
      "url": "https://www.gstatic.com/generate_204",
      "interval": "5m",
      "tolerance": 50
    },
    {
      "type": "selector",
      "tag": "select-proxy",
      "outbounds": ["${PGG.auto-proxy}", "${PPG.pvd.pvd0}"],
      "default": "${PGG.auto-proxy}"
    }
  ]
}
```

### sing-box 替代 `proxy-providers`

sing-box 原生不支持 `proxy-providers`。ClashTui 将各订阅的 JSON 出站节点缓存至 `sing-box/proxy-providers/<md5(url)>.json`，跨订阅同名节点按确定性字典序重命名为 `<tag>-<provider>`，在模板展开阶段直接内联节点，并在生成的 `profiles/<name>.tpl` 中写入 `clashtui.proxy_provider_groups` 元数据供后续 `Update` 追踪刷新。

## 生成、更新、选择与校验

- **生成（Generate）**：读取 `template_proxy_providers.yaml` 与 `templates/<template>`。Mihomo 展平 YAML 锚点（`<<`）、展开 `tpl_param` 与 `${PPG}` / `${PGG}`、移除 `proxy-anchor` 后直接写入 `profiles/<template>.tpl`；sing-box 复用或按需下载 `sing-box/proxy-providers/<md5(url)>.json` 节点缓存，展开策略组与具体节点后直接写入 `profiles/<template>.tpl`。
- **更新（Update）**：Mihomo 并行拉取引用的 `proxy-providers` 与 `rule-providers` 至内核 `config_dir`（若当前激活 Profile 启用了 `no_pp` 则仅将 `proxy-providers` 节点内联）；sing-box 重新拉取订阅节点更新缓存、重展开模板写回 `profiles/<name>` 并同步远程 `rule_set`。若被更新 Profile 处于激活状态则自动重新应用。
- **选择（Select）**：将 `profiles/<name>` 与 `core_override_config` 递归深合并（Mihomo 先按需补齐缺失网络资源），调用内核二进制（`mihomo -t` / `sing-box check`）校验通过后原子写入 `config_path`，服务在线时自动重载。

## sing-box 1.14+ 模板示例

内置模板位于 `contrib/templates/sing-box/`（`tun_common_tpl.json` 与 `tun_bypass_tpl.json`）：

```json
{
  "log": {
    "level": "info",
    "timestamp": true
  },
  "dns": {
    "servers": [
      {
        "type": "https",
        "tag": "dns-remote",
        "server": "1.1.1.1",
        "path": "/dns-query",
        "domain_resolver": "dns-direct",
        "detour": "Entry"
      },
      {
        "type": "https",
        "tag": "dns-direct",
        "server": "223.5.5.5",
        "path": "/dns-query"
      },
      {
        "type": "local",
        "tag": "dns-local"
      },
      {
        "type": "fakeip",
        "tag": "dns-fake",
        "inet4_range": "198.18.0.0/15",
        "inet6_range": "fc00::/18"
      }
    ],
    "rules": [
      {
        "rule_set": ["geosite-geolocation-cn"],
        "server": "dns-direct"
      },
      {
        "query_type": ["A", "AAAA"],
        "server": "dns-fake",
        "rewrite_ttl": 1
      }
    ],
    "final": "dns-remote",
    "strategy": "prefer_ipv4"
  },
  "inbounds": [
    {
      "type": "mixed",
      "tag": "mixed-in",
      "listen": "127.0.0.1",
      "listen_port": 7890
    },
    {
      "type": "tun",
      "tag": "tun-in",
      "address": ["172.19.0.1/30"],
      "mtu": 9000,
      "auto_route": true,
      "strict_route": true,
      "stack": "system"
    }
  ],
  "outbounds": [
    {
      "type": "selector",
      "tag": "Entry",
      "outbounds": ["${PGG.Auto}", "${PGG.Select}", "direct"],
      "default": "${PGG.Auto}"
    },
    {
      "type": "urltest",
      "tag": "Auto",
      "expand_group_with": ["${PPG.pvd}"],
      "url": "https://www.gstatic.com/generate_204",
      "interval": "5m",
      "tolerance": 50
    },
    {
      "type": "selector",
      "tag": "Select",
      "expand_group_with": ["${PPG.pvd}"]
    },
    {
      "type": "direct",
      "tag": "direct"
    }
  ],
  "route": {
    "auto_detect_interface": true,
    "default_domain_resolver": "dns-direct",
    "rule_set": [
      {
        "type": "remote",
        "tag": "geoip-cn",
        "format": "binary",
        "url": "https://raw.githubusercontent.com/SagerNet/sing-geoip/rule-set/geoip-cn.srs",
        "download_detour": "Entry",
        "update_interval": "7d"
      },
      {
        "type": "remote",
        "tag": "geosite-geolocation-cn",
        "format": "binary",
        "url": "https://raw.githubusercontent.com/SagerNet/sing-geosite/rule-set/geosite-geolocation-cn.srs",
        "download_detour": "Entry",
        "update_interval": "7d"
      },
      {
        "type": "remote",
        "tag": "geosite-category-ads-all",
        "format": "binary",
        "url": "https://raw.githubusercontent.com/SagerNet/sing-geosite/rule-set/geosite-category-ads-all.srs",
        "download_detour": "Entry",
        "update_interval": "7d"
      }
    ],
    "rules": [
      {
        "action": "sniff"
      },
      {
        "protocol": "dns",
        "action": "hijack-dns"
      },
      {
        "rule_set": ["geosite-category-ads-all"],
        "action": "reject"
      },
      {
        "ip_is_private": true,
        "outbound": "direct"
      },
      {
        "rule_set": ["geosite-geolocation-cn", "geoip-cn"],
        "outbound": "direct"
      }
    ],
    "final": "Entry"
  },
  "experimental": {
    "clash_api": {
      "external_controller": "127.0.0.1:9090",
      "default_mode": "Rule"
    },
    "cache_file": {
      "enabled": true,
      "path": "cache.db",
      "store_fakeip": true,
      "store_dns": true
    }
  }
}
```

## Mihomo 模板示例

内置模板位于 `contrib/templates/mihomo/`（`generic_tpl.yaml` 与 `generic_tpl_with_filter.yaml`）。前置知识：[Mihomo 配置文档](https://wiki.metacubex.one/config/) 与 YAML 锚点语法。

### 1. 声明 `proxy-providers` 模板

为 `template_proxy_providers.yaml` 中的每个订阅生成一个 `proxy-provider`：

```yaml
proxy-anchor:
  - delay_test: &pa_dt {url: https://www.gstatic.com/generate_204, interval: 300}
  - proxy_provider: &pa_pp {interval: 3600, health-check: {enable: true, url: https://www.gstatic.com/generate_204, interval: 300}}

proxy-providers:
  pvd:
    tpl_param:
    type: http    # type 必须直接写在此处而非 pa_pp 锚点内，供 ClashTui 识别网络资源
    <<: *pa_pp
```

### 2. 按每个 `proxy-provider` 生成策略组并引用

```yaml
proxy-groups:
  - name: "entry"
    type: select
    proxies:
      - ${PGG.auto}
      - ${PGG.select}

  - name: "select"
    expand_group_with: ["${PPG.pvd}"]
    type: select

  - name: "auto"
    expand_group_with: ["${PPG.pvd}"]
    type: url-test
    <<: *pa_dt
```

## 同名节点消歧

多个 `proxy-provider` 存在同名节点时，按 provider 名称字典序依次遍历：遇到与前序 provider 重名的节点自动改名为 `<origin_name>-<provider_name>`，保证展开结果的节点名与出站 tag 全局唯一且确定。
