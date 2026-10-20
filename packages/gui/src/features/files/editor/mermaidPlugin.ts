import type { DiagramPlugin, MermaidConfig, MermaidInstance } from "@streamdown/mermaid"
import type Mermaid from "mermaid"

/** Loads mermaid (~730 KB) on first render instead of into the boot chunk. */
const BASE: MermaidConfig = {
  startOnLoad: false,
  theme: "default",
  securityLevel: "strict",
  fontFamily: "monospace",
  suppressErrorRendering: true,
}

export function createLazyMermaidPlugin(options: { config?: MermaidConfig } = {}): DiagramPlugin {
  let config: MermaidConfig = { ...BASE, ...options.config }
  let initialized = false
  let engine: Promise<typeof Mermaid> | null = null

  const load = () => (engine ??= import("mermaid").then((mod) => mod.default))

  const instance: MermaidInstance = {
    initialize(next: MermaidConfig) {
      config = { ...BASE, ...options.config, ...next }
      // The real plugin initializes eagerly; deferring it to `render` keeps
      // mermaid off the boot path without changing what gets applied.
      initialized = false
    },
    async render(id: string, source: string) {
      const mermaid = await load()
      if (!initialized) {
        mermaid.initialize(config)
        initialized = true
      }
      return mermaid.render(id, source)
    },
  }

  return {
    name: "mermaid",
    type: "diagram",
    language: "mermaid",
    getMermaid(next?: MermaidConfig) {
      if (next) instance.initialize(next)
      return instance
    },
  }
}
