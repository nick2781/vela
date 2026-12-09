<p align="center">
  <img src="assets/macos/vela-app.png" width="96" height="96" alt="Vela" />
</p>

<h1 align="center">Vela</h1>

<p align="center">
  <strong>原生桌面网络工具箱与实时流量分析器</strong>
</p>

<p align="center">
  洞察每一条网络连接，实时可视化吞吐与流向，调试 DNS 与分流规则，全面掌控设备的网络流量 —— 底层分流内核采用 <strong>Mihomo (Clash.Meta)</strong>，桌面端使用纯 Rust 与 GPU 加速原生渲染打造。
</p>

<p align="center">
  <a href="https://github.com/nick2781/vela/releases/latest"><strong>下载最新版本</strong></a> ·
  <a href="https://github.com/nick2781/vela/releases">更新日志</a> ·
  <a href="docs/SPEC.md">架构文档</a> ·
  <a href="README.md">English</a>
</p>

> **正在积极开发中**：Vela 目前仍处于快速迭代开发阶段。macOS（Apple Silicon 与 Intel）签名版已可用于日常使用，但部分流量分析功能（如更深层的请求分析与统计能力）以及完整的 Windows 桌面端支持仍在持续开发中。

## 平台支持现状

| 平台 | 当前状态 | 说明 |
| --- | --- | --- |
| **macOS**（Apple Silicon & Intel） | **已可用** | 提供 `arm64` / `x64` 双架构签名 DMG，内置 Mihomo 内核、菜单栏实时速率、系统代理与增强模式（TUN）提权服务，以及独立 Dock 图标的 `Vela Dashboard.app`。 |
| **Windows** | **开发中** | 与 macOS 共享同一套跨平台 Rust + GPUI 原生内核与界面架构，系统代理接管、TUN 服务集成及安装包构建正在积极完善中。 |

---

## 为什么选择 Vela

现代桌面应用与后台进程每分钟都在发起大量网络连接。**Vela** 将成熟稳定的 **Mihomo (Clash.Meta)** 流量分流内核，与原生高速的**实时流量分析与网络调试工作台**融为一体 —— 告别 Electron 资源占用，提供原生级轻快体验。

- **全景流量可见性**：实时掌握每个应用与后台进程的网络活动，按进程、域名、应用层协议（`HTTPS`、`HTTP`、`QUIC`、`DNS`、`TCP`、`UDP`）和分流策略清晰呈现。
- **独立 Dashboard 工作台**：`⌘⇧D` 一键呼出独立窗口 **Vela Dashboard**，拥有专属 Dock 图标、窗口置顶以及完全自定义的列视图。
- **精细化流量分流与测试**：基于 Mihomo 规则引擎进行精准分流，内置交互式规则测试、策略延迟并发测速、本地覆写与网络环境自动化。
- **纯原生高性能**：Rust + GPU 加速 GPUI 渲染，明暗双主题自然融入 macOS，常驻菜单栏轻巧流畅。

---

## 核心特性

### 实时流量分析与 Activity 总览
- **Activity 仪表盘**：一眼掌握实时上传/下载速率、直连与分流累计占比、活跃连接数、内核内存占用，以及 1 分钟 / 5 分钟实时吞吐趋势图。
- **多维流量排行**：按**进程**、**域名**、**策略**实时统计流量排行，搭配原生 macOS 应用图标，一眼揪出异常耗流进程。
- **菜单栏实时监控**：Retina 矢量托盘图标叠加 `R / G / D` 模式角标，可选显示双行 `KB/s` / `MB/s` 实时速率；点击菜单栏中任意活跃进程即可直达该进程的连接详情。

### 独立 Vela Dashboard（`⌘⇧D`）
- **专属应用与 Dock 图标**：以独立进程和专属 Dock 图标（`Vela Dashboard`）运行，不与主窗口绑定生命周期，适合常驻副屏或置顶在 IDE 旁实时抓看请求。
- **15 列自由开关与拖拽排序**：可通过顶部自定义列按钮或右键表头自由勾选列（支持**出站节点 Outbound**、**规则匹配内容 Rule Payload**、**总流量 Total**、**入站方式 Inbound**、**目标 IP**、**来源地址**等），并支持直接拖拽表头任意列调整顺序与自动记忆。
- **应用层协议识别与结构化筛选**：自动识别并高亮展示 **HTTPS**、**HTTP**、**QUIC**、**DNS**、**TCP**、**UDP** 彩色标签；支持 `host:`、`process:`、`rule:`、`policy:` 结构化检索与一键暂停抓流。
- **连接深度检视器**：完整查看起止时间、持续时长、来源与目标端点、入站类型、策略链路与命中规则，支持断开连接、复制地址以及一键生成规则草稿。

