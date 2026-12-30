<div align="center">

<img src="assets/icon.png" width="128" height="128" alt="FlowDock" />

# FlowDock

**A native macOS desktop studio and REST/MCP agent gateway for Google Flow — rewritten in Rust + NSH.**

[English](README.md) | [简体中文](README.zh-CN.md)

![macOS 14+ Apple Silicon](https://img.shields.io/badge/macOS-14%2B%20Apple%20Silicon-000000?style=flat-square&logo=apple)
![Rust Workspace](https://img.shields.io/badge/Rust-8%20crates-DE5833?style=flat-square&logo=rust)
![NSH](https://img.shields.io/badge/UI-NSH%20AppKit-4F46E5?style=flat-square)
![MCP](https://img.shields.io/badge/Protocol-MCP%20%2B%20REST%20v1-0EA5E9?style=flat-square)

No Electron bloat. No heavy polling. Just native AppKit, an 8-crate Rust engine, and a local-first MCP gateway.

</div>

---

## Is FlowDock for you?

FlowDock wraps Google Chrome profiles with strict per-profile proxy isolation, extracts generation work off the browser UI via a native Rust engine, and exposes both a desktop studio and a programmable HTTP/MCP endpoint.

**FlowDock fits you well if you:**

- Generate images or videos across **multiple Google Flow accounts** and want each account pinned to its own Chrome profile and proxy route.
- Want your coding agents (Claude Desktop, Cursor, Antigravity, or custom scripts) to drive Google Flow via **14 MCP tools** or a typed **REST `/v1/*` API**.
- Prefer a lightweight **native macOS AppKit app** (`nsh` + Rust) over running a full Electron runtime.
- Need crash-safe job tracking (`never-resubmit`) where an interrupted download resumes from saved `flow_refs` instead of spending duplicate credits.

**Look elsewhere if you:**

- Do not have Google Chrome installed on macOS or want a completely headless reverse-engineered API without browser login.
- Want a cross-platform Windows/Linux GUI binary right now (the workspace is macOS-first, using macOS Keychain and `CdpPipe` FD 3/4 isolation).

---

## Quick start

### 1. Prerequisites

| Dependency | Requirement | Notes |
| :--- | :--- | :--- |
| **macOS** | `14.0+` (`arm64` / `x86_64`) | Native AppKit UI via `nsh` + Keychain integration |
| **Google Chrome** | Installed in `/Applications` | Located automatically via `Info.plist` |
| **FFmpeg** | `brew install ffmpeg` | Used by `flowdock-media` for probe, lossless `concat`, and frame extraction |
| **Rust & NSH** | `rustc` / `cargo` + `nsh 0.5.1` | Required only when building from source |
| **cloudflared** | Optional (`brew install cloudflared`) | Uses locally installed `cloudflared` (or `FLOWDOCK_CLOUDFLARED_PATH`) for remote tunnels |

### 2. Run from source

```sh
git clone https://github.com/Cluas/flowdock.git
cd flowdock

# Launch the native macOS desktop app
nsh run --target macos

# Type-check Rust workspace + TSX declarations
FLOWDOCK_TEST_VAULT=memory nsh check

# Run Rust + headless UI tests
cargo test --workspace
FLOWDOCK_TEST_VAULT=memory nsh test
```

### 3. Connect an MCP client

Enable **API Gateway** in FlowDock's **Settings** screen and create an API key. By default, the local server listens on `127.0.0.1:47831`.

```json
{
  "mcpServers": {
    "flowdock": {
      "type": "http",
      "url": "http://127.0.0.1:47831/mcp",
      "headers": {
        "Authorization": "Bearer YOUR_FLOWDOCK_API_KEY"
      }
    }
  }
}
```

> Local requests enforce `Origin` (`403`) and `Host` (`421`) checks, SHA-256 hashed Bearer tokens, and a `60 req/min` rate limiter.

---

## What's inside

### 1. Per-profile isolation & fail-closed proxies

Every Google account lives in its own isolated browser profile directory:

- **macOS Keychain Vault**: Proxy credentials are encrypted with AES-256-GCM under a master key stored in macOS Keychain (`MacOsKeychainVault`).
- **Fail-Closed Local Forwarder (`flowdock-proxy`)**: Spawns a loopback `127.0.0.1:0` forwarder supporting HTTP `CONNECT` and `socks5h`. Chrome connects only to loopback; if the upstream proxy fails, traffic never falls back to direct internet.
- **Pipe-only CDP (`flowdock-chrome`)**: Communicates with Chrome over POSIX `FD 3` / `FD 4` (`CdpPipe`) with forbidden debug switches guarded — no open `--remote-debugging-port` on localhost.

### 2. "Let Chrome Rest" & crash-safe execution

Instead of keeping heavy DOM observers running during long video renders:

| Path | How FlowDock handles it | Why it matters |
| :--- | :--- | :--- |
| **Control & submission** | Chrome session + `batchexecute` RPC | Uses real authenticated browser state cleanly |
| **Media fetch & polling** | `LightWatch` + HTTP/2 `flowread` | Minimal browser footprint while generations run |
| **Crash recovery** | SQLite WAL + persisted `flow_refs` | `never-resubmit` recovery avoids double-billing after restarts |
| **Post-processing** | Local `ffmpeg` pipeline (`flowdock-media`) | Lossless `concat`, last-frame extraction, image/video probing |

### 3. Native desktop UI (7 screens)

Built with **NSH 0.5.1** (`--template mixed`) rendering to native AppKit views via a `FlowDockEngine` bridge:

- **Studio** (`StudioScreen`) — Prompt composer, model/aspect/batch/voice/character selectors, quick generate
- **Queue** (`QueueScreen`) — Active & queued jobs, step status, cancel & retry state
- **Library** (`LibraryScreen`) — Generated images/videos, Finder reveal (`openInFinder`), extend/edit/upscale actions
- **Characters** (`CharactersScreen`) — Reusable subject identities & reference assets
- **Profiles** (`ProfilesScreen`) — Browser accounts, per-profile proxy settings, isolated launch
- **Browsers** (`BrowsersScreen`) — Live Chrome session inspection and frame capture
- **Settings** (`SettingsScreen`) — API gateway port/status, scoped API keys, OAuth 2.1, Cloudflare Tunnel controls

### 4. Agent gateway: 14 MCP tools & REST `/v1/*`

Local API (`127.0.0.1:47831`) and optional remote OAuth 2.1 listener (`127.0.0.1:47832` via `cloudflared`):

| Category | MCP Tools | REST Endpoints |
| :--- | :--- | :--- |
| **Discovery & Status** | `flow_status`, `flow_models`, `flow_list_voices` | `GET /v1/health`, `GET /v1/status`, `GET /v1/models`, `GET /v1/voices`, `GET /v1/openapi.json` |
| **Characters** | `flow_list_characters`, `flow_create_character` | `GET/POST /v1/characters`, `PATCH /v1/characters/{id}` |
| **References & Jobs** | `flow_upload_reference`, `flow_generate`, `flow_get_job`, `flow_wait_job`, `flow_list_jobs`, `flow_cancel_job` | `POST /v1/references`, `GET/POST /v1/jobs`, `GET /v1/jobs/{id}`, `GET /v1/jobs/{id}/wait`, `POST /v1/jobs/{id}/cancel` |
| **Video & Image Ops** | `flow_upscale` (`flow_extend_video`, `flow_edit_video` gated*) | `POST /v1/outputs/{id}/upscale`, `GET/HEAD /v1/outputs/{id}/content` (`*/extend`, `*/edit` gated*) |
| **Remote OAuth 2.1** | — | `POST /oauth/register`, `/oauth/authorize`, `/oauth/token`, `/oauth/revoke`, `/.well-known/oauth-authorization-server` |

> *Note: `VideoExtend` / `VideoEdit` automation fails closed (returning a validation error without charging credits) until timeline controls are finalized, and built-in watermark/logo removal requires an external logo engine.*

---

## Architecture

```
  App.tsx + src/ui/* (7 NSH Screens)
           │  native_module("flowdock/native")
           ▼
  src/lib.rs (FlowDockEngine · 4-thread Tokio runtime)
           │
           ▼
  flowdock-service (App state, profile orchestration, queue & API wiring)
   ├── flowdock-domain   Shared models, validation, errors
   ├── flowdock-store    SQLite WAL persistence + macOS Keychain AES-256-GCM vault
   ├── flowdock-proxy    Fail-closed local 127.0.0.1 HTTP/CONNECT/socks5h forwarder
   ├── flowdock-chrome   Info.plist locator, FD 3/4 CdpPipe, forbidden-switch guard
   ├── flowdock-flow     batchexecute, HTTP/2 flowread, LightWatch, JobQueue
   ├── flowdock-media    ffmpeg probe/concat/last-frame + logo cleanup
   └── flowdock-api      axum REST /v1/*, OpenAPI 3.1, MCP (14 tools), OAuth 2.1, cloudflared
```

---

## Building, signing & release

Local unsigned / Developer ID app and DMG packaging:

```sh
# Build FlowDock.app (uses FLOWDOCK_SIGN_IDENTITY or auto-detects Developer ID Application, else ad-hoc)
./scripts/build-app.sh

# Build + wrap into compressed DMG + SHA-256
./scripts/package-dmg.sh

# Optional: Developer ID signing + Apple Notarization + Gatekeeper stapling
FLOWDOCK_SIGN_IDENTITY="Developer ID Application: Your Name (TEAMID)" \
FLOWDOCK_NOTARIZE=1 \
APPLE_NOTARY_KEY_PATH=/path/to/AuthKey_KEYID.p8 \
APPLE_NOTARY_KEY_ID=KEYID \
APPLE_NOTARY_ISSUER_ID=ISSUER_UUID \
./scripts/package-dmg.sh
```

Push a `v*` tag (or trigger `workflow_dispatch`) to run [`.github/workflows/release.yml`](.github/workflows/release.yml). When the repository configures these six GitHub Actions secrets, CI automatically builds, signs with Hardened Runtime, notarizes, staples, and publishes `FlowDock-<version>-arm64.dmg` + `.sha256`:

- `APPLE_DEVELOPER_ID_P12_BASE64`, `APPLE_DEVELOPER_ID_P12_PASSWORD`, `APPLE_KEYCHAIN_PASSWORD`
- `APPLE_NOTARY_KEY_BASE64`, `APPLE_NOTARY_KEY_ID`, `APPLE_NOTARY_ISSUER_ID`

---

## Privacy & disclaimer

- All profiles, job records, and generated outputs stay locally under `~/Library/Application Support/FlowDock` (overridable via `FLOWDOCK_DATA_DIR`), with secrets stored in **macOS Keychain**.
- FlowDock sends **no telemetry** anywhere other than the Google Flow and upstream proxy endpoints you configure.
- FlowDock is an independent client and is not affiliated with or endorsed by Google. Use responsibly within applicable terms of service.

---

## License

MIT
