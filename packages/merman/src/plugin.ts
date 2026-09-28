import { Plugin } from "@supercode/plugin/tui"
import { createMermaidCodeBlockRenderer } from "./markdown.js"
import { resolveSupercodeDiagramPalette } from "./palette.js"

export default Plugin.define({
  id: "supercode.merman",
  setup(context) {
    context.markdown.registerCodeBlockRenderer(
      "mermaid",
      createMermaidCodeBlockRenderer(context.renderer, () => ({
        colors: resolveSupercodeDiagramPalette(context.theme, context.themeMode),
      })),
    )
  },
})