### 网络接管与环境自动化
- **系统代理与绕过管理**：一键接管系统 HTTP / HTTPS / SOCKS5 流量并在退出时自动还原；支持**系统代理守护**防止外部软件篡改，并支持自定义域名、通配符与局域网 CIDR 绕过列表。
- **增强模式（TUN）**：通过托管提权服务按需开启全局虚拟网卡接管，完整捕获终端命令行、系统服务以及不走系统代理的应用流量，无需以 root 运行界面。
- **网络环境自动化**：根据当前 Wi-Fi SSID、默认网关或活跃网络接口自动切换分流模式与接管状态。

### 规则分流引擎与策略测速（由 Mihomo 驱动）
- **Mihomo (Clash.Meta) 分流内核**：内置并托管 **Mihomo (Clash.Meta)** 负责流量识别、规则匹配与多策略分流，全面兼容标准 Mihomo 规则语法、Rule Providers 与 YAML 配置体系。
- **交互式规则测试（Rule Tester）**：输入任意域名或 IP 即可即时预览规则匹配顺序与最终命中的策略。
- **清爽规则管理**：按类型或关键词快速筛选生效规则、管理规则提供器，并支持导入、导出与清空自定义导入规则。
- **策略组与并发测速**：清晰查看各策略组与解析链路，支持按延迟排序、紧凑卡片视图以及单节点/全量并发延迟测试。

### 网络诊断与开发者工具
- **DNS 查询与缓存管理**：随时发起指定记录类型的 DNS 查询，一键刷新 FakeIP 与 DNS 解析缓存。
- **本地 Hosts 管理**：图形化编辑本地域名映射覆写，无需手动修改系统 `/etc/hosts`。
- **出口与连通性诊断**：一键检测当前出口 IP、ASN、归属地与常用端点可达性。
- **局域网设备调试**：一键开启带认证的局域网本地端点并生成二维码，方便手机、平板等测试设备接入分析流量。
- **实时日志**：支持流式查看、级别筛选、关键词检索与筛选日志导出。

### 配置管理、覆写与安全重载
- **内置多标签配置编辑器**：同屏编辑基础 YAML、全局/单配置 Merge 覆写及 JavaScript 覆写脚本，并实时预览合并后的最终生效配置。
- **校验前置与回滚保护**：每次保存均先经 Mihomo 内核校验；若存在语法或规则错误将定位到具体行列，同时保持上一次可用配置不受影响。
- **灵活导入与迁移**：支持导入本地 YAML、远程配置链接，以及只读迁移 Clash Verge Rev 现有配置与覆写（不修改原软件文件），并支持导出完整生效配置。

---

## 原生桌面体验

| 快捷键（macOS） | 功能 |
| --- | --- |
| `⌘K` | 打开命令面板（快速切页、切换模式与配置） |
| `⌘⇧D` | 打开 / 聚焦独立 **Vela Dashboard** |
| `⌘,` | 打开设置 |
| `⌘W` | 关闭当前窗口（Vela 继续常驻菜单栏 / 托盘运行） |

- **跨平台 Rust + GPUI 原生底座**：单一原生代码库，当前优先交付 macOS 体验并持续推进 Windows 平台完善。
- **双语与系统外观跟随**：支持浅色 / 深色主题自动跟随系统，以及英文 / 简体中文即时切换。
- **无感应用内更新**：后台静默检查更新并校核 SHA-256，重启后自动恢复此前的接管与窗口状态。

---

## 快速开始

1. 前往 [GitHub Releases](https://github.com/nick2781/vela/releases/latest) 下载对应架构的 macOS 安装包：
   - **Apple Silicon（M1 / M2 / M3 / M4）**：`Vela-<version>-macos-arm64.dmg`
   - **Intel Mac**：`Vela-<version>-macos-x64.dmg`
2. 打开 DMG 并将 **Vela** 拖入 **Applications（应用程序）**，启动后内置分流内核会自动就绪。
3. 在 **Profiles（配置）** 中导入本地 YAML 或远程配置，并在顶部栏或菜单栏开启 **System Proxy** 或 **Enhanced Mode** 即可开始捕获与分析流量。
4. 按下 `⌘⇧D` 打开 **Vela Dashboard** 进行深度实时请求分析。

---

## 开发与构建

- [架构与规格说明](docs/SPEC.md)
- [工程规范](AGENTS.md) · [实现说明](docs/IMPLEMENTATION.md)
- 运行离线 Mock 预览：`cargo run --locked -p vela-app -- --mock`
- 运行工作区检查：`cargo clippy --locked --workspace --all-targets -- -D warnings && cargo test --locked --workspace`
- 本地打包 macOS DMG：`bash scripts/package-macos.sh arm64`（或 `x86_64`）
