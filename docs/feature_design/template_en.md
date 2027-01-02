# Template Management and Expansion Design

## Purpose and Core Concepts

- **Expanded profile in `profiles/`**: Generating a `Template` profile expands placeholders immediately and writes a ready-to-merge YAML/JSON file into `profiles/<name>.tpl` (`clashtui.db` records `kind: !Template { template: ... }`; see [profile_and_merge_en.md](profile_and_merge_en.md)).
- **Purpose**: Keep each `proxy-provider` subscription in its own group instead of mixing proxies together. Because template files omit concrete proxy names, binding a group name (e.g. `pvd`), provider names (`pvd0, pvd1, ...`), and subscription URLs in `template_proxy_providers.yaml` produces a complete profile.

## Placeholders and Expansion Rules

`template_proxy_providers.yaml` example:

```yaml
pvd:
  pvd0: https://example.com/sub0
  pvd1: https://example.com/sub1
```

Placeholders use two domains:
- **`PPG` (proxy-provider group)**: `"${PPG.pvd}"` expands all providers/proxies in group `pvd`; `"${PPG.pvd.pvd0}"` targets `pvd0` only.
- **`PGG` (proxy-group group)**: `"${PGG.auto}"` expands to generated proxy-group names `auto-pvd0, auto-pvd1, ...`; `"${PGG.auto.pvd0}"` refers to `auto-pvd0`.

Templates support three constructs:
1. Generate `proxy-provider` entries (Mihomo `tpl_param:` expands `pvd` into `pvd0, pvd1, ...`).
2. Generate one proxy-group per `proxy-provider` via `expand_group_with` (expands to `At-pvd0, At-pvd1, ...`):

```yaml
- name: "At"
  expand_group_with: ["${PPG.pvd}"]
  type: url-test
  <<: *pa_dt
```

3. Reference a provider group or generated proxy-groups inside `proxy-groups` / `outbounds` (e.g. Mihomo `use: ["${PPG.pvd}"]` or sing-box `"outbounds": ["${PGG.auto-proxy}", "${PPG.pvd.pvd0}"]`):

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

### Replacing `proxy-providers` in sing-box

sing-box has no native `proxy-providers`. ClashTui fetches each JSON outbound subscription into `sing-box/proxy-providers/<md5(url)>.json`, deduplicates colliding node tags across providers (`<tag>-<provider>`), inlines the concrete outbounds during template expansion, and embeds `clashtui.proxy_provider_groups` in the generated profile JSON so future `Update` runs know which URLs to refresh.

## Generation, Update, Selection, and Validation

- **Generate**: Read `template_proxy_providers.yaml` and `templates/<template>`. For Mihomo, flatten YAML anchors (`<<`), expand `tpl_param` providers and `${PPG}` / `${PGG}` groups, strip `proxy-anchor`, and write `profiles/<template>.tpl`. For sing-box, reuse cached `sing-box/proxy-providers/<md5(url)>.json` files (downloading missing ones), expand `${PPG}` / `${PGG}` and concrete outbounds, and write `profiles/<template>.tpl`.
- **Update**: For Mihomo, download referenced `proxy-providers` and `rule-providers` into the core `config_dir` (and inline `proxy-providers` when `no_pp` is enabled on the active profile). For sing-box, download fresh subscription JSON into `sing-box/proxy-providers/`, re-expand the template into `profiles/<name>`, and fetch remote `rule_set` files. If the updated profile is active, re-apply it automatically.
- **Select**: Deep-merge `core_override_config` over `profiles/<name>` (fetching any missing Mihomo network resources first), validate the merged output with the core binary (`mihomo -t` / `sing-box check`), write atomically to `config_path`, and reload the core service if running.

## sing-box 1.12+ Template Example

Full built-in templates live under [`contrib/templates/sing-box/`](../../contrib/templates/sing-box/) (`v1.12-tun_common_tpl.json` and `v1.12-tun_bypass_tpl.json`). Key `outbounds` expansion excerpt:

```json
{
  "outbounds": [
    {
      "type": "selector",
      "tag": "Entry",
      "outbounds": ["${PGG.Auto}", "${PGG.Select}"]
    },
    {
      "type": "selector",
      "tag": "Select",
      "expand_group_with": ["${PPG.pvd}"]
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
      "type": "direct",
      "tag": "direct"
    }
  ]
}
```

## Mihomo Template Example

Built-in templates live under `contrib/templates/mihomo/` (`generic_tpl.yaml`, `generic_tpl_with_filter.yaml`, `generic_tpl_with_all.yaml`, and `generic_tpl_with_ruleset.yaml`). Prerequisite: familiarity with [Mihomo configuration](https://wiki.metacubex.one/config/) and YAML anchors.

### 1. Proxy-Providers Template

Generates one `proxy-provider` per subscription in `template_proxy_providers.yaml`:

```yaml
proxy-anchor:
  - delay_test: &pa_dt {url: https://www.gstatic.com/generate_204, interval: 300}
  - proxy_provider: &pa_pp {interval: 3600, health-check: {enable: true, url: https://www.gstatic.com/generate_204, interval: 300}}

proxy-providers:
  pvd:
    tpl_param:
    type: http    # Must stay here rather than inside pa_pp so ClashTui detects it as a network resource
    <<: *pa_pp
```

### 2. Proxy-Groups Template

Generates one `proxy-group` per generated `proxy-provider`, and references all generated groups via `${PGG.auto}`:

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

## Resolving Duplicate Proxy Names Across Providers

Providers are traversed in deterministic sorted order. When a proxy name or tag collides with an earlier provider's node, ClashTui renames it to `<origin_name>-<provider_name>` so every outbound tag / proxy name stays unique.
