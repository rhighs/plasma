import { invoke } from "@tauri-apps/api/core"
import { beforeEach, describe, expect, it, vi } from "vitest"
import {
  clearInboxCache,
  githubRepo,
  githubPrDiff,
  githubRepositories,
  githubWorkItemComment,
  githubWorkItemDetails,
  githubWorkItemThread,
  listInboxItems,
  peekGithubWorkItemDetails,
  type GithubWorkItem,
} from "./githubTasks"

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }))

beforeEach(() => {
  clearInboxCache()
  vi.mocked(invoke).mockReset()
})

function workItem(repo: string, kind: "issue" | "pr"): GithubWorkItem {
  return {
    kind,
    number: 10,
    title: `${repo} item`,
    url: `https://github.com/${repo}/${kind === "pr" ? "pull" : "issues"}/10`,
    state: "open",
    updatedAt: "2026-09-16T08:00:00Z",
    labels: [],
    assignees: [],
    draft: false,
    repo,
  }
}

function deferred<T>() {
  let resolve: (value: T) => void = () => undefined
  let reject: (reason?: unknown) => void = () => undefined
  const promise = new Promise<T>((nextResolve, nextReject) => {
    resolve = nextResolve
    reject = nextReject
  })
  return { promise, reject, resolve }
}

describe("GitHub fork repositories", () => {
  it("caches the local repository and parent metadata", async () => {
    vi.mocked(invoke).mockResolvedValue(["maya/web", "acme/web"] as never)

    await expect(githubRepositories("/tmp/web")).resolves.toEqual(["maya/web", "acme/web"])
    await expect(githubRepositories("/tmp/web/")).resolves.toEqual(["maya/web", "acme/web"])

    expect(invoke).toHaveBeenCalledTimes(1)
    expect(invoke).toHaveBeenCalledWith("git_github_repositories", {
      cwd: "/tmp/web",
    })
  })

  it("shares normalized-path discovery and retries after rejection", async () => {
    const retry = deferred<string[]>()
    vi.mocked(invoke).mockImplementation((command) => {
      if (command !== "git_github_repositories") {
        throw new Error(`Unexpected command: ${command}`)
      }
      if (vi.mocked(invoke).mock.calls.length === 1) {
        return Promise.reject(new Error("offline")) as never
      }
      return retry.promise as never
    })

    await expect(githubRepositories("/tmp/web")).rejects.toThrow("offline")
    const first = githubRepositories("/tmp/web")
    const second = githubRepositories("/tmp/web/")
    expect(invoke).toHaveBeenCalledTimes(2)
    retry.resolve(["acme/web"])
    await expect(Promise.all([first, second])).resolves.toEqual([["acme/web"], ["acme/web"]])
    await expect(githubRepositories("/tmp/web")).resolves.toEqual(["acme/web"])
    expect(invoke).toHaveBeenCalledTimes(2)
  })

  it("releases an empty discovery so a later request can retry", async () => {
    vi.mocked(invoke)
      .mockResolvedValueOnce([] as never)
      .mockResolvedValueOnce(["acme/web"] as never)

    await expect(githubRepositories("/tmp/web")).rejects.toThrow("GitHub did not return a repository")
    await expect(githubRepositories("/tmp/web")).resolves.toEqual(["acme/web"])
    expect(invoke).toHaveBeenCalledTimes(2)
  })

  it("does not retain a resolved pre-reset repository while current discovery is pending", async () => {
    const oldRepo = deferred<string>()
    const currentRepositories = deferred<string[]>()
    const refreshedRepo = deferred<string>()
    vi.mocked(invoke).mockImplementation((command) => {
      if (command === "git_github_repositories") {
        return currentRepositories.promise as never
      }
      if (command !== "git_github_repo") {
        throw new Error(`Unexpected command: ${command}`)
      }
      if (vi.mocked(invoke).mock.calls.length === 1) return oldRepo.promise as never
      return refreshedRepo.promise as never
    })

    const stale = githubRepo("/tmp/web")
    clearInboxCache()
    const current = githubRepositories("/tmp/web/")
    oldRepo.resolve("stale/web")
    await expect(stale).resolves.toBe("stale/web")

    const refreshed = githubRepo("/tmp/web")
    refreshedRepo.resolve("current/web")
    await expect(refreshed).resolves.toBe("current/web")
    currentRepositories.resolve(["current/web"])
    await expect(current).resolves.toEqual(["current/web"])
    await expect(githubRepo("/tmp/web")).resolves.toBe("current/web")
    expect(invoke).toHaveBeenCalledTimes(3)
  })

  it("keeps a current request registered when a pre-reset request rejects", async () => {
    const oldRequest = deferred<string[]>()
    const currentRequest = deferred<string[]>()
    vi.mocked(invoke).mockImplementation((command) => {
      if (command !== "git_github_repositories") {
        throw new Error(`Unexpected command: ${command}`)
      }
      return (vi.mocked(invoke).mock.calls.length === 1 ? oldRequest.promise : currentRequest.promise) as never
    })

    const old = githubRepositories("/tmp/web")
    clearInboxCache()
    const current = githubRepositories("/tmp/web/")
    oldRequest.reject(new Error("offline"))
    await expect(old).rejects.toThrow("offline")
    const shared = githubRepositories("/tmp/web")
    expect(invoke).toHaveBeenCalledTimes(2)
    currentRequest.resolve(["acme/web"])
    await expect(Promise.all([current, shared])).resolves.toEqual([["acme/web"], ["acme/web"]])
    await expect(githubRepositories("/tmp/web")).resolves.toEqual(["acme/web"])
    expect(invoke).toHaveBeenCalledTimes(2)
  })

  it("fetches a shared parent once and keeps the preferred local checkout", async () => {
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      const input = args as Record<string, unknown> | undefined
      if (command === "git_github_repositories") {
        return (input?.cwd === "/tmp/fork-a" ? ["maya/web", "acme/web"] : ["lin/web", "ACME/web"]) as never
      }
      if (command === "git_github_work_items") {
        const repo = String(input?.repo ?? "")
        const kind = input?.kind as "issue" | "pr"
        return (repo.toLowerCase() === "acme/web" && kind === "issue" ? [workItem("acme/web", kind)] : []) as never
      }
      if (
        command === "linear_status" ||
        command === "jira_status" ||
        command === "gitlab_status" ||
        command === "azure_devops_status"
      ) {
        return { connected: false } as never
      }
      throw new Error(`Unexpected command: ${command}`)
    })

    const result = await listInboxItems([{ path: "/tmp/fork-a" }, { path: "/tmp/fork-b" }], {
      assignedToMe: false,
      state: "open",
      search: "",
    })

    expect(result.items).toHaveLength(1)
    expect(result.items[0]).toMatchObject({
      repo: "acme/web",
      projectPath: "/tmp/fork-a",
    })
    const listCalls = vi.mocked(invoke).mock.calls.filter(([command]) => command === "git_github_work_items")
    expect(listCalls).toHaveLength(6)
    expect(
      listCalls.filter(([, args]) => String((args as Record<string, unknown>).repo).toLowerCase() === "acme/web"),
    ).toHaveLength(2)
  })

  it("reports an error when repository discovery fails", async () => {
    vi.mocked(invoke).mockImplementation(async (command) => {
      if (command === "git_github_repositories") {
        throw new Error("not a GitHub repository")
      }
      if (
        command === "linear_status" ||
        command === "jira_status" ||
        command === "gitlab_status" ||
        command === "azure_devops_status"
      ) {
        return { connected: false } as never
      }
      throw new Error(`Unexpected command: ${command}`)
    })

    await expect(
      listInboxItems([{ path: "/tmp/local" }], {
        assignedToMe: false,
        state: "open",
        search: "",
      }),
    ).resolves.toEqual({
      items: [],
      errors: { github: "not a GitHub repository" },
    })
  })

  it("preserves the last list while GitHub is rate limited and refreshes it on recovery", async () => {
    let limited = false
    const projects = [{ path: "/tmp/web" }]
    const query = { assignedToMe: false, state: "open", search: "" } as const
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === "git_github_repositories") return ["acme/web"]
      if (command === "git_github_work_items") {
        if (limited) throw new Error("GraphQL: API rate limit already exceeded")
        return [workItem("acme/web", (args as { kind: "issue" | "pr" }).kind)]
      }
      return { connected: false }
    })
    const initial = await listInboxItems(projects, query)
    limited = true
    const stale = await listInboxItems(projects, query, { force: true })
    expect(stale.items).toEqual(initial.items)
    expect(stale.errors.github).toContain("rate limit")
    limited = false
    const recovered = await listInboxItems(projects, query, { force: true })
    expect(recovered.items).toEqual(initial.items)
    expect(recovered.errors).toEqual({})
  })
})

