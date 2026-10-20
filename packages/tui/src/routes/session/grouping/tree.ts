export type GroupNode<Entry, Kind extends string> =
  | { readonly type: "entry"; readonly entry: Entry; readonly size: 1 }
  | {
      readonly type: "group"
      readonly kind: Kind
      readonly children: readonly GroupNode<Entry, Kind>[]
      /** Number of descendant leaves, independent of disclosure state. */
      readonly size: number
    }

/** Groups adjacent entries by nesting path; entries stay opaque and a [] path makes a standalone leaf. */
export function groupEntries<Entry, Kind extends string>(
  entries: readonly Entry[],
  path: (entry: Entry) => readonly Kind[],
): readonly GroupNode<Entry, Kind>[] {
  const result: BuildingNode<Entry, Kind>[] = []
  entries.forEach((entry) => {
    appendEntry(result, entry, path(entry))
  })
  return result
}

// Only freshly constructed nodes are writable; the published tree is readonly.
type BuildingNode<Entry, Kind extends string> =
  | { type: "entry"; entry: Entry; size: 1 }
  | { type: "group"; kind: Kind; children: BuildingNode<Entry, Kind>[]; size: number }

function appendEntry<Entry, Kind extends string>(
  nodes: BuildingNode<Entry, Kind>[],
  entry: Entry,
  path: readonly Kind[],
  depth = 0,
) {
  const kind = path[depth]
  if (kind === undefined) {
    nodes.push({ type: "entry", entry, size: 1 })
    return
  }
  const previous = nodes.at(-1)
  if (previous?.type === "group" && previous.kind === kind) {
    previous.size++
    appendEntry(previous.children, entry, path, depth + 1)
    return
  }
  const children: BuildingNode<Entry, Kind>[] = []
  appendEntry(children, entry, path, depth + 1)
  nodes.push({ type: "group", kind, children, size: 1 })
}

/**
 * Concatenates disjoint chunks, merging groups at the seam. Callers reconcile overlapping IDs first;
 * equal payloads are kept, never deduplicated here.
 */
export function mergeGroups<Entry, Kind extends string>(
  left: readonly GroupNode<Entry, Kind>[],
  right: readonly GroupNode<Entry, Kind>[],
): readonly GroupNode<Entry, Kind>[] {
  if (!left.length) return right
  if (!right.length) return left
  const a = left[left.length - 1]
  const b = right[0]
  if (a.type !== "group" || b.type !== "group" || a.kind !== b.kind) return [...left, ...right]
  return [
    ...left.slice(0, -1),
    {
      type: "group",
      kind: a.kind,
      size: a.size + b.size,
      children: mergeGroups(a.children, b.children),
    },
    ...right.slice(1),
  ]
}

/** Splits at a depth-first leaf offset; group headers count as zero and halves can be seam-merged again. */
export function splitGroups<Entry, Kind extends string>(
  nodes: readonly GroupNode<Entry, Kind>[],
  count: number,
): readonly [readonly GroupNode<Entry, Kind>[], readonly GroupNode<Entry, Kind>[]] {
  if (!Number.isInteger(count) || count < 0) throw new RangeError("Group split requires a non-negative integer")
  if (count === 0) return [[], nodes]
  let offset = 0
  for (const [index, node] of nodes.entries()) {
    const end = offset + node.size
    if (count === end) return [nodes.slice(0, index + 1), nodes.slice(index + 1)]
    if (count < end) {
      if (node.type !== "group") throw new RangeError("Cannot split inside an entry")
      const size = count - offset
      const [left, right] = splitGroups(node.children, size)
      return [
        [...nodes.slice(0, index), { ...node, children: left, size }],
        [{ ...node, children: right, size: node.size - size }, ...nodes.slice(index + 1)],
      ]
    }
    offset = end
  }
  throw new RangeError("Group split exceeds entry count")
}
