import { Extension } from "@supercode/plugin/extension"

export async function listExtensions(root: string, host: string) {
  return (await Extension.list(root, host)).map(entry)
}

export async function changeExtension(root: string, host: string, id: string, fn: () => Promise<unknown>) {
  await fn()
  const found = (await listExtensions(root, host)).find((e) => e.id === id)
  if (!found) throw new Error(`Extension not found: ${id}`)
  return found
}

function entry(e: Extension.Entry) {
  return {
    id: e.manifest.id,
    name: e.manifest.name,
    version: e.manifest.version,
    ...(e.manifest.description === undefined ? {} : { description: e.manifest.description }),
    status: e.status,
    enabled: e.enabled,
    pinned: e.pinned,
    requested: e.manifest.permissions,
    grants: e.grants,
  }
}