describe("repository-qualified GitHub item operations", () => {
  it("passes the repository through and isolates same-number caches", async () => {
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      const input = args as Record<string, unknown>
      if (command === "git_github_work_item_details") {
        return { body: String(input.repo), author: "octocat" } as never
      }
      if (command === "git_github_work_item_thread") {
        return {
          comments: [],
          commits: [],
          truncated: false,
          reviewDecision: "",
          baseRefName: "main",
          headRefName: "feature",
        } as never
      }
      if (command === "git_github_pr_diff") {
        return {
          additions: 1,
          deletions: 0,
          files: [],
          patch: "diff",
          truncated: false,
        } as never
      }
      if (command === "git_github_work_item_comment") {
        return "https://github.com/acme/web/issues/10#issuecomment-1" as never
      }
      throw new Error(`Unexpected command: ${command}`)
    })

    await githubWorkItemDetails("/tmp/web", "maya/web", "issue", 10)
    await githubWorkItemDetails("/tmp/web", "acme/web", "issue", 10)
    expect(peekGithubWorkItemDetails("maya/web", "issue", 10)?.body).toBe("maya/web")
    expect(peekGithubWorkItemDetails("acme/web", "issue", 10)?.body).toBe("acme/web")

    await githubWorkItemThread("/tmp/web", "acme/web", "pr", 10)
    await githubPrDiff("/tmp/web", "acme/web", 10)
    await githubWorkItemComment("/tmp/web", "acme/web", "issue", 10, "Looks good")

    expect(invoke).toHaveBeenCalledWith("git_github_work_item_thread", {
      cwd: "/tmp/web",
      repo: "acme/web",
      kind: "pr",
      number: 10,
    })
    expect(invoke).toHaveBeenCalledWith("git_github_pr_diff", {
      cwd: "/tmp/web",
      repo: "acme/web",
      number: 10,
      fullContext: false,
    })
    expect(invoke).toHaveBeenCalledWith("git_github_work_item_comment", {
      cwd: "/tmp/web",
      repo: "acme/web",
      kind: "issue",
      number: 10,
      body: "Looks good",
      inReplyTo: "",
    })
  })
})

