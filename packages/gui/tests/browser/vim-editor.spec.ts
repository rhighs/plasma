import { expect, test, type Page } from "@playwright/test"

async function open(page: Page, flags: { vim?: boolean; cursor?: string } = {}) {
  await page.addInitScript((f) => {
    if (f.vim) localStorage.setItem("supercode.editor-vim", "1")
    if (f.cursor) localStorage.setItem("supercode.editor-cursor", f.cursor)
  }, flags)
  await page.goto("/tests/browser/vim-editor.html")
  await page.locator(".cm-content").click()
}

const text = (page: Page) => page.locator(".cm-line").evaluateAll((els) => els.map((el) => el.textContent).join("\n"))

test("vim: modes, operators, undo, visual, tab and :w behave like vim", async ({ page }) => {
  await open(page, { vim: true })
  await page.keyboard.press("g")
  await page.keyboard.press("g")

  await page.keyboard.press("z")
  await page.keyboard.press("Tab")
  expect(await text(page)).toBe("one two\n\tthree\nfour")

  await page.keyboard.press("i")
  await page.keyboard.type("hi ")
  await page.keyboard.press("Escape")
  expect(await text(page)).toBe("hi one two\n\tthree\nfour")

  await page.keyboard.type("dd")
  expect(await text(page)).toBe("\tthree\nfour")
  await page.keyboard.press("u")
  expect(await text(page)).toBe("hi one two\n\tthree\nfour")
  await page.keyboard.press("Control+r")
  expect(await text(page)).toBe("\tthree\nfour")

  await page.keyboard.type("ved")
  expect(await text(page)).toBe("\nfour")

  await page.keyboard.type("/four")
  await page.keyboard.press("Enter")
  await page.keyboard.type("x")
  expect(await text(page)).toBe("\nour")

  await page.keyboard.type(":w")
  await page.keyboard.press("Enter")
  await expect(page.locator("#saved")).toHaveText("\nour")
})

test("vim: block cursor in normal and visual, bar in insert, aligned over a tab", async ({ page }) => {
  await open(page, { vim: true })
  await page.keyboard.type("gg")
  const fat = page.locator(".cm-fat-cursor.cm-cursor-primary")
  await expect(fat).toHaveCount(1)
  const w = await fat.evaluate((el) => el.getBoundingClientRect().width)
  expect(w).toBeGreaterThan(4)

  await page.keyboard.press("i")
  await expect(fat).toHaveCount(0)
  await expect(page.locator(".cm-cursor")).toHaveCount(1)
  await page.keyboard.press("Escape")

  await page.keyboard.type("j")
  await page.keyboard.type("0")
  const next = await page
    .locator(".cm-line")
    .nth(1)
    .evaluate((el) => {
      const node = el.firstChild as Text
      const r = document.createRange()
      r.setStart(node, 1)
      r.setEnd(node, 2)
      return r.getBoundingClientRect().left
    })
  await expect
    .poll(async () => Math.abs((await fat.evaluate((el) => el.getBoundingClientRect().right)) - next))
    .toBeLessThan(1.5)

  await page.keyboard.press("v")
  await expect(fat).toHaveCount(1)
})

test("explicit underline applies to normal and insert modes", async ({ page }) => {
  await open(page, { vim: true, cursor: "underline" })
  await page.keyboard.type("gg")
  const fat = page.locator(".cm-fat-cursor.cm-cursor-primary")
  await expect(fat).toHaveCSS("border-bottom-width", "2px")
  await page.keyboard.press("i")
  await expect(page.locator(".cm-cursor")).toHaveCSS("border-bottom-width", "2px")
  await expect(page.locator(".cm-cursor")).toHaveCSS("border-left-width", "0px")
})

test("block cursor works without vim and typing stays literal", async ({ page }) => {
  await open(page, { cursor: "block" })
  await page.locator(".cm-line").first().click()
  await page.keyboard.press("Home")
  await page.keyboard.type("x")
  expect(await text(page)).toBe("xone two\n\tthree\nfour")
  await expect(page.locator(".cm-fat-cursor")).toHaveCount(0)
  const w = await page.locator(".cm-cursor").evaluate((el) => el.getBoundingClientRect().width)
  expect(w).toBeGreaterThan(4)
})

test("default editor keeps the native bar cursor", async ({ page }) => {
  await open(page)
  await expect(page.locator(".cm-cursor")).toHaveCSS("border-left-width", "1px")
})

test("global shortcuts do not fire from the vim editor and Mod-s still saves", async ({ page }) => {
  await open(page, { vim: true })
  await page.keyboard.type("gg")
  await page.keyboard.press("ControlOrMeta+s")
  await expect(page.locator("#saved")).toHaveText("one two\n\tthree\nfour")
})
