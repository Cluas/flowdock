(() => {
  const STRINGS = {
    en: {
      "nav.home": "Home",
      "nav.features": "Features",
      "nav.architecture": "Architecture",
      "nav.quickstart": "Quick Start",
      "nav.docs": "Docs",
      "hero.badge": "v0.3.0 · macOS Native AppKit · Rust + NSH · EN / 简 / 繁 / 日",
      "hero.title": "Your Flow accounts.<br>Your native studio. Any agent.",
      "hero.sub": "Nano Banana 3 native RGBA transparent layers, spatial object transforms, 15 aspect ratios, 2K–8K upscaling, Omni 1.2 direct video editing, and a local MCP gateway — all inside one fast macOS app.",
      "hero.download": "Download for macOS",
      "hero.docs": "Read the Docs",
      "hero.mcp": "Connect MCP Agent",
      "feat.eyebrow": "WHY FLOWDOCK",
      "feat.title": "Everything Google Flow Ultra can do — out of browser tabs",
      "feat.lead": "Zero Electron overhead. Built with an 8-crate Rust engine and native AppKit views so creative iteration and agent automation stay quiet, isolated, and crash-safe.",
      "card1.title": "Nano Banana 3 Alpha & Layers",
      "card1.desc": "Detect objects automatically, remove backgrounds to true RGBA PNG with live checkerboard preview, extract isolated layers, recolor by #HEX, or erase objects cleanly.",
      "card2.title": "Spatial Control & 1K–8K",
      "card2.desc": "Move, scale, and rotate detected subjects with a live dashed preview box. Switch across all 15 native aspect ratios, NB3 1K/2K + Thinking depth, and 2K/4K/8K upscaling.",
      "card3.title": "Video Workbench & Version Chains",
      "card3.desc": "Run Omni 1.2 Flash direct video edits and +4s..+10s extensions with automatic v1 → v2 → v3 version history and Current / Before / Side-by-Side comparison.",
      "card4.title": "Fail-Closed Multi-Account Isolation",
      "card4.desc": "Each account gets its own profile directory, Keychain AES-256-GCM proxy vault, fail-closed loopback forwarder, and FD 3/4 pipe-only CDP with no open debug ports.",
      "card5.title": "Never-Resubmit Crash Recovery",
      "card5.desc": "SQLite WAL records Flow references immediately after submission so restarts resume downloads instead of double-charging credits, guarded by per-job & daily caps.",
      "card6.title": "Local MCP & REST Gateway",
      "card6.desc": "18 MCP tools + real-time SSE progress & event streams. Connect Claude Code, Codex, Cursor, or Antigravity to 127.0.0.1:47831/mcp with scoped Bearer keys and optional Cloudflare Tunnel access.",
      "show.eyebrow": "VISUAL WORKBENCH",
      "show.title": "Built for precision iteration & global teams",
      "show.lead": "Every screenshot below is rendered directly by FlowDock on macOS — featuring NB3 spatial transforms, 15 native ratios, and instant 4-language UI switching.",
      "shot1.title": "Object Segmentation & Spatial Transform",
      "shot1.desc": "Interactive object boxes overlaid on the viewport with live move, scale, and rotation preview before dispatching to Flow Ultra.",
      "shot2.title": "15 Native Ratios · NB3 Thinking · 2K/4K/8K",
      "shot2.desc": "Reframe images from 8:1 banners to 1:8 skyscrapers, tune NB3 thinking depth, and trigger 2K/4K/8K upscales in one click.",
      "shot3.title": "Batch Studio in 简体中文 / 繁體中文",
      "shot3.desc": "Multi-line batch prompting, auto-pool account scheduling, NB3 1K/2K + Alpha PNG toggle, and full CJK typography.",
      "shot4.title": "Native Japanese & English UI",
      "shot4.desc": "Switch seamlessly between English, 简体中文, 繁體中文, and 日本語 from Settings or the ⌘K Command Palette.",
      "arch.eyebrow": "HOW IT FITS TOGETHER",
      "arch.title": "One local Rust core powering both Studio and Agents",
      "arch.lead": "The macOS desktop studio and the local MCP/REST server share the exact same queue, Keychain proxy vault, media pipeline, and isolated Google Flow engine pool.",
      "qs.eyebrow": "QUICK START",
      "qs.title": "Up and running in two minutes",
      "qs.buildTitle": "1. Build & launch on macOS",
      "qs.mcpTitle": "2. Connect any MCP coding agent",
      "doc.groupStart": "Getting Started",
      "doc.tocInstall": "Install & Setup",
      "doc.tocNb3": "Nano Banana 3 Studio",
      "doc.tocLayers": "Layers, Alpha & Spatial",
      "doc.tocVideo": "Video Workbench",
      "doc.groupCore": "Core & Security",
      "doc.tocSecurity": "Accounts & Isolation",
      "doc.tocI18n": "i18n & Shortcuts",
      "doc.groupApi": "Agents & Automation",
      "doc.tocMcp": "MCP & REST API",
      "doc.tocDev": "Build & Testing",
      "doc.h1": "FlowDock Documentation",
      "doc.intro": "Complete guide to installing FlowDock on macOS, using Nano Banana 3 native alpha & spatial controls, managing isolated accounts, and connecting AI agents over MCP and REST.",
      "doc.prereq": "Prerequisites",
      "doc.firstRun": "First-Time Setup",
      "doc.nb3Title": "Nano Banana 3 Studio Controls",
      "doc.layersTitle": "NB3 Layers, Alpha & Spatial Control",
      "doc.videoTitle": "Video Workbench & Version Chains",
      "doc.secTitle": "Accounts, Proxies & Security",
      "doc.i18nTitle": "Internationalization & Shortcuts",
      "doc.mcpTitle": "MCP & REST API Reference",
      "doc.devTitle": "Build, Test & Cache Cleanup"
    },
    "zh-CN": {
      "nav.home": "首页",
      "nav.features": "核心特性",
      "nav.architecture": "系统架构",
      "nav.quickstart": "快速上手",
      "nav.docs": "文档",
      "hero.badge": "v0.3.0 · 原生 macOS AppKit · Rust + NSH · 中/英/繁/日",
      "hero.title": "你的 Flow 账号。<br>你的原生创作室。赋能任意 Agent。",
      "hero.sub": "Nano Banana 3 原生 RGBA 透明通道与层控、空间物体变换、15 种画幅比例、2K–8K 高清放大、Omni 1.2 视频直编，以及本地 MCP 网关——全部凝聚在一个轻量原生 macOS 应用中。",
      "hero.download": "下载 macOS 版",
      "hero.docs": "阅读完整文档",
      "hero.mcp": "接入 MCP Agent",
      "feat.eyebrow": "为什么选择 FLOWDOCK",
      "feat.title": "把 Google Flow Ultra 的全部实力，从浏览器标签页解放出来",
      "feat.lead": "零 Electron 臃肿。基于 8-crate Rust 引擎与原生 AppKit 打造，让视觉创作与 Agent 自动化安静、隔离、断电续传。",
      "card1.title": "Nano Banana 3 透明通道与层控",
      "card1.desc": "自动识别画面物体，一键移除背景导出真 RGBA 透明 PNG（配棋盘格预览），支持图层拆解、#HEX 改色与物体消除。",
      "card2.title": "空间变换与 1K–8K 输出",
      "card2.desc": "带实时虚线预览的平移、缩放与旋转空间控制；完整覆盖 15 种原生比例、NB3 1K/2K 与思考深度，以及 2K/4K/8K 一键超分。",
      "card3.title": "视频工作台与版本历史链",
      "card3.desc": "直接发起 Omni 1.2 Flash 视频编辑与 +4s..+10s 续写，自动串联 v1 → v2 → v3 版本历史并支持并排对比。",
      "card4.title": "多账号与防泄漏代理隔离",
      "card4.desc": "每个账号独立配置目录、macOS Keychain AES-256-GCM 代理加密、Fail-Closed 环回转发与 FD 3/4 纯管道 CDP。",
      "card5.title": "断电续传与防重扣积分",
      "card5.desc": "SQLite WAL 即时持久化 flow_refs，重启只续传下载绝不重复扣费，并内置单任务与每日积分硬上限。",
      "card6.title": "本地 MCP 与 REST 网关",
      "card6.desc": "18 个 MCP 工具 + 实时 SSE 进度与事件流。让 Claude Code、Codex、Cursor、Antigravity 直连 127.0.0.1:47831/mcp，支持权限 Key、幂等请求与 Cloudflare 远程隧道。",
      "show.eyebrow": "实机界面预览",
      "show.title": "为精细化视觉迭代与多语团队而生",
      "show.lead": "以下均为 FlowDock 在 macOS 上的真实渲染截图，展示 NB3 空间控制、15 比例与四语秒切。",
      "shot1.title": "物体分割叠框与空间变换预览",
      "shot1.desc": "画布上直接点选物体框，调整位移、缩放与旋转时实时显示绿色虚线目标框。",
      "shot2.title": "15 原生比例 · NB3 思考深度 · 2K/4K/8K",
      "shot2.desc": "从 8:1 超宽横幅到 1:8 竖屏无缝切换，一键触发 2K/4K/8K 放大。",
      "shot3.title": "简体中文 / 繁體中文创作台",
      "shot3.desc": "支持多行批量提示词、多账号自动池调度、NB3 1K/2K 与透明 PNG 开关。",
      "shot4.title": "原生日语与英语界面",
      "shot4.desc": "在设置或 ⌘K 命令面板一键切换 English、简体中文、繁體中文、日本語。",
      "arch.eyebrow": "系统架构",
      "arch.title": "同一套本地 Rust 核心，同时驱动桌面工作室与 AI Agent",
      "arch.lead": "原生 AppKit 客户端与本地 MCP/REST 服务共享同一任务队列、Keychain 代理库、媒体管线与隔离会话池。",
      "qs.eyebrow": "快速上手",
      "qs.title": "两分钟跑通本地创作与 Agent 接入",
      "qs.buildTitle": "1. 在 macOS 上编译与启动",
      "qs.mcpTitle": "2. 接入任意 MCP 编程 Agent",
      "doc.groupStart": "快速入门",
      "doc.tocInstall": "安装与初始化",
      "doc.tocNb3": "Nano Banana 3 创作台",
      "doc.tocLayers": "层控、透明通道与空间控制",
      "doc.tocVideo": "视频工作台与版本链",
      "doc.groupCore": "架构与安全",
      "doc.tocSecurity": "多账号与隔离安全",
      "doc.tocI18n": "多语言与快捷键",
      "doc.groupApi": "Agent 与自动化",
      "doc.tocMcp": "MCP 与 REST API 参考",
      "doc.tocDev": "本地构建与测试",
      "doc.h1": "FlowDock 使用文档",
      "doc.intro": "涵盖 macOS 安装配置、Nano Banana 3 透明通道与空间控制、多账号代理隔离，以及 MCP / REST 接口完整参考。",
      "doc.prereq": "环境依赖",
      "doc.firstRun": "首次上手步骤",
      "doc.nb3Title": "Nano Banana 3 创作台参数",
      "doc.layersTitle": "NB3 层控、透明通道与空间变换",
      "doc.videoTitle": "视频工作台与版本历史链",
      "doc.secTitle": "多账号、代理与安全架构",
      "doc.i18nTitle": "多语言切换与快捷键",
      "doc.mcpTitle": "MCP 与 REST API 参考",
      "doc.devTitle": "构建、测试与缓存清理"
    },
    "zh-TW": {
      "nav.home": "首頁",
      "nav.features": "核心特性",
      "nav.architecture": "系統架構",
      "nav.quickstart": "快速上手",
      "nav.docs": "文件",
      "hero.badge": "v0.3.0 · 原生 macOS AppKit · Rust + NSH · 繁/簡/英/日",
      "hero.title": "你的 Flow 帳號。<br>你的原生創作室。賦能任意 Agent。",
      "hero.sub": "Nano Banana 3 原生 RGBA 透明色版與圖層控制、空間物件變換、15 種畫幅比例、2K–8K 高畫質放大、Omni 1.2 影片直編與本機 MCP 閘道——全部整合於輕量原生 macOS 應用。",
      "hero.download": "下載 macOS 版",
      "hero.docs": "閱讀完整文件",
      "hero.mcp": "連線 MCP Agent",
      "feat.eyebrow": "為什麼選擇 FLOWDOCK",
      "feat.title": "把 Google Flow Ultra 的完整實力，從瀏覽器分頁解放出來",
      "feat.lead": "零 Electron 負擔。以 8-crate Rust 引擎與原生 AppKit 打造，讓視覺創作與 Agent 自動化安靜、隔離且防中斷。",
      "card1.title": "Nano Banana 3 透明色版與圖層",
      "card1.desc": "自動偵測畫面物件，一鍵去背匯出真 RGBA 透明 PNG（含棋盤格預覽），支援圖層拆解、#HEX 改色與物件消除。",
      "card2.title": "空間變換與 1K–8K 輸出",
      "card2.desc": "即時虛線預覽平移、縮放與旋轉；完整支援 15 種原生比例、NB3 1K/2K 思考深度與 2K/4K/8K 一鍵升頻。",
      "card3.title": "影片工作台與版本鏈",
      "card3.desc": "直接執行 Omni 1.2 Flash 影片編輯與 +4s..+10s 鏡頭延展，自動串聯 v1 → v2 → v3 版本並支援並排對比。",
      "card4.title": "多帳號與防外洩代理隔離",
      "card4.desc": "每個帳號獨立設定檔、Keychain AES-256-GCM 代理加密、Fail-Closed 環回轉發與 FD 3/4 純管線 CDP。",
      "card5.title": "斷點續傳與防重複扣點",
      "card5.desc": "SQLite WAL 即時持久化 flow_refs，重啟只續傳下載絕不重複扣點，搭配單任務與每日點數上限。",
      "card6.title": "本機 MCP 與 REST 閘道",
      "card6.desc": "18 個 MCP 工具 + 即時 SSE 進度與事件流，讓 Claude Code、Codex、Cursor 或 Antigravity 直連 127.0.0.1:47831/mcp。",
      "show.eyebrow": "實機畫面預覽",
      "show.title": "為精準視覺迭代與跨語言團隊打造",
      "show.lead": "以下皆為 FlowDock 在 macOS 上的真實算圖畫面。",
      "arch.eyebrow": "系統架構",
      "arch.title": "單一本機 Rust 核心，同時驅動桌面工作室與 AI Agent",
      "arch.lead": "原生 AppKit 介面與本機 MCP/REST 閘道共享同一任務佇列、Keychain 代理庫與隔離執行池。",
      "qs.eyebrow": "快速上手",
      "qs.title": "兩分鐘啟動本機創作與 Agent 連線",
      "qs.buildTitle": "1. 在 macOS 上編譯並啟動",
      "qs.mcpTitle": "2. 連線任意 MCP 編程 Agent",
      "doc.groupStart": "快速入門",
      "doc.tocInstall": "安裝與設定",
      "doc.tocNb3": "Nano Banana 3 創作台",
      "doc.tocLayers": "圖層、透明色版與空間控制",
      "doc.tocVideo": "影片工作台",
      "doc.groupCore": "架構與安全",
      "doc.tocSecurity": "帳號與隔離安全",
      "doc.tocI18n": "多語言與快速鍵",
      "doc.groupApi": "Agent 與自動化",
      "doc.tocMcp": "MCP 與 REST API 參考",
      "doc.tocDev": "建置與測試",
      "doc.h1": "FlowDock 使用文件",
      "doc.intro": "完整涵蓋 macOS 安裝、Nano Banana 3 透明圖層與空間控制、多帳號代理隔離，以及 MCP / REST API 參考。"
    },
    ja: {
      "nav.home": "ホーム",
      "nav.features": "機能",
      "nav.architecture": "アーキテクチャ",
      "nav.quickstart": "クイックスタート",
      "nav.docs": "ドキュメント",
      "hero.badge": "v0.3.0 · macOS ネイティブ AppKit · Rust + NSH · 日/英/中",
      "hero.title": "自分の Flow アカウントを。<br>ネイティブスタジオと任意の Agent へ。",
      "hero.sub": "Nano Banana 3 ネイティブ RGBA 透過レイヤー、空間トランスフォーム、全 15 比率、2K–8K 高解像度化、Omni 1.2 動画編集、ローカル MCP ゲートウェイを 1 つの高速な macOS アプリに統合。",
      "hero.download": "macOS 版をダウンロード",
      "hero.docs": "ドキュメントを読む",
      "hero.mcp": "MCP Agent を接続",
      "feat.eyebrow": "FLOWDOCK の特徴",
      "feat.title": "Google Flow Ultra の全機能をブラウザタブの外へ",
      "feat.lead": "Electron 不使用。8-crate の Rust エンジンとネイティブ AppKit により、静かで安全、クラッシュ耐性のある制作環境を実現。",
      "card1.title": "Nano Banana 3 透過 & レイヤー",
      "card1.desc": "被写体を自動検出し、チェック柄プレビュー付きの真の RGBA 透過 PNG を書き出し。レイヤー抽出・#HEX 色変更・消去に対応。",
      "card2.title": "空間制御 & 1K–8K 出力",
      "card2.desc": "移動・拡大縮小・回転をリアルタイム破線プレビューで指定。全 15 比率、NB3 1K/2K + 思考レベル、2K/4K/8K 化に対応。",
      "card3.title": "動画ワークベンチ & バージョン履歴",
      "card3.desc": "Omni 1.2 Flash による動画直接編集と +4〜10 秒延長を実行。v1 → v2 → v3 の履歴と並列比較を自動管理。",
      "card4.title": "アカウント隔離 & フェイルクローズプロキシ",
      "card4.desc": "アカウントごとにプロファイル分離、macOS Keychain AES-256-GCM 暗号化、FD 3/4 パイプ専用 CDP を採用。",
      "card5.title": "二重課金防止のクラッシュ復旧",
      "card5.desc": "SQLite WAL が送信直後に flow_refs を永続化し、再起動時は再送信せずダウンロードのみを再開。",
      "card6.title": "ローカル MCP & REST ゲートウェイ",
      "card6.desc": "18 種の MCP ツール + リアルタイム SSE 進捗・イベント配信。Claude Code・Codex・Cursor・Antigravity を 127.0.0.1:47831/mcp へ安全に接続。",
      "show.eyebrow": "ビジュアルワークベンチ",
      "show.title": "精密な反復制作と多言語チームのために",
      "show.lead": "以下はすべて macOS 上の FlowDock で実際にレンダリングされた画面です。",
      "arch.eyebrow": "アーキテクチャ",
      "arch.title": "単一のローカル Rust コアがスタジオと Agent を駆動",
      "arch.lead": "ネイティブ AppKit アプリとローカル MCP/REST サーバーが同一のキュー・Keychain 保管庫・隔離エンジンを共有します。",
      "qs.eyebrow": "クイックスタート",
      "qs.title": "2分で制作と Agent 接続を開始",
      "qs.buildTitle": "1. macOS でビルドして起動",
      "qs.mcpTitle": "2. 任意の MCP Agent を接続",
      "doc.groupStart": "はじめに",
      "doc.tocInstall": "インストールと設定",
      "doc.tocNb3": "Nano Banana 3 スタジオ",
      "doc.tocLayers": "レイヤー・透過・空間制御",
      "doc.tocVideo": "動画ワークベンチ",
      "doc.groupCore": "コアとセキュリティ",
      "doc.tocSecurity": "アカウントと隔離",
      "doc.tocI18n": "多言語とショートカット",
      "doc.groupApi": "Agent と自動化",
      "doc.tocMcp": "MCP & REST API リファレンス",
      "doc.tocDev": "ビルドとテスト",
      "doc.h1": "FlowDock ドキュメント",
      "doc.intro": "macOS へのインストール、Nano Banana 3 の透過レイヤー・空間制御、アカウント隔離、MCP/REST API の完全ガイド。"
    }
  };

  function detectLang() {
    const saved = localStorage.getItem("flowdock_docs_lang");
    if (saved && STRINGS[saved]) return saved;
    const nav = (navigator.language || "en").toLowerCase();
    if (nav.startsWith("zh-tw") || nav.startsWith("zh-hk") || nav.startsWith("zh-hant")) return "zh-TW";
    if (nav.startsWith("zh")) return "zh-CN";
    if (nav.startsWith("ja")) return "ja";
    return "en";
  }

  function applyLang(lang) {
    const dict = STRINGS[lang] || STRINGS.en;
    document.documentElement.lang = lang;
    localStorage.setItem("flowdock_docs_lang", lang);
    document.querySelectorAll("[data-i18n]").forEach((el) => {
      const key = el.getAttribute("data-i18n");
      const val = dict[key] || STRINGS.en[key];
      if (!val) return;
      if (val.includes("<br>")) {
        el.innerHTML = val;
      } else {
        el.textContent = val;
      }
    });
    document.querySelectorAll(".lang-btn").forEach((btn) => {
      btn.classList.toggle("active", btn.getAttribute("data-lang") === lang);
    });
  }

  document.querySelectorAll(".lang-btn").forEach((btn) => {
    btn.addEventListener("click", () => applyLang(btn.getAttribute("data-lang")));
  });

  document.querySelectorAll("[data-copy]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const pre = btn.closest(".code-block")?.querySelector("pre");
      if (!pre) return;
      try {
        await navigator.clipboard.writeText(pre.textContent || "");
        const prev = btn.textContent;
        btn.textContent = "Copied";
        setTimeout(() => { btn.textContent = prev; }, 1400);
      } catch {
        // ignore clipboard denial
      }
    });
  });

  // Highlight active TOC item on docs.html
  const tocLinks = [...document.querySelectorAll(".docs-toc a[href^='#']")];
  if (tocLinks.length > 0 && "IntersectionObserver" in window) {
    const sections = tocLinks
      .map((a) => document.querySelector(a.getAttribute("href")))
      .filter(Boolean);
    const io = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          if (entry.isIntersecting) {
            const id = "#" + entry.target.id;
            tocLinks.forEach((a) => a.classList.toggle("active", a.getAttribute("href") === id));
          }
        }
      },
      { rootMargin: "-20% 0px -70% 0px" }
    );
    sections.forEach((s) => io.observe(s));
  }

  applyLang(detectLang());
})();
