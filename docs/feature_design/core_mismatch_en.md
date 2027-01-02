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
- **Probe order**: Call `GET /version` first; if it succeeds, skip querying the service manager or spawning processes. On failure, query the service status once to distinguish `Stopped` from `Unreachable` (non-`CoreSrvCtl` pages then drop to 0 Hz with no further status subprocess polling).
- **State updates and gating**: `CoreMonitor` sends probe outcomes over `UiBus` to the UI thread, which updates the `MonitorView` snapshot and broadcasts `StatusChanged` on transitions (steady-state probes with no change trigger zero redraws). TUI pages check `MonitorView::status().ready()` and CLI REST commands call `core_detect::ensure_core_matches`, avoiding process-global flags.
- **Page loading and recovery**: Pages skip API calls until the first `Ready`, check `MonitorView::status().ready()` before requesting, and clear stale data with an explicit reason on `Mismatch { running, expected }` or offline states. Once the configured core returns, `CoreMonitor` broadcasts `StatusChanged(Ready)`: the visible page reloads immediately, and hidden pages reload when shown (`Shown`).
- **Switching cores**: CoreSrvCtl's `Switch Core` stops the source core via `stop_core` in `scripts.json`, updates `core_type` in `clashtui.db`, exits the TUI immediately, and prints a notice on the restored terminal to reopen Clashtui under the new core.
