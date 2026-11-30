# Template Management and Expansion Design

## Purpose and Core Concepts

- **`raw profile`**: A file directly usable by core config merging. `File`/`Url` profiles are already `raw profiles`; a `Template` profile must be expanded into a `raw profile` first.
- **Purpose**: Keep each `proxy-provider` subscription in its own group instead of mixing proxies together. Because template files omit concrete proxy names, binding a group name (e.g. `pvd`), provider names (`pvd0, pvd1, ...`), and subscription URLs is enough to generate a complete profile.

## Template Profile Structure and Placeholders

### File Synthesis and Metadata

Generating a Template Profile prepends `template_proxy_providers` (`clashtui.proxy_provider_groups`) to the template body and writes the combined file into `profiles/`:

```yaml
clashtui:
  proxy_provider_groups:
    pvd: # proxy-provider group name
      foo_pvd: https://example.com
      bar_pvd: https://example.com

# template file content
...
```

`clashtui.db` records the template reference:

```yaml
  common_tpl.yaml.tpl:
    dtype: !Template
      template: common_tpl.yaml
```

### Placeholder Domains and Expansion Rules

`template_proxy_providers.yaml` example:

```yaml
pvd:  # proxy-provider group name
  pvd0: https://example.com
  pvd1: https://example.com
```

Placeholders use two domains:
- **`PPG` (proxy-provider group)**: Expands to proxies. `"${PPG.pvd}"` expands all proxies in group `pvd`; `"${PPG.pvd.pvd0}"` expands only `pvd0`'s proxies.
- **`PGG` (proxy-group group)**: Expands to generated proxy-group names. `"${PGG.auto}"` expands to `auto-pvd0, auto-pvd1, ...`; `"${PGG.auto.pvd0}"` refers to `auto-pvd0`.

Templates support three constructs:
1. Generate `proxy-provider` groups (e.g. `pvd {pvd0, pvd1, ...}`).
2. Generate one proxy-group per `proxy-provider` (expands to `At-pvd0, At-pvd1, ...`):

```yaml
- name: "At"
  expand_group_with: ["${PPG.pvd}"] # Or target specific providers, e.g. ["${PPG.pvd.pvd0}", "${PPG.pvd.pvd2}"]
  type: url-test
  <<: *pa_dt
```

3. Reference a provider group inside `proxy-groups` (e.g. Mihomo `use: [${PPG.pvd}]` expands to `pvd0, pvd1, ...`).

sing-box uses the same pattern for outbound group generation and proxy expansion:

```json
  "outbounds": [
    {
      "type": "urltest",
      "tag": "auto-proxy",
      "expand_group_with": ["${PPG.pvd}"], // Or target specific providers, e.g. ["${PPG.pvd.pvd0}", "${PPG.pvd.pvd2}"]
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

### Replacing `proxy-providers` in sing-box

sing-box has no native `proxy-providers`; Templates replace them by storing subscription URLs in the Template Profile, caching fetched provider files at `~/.config/clashtui/sing-box/proxy-providers/<md5 of url>.json`, and inlining those proxies during expansion.

## Generation, Update, Selection, and Validation

- **Generate**: Fetch `proxy-providers` only if cached content is missing; write the combined Template Profile to `profiles/` and record it in `clashtui.db`.
- **Update**: Download `proxy_provider_urls` into the corresponding `proxy-providers` directory (used during selection). Updating does not regenerate the Template Profile itself (regeneration happens only when entering the template), but re-runs selection if this profile is currently active.
- **Select**: Abort raw profile generation if any `proxy_provider_url` lacks its local file (preventing malformed configs). Otherwise, expand the Template Profile into a `raw profile` and run the standard `File`/`Url` selection flow.
- **Pre-write check**: Validate profiles (using the expanded `raw profile` for templates) and `proxy-providers` with the core binary before writing; write to disk only when validation succeeds.

## sing-box Template Example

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
    // `"${PGG.auto}"` expands to `auto-pvd0, auto-pvd1, ...`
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
    // Concrete non-selector/urltest proxies from proxy-providers are appended here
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

## Mihomo Template Example

Prerequisite: familiarity with [Mihomo configuration](https://wiki.metacubex.one/config/) and YAML anchors.

### 1. Proxy-Providers Template

Generates one `proxy-provider` per subscription in `template_proxy_providers`:

```yaml
proxy-anchor:
  - delay_test: &pa_dt {url: https://www.gstatic.com/generate_204, interval: 300}
  - proxy_provider: &pa_pp {interval: 3600, health-check: {enable: true, url: https://www.gstatic.com/generate_204, interval: 300}}

proxy-providers:
  pvd:
    tpl_param:
    type: http    # Must stay here rather than inside pa_pp so ClashTUI can detect it as a network resource
    <<: *pa_pp
```

### 2. Proxy-Groups Template

Generates one `proxy-group` per generated `proxy-provider`:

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

### 3. Referencing Generated Proxy-Groups

Reference all generated groups via `${PGG.auto}`:

```yaml
proxy-groups:
  - name: "entry"
    type: select
    proxies:
      - ${PGG.auto}
      - ${PGG.select}
```

## Resolving Duplicate Proxy Names Across Proxy-Providers

1. Put each `proxy-provider` into a Set and insert each provider's proxies into a temporary set in order.
2. Rename any colliding proxy to `<origin_name>-<proxy_provider_name>` and record the mapping as `Set name: [{origin_name, new_name}, ...]`.
