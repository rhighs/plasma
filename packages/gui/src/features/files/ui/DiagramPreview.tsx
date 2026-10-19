import { useEffect, useState } from "react"
import { useColorScheme } from "../../../shared/hooks/useColorScheme"
import { requestAddToChat } from "../../sessions/model/quoteDraft"
import { SketchDialog } from "../../sessions/ui/SketchDialog"
import { diagramAskText, diagramSketchText, renderDiagram } from "../model/diagram"

type Props = {
  source: string
  relPath: string
}

const btn = "rounded-md border border-content/15 px-2.5 py-1 text-[12px] text-content hover:bg-content/10"

export function DiagramPreview({ source, relPath }: Props) {
  const scheme = useColorScheme()
  const [svg, setSvg] = useState<string | null>(null)
  const [err, setErr] = useState<string | null>(null)
  const [sketching, setSketching] = useState(false)

  useEffect(() => {
    let stale = false
    void renderDiagram(source, scheme === "light" ? "light" : "dark").then((res) => {
      if (stale) return
      if (res.ok) {
        setSvg(res.svg)
        setErr(null)
        return
      }
      setErr(res.error)
      if (!source.trim()) setSvg(null)
    })
    return () => {
      stale = true
    }
  }, [source, scheme])

  return (
    <div className="flex h-full min-h-0 flex-col gap-2 p-3">
      <div className="flex shrink-0 items-center gap-1.5">
        <button
          type="button"
          className={btn}
          onClick={() => requestAddToChat(diagramAskText(relPath, source), "plain")}
        >
          Ask AI to edit
        </button>
        <button type="button" className={btn} onClick={() => setSketching(true)}>
          Sketch to diagram
        </button>
      </div>
      {err ? (
        <p role="alert" className="shrink-0 whitespace-pre-wrap font-mono text-[12px] text-red-400">
          {err}
        </p>
      ) : null}
      {svg ? (
        <div
          data-testid="diagram-render"
          className="min-h-0 flex-1 overflow-auto rounded-md border border-content/10 p-3"
          dangerouslySetInnerHTML={{ __html: svg }}
        />
      ) : null}
      {sketching ? (
        <SketchDialog
          onCancel={() => setSketching(false)}
          onSubmit={(file) => {
            requestAddToChat(diagramSketchText(relPath), "plain", [file])
            setSketching(false)
          }}
        />
      ) : null}
    </div>
  )
}
