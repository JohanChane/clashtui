# Config Merge and Profile Management Design

## Config Merge Design

### Mihomo: Recursive Deep Merge Override

`mihomo/core_override_config.yaml` is recursively deep-merged into the selected profile (mappings merged recursively, sequences replaced as a whole, scalars overridden directly), allowing partial overrides inside nested sections like `tun` or `dns` without erasing unrelated keys. If the override file is absent, the profile is used as-is.

### sing-box: Recursive Deep Merge

sing-box's top-level sections are tightly coupled (for example, overriding `inbounds` must not drop the profile's `route`, `dns`, or `outbounds`). Clashtui implements recursive deep merge internally rather than calling `sing-box merge`, avoiding external CLI version issues and keeping full control over merge semantics.

Merge rules:
- **Object**: merge recursively. Keys in the override replace matching profile values; keys unique to the profile are kept.
- **Array**: replace as a whole. Override arrays completely replace profile arrays — matching GUI.for.SingBox, keeping semantics explicit, and preventing duplicate `inbounds`.
- **Scalar (string, number, bool, null)**: override directly.

Triggered when selecting a profile:
1. Read `sing-box/profiles/<profile_name>.json` as base.
2. Read `sing-box/core_override_config.json` as overlay; if absent, skip merging and use the profile as-is.
3. Deep-merge overlay into base, write to the core config path, and reload the core service.

`core_override_config.json` uses standard sing-box JSON syntax (matching upstream docs) and only needs the fields to override. Example overriding `inbounds`, `experimental`, and `log`:

```json
{
  "experimental": {
    "clash_api": {
      "external_controller": "127.0.0.1:9090",
      "secret": ""
    }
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
      "stack": "gvisor",
      "auto_route": true,
      "address": ["172.19.0.1/30"]
    }
  ],
  "log": {
    "level": "info"
  }
}
```

Merge example:

```
profile.json:                           core_override_config.json:
{                                       {
  "inbounds": [                           "inbounds": [
    {"type":"mixed","listen_port":12345},   {"type":"mixed","listen_port":20122},
    {"type":"http","listen_port":8080}      {"type":"tun","stack":"gvisor"}
  ],                                      ],
  "route": { "rules": [...],              "log": { "level": "debug" }
    "final": "entry" },                  }
  "experimental": {
    "clash_api": {
      "external_controller": "0.0.0.0:9090"
    }
  }
}
                        ↓ Recursive deep merge ↓
Result (config.json):
{
  "inbounds": [                           ← Array fully replaced
    {"type":"mixed","listen_port":20122},
    {"type":"tun","stack":"gvisor"}
  ],
  "route": { "rules": [...],              ← Object preserved (override didn't touch)
    "final": "entry"
  },
  "experimental": {                       ← Object recursively merged
    "clash_api": {
      "external_controller": "127.0.0.1:9090",  ← Scalar overridden
      "secret": ""                              ← Newly added
    }
  },
  "log": { "level": "debug" }            ← Newly added
}
```

## Profile Management Design

Under each core section in `clashtui.db`, `profiles` stores three `kind` variants (`sing-box` uses the same layout):

```yaml
mihomo:
  cur_profile: my
  profiles:
    my:
      kind: !Url https://example.com
      no_pp: false
      update_with_proxy: false
    local_cfg:
      kind: !File
      no_pp: false
      update_with_proxy: false
    generic_tpl.yaml.tpl:   # Template profile names end with `.tpl`
      kind: !Template
        template: generic_tpl.yaml
      no_pp: false
      update_with_proxy: false
```

Key rules and operations:
- **File mapping and raw storage**: Each profile maps by name to `profiles/<profile_name>.{yaml | json}`. Renaming is unsupported (delete and re-import instead). Files under `profiles/` stay untouched by options such as `no_pp` and `update_with_proxy`.
- **Import (File / Url)**: Local paths become `File`; URLs become `Url`.
- **Update (File / Url / Template)**: `Url` profiles fetch fresh content (routing through the active core's local proxy when `update_with_proxy` is enabled) and only overwrite the local file after HTTP 2xx download, format validation, and dependent network resource fetches succeed; referenced network resources (Mihomo `proxy-providers`/`rule-providers`, or sing-box remote `rule_set` and subscription caches) are downloaded in parallel, falling back to an existing valid local cache with an explicit `WARN (using cached copy)` notice when a remote fetch fails, or aborting without overwriting the profile when no valid cache exists. Both cores snapshot `clashtui.proxy_provider_groups` into `profiles/<name>` when a template is generated: updating a Mihomo `Template` profile refreshes its provider cache files, while updating a sing-box `Template` profile refreshes subscription caches and re-expands the template JSON.
- **Select (File / Url / Template)**: Mihomo fetches only missing cached resources instead of re-downloading existing ones, validates the merged config, writes the output atomically, and reloads the core only when running.
- **Why not update via Clash API**: The API update endpoint returns no result, leaving success status and dependent updates unknown; handling updates directly gives predictable feedback.
- **Default provider/rule-set paths**: Mihomo providers omitting `path` default to `proxies/<md5 of url>`; pathless sing-box remote `rule_set` entries map to unique format-aware hashed paths to prevent collisions.
