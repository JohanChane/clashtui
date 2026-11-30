# Template 管理与展开设计

## 设计目的与核心概念

- **`raw profile`**：接近内核最终配置的原始文件。`File`/`Url` Profile 本身即 `raw profile`；`Template` Profile 展开后的产物才是 `raw profile`。
- **设计目的**：按订阅将各 `proxy-provider` 分组管理，避免不同订阅节点混在一起。模板文件不包含具体节点名称，只需提供 `proxy-provider` 组名（如 `pvd`）、名称（`pvd0, pvd1, ...`）与订阅 URL，即可确定最终配置结构。

## Template Profile 结构与占位符

### 文件合成与记录

生成 Template Profile 时，将 `template_proxy_providers` 置于文件头部（`clashtui.proxy_provider_groups`），与模板正文拼接后存入 `profiles/`：

```yaml
clashtui:
  proxy_provider_groups:
    pvd: # proxy-provider group name
      foo_pvd: https://example.com
      bar_pvd: https://example.com

# template file content
...
```

`clashtui.db` 记录对应模板名：

```yaml
  common_tpl.yaml.tpl:
    dtype: !Template
      template: common_tpl.yaml
```

### 占位符域与展开规则

`template_proxy_providers.yaml` 示例：

```yaml
pvd:  # proxy-provider group name
  pvd0: https://example.com
  pvd1: https://example.com
```

占位符分两个域：
- **`PPG`（proxy-provider group）**：展开为节点列表。`"${PPG.pvd}"` 展开 `pvd` 组全部节点；`"${PPG.pvd.pvd0}"` 仅展开 `pvd0` 的节点。
- **`PGG`（proxy-group group）**：展开为策略组名列表。`"${PGG.auto}"` 展开为 `auto-pvd0, auto-pvd1, ...`；`"${PGG.auto.pvd0}"` 指代单个 `auto-pvd0`。

模板支持三类构造：
1. 生成 `proxy-provider` 组（如 `pvd {pvd0, pvd1, ...}`）。
2. 为每个 `proxy-provider` 各自生成一个策略组（展开为 `At-pvd0, At-pvd1, ...`）：

```yaml
- name: "At"
  expand_group_with: ["${PPG.pvd}"] # 也可指定多个 provider，如 ["${PPG.pvd.pvd0}", "${PPG.pvd.pvd2}"]
  type: url-test
  <<: *pa_dt
```

3. 在策略组中引用整组（如 Mihomo `use: [${PPG.pvd}]` 展开为 `pvd0, pvd1, ...`）。

sing-box 同理支持按组批量生成与节点展开：

```json
  "outbounds": [
    {
      "type": "urltest",
      "tag": "auto-proxy",
      "expand_group_with": ["${PPG.pvd}"], // 也可指定多个 provider，如 ["${PPG.pvd.pvd0}", "${PPG.pvd.pvd2}"]
      "url": "https://www.gstatic.com/generate_204",
      "interval": "5m",
      "tolerance": 50
    },
    {
      "type": "selector",
      "tag": "select-proxy",
      "outbounds": ["auto-proxy", "${PPG.pvd.pvd0}"],
      "default": "auto-proxy"
    }
  ]
```

### sing-box 替代 `proxy-providers`

sing-box 原生不支持 `proxy-providers`，由 Template 替代：生成 Template Profile 时记录订阅 URL，并将对应节点文件缓存于 `~/.config/clashtui/sing-box/proxy-providers/<url 的 md5 的值>.json`，展开时直接内联。

## 生成、更新、选择与校验

- **生成**：若本地尚无 `proxy-providers` 内容则先拉取，已有则跳过；合成 Template Profile 存入 `profiles/` 并写入 `clashtui.db`。
- **更新**：拉取 `proxy_provider_urls` 更新至对应的 `proxy-providers` 目录（选择 Profile 时直接读取该目录）。更新不重新生成 Template Profile（仅在重新执行 enter template 时重新生成）；若该 Profile 正处于激活状态，则自动重新执行一次选择。
- **选择**：若任一 `proxy_provider_url` 缺少本地文件，则中止生成以防产生格式损坏的 `raw profile`；齐全时按模板规则展开出 `raw profile`，后续合并与重载流程同 `File`/`Url` Profile。
- **写入前校验**：Profile（Template 类型检验展开后的 `raw profile`）与 `proxy-provider` 落盘前均先调用内核测试，校验通过才写入文件。

## sing-box 模板示例

