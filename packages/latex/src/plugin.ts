import { Plugin } from "@supercode/plugin/tui"
import { createLatexCodeBlockRenderer } from "./markdown.js"

export default Plugin.define({
  id: "supercode.latex",
  setup(context) {
    const render = createLatexCodeBlockRenderer(context.renderer, () => ({
      text: context.theme.text.base,
      subdued: context.theme.text.muted,
    }))
    context.markdown.registerCodeBlockRenderer("latex", render)
    context.markdown.registerCodeBlockRenderer("math", render)
  },
})
