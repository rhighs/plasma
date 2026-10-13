import { describe, expect, test } from "bun:test"
import { OauthCallbackPage } from "../src/oauth/page"

describe("OauthCallbackPage", () => {
  test("escapes bootstrap options embedded in the inline script", () => {
    const html = OauthCallbackPage.bootstrap({
      provider: `xAI</script><script>alert("provider")</script>`,
      tokenPath: `/token</script><script>alert("path")</script>`,
    })

    expect(html.match(/<\/script>/g)).toHaveLength(1)
    expect(html).toContain(`xAI\\u003c/script>\\u003cscript>alert(\\\"provider\\\")\\u003c/script>`)
    expect(html).toContain(`/token\\u003c/script>\\u003cscript>alert(\\\"path\\\")\\u003c/script>`)
  })
})

describe("OauthCallbackPage styling", () => {
  const pages = [
    OauthCallbackPage.success({ provider: "xAI" }),
    OauthCallbackPage.error("invalid_grant", { provider: "xAI" }),
    OauthCallbackPage.bootstrap({ tokenPath: "/token" }),
  ]

  test("makes no external requests", () => {
    for (const html of pages) {
      expect(html).not.toMatch(/https?:\/\//)
      expect(html).not.toMatch(/<link|@import|url\(|@font-face|<img|src=/)
    }
  })

  test("uses the supercode palette with a light scheme and the › wordmark", () => {
    for (const html of pages) {
      expect(html).toContain("--sc-bg: #0b0c0e")
      expect(html).toContain("--sc-bg: #fafaf8")
      expect(html).toContain("--sc-accent: #3d5afe")
      expect(html).toContain("prefers-color-scheme: light")
      expect(html).toContain(`<span class="mark" aria-hidden="true">›</span> supercode`)
      expect(html).not.toContain("Supercode")
    }
  })

  test("shows one status line and a muted close hint", () => {
    const [ok, failed] = pages
    expect(ok).toContain("Authorization successful")
    expect(ok).toContain("supercode is now connected to xAI.")
    expect(ok).toContain("You can close this tab.")
    expect(failed).toContain("Authorization failed")
    expect(failed).toContain("invalid_grant")
    expect(failed).toContain("You can close this tab and try again from supercode.")
    expect(ok.match(/<h1/g)).toHaveLength(1)
  })
})
