import { expect, test } from "@playwright/test"

test("custom selects retain native keyboard, validation, and control semantics", async ({ page }, testInfo) => {
  await page.goto("/tests/browser/controls-cleanup.html")
  const select = page.getByRole("combobox", { name: /Fixture format/ })
  const menu = page.getByRole("listbox", { name: "Fixture format" })

  await select.focus()
  await page.keyboard.press("ArrowDown")
  await expect(menu).toBeVisible()
  await expect(menu).toBeFocused()
  await page.keyboard.press("End")
  await expect.poll(() => menu.evaluate((element) => element.scrollTop)).toBeGreaterThan(0)
  await page.keyboard.press("Space")
  await expect(select).toHaveAccessibleName(/Option 18/)
  await select.focus()
  await page.keyboard.press("ArrowDown")
  await expect(menu).toBeFocused()
  await page.keyboard.press("Home")
  await page.keyboard.press("Enter")
  await expect(select).toHaveAccessibleName(/Alpha/)

  await select.focus()
  await page.keyboard.press("ArrowDown")
  await expect(menu).toBeFocused()
  await page.keyboard.press("End")
  await page.keyboard.press("a")
  await expect(menu).toHaveAttribute(
    "aria-activedescendant",
    await menu.getByRole("option", { name: "Alpha" }).getAttribute("id"),
  )
  await page.keyboard.press("a")
  await expect(menu).toHaveAttribute(
    "aria-activedescendant",
    await menu.getByRole("option", { name: "Alpine" }).getAttribute("id"),
  )
  await page.waitForTimeout(550)
  await page.keyboard.press("a")
  await expect(menu).toHaveAttribute(
    "aria-activedescendant",
    await menu.getByRole("option", { name: "Alpha" }).getAttribute("id"),
  )
  await page.keyboard.press("Escape")
  await expect(menu).toHaveCount(0)
  await expect(select).toBeFocused()

  await select.focus()
  await page.keyboard.press("ArrowDown")
  await expect(menu).toBeFocused()
  await page.keyboard.press("Tab")
  await expect(page.getByRole("button", { name: "After select" })).toBeFocused()
  await page.getByRole("button", { name: "After select" }).focus()
  await page.keyboard.press("Shift+Tab")
  await page.keyboard.press("ArrowDown")
  await expect(menu).toBeFocused()
  await page.keyboard.press("Shift+Tab")
  await expect(page.getByRole("button", { name: "Before select" })).toBeFocused()

  const providerForm = page.getByRole("form", { name: "Provider form" })
  const requiredChoice = page.getByRole("combobox", { name: /Required choice/ })
  expect(await providerForm.evaluate((form) => (form as HTMLFormElement).checkValidity())).toBe(false)
  await providerForm.evaluate((form) => (form as HTMLFormElement).requestSubmit())
  await expect(page.getByLabel("Submit count")).toHaveText("0")
  await expect(requiredChoice).toBeFocused()
  await expect(requiredChoice).toHaveAttribute("aria-expanded", "true")
  await page.getByRole("option", { name: "Chosen" }).click()
  expect(await providerForm.evaluate((form) => (form as HTMLFormElement).checkValidity())).toBe(true)
  await providerForm.evaluate((form) => (form as HTMLFormElement).requestSubmit())
  await expect(page.getByLabel("Submit count")).toHaveText("1")
  expect(
    await page
      .getByRole("form", { name: "Disabled required form" })
      .evaluate((form) => (form as HTMLFormElement).checkValidity()),
  ).toBe(true)

  const region = page.getByLabel("Provider region", { exact: true })
  await expect(region).toHaveAttribute("type", "email")
  const regionSuggestions = page.getByRole("combobox", { name: /Suggestions for Provider region/ })
  await regionSuggestions.click()
  await page.getByRole("option", { name: "US East" }).click()
  await expect(region).toHaveValue("us-east@example.com")
  await region.fill("custom@example.com")
  await expect(region).toHaveValue("custom@example.com")
  const tags = page.getByRole("combobox", { name: /Provider tags/ })
  await tags.click()
  await page.getByRole("option", { name: /private/i }).click()
  await expect(tags).not.toHaveAccessibleName(/private/i)
  await page.getByLabel("Custom Provider tags").fill("private")
  await page.getByLabel("Custom Provider tags").press("Enter")
  await expect(tags).toHaveAccessibleName(/private/i)

  await expect(select).toHaveCSS("cursor", "pointer")
  await expect(page.getByRole("combobox", { name: /Disabled format/ })).toBeDisabled()
  await expect(page.getByRole("combobox", { name: /Disabled format/ })).toHaveCSS("cursor", "default")
  await expect(page.getByLabel("Editing")).toHaveCSS("cursor", "text")
  await expect(page.locator("[data-resize]")).toHaveCSS("cursor", "col-resize")
  await expect(page.getByRole("button", { name: "Aria disabled" }).locator("span")).toHaveCSS("cursor", "default")
  await expect(page.locator("[inert] button span")).toHaveCSS("cursor", "default")
  await expect(page.getByRole("button", { name: "Legend action" })).toHaveCSS("cursor", "pointer")
  await expect(page.getByRole("button", { name: "Disabled fieldset action" })).toHaveCSS("cursor", "default")
  await expect(page.getByText("Fixture summary")).toHaveCSS("cursor", "pointer")
  await expect(page.getByRole("button", { name: "Titlebar action" })).toHaveCSS("cursor", "pointer")
  await expect(page.getByRole("button", { name: "Titlebar action" })).toHaveCSS("app-region", "no-drag")
  await expect(page.locator("[data-grab]")).toHaveCSS("cursor", "grab")
  await page.locator("[data-grab]").hover()
  await page.mouse.down()
  await expect(page.locator("[data-grab]")).toHaveCSS("cursor", "grabbing")
  await page.mouse.up()
  await expect(page.getByLabel("Unstyled checkbox")).toHaveCSS("appearance", "none")
  await page.emulateMedia({ forcedColors: "active" })
  await expect(page.getByLabel("Fixture checkbox")).toHaveCSS("appearance", "auto")
  await expect(page.getByLabel("Unstyled checkbox")).toHaveCSS("appearance", "none")
  await page.emulateMedia({ forcedColors: "none" })

  await select.click()
  await expect(menu).toBeVisible()
  await page.screenshot({ path: testInfo.outputPath("light-menu.png") })
  await page.getByRole("button", { name: "Toggle theme" }).click()
  await expect(page.locator("html")).not.toHaveClass(/theme-light/)
  await select.click()
  await expect(menu).toBeVisible()
  await page.waitForFunction(() => {
    const menu = document.querySelector('[role="listbox"][aria-label="Fixture format"]')
    return (
      menu instanceof HTMLElement && menu.getBoundingClientRect().height > 0 && getComputedStyle(menu).opacity === "1"
    )
  })
  await page.screenshot({ path: testInfo.outputPath("dark-menu.png") })
})
