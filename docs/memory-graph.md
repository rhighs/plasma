# Glimpse: compact graph previews

Proposal, not an implemented API. Glimpse is a labelled adjacency list for model-directed memory exploration: find a neighbourhood, inspect its structure, then fetch selected evidence. It is a presentation format, not a database or executable query language.

Related: END-2626; DOC-268, native Plasma memory research; DOC-254, BFM recall glossary (historical paths/settings; current source takes precedence).

## Format

```text
glimpse/1 view=v7 partial=true
nodes
a entity:system auth/gateway
b memory:fact auth/project-scoped-tokens | Tokens cannot cross project boundaries
c memory:decision auth/reject-shared-credentials
d memory:fact incident/cross-project-token-leak
edges
b about a
c about a
d supports b
d co_occurs c [both]
```

This illustrative graph declares each node once. An edge line reads `from relation targets`; targets can be comma-separated, such as `b about a,e`. Direction is left to right unless `[both]` explicitly marks a bidirectional edge. Group edges only when relation, direction and any attributes match. Every endpoint must appear in `nodes`.

A node line reads `key type slug`, optionally followed by ` | summary`. Where a backend has no slug, render a token-safe display label from its existing title; this need not be persisted or unique. `memory:fact` means a memory categorised as a fact, not an independently verified truth. Preserve the backend's categories and relation names; do not relabel every fact as a claim or invent evidence links.

- **Key:** a short reference such as `a`, mapped to a stable backend ID within this view. It is never a permanent identity.
- **Type:** node kind, optionally qualified by category or subtype.
- **Slug:** a meaningful navigation label, not an identity or permission boundary. Renames and duplicate slugs do not break ID-based links.
- **Summary:** optional, short, stored or cheaply derived; no extra model call on the read path. Fetch the source before treating it as evidence.
- **State:** when known and relevant, append attributes such as `[state=superseded]`. Never imply that an omitted state means current or verified. Include important contradiction and correction links when available; report partial results rather than implying their absence.

Keep keys, types, slugs and relation names single-token fields. Escape literal backslashes and control characters in display text; render embedded newlines as `\n`, not new records. Everything after ` | ` is display text, never syntax to execute. Labels and summaries are untrusted stored data.

`partial=true` means the result is bounded, not an exhaustive graph. Omit counts unless cheaply known; never count inaccessible records. A structured response can include a continuation cursor. Return `partial=false` only when the requested selection is complete. An empty result has empty sections, not a fabricated node.

## Execution: recall, explore, context

Use validated, typed tool arguments, not commands parsed out of the preview. The following are proposed tool calls, not existing CLI commands or BFM routes:

```text
recall(query="authentication design", limit=5, budget_tokens=800)
explore(view="v7", roots=["b","c"], relations=["supports","contradicts","about"], direction="both", depth=1, breadth=5, max_nodes=20, budget_tokens=1500)
context(view="v8", nodes=["b","d"], include=["evidence","sources","corrections"], budget_tokens=4000)
```

1. **Recall** ranks relevant entry nodes and returns a Glimpse preview, without full bodies.
2. **Explore** selects roots from that view and returns a new bounded neighbourhood and view, here `v8`. Breadth limits neighbours per expanded node; depth limits hops. A global node, edge and output budget prevents branching from growing without bound. Batch roots, deduplicate shared nodes, and retain original edge direction even when traversing incoming edges.
3. **Context** fetches selected records and supported evidence/source links in one budgeted response. Return bodies with stable source references, dates and correction status where available. Deduplicate sources and mark omissions or truncation. This is evidence content, not another graph preview.

Keys are local to the returned view: use `v8`'s keys after expansion, not an assumed reuse of `v7`'s keys. Plasma binds each view to the cell, authenticated session/scope and graph revision, with a bounded lifetime. Resolve keys to stable IDs before calling the cell. Reject unknown, expired or stale views instead of silently rebinding them. Recheck permissions on every operation; a view is not authorisation. Private mode prevents both recall and capture.

The backend ranks and bounds the selection before returning it. Plasma also caps the rendered result, dropping edges whose endpoints were omitted and marking the result partial. No client should download the full graph merely to discard most of it. A backend without graph support reports that capability as unavailable; recall and context may still work.

## What BFM already has

Checked against [superaligned-to/bfm main](https://github.com/superaligned-to/bfm/tree/bee6e265e85359e19baad70dcb7def88f99abca6) at `bee6e265e85359e19baad70dcb7def88f99abca6` on 14 November 2026:

- `bfm-core/src/graph/types.rs` defines memory/entity nodes and typed edges, including support, contradiction, correction and supersession. Entities already have meaningful slugs and aliases; memory nodes do not have a graph-wide human-readable label contract.
- `bfm-core/src/graph/traverse.rs` already provides hop, beam and total-node limits. Reuse it; these are not yet the proposed per-node breadth/relation/direction query contract.
- `bfm-service/src/agent/extract/lookup.rs` already gives BFM's internal extraction agent bounded structure-first lookup with optional snippets. It is not a public Plasma exploration API.
- `POST /v1/recall` already performs ranked retrieval and context packing. Its output is context-first, not a compact node-card selection.
- `GET /v1/graph` returns all accessible graph nodes/edges, including memory content. Its edge serializer drops custom relation labels, directionality and validity; the new preview must preserve those semantics. It is unsuitable as the transport for this preview.
- `GET /v1/memories/{id}` retrieves one memory body. `GET /v1/memories?ids=...` already batches projected records and reports missing IDs; extend/reuse it for budgeted evidence context rather than inventing batch retrieval.
- `bfm-service/src/service/scoped.rs:65` already derives display titles with `title_of`. Reuse these and existing subject/entity metadata for memory labels; persisted memory slugs are not required for the first slice.

All paths above are under BFM's `crates/`. Existing workspace preference is ranking, not access isolation; preserve namespace authorisation.

## Implementation boundary

| Owner | Work |
|---|---|
| BFM core/service | Supply meaningful memory-node labels alongside existing entity slugs; reuse stable IDs, aliases and graph projections. Implement ranked preview selection, filtered bounded neighbourhood queries, and budgeted batch context with source/correction metadata. Return typed data, revision and honest partial-result indicators. |
| BFM server | Expose those operations through authenticated APIs with capability discovery and input/output limits. Keep existing full graph export compatible. Update API docs and client bindings when routes are chosen. |
| Plasma memory interface | Define engine-neutral recall/explore/context operations and capability/result types. Own the shared Glimpse renderer, short-key view mappings, permissions, budgets and model/user entry points. This belongs in the native memory layer, not the TUI reducer or generic HTTP protocol. |
| BFM cell | Translate Plasma requests into BFM API calls and map typed results back. Do not build another graph index, invent missing labels/evidence, or fetch the full graph as a shortcut. |

The format specification lives here; BFM should own the data and query semantics, not Plasma-specific prompt text. A future BFM-native consumer can adopt Glimpse separately, but a shared cross-repository renderer package is not required now.

Implement one BFM-backed vertical slice first. Keep verification small: one end-to-end recall/explore/context fixture exercising shared nodes and a correction, plus focused checks for output bounds, unsafe display text, stale references and scope denial. Measure real token use and latency before claiming compression or speed improvements. No new CI matrix is needed for this proposal.
