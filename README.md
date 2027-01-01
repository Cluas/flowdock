<div align="center">

<a href="https://cluas.github.io/flowdock/"><img src="docs/img/icon.png" width="112" alt="FlowDock"></a>

# FlowDock

### Your Flow accounts. Your native studio. Any agent.

**Nano Banana 3 native alpha & layers. Direct Omni 1.2 video editing & extension. Local MCP gateway for your coding agents.**<br>
Connect your Google Flow accounts once, isolate every session behind its own fail-closed proxy, and create from a native macOS studio — or drive the entire pipeline over HTTP and MCP.

[![Release](https://img.shields.io/github/v/release/Cluas/flowdock?label=release&color=111111)](https://github.com/Cluas/flowdock/releases/latest)
[![Stars](https://img.shields.io/github/stars/Cluas/flowdock?style=flat&color=111111)](https://github.com/Cluas/flowdock/stargazers)
[![License](https://img.shields.io/badge/license-MIT-111111)](LICENSE)
![macOS](https://img.shields.io/badge/macOS-14%2B%20Apple%20Silicon-000000?logo=apple&logoColor=white)
![Rust](https://img.shields.io/badge/Rust-8%20crates-111111?logo=rust&logoColor=white)
![i18n](https://img.shields.io/badge/i18n-EN%20%7C%20%E7%AE%80%20%7C%20%E7%B9%81%20%7C%20%E6%97%A5-111111)

**[Website](https://cluas.github.io/flowdock/)** &nbsp;·&nbsp; **[Docs](https://cluas.github.io/flowdock/docs.html)** &nbsp;·&nbsp; **[Releases](https://github.com/Cluas/flowdock/releases)** &nbsp;·&nbsp; **English** · [简体中文](README.zh-CN.md)

<br>

<img src="docs/img/workbench-alpha.png" width="900" alt="FlowDock Image Workbench showing a real Nano Banana 3 transparent RGBA cutout on a dark transparency checkerboard with v1 -> v2 (2K) -> v3 (Alpha PNG) version chain">

</div>

<br>

## Is FlowDock for you?

Google Flow lives inside browser tabs — one account per window, manual clicks for every edit, no version history across tools, and no way for an AI agent to call it safely. FlowDock puts all of that behind one native macOS studio and one local gateway:

- **Native Nano Banana 3 Workbench**: Generate with all **15 native aspect ratios**, `1K/2K` output, `Thinking` depth (`Low / Medium / High / Extra`), one-click **`2K / 4K / 8K`** upscaling, automatic object segmentation (`Detect Objects`), **native RGBA transparent PNG** background removal, layer extraction, `#HEX` object recoloring, object removal, and **spatial move / scale / rotate** transforms.
- **Direct Video Edit & Shot Extension**: Iterate on any clip directly inside the **Video Workbench** with Omni 1.2 Flash (`Edit` and `+4s..+10s Extend`), complete with **`v1 → v2 → v3` version chains** and **Before / After / Side-by-Side** comparison.
- **Invisible Engine & Multi-Account Isolation**: Every Google account runs in its own isolated profile directory with AES-256-GCM macOS Keychain proxy encryption, a **fail-closed loopback proxy forwarder** (never leaks to direct internet if a proxy drops), and **pipe-only CDP** (`FD 3/4` — no open localhost debug ports).
- **Crash-Safe & Credit-Safe (`never-resubmit`)**: SQLite WAL persists `flow_refs` the moment Flow accepts a job. If macOS sleeps or restarts, FlowDock resumes downloading instead of double-billing your credits, backed by hard per-job and daily credit caps.
- **One Local MCP & REST Gateway (18 Tools + Live SSE Events)**: Point Claude Code, Codex, Cursor, Antigravity, or any script at `http://127.0.0.1:47831/mcp` — includes Streamable HTTP `notifications/progress` SSE, `GET /mcp` & `GET /v1/events` live event streams, `flow_poll_events`, dynamic `flowdock://` resources, full NB3 layer/upscale tools, scoped Bearer keys, and optional Cloudflare Tunnel remote access.
- **4-Language Native UI**: Instant live switching across **English**, **简体中文**, **繁體中文**, and **日本語** — zero Electron bloat, built with Rust + NSH AppKit.

It's for you if you create heavily with Google Flow, manage multiple accounts/proxies, want real RGBA layers & spatial edits in a desktop studio, or want your AI agents to generate and iterate on visual assets locally.

---

## Quick start

### 1. Install or run the macOS app

Install with Homebrew on macOS 14+ (Apple Silicon):

```sh
brew install --cask cluas/tap/flowdock
```

Or download `FlowDock.dmg` directly from [Releases](https://github.com/Cluas/flowdock/releases), or build from source:

```sh
git clone https://github.com/Cluas/flowdock.git
cd flowdock

# Run directly in dev mode
nsh run --target macos

# Package & codesign release dist/FlowDock.app
bash scripts/build-app.sh
```

> Prerequisites for building from source: Rust toolchain, `nsh 0.5.1`, and `ffmpeg` (`brew install ffmpeg`) for local media probing, frame extraction, and lossless concat.

### 2. Connect an MCP agent

Enable **Local API & MCP Gateway** in **Settings**, create a scoped API key, and add FlowDock to your agent's MCP config:

```json
{
  "mcpServers": {
    "flowdock": {
      "type": "http",
      "url": "http://127.0.0.1:47831/mcp",
      "headers": {
        "Authorization": "Bearer fsk_YOUR_API_KEY"
      }
    }
  }
}
```

Local requests enforce `Origin` (`403`) and `Host` (`421`) validation, SHA-256 hashed API keys, per-key daily credit caps, and rate limiting.

---

## How it fits together

The native AppKit studio and the local gateway at `127.0.0.1:47831` share the same 8-crate Rust core, SQLite WAL state, Keychain vault, and isolated background engine pool.

<img src="docs/img/architecture.svg" width="900" alt="FlowDock Architecture: Native macOS Studio and AI Agents connect to the 8-crate Rust Core, which orchestrates isolated background sessions against Google Flow Ultra">

---

## What it does

### Nano Banana 3: Layers, RGBA Alpha & Spatial Control

Click **Detect Objects** on any image to run Flow Ultra's native segmentation and overlay interactive bounding boxes directly on the viewport. Select any object to **Edit**, **Remove BG (RGBA PNG)**, **Extract Layer**, **Recolor (`#HEX`)**, **Remove**, or **Move / Scale / Rotate** with a live dashed preview box.

<table>
<tr>
<td width="50%">
<img src="docs/img/workbench-spatial.png" alt="NB3 object segmentation bounding boxes and rotated dashed spatial transform preview">
</td>
<td width="50%">
<img src="docs/img/workbench-edit.png" alt="Image Workbench with all 15 aspect ratios, NB3 1K/2K, Thinking depth, and 2K/4K/8K upscale bar">
</td>
</tr>
</table>

### Multilingual Native Studio (`EN` · `简体中文` · `繁體中文` · `日本語`)

Switch languages anytime in **Settings** or from the **`⌘K` Command Palette** — every screen, workbench panel, and macOS application menu updates immediately and persists in SQLite.

<table>
<tr>
<td width="50%">
<img src="docs/img/studio-zh.png" alt="FlowDock Studio in Simplified Chinese showing NB3 1K/2K, Thinking level, and 14 aspect ratios">
</td>
<td width="50%">
<img src="docs/img/workbench-ja.png" alt="FlowDock Image Workbench Layers tab in Japanese">
</td>
</tr>
</table>

---

## Development & Verification

```sh
# Rust workspace unit & service tests (offline, zero browser calls)
cargo test --workspace

# Headless NSH UI test suite (8 tests including i18n & NB3 controls)
FLOWDOCK_TEST_VAULT=memory nsh test App.test.tsx

# Reclaim Cargo build cache after packaging
cargo clean
```

## License

[MIT](LICENSE)
