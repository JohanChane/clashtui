# ClashTui `sing-box` Template Reference

ClashTui synthesizes complete `sing-box` profiles from JSON templates by fetching subscription URLs, caching parsed proxy nodes under `CONFIG_ROOT/sing-box/proxy-providers/`, and expanding `${PPG...}` / `${PGG...}` placeholders.

## File Locations in `CONFIG_ROOT`

- **Templates**: `CONFIG_ROOT/sing-box/templates/<name>.json`
  *(Repository examples: `contrib/templates/sing-box/v1.12-tun_common_tpl.json` and `contrib/templates/sing-box/v1.12-tun_bypass_tpl.json`.)*
- **Provider URLs**: `CONFIG_ROOT/sing-box/template_proxy_providers.yaml` (shared default), or embedded per template under top-level `"clashtui": { "proxy_provider_groups": { ... } }` (subscriptions must return `sing-box` JSON outbounds; Clash/Mihomo YAML subscriptions are rejected):
  ```yaml
  pvd:
    pvd0: "https://example.com/sub1.json"
    pvd1: "https://example.com/sub2.json"
  ```
- **Runtime Override**: `CONFIG_ROOT/sing-box/core_override_config.json` is deep-merged onto the selected profile when writing `sing-box/config/config.json` (JSON objects merge recursively; **JSON arrays such as `inbounds` replace the profile's array wholesale** if present in `core_override_config.json`).

---

## Placeholder & Expansion Syntax

Placeholders are used inside `outbounds[]` (`expand_group_with`, `outbounds`, and `default`):

| Syntax | Meaning |
|---|---|
| `"expand_group_with": ["${PPG.<group>}"]` | Generate one `selector` or `urltest` outbound (`<tag>-<provider>`) per non-empty provider in `<group>` |
| `"expand_group_with": ["${PPG.<group>.<provider>}"]` | Generate an outbound group for a single named provider |
| `"${PGG.<name>}"` | All group tags generated from the template outbound whose `tag` is `"<name>"` (e.g. `Auto-pvd0`, `Auto-pvd1`) |
| `"${PGG.<name>.<provider>}"` | Specific generated group tag `<name>-<provider>` (also valid in `"default"` on non-`expand_group_with` outbounds) |
| `"${PPG.<group>}"` (inside `outbounds: [...]`) | All concrete proxy node tags across every provider in `<group>` |
| `"${PPG.<group>.<provider>}"` (inside `outbounds: [...]`) | All concrete proxy node tags from `<provider>` |

### Outbound Template Pattern

```json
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
```

Key ClashTui template rules:
- **Do not hardcode `"default": "Auto-pvd"`** on `Entry` unless a provider in `template_proxy_providers.yaml` is literally named `pvd` (with `pvd0`/`pvd1`, the generated tags are `Auto-pvd0`, `Auto-pvd1`). Omit `default` or use `"${PGG.Auto.pvd0}"`.
- **Keep `experimental.clash_api` enabled** so ClashTui can query core status, switch nodes/modes, and stream logs/connections.
- **Align `clash_mode` rules** (`Direct`, `Proxy` or `Global`) in `dns.rules` and `route.rules` with the outbound tag (`"Entry"` / `"proxy"`).
- Concrete proxy nodes from subscriptions are deduplicated and appended to `outbounds[]` automatically during template expansion — do not add placeholder node objects to the saved template.

---

## Verifying a ClashTui Template with `sing-box check`

`sing-box` does not understand `expand_group_with`, `${PPG...}`, `${PGG...}`, or top-level `clashtui`. Never leave a ClashTui template unverified — validate it via a temporary expanded copy in `/tmp`:

1. Copy the template JSON to `/tmp/clashtui_tpl_check.json` and transform only the temp copy:
   - Remove top-level `"clashtui"` if present.
   - Replace each `expand_group_with` outbound (e.g. `"tag": "Auto"`) with a concrete outbound (`"tag": "Auto-pvd0"`, `"outbounds": ["dummy-node"]`, without `expand_group_with`).
   - Replace `"${PGG.<Name>}"` / `"${PGG.<Name>.<provider>}"` with `"<Name>-pvd0"`, and `"${PPG...}"` with `"dummy-node"`.
   - Append `{"type": "socks", "tag": "dummy-node", "server": "127.0.0.1", "server_port": 1080}` to `outbounds[]`.
2. Run:
   ```sh
   sing-box check -D /tmp -c /tmp/clashtui_tpl_check.json
   ```
3. Fix any reported schema/deprecation error in the real template, re-check, and delete `/tmp/clashtui_tpl_check.json`.
