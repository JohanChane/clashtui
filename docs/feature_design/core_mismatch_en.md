# When API Data Doesn't Match the Current Core

The `core_type` in `clashtui.db` takes precedence. If the API returns core data that doesn't match the configuration, that data is invalid and must not be used — otherwise users would be confused by dashboard data from an unknown source.

## Mismatch Scenarios

- The user started another core's service outside of Clashtui
- Both cores happen to listen on the same port, and API requests return data from the wrong core

## Detection Method

**Identify the core via the `version` field from `/version`**:

- sing-box returns `"version": "sing-box 1.13.11"` → contains the `"sing-box"` substring
- mihomo returns `"version": "v1.18.10"` → does not contain it

> Note: sing-box ≥ 1.13 also returns `"meta": true` in clash API emulation — this field is not reliable.

## Architecture

`CoreMonitor` probes in the background and publishes one `CoreStatus`:

| Value | Meaning |
|-------|---------|
| `Unknown` | No confirmed result yet (startup, or just after a service command) |
| `Stopped` | The configured core's service is not running. The API cannot be reached |
| `Unreachable` | The service is running or its state is unknown, but the API is not reachable |
| `Mismatch` | `/version` belongs to a different core |
| `Ready` | The API is up and belongs to the configured core |

The probe calls `GET /version` first. Success does not start a service-manager process. Failure then checks the service, to tell `Stopped` from `Unreachable`.

On each change, `CoreMonitor` updates `monitor::status()`, sets `CORE_MISMATCH` when the status is `Mismatch`, and broadcasts `StatusChanged`. Pages call `monitor::status().ready()` before using the API and clear stale data when it is not ready. `request()` still rejects non-`/version` calls while `CORE_MISMATCH` is set. `CoreMonitor` is the only writer.

Pages do not call the API before the first `Ready`. A later `Ready` makes them load again.

Set `core_type` in `clashtui.db` and restart Clashtui to change cores. CoreSrvCtl runs the configured script actions for that core.

## Returning to Normal

When the probe again sees the configured core, `CoreMonitor` clears `CORE_MISMATCH` and broadcasts `StatusChanged(Ready)`. The visible page reloads immediately, and hidden pages reload when shown.