describe("Inbox GitHub fan-out", () => {
  const counts = [1, 20, 40]
  const query = { assignedToMe: false, state: "open", search: "" } as const

  it.each(counts)("costs 2 work-item calls per repo and no discovery after warmup at %i repos", async (n) => {
    const projects = Array.from({ length: n }, (_, i) => ({ path: `/tmp/p${i}` }))
    vi.mocked(invoke).mockImplementation((async (cmd: string, args?: { cwd?: string; repo?: string }) => {
      if (cmd === "git_github_repositories") return [`acme/r${args?.cwd?.slice(6)}`]
      if (cmd === "git_github_work_items") return []
      return { connected: false }
    }) as never)

    await listInboxItems(projects, query, { force: true })
    const calls = (cmd: string) => vi.mocked(invoke).mock.calls.filter((c) => c[0] === cmd).length
    expect(calls("git_github_repositories")).toBe(n)
    expect(calls("git_github_work_items")).toBe(2 * n)

    await listInboxItems(projects, query)
    expect(calls("git_github_work_items")).toBe(2 * n)

    await listInboxItems(projects, query, { force: true })
    expect(calls("git_github_repositories")).toBe(n)
    expect(calls("git_github_work_items")).toBe(4 * n)
  })

  it("collapses projects sharing a repository into one fetch", async () => {
    const projects = Array.from({ length: 20 }, (_, i) => ({ path: `/tmp/wt${i}` }))
    vi.mocked(invoke).mockImplementation((async (cmd: string) => {
      if (cmd === "git_github_repositories") return ["acme/shared"]
      if (cmd === "git_github_work_items") return []
      return { connected: false }
    }) as never)
    await listInboxItems(projects, query, { force: true })
    expect(vi.mocked(invoke).mock.calls.filter((c) => c[0] === "git_github_work_items")).toHaveLength(2)
  })
})

