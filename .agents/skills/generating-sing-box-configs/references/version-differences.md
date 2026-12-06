# `sing-box` Version Syntax Matrix (`1.8` → `1.15+`)

Match every generated field to the target `sing-box` version answered in the upfront questions. For step-by-step migration of an existing config, use the `migrating-sing-box-configs` skill.

| Feature Area | `1.15+` | `1.14` | `1.12` – `1.13` | `1.11` | `1.10` | `1.8` – `1.9` |
|---|---|---|---|---|---|---|
| **TUN `stack`** | Omit `stack` (deprecated in `1.15`, removed in `1.17`) | `"system"` / `"mixed"` / `"gvisor"` | `"system"` / `"mixed"` / `"gvisor"` | `"system"` / `"mixed"` / `"gvisor"` | `"system"` / `"mixed"` / `"gvisor"` | `"system"` / `"mixed"` / `"gvisor"` |
| **ACME TLS** | `certificate_providers[]` or `tls.certificate_provider` | `certificate_providers[]` or `tls.certificate_provider` (`tls.acme` deprecated) | `tls.acme` | `tls.acme` | `tls.acme` | `tls.acme` |
| **Remote `rule_set` HTTP** | `http_clients[]` + `route.default_http_client` / `http_client` | `http_clients[]` (`download_detour` deprecated) | `download_detour` on `rule_set` | `download_detour` | `download_detour` | `download_detour` |
| **DNS server format** | `type` + `server` (`"type": "https"`, `"server": "..."`) | `type` + `server` (legacy `address` removed in `1.14`) | `type` + `server` (introduced in `1.12`) | URI `address` (`"https://.../dns-query"`, `"local"`, `"fakeip"`) | URI `address` | URI `address` |
| **FakeIP config** | `{"type": "fakeip", "inet4_range": ...}` in `dns.servers[]` | In `dns.servers[]` (top-level `dns.fakeip` removed in `1.14`) | In `dns.servers[]` (deprecated top-level `dns.fakeip`) | Top-level `dns.fakeip` + `{"address": "fakeip"}` | Top-level `dns.fakeip` | Top-level `dns.fakeip` |
| **DNS GeoIP / strategy** | `evaluate` + `match_response`; global `dns.strategy` or `query_type` rules | `evaluate` + `match_response`; **no** `strategy` on `dns.rules[]` | `rule_set` on `dns.rules[]`; `dns.strategy` | `rule_set` on `dns.rules[]` | `rule_set` on `dns.rules[]` | `rule_set` (`1.9`) or `geoip` (`1.8`) |
| **DNS cache flags** | Omit `independent_cache`; `cache_file.store_dns` | Omit `independent_cache`; `cache_file.store_dns` | `dns.independent_cache` optional; `store_rdrc` | `independent_cache`; `store_rdrc` | `independent_cache`; `store_rdrc` | `experimental.cache_file` (`1.9+`) |
| **Bootstrap / outbound DNS** | `domain_resolver` + `route.default_domain_resolver` | `domain_resolver` + `route.default_domain_resolver` | `domain_resolver` + `route.default_domain_resolver` | `address_resolver`; `dns.rules[].outbound`; outbound `domain_strategy` | Same as `1.11` | Same as `1.11` |
| **Sniffing, hijack, reject** | Route rule `action`: `"sniff"`, `"hijack-dns"`, `"reject"` | Route rule actions | Route rule actions (legacy inbound/special outbounds removed in `1.13`) | Route rule actions introduced (`1.11`) | Inbound `sniff: true` + `dns`/`block` outbounds | Same as `1.10` |
| **WireGuard** | Top-level `endpoints[]` | Top-level `endpoints[]` | Top-level `endpoints[]` (outbound removed in `1.13`) | Top-level `endpoints[]` (`1.11`) | `outbounds[]` (`"type": "wireguard"`) | `outbounds[]` |
| **TUN addresses** | Merged `address: [...]`, `route_address: [...]` | Merged `address: [...]` | Merged `address: [...]` | Merged `address: [...]` | Merged `address: [...]` (`1.10`) | `inet4_address` / `inet6_address` |
| **Geo rules** | `route.rule_set` (`.srs`) + `ip_is_private: true` | `route.rule_set` | `route.rule_set` (`geoip`/`geosite` removed in `1.12`) | `route.rule_set` | `route.rule_set` | `route.rule_set` (`1.8+`, `cache_file` `1.8+`) |

## Version Pitfalls When Generating

- **Targeting `1.15+`**: Omit `stack` on `tun` inbounds.
- **Targeting `1.14+`**: Never emit `tls.acme`, `dns.independent_cache`, `store_rdrc`, `download_detour` (prefer `http_clients[]` + `route.default_http_client`), `strategy` on `dns.rules[]`, or `disable_cache` alongside `action: "predefined"`.
- **Targeting `1.12+`**: Never emit `dns.servers[].address`, `address_resolver`, `dns.fakeip`, `dns.rules[].outbound`, outbound `domain_strategy`, `strategy` on `dns.servers[]`, or `"detour": "direct"` on a DNS server backed by an empty direct outbound. Always set `route.default_domain_resolver` when using TUN or domain-addressed proxy outbounds.
- **Targeting `<= 1.11`**: Do **not** emit `1.12+` `dns.servers[].type`, `http_clients`, or `route.default_domain_resolver` — `<= 1.11` only understands `address` URI strings and `address_resolver`.
