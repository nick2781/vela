import { defineConfig } from "astro/config";
import tailwindcss from "@tailwindcss/vite";
import nimbus, {
  defineConfig as defineNimbusConfig,
} from "@cloudflare/nimbus-docs";
import { tableScroll } from "@cloudflare/nimbus-docs/markdown";
import type { SidebarConfigItem } from "@cloudflare/nimbus-docs/types";
import { docsBase, docsSite } from "./pages-target.mjs";

const sidebarItems = [
  // ---- English (docs) ----
  {
    label: "Get Started",
    items: [
      "index",
      { label: "Quick Start", link: "/quick-start", badge: { text: "Start here", variant: "success" } },
    ],
  },
  {
    label: "Guides",
    items: [
      "guides/capture",
      "guides/rewrite",
      "guides/protobuf",
      { label: "Plugins & External Spec", link: "/guides/plugins", badge: { text: "Spec", variant: "info" } },
      "guides/routing",
    ],
  },
  {
    label: "Reference",
    items: [
      "reference/cli",
      "reference/architecture",
    ],
  },
  // ---- 中文 (zh-CN) ----
  {
    label: "开始使用",
    items: [
      { label: "概览", link: "/zh-CN/" },
      { label: "快速开始", link: "/zh-CN/quick-start", badge: { text: "从这里开始", variant: "success" } },
    ],
  },
  {
    label: "指南",
    items: [
      { label: "抓包与 MITM", link: "/zh-CN/guides/capture" },
      { label: "声明式 YAML 改写与 Mock", link: "/zh-CN/guides/rewrite" },
      { label: "Protobuf 与 gRPC 解码", link: "/zh-CN/guides/protobuf" },
      { label: "插件体系与外部插件规范", link: "/zh-CN/guides/plugins", badge: { text: "规范", variant: "info" } },
      { label: "策略分流、系统代理与 TUN", link: "/zh-CN/guides/routing" },
    ],
  },
  {
    label: "参考",
    items: [
      { label: "CLI 与 AI Agent 参考", link: "/zh-CN/reference/cli" },
      { label: "架构与 Runtime 设计", link: "/zh-CN/reference/architecture" },
    ],
  },
] satisfies SidebarConfigItem[];

const nimbusConfig = defineNimbusConfig({
  site: docsSite,
  title: "Vela",
  description:
    "Native macOS network traffic analyzer, HTTPS/gRPC/Protobuf MITM debugger, declarative YAML rewrite engine, and extensible plugin platform with full CLI and AI Agent parity.",
  locale: "en",
  github: "https://github.com/nick2781/vela",
  socialImageAlt: "Vela documentation preview",
  sidebar: {
    items: sidebarItems,
  },
});

export default defineConfig({
  output: "static",
  base: docsBase,
  vite: {
    plugins: [tailwindcss()],
  },
  prefetch: {
    prefetchAll: true,
    defaultStrategy: "hover",
  },
  integrations: [
    nimbus(nimbusConfig, {
      rules: {
        "nimbus/bare-url": "error",
        "nimbus/code-block-lang": "error",
        "nimbus/code-block-prompt-prefix": "error",
        "nimbus/description-required": "error",
        "nimbus/duplicate-heading-text": "error",
        "nimbus/emphasis-style": "error",
        "nimbus/frontmatter-shape": "error",
        "nimbus/heading-hierarchy": "error",
        "nimbus/heading-punctuation": "error",
        "nimbus/internal-link": "error",
        "nimbus/list-marker-style": "error",
        "nimbus/single-h1": "error",
      },
      markdown: {
        hastPlugins: [
          tableScroll(),
          {
            name: "vela:docs-image-base",
            element: {
              filter: ["img"],
              visit(node) {
                const src = node.properties.src;
                if (typeof src === "string" && src.startsWith("/assets/")) {
                  return { ...node, properties: { ...node.properties, src: `${docsBase}${src}` } };
                }
              },
            },
          },
        ],
      },
    }),
  ],
});
