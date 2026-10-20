import type { HarnessId, ServerHarnessProvider } from "../../sessions/model/session"
import type { GitFileDiffKind, GitHistoryCommit } from "../../../platform/tauri/fs"
import { GitChangesPanel } from "./GitChangesPanel"

type Props = {
  cwd: string
  enabled: boolean
  textHarness?: HarnessId
  serverHarnessProvider?: ServerHarnessProvider
  selectedPath?: string
  selectedKind?: GitFileDiffKind
  selectedSha?: string
  onOpenFile: (path: string, kind: GitFileDiffKind) => void
  onOpenAllChanges: (kind: GitFileDiffKind) => void
  onOpenCommit: (commit: GitHistoryCommit) => void
}

export function SourceControl({
  cwd,
  enabled,
  textHarness,
  serverHarnessProvider,
  selectedPath,
  selectedKind,
  selectedSha,
  onOpenFile,
  onOpenAllChanges,
  onOpenCommit,
}: Props) {
  return (
    <div className="flex h-full min-h-0 flex-1 flex-col overflow-hidden">
      <GitChangesPanel
        key={cwd}
        cwd={cwd}
        enabled={enabled}
        textHarness={textHarness}
        serverHarnessProvider={serverHarnessProvider}
        selectedPath={selectedPath}
        selectedKind={selectedKind}
        selectedSha={selectedSha}
        onOpenFile={onOpenFile}
        onOpenAllChanges={onOpenAllChanges}
        onOpenCommit={onOpenCommit}
      />
    </div>
  )
}
