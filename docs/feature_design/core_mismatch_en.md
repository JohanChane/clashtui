# Detecting API and Active Core Mismatches

`core_type` in `clashtui.db` is the source of truth. If another core is started externally on the same API port, responses come from the wrong core and must be rejected so the UI never displays data from an unexpected source.

## Core Identification

Identify the running core from `version` in `GET /version`:
- **sing-box**: contains `"sing-box"` (e.g. `"sing-box 1.13.11"`).
- **mihomo**: does not contain `"sing-box"` (e.g. `"v1.18.10"`).

> sing-box ≥ 1.13 also returns `"meta": true` in Clash API emulation, so `meta` is unreliable.

## Probing and Request Gating

`CoreMonitor` probes in the background as the sole writer of `CoreStatus`:

| Value | Meaning |
|---|---|
| `Unknown` | Unconfirmed (at startup, or right after a service command) |
| `Stopped` | Configured core service is not running; API is unreachable |
| `Unreachable` | Service is running or unknown, but API is unreachable |
| `Mismatch` | `/version` belongs to a different core |
| `Ready` | API is reachable and matches the configured core |

Probing and page lifecycle:
- **Probe order**: Call `GET /version` first; if it succeeds, skip querying the service manager or spawning processes. Query the service only on failure to distinguish `Stopped` from `Unreachable`.
- **State updates and gating**: On transitions, `CoreMonitor` updates `monitor::status()`, sets `CORE_MISMATCH` on `Mismatch`, and broadcasts `StatusChanged`. While `CORE_MISMATCH` is set, `request()` rejects all non-`/version` calls.
- **Page loading and recovery**: Pages skip API calls until the first `Ready`, check `monitor::status().ready()` before requesting, and clear stale data when not ready. Once the configured core returns, `CoreMonitor` clears `CORE_MISMATCH` and broadcasts `StatusChanged(Ready)`: the visible page reloads immediately, and hidden pages reload when shown (`Shown`).
- **Switching cores**: Update `core_type` in `clashtui.db` and restart Clashtui; CoreSrvCtl runs the script actions configured for that core.
