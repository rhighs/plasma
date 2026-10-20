import { convertFileSrc, invoke } from "@tauri-apps/api/core"
import { open } from "@tauri-apps/plugin-dialog"
import { projectKey } from "../../../shared/lib/paths"
import {
  loadTabGroupLogos,
  notifyTabGroupLogosChanged,
  saveTabGroupLogo,
  tabGroupLogoDisplayRevision,
} from "../../workspace/model/tabGroups"

async function pickImageFile(directory: string): Promise<string | null> {
  const selected = await open({
    defaultPath: directory,
    multiple: false,
    directory: false,
    title: "Choose project logo",
    filters: [
      {
        name: "Images",
        extensions: ["png", "jpg", "jpeg", "gif", "webp", "svg"],
      },
    ],
  })
  if (typeof selected === "string" && selected) return selected
  return null
}

/** Stored logo file to delete, or `null` while another project still points at it. */
export function droppableLogoFile(logos: Record<string, string>, project: string, keep?: string): string | null {
  const previous = logos[project]
  if (!previous || previous === keep) return null
  const shared = Object.entries(logos).some(([key, path]) => key !== project && path === previous)
  return shared ? null : previous
}

async function forgetLogoFile(path: string | null): Promise<void> {
  if (!path) return
  await invoke("forget_logo_file", { path }).catch(() => undefined)
}

export async function pickAndSetProjectLogo(projectPath: string): Promise<string | null> {
  const sourcePath = await pickImageFile(projectPath)
  if (!sourcePath) return null
  const project = projectKey(projectPath)
  const logos = loadTabGroupLogos()
  const path = await invoke<string>("save_project_logo", {
    project,
    sourcePath,
  })
  await forgetLogoFile(droppableLogoFile(logos, project, path))
  saveTabGroupLogo(project, path)
  notifyTabGroupLogosChanged()
  return path
}

export async function clearProjectLogo(project: string): Promise<void> {
  const stale = droppableLogoFile(loadTabGroupLogos(), project)
  await invoke("remove_project_logo", { project })
  await forgetLogoFile(stale)
  saveTabGroupLogo(project, null)
  notifyTabGroupLogosChanged()
}

export function projectLogoSrc(path: string | null | undefined): string | null {
  if (!path) return null
  return `${convertFileSrc(path)}?v=${tabGroupLogoDisplayRevision()}`
}