describe("GitHub repo revalidation", () => {
  const query = { assignedToMe: false, state: "open", search: "" } as const
  const projects = [{ path: "/tmp/a" }, { path: "/tmp/b" }]

  function backend(opts: { probeFails?: () => boolean } = {}) {
    const etags: Record<string, string> = { "acme/a": "e1", "acme/b": "e1" }
    const calls = { probe: [] as string[], list: [] as string[] }
    vi.mocked(invoke).mockImplementation((async (command: string, args: Record<string, unknown>) => {
      if (command === "git_github_repositories") return [args.cwd === "/tmp/a" ? "acme/a" : "acme/b"]
      if (command === "git_github_repo_probe") {
        calls.probe.push(String(args.repo))
        if (opts.probeFails?.()) throw new Error("HTTP 403: API rate limit exceeded")
        const etag = etags[String(args.repo)]!
        return { changed: args.etag !== etag, etag }
      }
      if (command === "git_github_work_items") {
        calls.list.push(`${args.repo}:${args.kind}`)
        return [workItem(String(args.repo), args.kind as "issue" | "pr")]
      }
      return { connected: false }
    }) as never)
    return { etags, calls }
  }

  it("lists each repo once, then serves unchanged repos from cache and refetches only the moved one", async () => {
    const { etags, calls } = backend()
    await listInboxItems(projects, query, { force: true })
    expect(calls.list).toHaveLength(4)
    calls.list.length = 0
    const again = await listInboxItems(projects, query, { force: true })
    expect(calls.list).toEqual([])
    expect(again.items).toHaveLength(4)
    expect(calls.probe.filter((r) => r === "acme/a")).toHaveLength(2)
    etags["acme/b"] = "e2"
    await listInboxItems(projects, query, { force: true })
    expect(calls.list.sort()).toEqual(["acme/b:issue", "acme/b:pr"])
  })

  it("does not trust an etag until the item fetch succeeded", async () => {
    const { calls } = backend()
    let failList = true
    const inner = vi.mocked(invoke).getMockImplementation()!
    vi.mocked(invoke).mockImplementation((async (command: string, args: Record<string, unknown>) => {
      if (command === "git_github_work_items" && failList) throw new Error("boom")
      return inner(command, args as never)
    }) as never)
    const first = await listInboxItems([projects[0]!], query, { force: true })
    expect(first.errors.github).toBe("boom")
    failList = false
    const second = await listInboxItems([projects[0]!], query, { force: true })
    expect(second.items).toHaveLength(2)
    expect(calls.list.filter((c) => c.startsWith("acme/a"))).toHaveLength(2)
  })

  it("backs off probes after errors, serving the cached list, and recovers", async () => {
    vi.useFakeTimers()
    try {
      let fail = false
      const { calls } = backend({ probeFails: () => fail })
      await listInboxItems([projects[0]!], query, { force: true })
      fail = true
      await listInboxItems([projects[0]!], query, { force: true })
      const probesAfterFailure = calls.probe.length
      calls.list.length = 0
      for (let i = 0; i < 5; i++) {
        const res = await listInboxItems([projects[0]!], query, { force: true })
        expect(res.items).toHaveLength(2)
      }
      expect(calls.probe).toHaveLength(probesAfterFailure)
      expect(calls.list).toEqual([])
      fail = false
      vi.advanceTimersByTime(30_001)
      await listInboxItems([projects[0]!], query, { force: true })
      expect(calls.probe).toHaveLength(probesAfterFailure + 1)
    } finally {
      vi.useRealTimers()
    }
  })
})
