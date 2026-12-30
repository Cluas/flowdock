<div align="center">

<img src="assets/icon.png" width="128" height="128" alt="FlowDock" />

# FlowDock

**基于 Rust + NSH 重写的 Google Flow 原生 macOS 桌面工作室与 REST / MCP Agent 网关。**

[English](README.md) | [简体中文](README.zh-CN.md)

![macOS 14+ Apple Silicon](https://img.shields.io/badge/macOS-14%2B%20Apple%20Silicon-000000?style=flat-square&logo=apple)
![Rust Workspace](https://img.shields.io/badge/Rust-8%20crates-DE5833?style=flat-square&logo=rust)
![NSH](https://img.shields.io/badge/UI-NSH%20AppKit-4F46E5?style=flat-square)
![MCP](https://img.shields.io/badge/Protocol-MCP%20%2B%20REST%20v1-0EA5E9?style=flat-square)

没有 Electron 内存包袱，没有重度浏览器轮询。只有原生 AppKit 界面、8 个 Rust Crate 引擎，以及本地优先的 MCP 网关。

</div>

---

## FlowDock 适合你吗？

FlowDock 为每个 Google Chrome 账号配置独立隔离与失效闭合（fail-closed）的代理通道，把繁重的任务状态追踪与媒体拉取迁移到原生 Rust 引擎中执行，同时向上层 AI Agent 暴露结构化的 HTTP 与 MCP 接口。

**如果符合以下场景，FlowDock 很适合你：**

- 需要在**多个 Google Flow 账号**之间切换生图 / 生视频，并确保每个账号严格绑定独立的 Chrome Profile 与代理链路。
- 希望让 Claude Desktop、Cursor、Antigravity 或自研脚本通过 **14 个标准 MCP 工具** 或 **REST `/v1/*` API** 自动编排生成流程。
- 相比 Electron 桌面壳，更偏爱轻量、启动快、贴合系统的 **macOS 原生 AppKit 应用**（`nsh` + Rust）。
- 看重崩溃安全的任务队列（`never-resubmit`）：意外中断后通过已落盘的 `flow_refs` 直接恢复拉取结果，避免重复扣费或重复提交。

**如果属于以下情况，建议先观望：**

- 本机未安装 Google Chrome，或希望完全脱离真实浏览器登录态。
- 现阶段需要开箱即用的 Windows / Linux 桌面包（当前优先面向 macOS，深度集成 macOS Keychain 与 `CdpPipe` FD 3/4 隔离）。

---

## 快速上手

### 1. 运行与构建前提

| 依赖项 | 要求 | 说明 |
| :--- | :--- | :--- |
| **macOS** | `14.0+` (`arm64` / `x86_64`) | 原生 AppKit 界面（`nsh`）与 macOS Keychain 密钥托管 |
| **Google Chrome** | 安装在 `/Applications` | 通过读取 `Info.plist` 自动定位可执行文件 |
| **FFmpeg** | `brew install ffmpeg` | 供 `flowdock-media` 进行媒体探测、无损拼接 `concat` 与尾帧提取 |
| **Rust & NSH** | `rustc` / `cargo` + `nsh 0.5.1` | 仅从源码开发或打包时需要 |
| **cloudflared** | 可选（`brew install cloudflared`） | 启用远程隧道时自动检测本机 `cloudflared` 或 `FLOWDOCK_CLOUDFLARED_PATH` |

### 2. 从源码运行与验证

```sh
git clone https://github.com/Cluas/flowdock.git
cd flowdock

# 启动 macOS 原生桌面应用
nsh run --target macos

# 类型检查 Rust 工作区与 TSX 声明
FLOWDOCK_TEST_VAULT=memory nsh check

# 运行全部 Rust 单元测试与无头 UI 测试
cargo test --workspace
FLOWDOCK_TEST_VAULT=memory nsh test
```

### 3. 接入 MCP 客户端

在 FlowDock 的 **Settings（设置）** 页开启 **API Gateway** 并生成一个 API Key（默认本机监听 `127.0.0.1:47831`）：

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

> 本地接口默认强制校验 `Origin`（`403`）与 `Host`（`421`）、Bearer Token 采用 SHA-256 摘要校验，并内置 `60 req/min` 速率限制。

---

## 核心特性

### 1. 多账号隔离与 Fail-Closed 代理转发

每个 Google 账号都运行在独立的浏览器用户目录与网络沙箱约束下：

- **macOS Keychain 密钥库**：代理凭据由 `MacOsKeychainVault` 生成/托管主密钥，并以 AES-256-GCM 加密后持久化。
- **失效闭合本地转发器（`flowdock-proxy`）**：按 Profile 动态分配 `127.0.0.1:0` 回环代理，支持 HTTP `CONNECT` 与 `socks5h`。上游代理不可用时直接拒绝连接，绝不回退直连泄露本机 IP。
- **纯管道 CDP 通信（`flowdock-chrome`）**：严格拦截危险调试参数，仅通过 POSIX `FD 3` / `FD 4`（`CdpPipe`）与 Chrome 通信，不在本机暴露任何调试端口。

### 2. "让 Chrome 休息" 与崩溃恢复队列

避免在漫长的视频渲染期间持续占用重型 DOM：

| 环节 | FlowDock 的实现方式 | 实际收益 |
| :--- | :--- | :--- |
| **控制与任务提交** | Chrome 会话 + `batchexecute` RPC | 保持真实登录态且交互轻量 |
| **状态巡检与素材拉取** | `LightWatch` + HTTP/2 `flowread` | 生成过程中大幅降低浏览器常驻负担 |
| **崩溃恢复** | SQLite WAL + 持久化 `flow_refs` | 遵循 `never-resubmit` 原则，重启后直接恢复跟踪而不重复提交 |
| **媒体后处理** | 本地 `ffmpeg` 流水线（`flowdock-media`） | 无损视频拼接、尾帧提取与媒体元数据探测 |

### 3. 原生桌面工作室（7 个视图）

基于 **NSH 0.5.1**（`--template mixed`）通过 `FlowDockEngine` 原生桥接渲染 AppKit 界面：

- **Studio**（创作台）：提示词编辑、模型 / 比例 / 批次 / 音色 / 角色选择与快速生成
- **Queue**（队列）：实时查看生成阶段、并发排队、取消与状态流转
- **Library**（素材库）：浏览成片与图片、一键在 Finder 中定位，直接发起延展/编辑/超分
- **Characters**（角色库）：管理可复用的角色身份与参考图素材
- **Profiles**（账号配置）：管理多套浏览器 Profile、代理链与独立启动
- **Browsers**（浏览器巡检）：查看运行中的 Chrome 实例并抓取实时画面帧
- **Settings**（设置）：本机/远程 API 端口、分权限 Key 管理、OAuth 2.1 与 Cloudflare Tunnel 开关

### 4. Agent 网关：14 个 MCP 工具与 REST `/v1/*`

本机默认监听 `127.0.0.1:47831`；如需远程调用，可按需开启绑定 `127.0.0.1:47832` 的 OAuth 2.1 监听器并配合 `cloudflared`：

| 类别 | MCP 工具 | REST 路由 |
| :--- | :--- | :--- |
| **探测与状态** | `flow_status`, `flow_models`, `flow_list_voices` | `GET /v1/health`, `GET /v1/status`, `GET /v1/models`, `GET /v1/voices`, `GET /v1/openapi.json` |
| **角色管理** | `flow_list_characters`, `flow_create_character` | `GET/POST /v1/characters`, `PATCH /v1/characters/{id}` |
| **参考图与任务** | `flow_upload_reference`, `flow_generate`, `flow_get_job`, `flow_wait_job`, `flow_list_jobs`, `flow_cancel_job` | `POST /v1/references`, `GET/POST /v1/jobs`, `GET /v1/jobs/{id}`, `GET /v1/jobs/{id}/wait`, `POST /v1/jobs/{id}/cancel` |
| **视频与图片精修** | `flow_upscale`（`flow_extend_video`、`flow_edit_video` 已保护性关闭*） | `POST /v1/outputs/{id}/upscale`, `GET/HEAD /v1/outputs/{id}/content`（`*/extend`、`*/edit` 已关闭*） |
| **远程 OAuth 2.1** | — | `POST /oauth/register`, `/oauth/authorize`, `/oauth/token`, `/oauth/revoke`, `/.well-known/oauth-authorization-server` |

> *注：为避免在未接入时间线操作前误扣积分，`VideoExtend` / `VideoEdit` 目前采用 fail-closed 拒绝策略；内置去水印流水线需配合外部去水印引擎使用。*

---

## 系统架构

```
  App.tsx + src/ui/* (7 个 NSH 原生视图)
           │  native_module("flowdock/native")
           ▼
  src/lib.rs (FlowDockEngine · 4 线程 Tokio 运行时)
           │
           ▼
  flowdock-service (应用状态编排、Profile 生命周期、任务队列与 API 联动)
   ├── flowdock-domain   领域模型、校验逻辑与错误类型
   ├── flowdock-store    SQLite WAL 存储 + macOS Keychain AES-256-GCM 密钥库
   ├── flowdock-proxy    Fail-Closed 本地 127.0.0.1 HTTP/CONNECT/socks5h 转发器
   ├── flowdock-chrome   Chrome Info.plist 定位、FD 3/4 CdpPipe、危险参数拦截
   ├── flowdock-flow     batchexecute 协议、HTTP/2 flowread、LightWatch、JobQueue
   ├── flowdock-media    ffmpeg 探测/拼接/尾帧提取 + 水印清理适配层
   └── flowdock-api      axum REST /v1/*、OpenAPI 3.1、MCP（14 工具）、OAuth 2.1、cloudflared
```

---

## 打包、Apple 签名与公证发布

本地构建 `.app` 与 DMG 安装镜像：

```sh
# 打包 FlowDock.app（读取 FLOWDOCK_SIGN_IDENTITY 或自动匹配 Developer ID Application 证书，否则回退 ad-hoc）
./scripts/build-app.sh

# 打包并生成压缩 DMG 与 .sha256 校验文件
./scripts/package-dmg.sh

# 带 Developer ID Hardened Runtime 签名 + Apple 公证 + Stapler 装订票据
FLOWDOCK_SIGN_IDENTITY="Developer ID Application: Your Name (TEAMID)" \
FLOWDOCK_NOTARIZE=1 \
APPLE_NOTARY_KEY_PATH=/path/to/AuthKey_KEYID.p8 \
APPLE_NOTARY_KEY_ID=KEYID \
APPLE_NOTARY_ISSUER_ID=ISSUER_UUID \
./scripts/package-dmg.sh
```

推送 `v*` 标签（或手动触发 `workflow_dispatch`）会执行 [`.github/workflows/release.yml`](.github/workflows/release.yml)。在仓库中配置好以下 6 个 GitHub Actions Secrets 后，CI 将自动完成测试、Hardened Runtime 签名、Apple Notarization 公证、票据装订及 Release 发布：

- `APPLE_DEVELOPER_ID_P12_BASE64`、`APPLE_DEVELOPER_ID_P12_PASSWORD`、`APPLE_KEYCHAIN_PASSWORD`
- `APPLE_NOTARY_KEY_BASE64`、`APPLE_NOTARY_KEY_ID`、`APPLE_NOTARY_ISSUER_ID`

---

## 隐私与免责声明

- 所有浏览器 Profile、任务数据库与生成媒体均保存在本地 `~/Library/Application Support/FlowDock`（可通过 `FLOWDOCK_DATA_DIR` 覆盖），敏感凭据统一交由 **macOS Keychain** 管理。
- FlowDock **不采集、不上报任何遥测数据**，网络通信仅发生在你配置的 Google Flow 与上游代理之间。
- 本项目为非官方客户端，与 Google 无从属或背书关系，请遵守相关服务条款合理使用。

---

## 开源协议

MIT
