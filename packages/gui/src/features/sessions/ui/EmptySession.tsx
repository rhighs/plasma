import { type ReactNode, useState, useSyncExternalStore } from "react"
import { ConnectProviderDialog } from "../../providers/ui/ConnectProviderDialog"
import { allModels, getModelSnapshot, hasLiveCatalog, subscribeModels } from "../model/models"
import { basename } from "../../../platform/tauri/fs"
import { projectKey } from "../../../shared/lib/paths"
import { looksLikeProject } from "../../projects/model/recents"
import { loadTabGroupLabels, resolveTabGroupLabel, subscribeTabGroupLabels } from "../../workspace/model/tabGroups"
import { useLockOverscroll } from "../../../shared/hooks/useLockOverscroll"

type Props = {
  cwd: string
  composer?: ReactNode
}

function useNoModels() {
  useSyncExternalStore(subscribeModels, getModelSnapshot, getModelSnapshot)
  return hasLiveCatalog("supercode") && allModels().length === 0
}

export function EmptySession({ cwd, composer }: Props) {
  const lockOverscroll = useLockOverscroll<HTMLDivElement>()
  const getProjectLabel = () =>
    looksLikeProject(cwd) ? resolveTabGroupLabel(projectKey(cwd), loadTabGroupLabels(), basename(cwd)) : null
  const project = useSyncExternalStore(subscribeTabGroupLabels, getProjectLabel, getProjectLabel)
  const noModels = useNoModels()
  const [connecting, setConnecting] = useState(false)
  const title = project ? `What should we work on in ${project}?` : "What should we work on?"

  return (
    <div ref={lockOverscroll} className="relative flex h-full min-h-0 overflow-y-auto overscroll-none">
      {composer ? (
        // Same box as the docked composer (max-w-4xl, p-1.5), so the input
        // keeps its width when the first message docks it.
        <div className="pointer-events-none relative z-10 mx-auto flex w-full max-w-4xl flex-1 flex-col justify-center px-1.5 py-12">
          <div className="pointer-events-auto mb-4 px-2.5">
            <h1 className="truncate text-lg text-content" title={project ? cwd : undefined}>
              {title}
            </h1>
            {noModels ? (
              <p className="mt-1 flex items-center gap-2 text-[13px] text-content/60">
                Connect a model provider to start
                <button
                  type="button"
                  onClick={() => setConnecting(true)}
                  className="rounded-md bg-content/10 px-2 py-1 text-[12px] text-content hover:bg-content/15"
                >
                  Connect provider
                </button>
              </p>
            ) : null}
          </div>

          <div className="pointer-events-auto w-full">{composer}</div>
        </div>
      ) : null}
      {connecting ? (
        <ConnectProviderDialog
          directory={cwd}
          onClose={() => setConnecting(false)}
          onConnected={() => setConnecting(false)}
        />
      ) : null}
    </div>
  )
}
