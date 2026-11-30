# Config Merge and Profile Management Design

## Mihomo and sing-box Config Merge Design

### Mihomo Config Merge

Use the top-level keys of `basic_core_config` to override the profile's top-level keys.

I believe Mihomo's merge rules are better than sing-box's because they are less prone to pollution. Mihomo's top-level sections have low coupling.

### sing-box Config Merge

Because sing-box's top-level sections have high coupling, the following merge approach is used.

sing-box merging is implemented by Clashtui itself via recursive deep merge, no longer depending on the external `sing-box merge` command.

Merge algorithm:

- Object: recursive merge. Keys present in the override replace the profile's corresponding values; keys unique to the profile are preserved (no intersecting keys).
- Array: full replacement. Arrays in the override completely replace the profile's corresponding arrays. This prevents ending up with multiple inbounds.
- Scalar (string, number, bool, null): direct override.

Merge timing: triggered when the user selects a profile. The flow is:

1. Read `sing-box/profiles/<profile_name>.json` as base
2. Read `sing-box/core_override_config.json` as overlay (if the file doesn't exist, skip merge and use profile as-is)
3. Recursively deep-merge the overlay into the base
4. Write the merged result to the core config path
5. Reload core service

`core_override_config.json` uses standard sing-box JSON syntax, with fields consistent with the sing-box config documentation.
Users only need to write the parts they want to override. For example, overriding only inbounds + experimental + log:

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

Design rationale:

- Unlike Mihomo's entire-top-level-key replacement, sing-box needs deep merge because users may only want to override inbounds without losing the profile's route/dns/outbounds.
- Using standard sing-box JSON syntax lowers the learning curve; users can reference the sing-box documentation directly.
- Not depending on `sing-box merge` avoids version compatibility issues with external commands, and the merge logic is fully controlled by Clashtui.
- Array full replacement (rather than element-level merge) is consistent behavior with GUI.for.SingBox and has clear semantics: whatever inbounds the user writes are exactly what they get.

## Profile Management Design

Profiles' information is stored in `clashtui.db`, with the following format:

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
  common_tpl.yaml.tpl:    # Template type profile names end with a `.tpl` suffix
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
  common_tpl.json.tpl:    # Template type profile names end with a `.tpl` suffix
    dtype: !Template
      template: common_tpl.json
        proxy_provider_group:
          pvd:
            foo_pvd: https://example.com
            bar_pvd: https://example.com
    no_pp: false
```

The corresponding yaml/json profile is retrieved by profile name from `profiles/<profile_name>.{yaml | json}`.

Profiles cannot be renamed. If a user wants to rename, they must delete + import, so this management approach is feasible.

Files under the profiles directory are the profile's raw files, unaffected by other factors (e.g. the `no_pp` option).

File/Url Profile import:
- If the user input is a file path, the profile type is `File`
- If it is a URL, the type is `Url`

File/Url Profile update:
- If it's a URL Profile, update the profile content first
- Ensure the profile file is stored in the profiles directory
- Retrieve the profile's network resources (proxy-providers and rule-providers), then update them to the corresponding directories under Core Config Dir

File/Url Profile selection:
- Refer to the config merge design

Why not use the API to update Profiles:
- Because the API does not return values when updating Profiles (you don't know if the update succeeded), so you don't know what needs updating.
- Therefore, implementing profile updates ourselves provides a better experience.

*When Mihomo proxy-providers and rule-providers don't have a path, the path defaults to `proxies/<md5 of url>`. ClashTui needs to support this convention.*
