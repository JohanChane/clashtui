# sing-box Client & Server Configuration Patterns

Baseline patterns below target **`sing-box 1.14+`** (check [version-differences.md](./version-differences.md) when targeting `1.15+` or `<= 1.13`).

---

## 1. Design Choices by Focus

### General Convenience
- **Inbounds**: `tun` (`auto_route: true`, `strict_route: true`) + `mixed` (`127.0.0.1:7890`) fallback for apps bypassing TUN.
- **DNS**: `fakeip` for `A`/`AAAA` queries to avoid DNS leaks and extra resolution RTTs, paired with direct DNS for domestic (`geosite-cn`) domains.
- **Resolution & State**: `route.default_domain_resolver` set to a direct/bootstrap DNS tag; `http_clients` + `route.default_http_client` for remote `rule_set` downloads (`1.14+`); `experimental.clash_api` enabled; `experimental.cache_file` with `enabled: true` and `store_fakeip: true`.

### Performance
- **DNS**: Prefer low-latency `udp`/`tcp` upstreams where trusted instead of DoH/DoT.
- **Routing & Resolution**: Set `route.default_domain_resolver` (or per-outbound `domain_resolver` with explicit `strategy`) to avoid redundant lookups; keep `route.rule_set` minimal.
- **TUN & Transport**: On `1.15+`, omit `stack` (uses `sing-tun`'s native stack); on `<= 1.14`, use `stack: "system"` on Linux/Windows (`"gvisor"` on Android). Enable `multiplex` (`h2mux` / `smux`) on supported proxy outbounds; use `{"action": "sniff"}` in `route.rules`; omit `clash_api` on standalone non-ClashTui deployments.

### Privacy & Security
- **DNS**: Use encrypted DNS only (`type: "https"` DoH or `type: "tls"` DoT; transport cache isolation is automatic in `1.14+`). Separate remote and direct DNS server tags; skip FakeIP if strict real-IP DNS auditing is required (use real split DNS + `geosite` rules, and `evaluate` + `match_response` if matching response IPs in `1.14+`).
- **Leak & Protocol Blocking**: Block BitTorrent (`{"protocol": "bittorrent", "action": "reject"}`) and optionally reject UDP port `443` (QUIC) or port `853` (external DoT) to prevent browser/app DNS bypass.

---

## 2. DNS & TUN Quick Reference

### DNS Strategies (`1.12+` server types: `local`, `udp`, `tcp`, `tls`, `https`, `quic`, `h3`, `dhcp`, `fakeip`, `hosts`)

| Strategy | Best For | Pattern |
|---|---|---|
| **FakeIP + split direct** | Desktop/mobile TUN clients | `geosite-cn` → direct DNS; `query_type: ["A", "AAAA"]` → `fakeip`; fallback → remote/direct DNS |
| **Real split DNS** | Privacy / no FakeIP | `geosite-cn` → direct DNS; non-CN → remote DoH/DoT (`detour: "proxy"`) |
| **Local only** | Proxy servers | Omit `dns` block, or single `{"type": "local", "tag": "dns-local"}` |

- Any DoH/DoT/H3 server configured with a **domain name** (`"server": "dns.alidns.com"`) requires `"domain_resolver": "<bootstrap-tag>"` pointing to an IP-based or `"local"` DNS server.
- **Do not** add `"detour": "direct"` to DNS servers when `"direct"` is an empty `{"type": "direct"}` outbound (`detour to an empty direct outbound` error in `1.12+`).
- **Do not** set `"strategy"` on `dns.servers[]` (unknown field in `1.12+`) or `dns.rules[]` (deprecated in `1.14+`); use top-level `dns.strategy` or `query_type` rules.

### TUN Stack & Address Matrix

| Target Version / Stack | Platform | Notes |
|---|---|---|
| `1.15+`: *(omit `stack`)* | All platforms | `stack` is deprecated in `1.15.0` (removed in `1.17.0`); `sing-tun` uses its built-in stack |
| `<= 1.14`: `system` | Linux, Windows | Native kernel stack, highest throughput (`auto_redirect: true` available on Linux) |
| `<= 1.14`: `mixed` | Windows, macOS | System TCP + gVisor UDP; reliable cross-platform default |
| `<= 1.14`: `gvisor` | Android, restricted environments | Userspace stack, broadest compatibility |

- **IPv4-only TUN**: `"address": ["172.19.0.1/30"]` with `"dns": { "strategy": "ipv4_only" }` (recommended when the host has no working IPv6 upstream).
- **Dual-stack TUN**: `"address": ["172.19.0.1/30", "fdfe:dcba:9876::1/126"]` with `"strategy": "prefer_ipv4"`.

---

## 3. Baseline Client Config (`1.14.x`)

*(For `1.15+`, delete `"stack": "mixed"` on `tun-in`. For `1.12–1.13`, delete `http_clients` / `default_http_client` and use `"download_detour": "proxy"` on remote `rule_set` entries.)*

```json
{
  "log": { "level": "info", "timestamp": true },
  "http_clients": [
    { "tag": "proxy-http", "detour": "proxy" }
  ],
  "dns": {
    "servers": [
      { "tag": "dns-remote", "type": "tls", "server": "8.8.8.8", "detour": "proxy" },
      { "tag": "dns-direct", "type": "https", "server": "dns.alidns.com", "domain_resolver": "dns-local" },
      { "tag": "dns-local", "type": "local" },
      { "tag": "dns-fake", "type": "fakeip", "inet4_range": "198.18.0.0/15" }
    ],
    "rules": [
      { "clash_mode": "Direct", "server": "dns-direct" },
      { "clash_mode": "Global", "server": "dns-remote" },
      { "rule_set": "geosite-cn", "server": "dns-direct" },
      { "query_type": ["A", "AAAA"], "server": "dns-fake" }
    ],
    "final": "dns-remote",
    "strategy": "ipv4_only"
  },
  "inbounds": [
    { "type": "mixed", "tag": "mixed-in", "listen": "127.0.0.1", "listen_port": 7890 },
    {
      "type": "tun",
      "tag": "tun-in",
      "address": ["172.19.0.1/30"],
      "mtu": 9000,
      "auto_route": true,
      "strict_route": true,
      "stack": "mixed"
    }
  ],
  "outbounds": [
    { "type": "selector", "tag": "proxy", "outbounds": ["auto", "node1"], "default": "auto" },
    {
      "type": "urltest",
      "tag": "auto",
      "outbounds": ["node1"],
      "url": "https://www.gstatic.com/generate_204",
      "interval": "5m",
      "tolerance": 50
    },
    { "type": "socks", "tag": "node1", "server": "127.0.0.1", "server_port": 1080 },
    { "type": "direct", "tag": "direct" }
  ],
  "route": {
    "default_http_client": "proxy-http",
    "rule_set": [
      {
        "type": "remote",
        "tag": "geoip-cn",
        "format": "binary",
        "url": "https://raw.githubusercontent.com/SagerNet/sing-geoip/rule-set/geoip-cn.srs"
      },
      {
        "type": "remote",
        "tag": "geosite-cn",
        "format": "binary",
        "url": "https://raw.githubusercontent.com/SagerNet/sing-geosite/rule-set/geosite-geolocation-cn.srs"
      }
    ],
    "rules": [
      { "action": "sniff" },
      { "protocol": "dns", "action": "hijack-dns" },
      { "clash_mode": "Direct", "outbound": "direct" },
      { "clash_mode": "Global", "outbound": "proxy" },
      { "ip_is_private": true, "outbound": "direct" },
      { "rule_set": ["geosite-cn", "geoip-cn"], "outbound": "direct" },
      { "protocol": "bittorrent", "outbound": "direct" }
    ],
    "default_domain_resolver": "dns-local",
    "auto_detect_interface": true,
    "final": "proxy"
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

---

## 4. Baseline Server Config (`1.14+`)

Server configs stay minimal: one protocol inbound + a single `direct` outbound (plus `certificate_providers` when using ACME).

```json
{
  "log": { "level": "info", "timestamp": true },
  "certificate_providers": [
    {
      "type": "acme",
      "tag": "acme-le",
      "domain": ["example.com"],
      "email": "admin@example.com"
    }
  ],
  "inbounds": [
    {
      "type": "hysteria2",
      "tag": "hy2-in",
      "listen": "::",
      "listen_port": 443,
      "up_mbps": 100,
      "down_mbps": 100,
      "users": [{ "password": "replace-with-strong-password" }],
      "tls": {
        "enabled": true,
        "server_name": "example.com",
        "certificate_provider": "acme-le"
      }
    }
  ],
  "outbounds": [{ "type": "direct", "tag": "direct" }]
}
```

*(Inline `tls.certificate_provider: {"type": "acme", ...}` is also valid in `1.14+`. For `< 1.14`, remove `certificate_providers` and use `"acme": { "domain": [...], "email": "..." }` inside `tls`; see [version-differences.md](./version-differences.md).)*

## 5. Official & Community References

- Official configuration manual: `https://sing-box.sagernet.org/configuration/`
- Official migration notes: `https://sing-box.sagernet.org/migration/`
- Community server/client protocol examples (Shadowsocks, Trojan, VMess, VLESS Vision+REALITY / gRPC / HTTP2, Hysteria2, TUIC, ShadowTLS, Naive): `https://github.com/SagerNet/sing-box-examples`
