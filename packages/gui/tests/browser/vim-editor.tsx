import { StrictMode } from "react"
import { createRoot } from "react-dom/client"
import { CodeMirrorEditor } from "../../src/features/files/ui/FileEditor"
import "../../src/styles/index.css"

const doc = new URLSearchParams(location.search).get("doc") ?? "one two\n\tthree\nfour"

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <div className="flex h-full flex-col text-content">
      <CodeMirrorEditor
        path="/tmp/fixture.txt"
        commentPath="fixture.txt"
        value={doc}
        showDiff={false}
        gitOriginal={null}
        active
        formatOnSave={false}
        onDirtyChange={() => {}}
        onErrorCountChange={() => {}}
        canAutosave={() => true}
        onSave={async (content) => {
          document.getElementById("saved")!.textContent = content
        }}
      />
    </div>
  </StrictMode>,
)
