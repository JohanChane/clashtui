# Template Management and Expansion Design

## Template Management Design

Concept definitions:
- raw profile: a format close to core config. For example: file/url profiles are raw profiles, while template profiles are not — the files generated from them are raw profiles.

Because I prefer grouping each proxy-provider rather than mixing them together, I designed the Template feature.

Mihomo/sing-box template profile generation:
- Directly merge the template content with `template_proxy_providers` (placed at the front of the file)
- Then place the merged file in the profiles directory

    For example:

    ```yaml
    clashtui:
      proxy_provider_groups:
        pvd: # proxy-provider group name
          foo_pvd: https://example.com
          bar_pvd: https://example.com

    # template file content
    ...
    ```

- clashtui.db record:

    ```yaml
      common_tpl.yaml.tpl:
        dtype: !Template
          template: common_tpl.yaml
    ```

Template files primarily contain the following information:
- Generate proxy-provider groups. E.g.: pvd {pvd0, pvd1, ...}
- Generate a proxy-group for each proxy-provider:

    For example:

    ```yaml
    - name: "At"
      expand_group_with: ["${pvd}"] # Can also specify multiple proxy-provider names, e.g. ["${PPG.pvd.pvd0}", "${PPG.pvd.pvd2}"]
      type: url-test
      <<: *pa_dt
    ```

    Will expand to `At-pvd0, At-pvd1, ...`

- Use proxy-provider groups in proxy-groups:
    - For example: using `${pvd}` means using the proxy-provider group. It will be expanded to `pvd0, pvd1, ...`

A key point of Templates is that the template file content does not include proxy-provider proxy names, so you just need to write the proxy-provider group name (pvd) and proxy-provider names (pvd0, pvd1, ...) to know what kind of file the template will generate.

In summary, as long as you provide proxy-provider names + proxy-provider URLs, you can generate a Profile file.

Similarly, the same applies to sing-box. For example:

Expanding outbounds for proxy-providers:

```json
  "outbounds": [
    {
      "type": "urltest",
      "tag": "auto-proxy",
      "expand_outbound_with": ["${PPG.pvd}"], // Can also specify multiple proxy-provider names, e.g. ["${PPG.pvd.pvd0}", "${PPG.pvd.pvd2}"]
      "url": "https://www.gstatic.com/generate_204",
      "interval": "5m",
      "tolerance": 50
    },
  ]
```

Proxy-provider expansion:

```json
  "outbounds": [
    {
      "type": "selector",
      "tag": "select-proxy",
      "outbounds": ["auto-proxy", "${PPG.pvd.pvd0}"],
      "default": "auto-proxy"
    },
  ]
```

Because sing-box doesn't support proxy-providers, the Template feature can be used as an alternative:
- When generating a Template type profile, store the URLs in the profile
- Proxy-providers also have path info for URL files, e.g.: placed in `~/.config/clashtui/sing-box/proxy-providers/<md5 of url>.json`
- With the above information, the proxy-provider functionality can be replaced.

Template type profile generation:
- Prerequisite: proxy-provider content has already been updated. If there's no content, update; otherwise, don't.
- From the "template generation" section above, we know how Profile content is generated — store it in the profiles directory (same for sing-box)
- Generate the profile info in clashtui.db

Template type profile update:
- Download YAML profiles' proxy_provider_urls to the proxy-providers directory (these files are used when selecting the profile)
- Update proxy_provider_urls to the corresponding paths (for sing-box, update to the proxy-providers directory)
- Do not regenerate the template profile. Only regenerate when entering the template. However, if the user's current profile is this profile, a selection operation must be performed.

Mihomo/sing-box template type profile selection:
- If any proxy_provider_url lacks a corresponding file, do not use the template profile to generate the raw profile (to prevent generating malformed raw profiles)
- Generate a raw profile from the template profile according to the template generation rules (this file is equivalent to a Url/File profile)
- Selection is the same as File/Url profiles, except the object being operated on is the raw profile generated from the template profile

*To prevent writing malformed files, profiles and proxy-providers should be tested with the core before writing — only write on success. (For template profiles, the test uses the raw profile generated from the template profile)*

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
    // `"${PG.auto}"` will expand to `auto-pvd0, auto-pvd1, ...`
    {
      "type": "urltest",
      "tag": "auto",
      "expand_group_with": ["${PPG.pvd}"], // OR `"expand_group_with": ["${PPG.pvd.pvd0}", "${PPG.pvd.pvd2}"],`
      "url": "https://www.gstatic.com/generate_204",
      "interval": "5m",
      "tolerance": 50
    },
    // Similar to the group above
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
    },
    // ===
    // Place proxy-provider proxies here whose type is not selector, urltest, etc.
    // ===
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

template_proxy_providers.yaml:
```yaml
pvd:  # proxy-provider group name
  pvd0: https://example.com
  pvd1: https://example.com
```

Domains:
- PPG: proxy-provider group
- PGG: proxy-group group

Expansion rules:
- PPG: expands to proxies
- PGG: expands to proxy-group(s)

For example: expansion rules
- `"${PPG.pvd}"`: expands to proxies
- `"${PPG.pvd.pvd0}"`: expands to the proxies of proxy-provider `pvd0`
- `"${PGG.auto}"`: expands to proxy-group groups. E.g.: `auto-pvd0, auto-pvd1, ...`
- `"${PGG.auto.pvd0}"`: represents a single proxy-group, e.g. `auto-pvd0`

## Mihomo Template Example

Prerequisite: Familiarity with [mihomo configuration](https://wiki.metacubex.one/config/) and YAML syntax.

### Proxy-Providers Template

Purpose: Generates a proxy-provider for each subscription in `template_proxy_providers`.

For example:

```yaml
proxy-anchor:
  - delay_test: &pa_dt {url: https://www.gstatic.com/generate_204, interval: 300}
  - proxy_provider: &pa_pp {interval: 3600, health-check: {enable: true, url: https://www.gstatic.com/generate_204, interval: 300}}

proxy-providers:
  pvd:
    tpl_param:
    type: http    # The type field must be placed here, not in pa_pp. The reason is that ClashTUI uses this field to detect if it is a network resource.
    <<: *pa_pp
```

### Proxy-Groups Template

Purpose: Generates a Proxy-Group for each proxy-provider created by the Proxy-Providers template.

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

### Using Proxy-Groups Template

Use `${auto}` to enclose the name of the Proxy-Group template to utilize each proxy-group generated by the Proxy-Group template.

For example:

```yaml
proxy-groups:
  - name: "entry"
    type: select
    proxies:
      - ${PGG.auto}
      - ${PGG.select}
```

---

template_proxy_providers.yaml:
```yaml
pvd:  # proxy-provider group name
  pvd0: https://example.com
  pvd1: https://example.com
```

## Resolving Mihomo/sing-box Proxy-Provider Proxy Name Conflicts

Steps:
- Place each proxy-provider into a Set
- Create a temporary set, then add the proxies of each proxy-provider in order
- If a name collision occurs, rename it to `<origin_name>-<proxy_provider_name>`
- Simultaneously record a rename entry: `Set name: [{origin_name, new_name}, ...]`