```json
{
  "log": {
    "level": "info",
    "timestamp": true
  },
  "dns": {
    "servers": [
      {
        "tag": "dns-remote",
        "address": "https://1.1.1.1/dns-query",
        "address_resolver": "dns-direct",
        "detour": "entry",
        "strategy": "prefer_ipv4"
      },
      {
        "tag": "dns-direct",
        "address": "https://dns.alidns.com/dns-query",
        "address_resolver": "dns-direct",
        "detour": "direct"
      },
      {
        "tag": "dns-local",
        "address": "local",
        "detour": "direct"
      },
      {
        "tag": "dns-fake",
        "address": "fakeip"
      }
    ],
    "rules": [
      {
        "rule_set": ["geosite-geolocation-cn"],
        "server": "dns-direct"
      },
      {
        "rule_set": ["geosite-google"],
        "server": "dns-remote"
      },
      {
        "query_type": ["A", "AAAA"],
        "server": "dns-fake"
      },
      {
        "server": "dns-direct"
      }
    ],
    "final": "dns-direct",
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
      "auto_redirect": true,
      "stack": "system"
    }
  ],
  "outbounds": [
    {
      "type": "selector",
      "tag": "entry",
      "outbounds": ["${PGG.auto}", "${PGG.select}", "${PPG.pvd}"] // OR `"outbounds": ["${PGG.auto}", "${PGG.select}", "${PPG.pvd.pvd0}", "${PPG.pvd.pvd2}"],`
    },
    // `"${PGG.auto}"` 会展开为 `auto-pvd0, auto-pvd1, ...`
    {
      "type": "urltest",
      "tag": "auto",
      "expand_group_with": ["${PPG.pvd}"], // OR `"expand_group_with": ["${PPG.pvd.pvd0}", "${PPG.pvd.pvd2}"],`
      "url": "https://www.gstatic.com/generate_204",
      "interval": "5m",
      "tolerance": 50
    },
    {
      "type": "urltest",
      "tag": "select",
      "expand_group_with": ["${PPG.pvd}"], // OR `"expand_group_with": ["${PPG.pvd.pvd0}", "${PPG.pvd.pvd2}"],`
      "url": "https://www.gstatic.com/generate_204",
      "interval": "5m",
      "tolerance": 50
    },
    {
      "type": "direct",
      "tag": "direct"
    },
    {
      "type": "block",
      "tag": "block"
    },
    {
      "type": "dns",
      "tag": "dns-out"
    }
    // 展开后此处追加各 proxy-provider 中非 selector/urltest 类型的实际节点
  ],
  "route": {
    "rule_set": [
      {
        "type": "remote",
        "tag": "geoip-cn",
        "format": "binary",
        "url": "https://github.com/SagerNet/sing-geoip/raw/rule-set/geoip-cn.srs",
        "download_detour": "direct",
        "update_interval": "7d"
      },
      {
        "type": "remote",
        "tag": "geosite-geolocation-cn",
        "format": "binary",
        "url": "https://github.com/SagerNet/sing-geosite/raw/rule-set/geosite-geolocation-cn.srs",
        "download_detour": "direct",
        "update_interval": "7d"
      },
      {
        "type": "remote",
        "tag": "geosite-google",
        "format": "binary",
        "url": "https://github.com/SagerNet/sing-geosite/raw/rule-set/geosite-google.srs",
        "download_detour": "direct",
        "update_interval": "7d"
      },
      {
        "type": "remote",
        "tag": "geosite-category-ads-all",
        "format": "binary",
        "url": "https://github.com/SagerNet/sing-geosite/raw/rule-set/geosite-category-ads-all.srs",
        "download_detour": "direct",
        "update_interval": "7d"
      }
    ],
    "rules": [
      {
        "rule_set": ["geosite-category-ads-all"],
        "outbound": "block"
      },
      {
        "rule_set": ["geoip-cn"],
        "outbound": "direct"
      },
      {
        "rule_set": ["geosite-geolocation-cn"],
        "outbound": "direct"
      },
      {
        "rule_set": ["geosite-google"],
        "outbound": "entry"
      },
      {
        "ip_is_private": true,
        "outbound": "direct"
      },
      {
        "protocol": ["bittorrent"],
        "outbound": "direct"
      },
      {
        "outbound": "entry"
      }
    ],
    "auto_detect_interface": true,
    "final": "entry"
  },
  "experimental": {
    "clash_api": {
      "external_controller": "127.0.0.1:9090",
      "external_ui": "dashboard",
      "secret": "",
      "default_mode": "Rule"
    },
    "cache_file": {
      "enabled": true,
      "path": "cache.db",
      "store_fakeip": true
    }
  }
}
```

## Mihomo 模板示例

前置知识：[Mihomo 配置文档](https://wiki.metacubex.one/config/) 与 YAML 锚点语法。

### 1. 声明 `proxy-providers` 模板

为 `template_proxy_providers` 中的每个订阅生成一个 `proxy-provider`：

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

### 2. 按每个 `proxy-provider` 生成策略组

```yaml
proxy-groups:
  - name: "select"
    expand_group_with: ["${PPG.pvd}"]
    type: select

  - name: "auto"
    expand_group_with: ["${PPG.pvd}"]
    type: url-test
    <<: *pa_dt
```

### 3. 引用批量生成的策略组

用 `${PGG.auto}` 引用上一步生成的全部策略组：

```yaml
proxy-groups:
  - name: "entry"
    type: select
    proxies:
      - ${PGG.auto}
      - ${PGG.select}
```

## 同名节点消歧

多个 `proxy-provider` 存在同名节点时的重命名步骤：
1. 将各 `proxy-provider` 放入集合（Set），按顺序把每个 provider 的节点加入临时集合。
2. 若节点重名，改名为 `<origin_name>-<proxy_provider_name>`，并记录重命名映射 `Set name: [{origin_name, new_name}, ...]`。
