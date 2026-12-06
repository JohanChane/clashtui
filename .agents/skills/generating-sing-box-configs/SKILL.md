---
name: generating-sing-box-configs
description: >-
  Use when generating a new sing-box configuration file from scratch, creating
  a sing-box client or server config, setting up a TUN-based proxy client with
  DNS and routing rules, or building a ClashTui sing-box template with
  ${PPG...} and ${PGG...} placeholders.
---

# Generating sing-box Configs

Generate complete, version-accurate `sing-box` JSON configurations (standalone client/server configs or ClashTui templates) and verify every output with `sing-box check`.

## Mandatory Upfront Questions

**Do NOT generate any config until these questions are answered.** Ask all unanswered items together in the user's language (and briefly explain tradeoffs if the user is unsure):

1. **Focus**: General convenience, Performance, or Privacy/Security?
2. **Role & Platform**: Client (Linux / Windows / macOS / Android) or Server (and which protocol)?
3. **Clash API**: Enable Clash API + web dashboard? *(Always required if managed by ClashTui or Clash GUI clients.)*
4. **Target `sing-box` version**: Which `sing-box` version? *(Run `sing-box version` if installed and confirm with the user.)*
5. **ClashTui Template** *(when generating a client config)*: Generate a ClashTui `sing-box` template (`${PPG...}` / `${PGG...}` placeholders) or a standalone `sing-box` config?

## Core Workflow & Reference Routing

Once all upfront questions are answered, read only the relevant reference file(s):

| Need | Reference File | What It Covers |
|---|---|---|
| Client or server config structure | [client-and-server-patterns.md](./references/client-and-server-patterns.md) | Focus tradeoffs (Convenience / Performance / Privacy), DNS strategies, TUN stack matrix, complete client & server JSON baselines, and upstream doc/example links |
| ClashTui `sing-box` template | [clashtui-templates.md](./references/clashtui-templates.md) | `${PPG.<group>}` / `${PGG.<name>}` placeholders, `expand_group_with`, `template_proxy_providers.yaml`, `core_override_config.json` merge rules, and template validation |
| Version-specific syntax (`1.8`–`1.15+`) | [version-differences.md](./references/version-differences.md) | Syntax adjustments across `sing-box` `1.8` → `1.15+` so generated fields match the target binary without deprecation warnings |

If adapting an existing config from another `sing-box` version rather than writing from scratch, use the `migrating-sing-box-configs` skill.

## Mandatory Verification

Never skip verification. If `sing-box` is not installed, ask the user for the binary path or install it first.

- **Standalone client or server config**:
  ```sh
  sing-box check -D /tmp -c /absolute/path/to/config.json
  ```
  *(Always pass an **absolute** path to `-c` when using `-D`, because `sing-box` switches to `-D` before reading `-c`.)*
- **ClashTui template (`sing-box/templates/*.json`)**:
  Raw templates use ClashTui-only fields (`expand_group_with`, `${PPG...}`, `${PGG...}`, optional top-level `clashtui`) that `sing-box check` rejects directly. Validate using a temporary expanded copy in `/tmp` as shown in [clashtui-templates.md](./references/clashtui-templates.md), then remove the temp file.

If `sing-box check` reports any error or deprecation warning, fix it and re-run until `sing-box check` exits `0` cleanly.

## Unknown Protocols or Fields

Never guess field names:

1. Check official configuration docs (`https://sing-box.sagernet.org/configuration/`) and community examples (`https://github.com/SagerNet/sing-box-examples`) if web access is available.
2. Otherwise, ask the user for documentation URLs or a local clone of `https://github.com/SagerNet/sing-box` (`docs` branch).

## Red Flags

- Generating JSON before asking the mandatory upfront questions
- Emitting fields deprecated in the user's target `sing-box` version (`domain_strategy`, inbound `sniff`, URI `dns.servers[].address`, `route` `geoip`/`geosite`, or `< 1.14` `tls.acme` on `1.14+`)
- Setting `"detour": "direct"` on a DNS server when `"direct"` is an empty direct outbound (`1.12+` fatal error)
- Skipping `sing-box check` (or running it on an unexpanded ClashTui template without expanding placeholders in a temp copy)
- Guessing unfamiliar protocol or TLS options instead of checking official docs
