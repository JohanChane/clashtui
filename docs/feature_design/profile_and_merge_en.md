# Config Merge and Profile Management Design

## Config Merge Design

### Mihomo: Top-Level Key Override

Top-level keys in `basic_core_config` replace matching top-level keys in the profile. Because Mihomo's top-level sections have low coupling, top-level replacement avoids cross-section pollution.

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
    {"type":"mixed","port":12345},          {"type":"mixed","port":20122},
    {"type":"http","port":8080}             {"type":"tun","stack":"gvisor"}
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
    {"type":"mixed","port":20122},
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

Profile metadata is stored in `clashtui.db`:

```yaml
mihomo_cur_profile: my
singbox_cur_profile: johan
mihomo_profiles:
  my:
    dtype: !Url https://example.com
    no_pp: false
  file:
    dtype: !File
    no_pp: false
  template:
    dtype: !Template
    no_pp: false
  common_tpl.yaml.tpl:    # Template profile names end with `.tpl`
    dtype: !Template
      template: common_tpl.yaml
        proxy_provider_group:
          pvd:
            foo_pvd: https://example.com
            bar_pvd: https://example.com
    no_pp: false
singbox_profiles:
  my:
    dtype: !Url https://example.com
    no_pp: false
  file:
    dtype: !File
    no_pp: false
  template:
    dtype: !Template
    no_pp: false
  common_tpl.json.tpl:    # Template profile names end with `.tpl`
    dtype: !Template
      template: common_tpl.json
        proxy_provider_group:
          pvd:
            foo_pvd: https://example.com
            bar_pvd: https://example.com
    no_pp: false
```

Key rules and operations:
- **File mapping and raw storage**: Each profile maps by name to `profiles/<profile_name>.{yaml | json}`. Renaming is unsupported (delete and re-import instead). Files under `profiles/` stay untouched by options such as `no_pp`.
- **Import (File / Url)**: Local paths become `File`; URLs become `Url`.
- **Update (File / Url)**: `Url` profiles fetch fresh content first; ensure the file exists in `profiles/`, then download referenced network resources (`proxy-providers` and `rule-providers`) into the corresponding directories under Core Config Dir.
- **Select (File / Url)**: Run the config merge flow above.
- **Why not update via Clash API**: The API update endpoint returns no result, leaving success status and dependent updates unknown; handling updates directly gives predictable feedback.
- **Default Mihomo provider path**: When a Mihomo `proxy-provider` or `rule-provider` omits `path`, Mihomo defaults to `proxies/<md5 of url>`; ClashTui must support this convention.
