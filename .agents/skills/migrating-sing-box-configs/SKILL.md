---
name: migrating-sing-box-configs
description: >-
  Use when migrating sing-box JSON configuration files (including ClashTui
  sing-box profiles, templates, and core_override_config.json) between versions,
  when `sing-box check` or `sing-box run` reports deprecated or unknown fields
  after an upgrade, or when a config written for an older sing-box release fails
  validation.
---

# Migrating sing-box Configs

Migrate `sing-box` JSON configurations across versions (`1.8` through `1.15+`) sequentially, verifying every step with `sing-box check`.

## Core Workflow

1. **Identify target and source versions**:
   - Run `sing-box version` to check the installed target binary (ask the user if targeting a different version or if `sing-box` is not in `PATH`).
   - If the source config version is unknown, match its fields against **Version Fingerprints & Migration Routes** below.
2. **Read only the required reference guide(s) in chronological order** (oldest range first: `1.8–1.10`, then `1.11–1.13`, then `1.14–1.15+`). Never jump across multiple minor versions in one unverified edit.
3. **Migrate and verify iteratively**:
   - Apply the migration rules for the current hop (or fix one `sing-box check` error at a time when debugging cascading errors).
   - Run **Mandatory Verification** after each step and resolve all fatal errors and deprecation warnings before finishing.

## Version Fingerprints & Migration Routes

Load the reference files starting from the earliest matching fingerprint up to the target version:

| Migration Releases | Reference Guide | Source Config Fingerprints (any match means start at or before this range) |
|---|---|---|
| `1.8.0` – `1.10.0` | [v1.8-to-v1.10.md](./references/v1.8-to-v1.10.md) | • `experimental.clash_api.cache_file`, `cache_id`, or `store_fakeip`<br>• `geoip` or `geosite` in `route` / `dns` rules (removed in `1.12.0`)<br>• Windows `process_path` using `\Device\HarddiskVolume...`<br>• TUN `inet4_address`, `inet6_address`, `inet4_route_address`, or `inet6_route_exclude_address` |
| `1.11.0` – `1.13.0` | [v1.11-to-v1.13.md](./references/v1.11-to-v1.13.md) | • `"type": "dns"` or `"type": "block"` outbounds, or `direct` outbound `override_address`/`override_port` (removed in `1.13.0`)<br>• `sniff`, `sniff_override_destination`, `sniff_timeout`, or `domain_strategy` on `inbounds[]` (removed in `1.13.0`)<br>• `"type": "wireguard"` inside `outbounds[]` instead of top-level `endpoints[]` (removed in `1.13.0`)<br>• `dns.servers[].address` URI strings (`tls://`, `https://`, `rcode://`, `"local"`, `"fakeip"`), `address_resolver`, or top-level `dns.fakeip` (deprecated in `1.12.0`, removed in `1.14.0`)<br>• `dns.rules[].outbound`, or `domain_strategy` on `outbounds[]` |
| `1.14.0` – `1.15.0+` | [v1.14-to-v1.15.md](./references/v1.14-to-v1.15.md) | • Inline `tls.acme` instead of `certificate_provider` / `certificate_providers[]`<br>• Remote `rule_set` `download_detour` instead of `http_clients[]` + `route.default_http_client`<br>• GeoIP / `ip_cidr` / `ip_is_private` in `dns.rules` without `evaluate` + `match_response: true`<br>• Legacy `strategy` in `dns.rules[]`, `dns.independent_cache`, `disable_cache` on `predefined` DNS rules, or `experimental.cache_file.store_rdrc`<br>• TUN `stack` on `sing-box 1.15+`<br>• Also contains the **Error Message → Fix Quick Reference** table |

## Mandatory Verification

Run `sing-box check` after every migration step:

```sh
sing-box check -D /tmp -c /absolute/path/to/config.json
```

- **Always pass an absolute path to `-c` when using `-D`**, because `sing-box` changes working directory to `-D` before opening `-c`.
- **Never set `ENABLE_DEPRECATED_*` environment variables** — they hide broken legacy fields instead of migrating them.
- **ClashTui templates (`sing-box/templates/*.json`)**: Raw templates contain ClashTui-only fields (`expand_group_with`, `${PPG...}`, `${PGG...}`, optional top-level `clashtui`) that `sing-box check` rejects directly. Validate by writing a temporary expanded copy in `/tmp` (strip `clashtui`, replace `expand_group_with` groups and `${...}` placeholders with a dummy `{ "type": "socks", "tag": "dummy-node", "server": "127.0.0.1", "server_port": 1080 }` outbound), running `sing-box check` on that temp file, and deleting it afterward.
- **ClashTui `sing-box/core_override_config.json`**: Partial overlay merged onto profiles; migrate its fields (`inbounds`, `dns`, `experimental`) and verify against a merged config rather than checking a fragment lacking `outbounds`/`route`.

## Unknown Fields or Newer Versions

Never guess field names. If a field or target version (`> 1.15`) is not covered in `references/`:

1. Fetch the upstream migration guide (`https://sing-box.sagernet.org/migration/`) and config reference (`https://sing-box.sagernet.org/configuration/`) if web access is available.
2. Otherwise, ask the user for the target version's documentation URL or a local clone of `https://github.com/SagerNet/sing-box` (`docs` branch).

## Red Flags

- Editing a config without knowing or detecting the source and target `sing-box` versions
- Skipping `sing-box check` or ignoring `WARN` deprecation notices for the target version
- Passing `ENABLE_DEPRECATED_LEGACY_DNS_SERVERS=true` or other `ENABLE_DEPRECATED_*` flags
- Guessing undocumented field names (e.g. putting `strategy` on `dns.servers[]` in `1.12+`) instead of consulting official docs
- Referencing a DNS server tag in `domain_resolver` / `default_domain_resolver` when that server has no `tag` field
