<div align="center">

<a href="https://cluas.github.io/flowdock/"><img src="docs/img/icon.png" width="112" alt="FlowDock"></a>

# FlowDock

### 你的 Flow 账号。你的原生创作室。赋能任意 Agent。

**Nano Banana 3 原生透明通道与层控。Omni 1.2 视频直编与续写。为 AI 编程 Agent 打造的本地 MCP 网关。**<br>
一次接入你的 Google Flow 账号，每个会话独享防泄漏代理隔离，在原生 macOS 工作室里创作迭代——或者直接通过 HTTP 与 MCP 让你的 Agent 全自动调度。

[![Release](https://img.shields.io/github/v/release/Cluas/flowdock?label=release&color=111111)](https://github.com/Cluas/flowdock/releases/latest)
[![Stars](https://img.shields.io/github/stars/Cluas/flowdock?style=flat&color=111111)](https://github.com/Cluas/flowdock/stargazers)
[![License](https://img.shields.io/badge/license-MIT-111111)](LICENSE)
![macOS](https://img.shields.io/badge/macOS-14%2B%20Apple%20Silicon-000000?logo=apple&logoColor=white)
![Rust](https://img.shields.io/badge/Rust-8%20crates-111111?logo=rust&logoColor=white)
![i18n](https://img.shields.io/badge/i18n-EN%20%7C%20%E7%AE%80%20%7C%20%E7%B9%81%20%7C%20%E6%97%A5-111111)

**[官网](https://cluas.github.io/flowdock/)** &nbsp;·&nbsp; **[文档站](https://cluas.github.io/flowdock/docs.html)** &nbsp;·&nbsp; **[下载版本](https://github.com/Cluas/flowdock/releases)** &nbsp;·&nbsp; [English](README.md) · **简体中文**

<br>

<img src="docs/img/workbench-alpha.png" width="900" alt="FlowDock 图像工作台：Nano Banana 3 原生 RGBA 透明通道抠图、深色棋盘格预览与 v1 -> v2 (2K) -> v3 (Alpha PNG) 版本链">

</div>

<br>

## FlowDock 适合你吗？

Google Flow 的强大能力被锁在浏览器标签页里——多账号互相干扰、每次编辑都要手工点选、缺少版本对比，更没法安全地交给 AI Agent 编排调用。FlowDock 把这一切装进一个原生 macOS 桌面工作室和本地网关中：

- **Nano Banana 3 进阶层控工作台**：原生支持全部 **15 种画幅比例**、`1K/2K` 分辨率、`Thinking` 思考深度（低/中/高/极细）、一键 **`2K / 4K / 8K`** 高清放大、自动物体分割（**识别物体**）、**原生 RGBA 透明通道 PNG** 去背、图层拆解、`#HEX` 物体改色、智能消除，以及带实时虚线预览的**平移 / 缩放 / 旋转**空间控制。
- **视频直编、镜头续写与版本链**：在 **视频工作台** 直接发起 Omni 1.2 Flash 视频编辑与 `+4s..+10s` 无缝续写，自动串联 **`v1 → v2 → v3` 版本历史**，支持**当前 / 修改前 / 并排对比**。
- **隐形引擎与多账号强隔离**：每个 Google 账号独占浏览器配置目录；代理密码经 macOS Keychain AES-256-GCM 加密，本地环回代理转发器采用 **Fail-Closed 机制**（上游代理故障绝不回退直连）；通过 POSIX `FD 3/4` 管道控制 CDP，不在本机暴露任何调试端口。
- **断电续传与防重扣积分 (`never-resubmit`)**：任务被 Flow 接收的瞬间即将 `flow_refs` 写入 SQLite WAL。即便重启或休眠，也只续传下载而绝不重复提交扣费，并配有单任务与每日积分硬上限保护。
- **本地 MCP 与 REST 网关（18 工具 + 实时 SSE 进度与事件流）**：让 Claude Code、Codex、Cursor、Antigravity 或自定义脚本通过 `http://127.0.0.1:47831/mcp` 调用 FlowDock——内置 Streamable HTTP `notifications/progress` 实时进度推流、`GET /mcp` 与 `GET /v1/events` 事件订阅、`flow_poll_events` 通用长轮询、动态 `flowdock://` 资源与完整 NB3 层控/超分工具，并支持细粒度权限 Key 与可选 Cloudflare 远程隧道。
- **原生四语界面**：内置 **简体中文、繁體中文、English、日本語**，在设置或 `⌘K` 命令面板秒切生效；基于 Rust + NSH AppKit 构建，零 Electron 臃肿。

---

## 快速上手

### 1. 安装或源码运行

在 macOS 14+（Apple Silicon）上通过 Homebrew 一键安装：

```sh
brew install --cask cluas/tap/flowdock
```

也可以前往 [Releases](https://github.com/Cluas/flowdock/releases) 直接下载 DMG，或从源码构建：

```sh
git clone https://github.com/Cluas/flowdock.git
cd flowdock

# 开发模式启动原生 macOS 应用
nsh run --target macos

# 打包并签名体积优化的 Release 版 dist/FlowDock.app
bash scripts/build-app.sh
```

> 源码编译依赖：Rust 工具链、`nsh 0.5.1`，以及 `ffmpeg`（`brew install ffmpeg`）用于本地媒体探测、尾帧提取与无损拼接。

### 2. 接入你的 MCP Agent

在 FlowDock **偏好设置** 中开启 **本地 API 与 MCP 网关** 并创建 API Key，随后将配置加入你的 Agent：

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

---

## 架构一览

原生 AppKit 客户端与 `127.0.0.1:47831` 本地网关共享同一套 8-crate Rust 核心引擎、SQLite WAL 状态机、Keychain 密钥库与隔离的后台渲染会话池。

<img src="docs/img/architecture.svg" width="900" alt="FlowDock 系统架构图">

---

## 核心特性预览

### Nano Banana 3：物体分割、透明通道与空间控制

点击 **识别物体** 即可调用 Flow Ultra 原生分割能力，在画布上叠加可交互物体框；选中任意物体即可执行 **局部编辑**、**透明抠图 (RGBA PNG)**、**图层拆解**、**物体改色 (`#HEX`)**、**消除物体**，以及可视化**水平/垂直位移、缩放与旋转**。

<table>
<tr>
<td width="50%">
<img src="docs/img/workbench-spatial.png" alt="NB3 物体框叠加与绿色虚线旋转缩放空间预览">
</td>
<td width="50%">
<img src="docs/img/workbench-edit.png" alt="图像工作台：全部 15 比例、NB3 1K/2K、思考深度与 2K/4K/8K 放大栏">
</td>
</tr>
</table>

### 四语原生界面（简体中文 · 繁體中文 · English · 日本語）

在 **偏好设置** 或 **`⌘K` 命令面板** 一键切换语言，全界面与 macOS 顶部菜单实时刷新并持久化保存。

<table>
<tr>
<td width="50%">
<img src="docs/img/studio-zh.png" alt="简体中文创作台：NB3 1K/2K、思考深度、透明 PNG 与 14 比例">
</td>
<td width="50%">
<img src="docs/img/workbench-ja.png" alt="日语界面图像工作台 NB3 层控面板">
</td>
</tr>
</table>

---

## 本地测试与清理缓存

```sh
# 运行全部 Rust 离线单测（不触碰真实浏览器）
cargo test --workspace

# 运行 8 项 NSH UI 自动化测试（含四语切换与 NB3 参数）
FLOWDOCK_TEST_VAULT=memory nsh test App.test.tsx

# 打包完成后清理 Cargo 编译缓存释放磁盘空间
cargo clean
```

## 开源协议

[MIT](LICENSE)
