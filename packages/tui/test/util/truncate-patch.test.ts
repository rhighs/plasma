import { expect, test } from "bun:test"
import { truncatePatch } from "../../src/util/diff"

const patch = `diff --git a/a.ts b/a.ts
--- a/a.ts
+++ b/a.ts
@@ -1,3 +1,3 @@ first
 one
-two
+TWO
@@ -10,4 +10,5 @@ second
 ten
-eleven
+ELEVEN
+extra
 twelve
\\ No newline at end of file
`

test("keeps a patch within the limit unchanged", () => {
  expect(truncatePatch(patch, 8)).toEqual({ patch, hidden: 0 })
})

test("cuts the hunk crossing the limit and rewrites its counts", () => {
  expect(truncatePatch(patch, 5)).toEqual({
    patch: `diff --git a/a.ts b/a.ts
--- a/a.ts
+++ b/a.ts
@@ -1,3 +1,3 @@ first
 one
-two
+TWO
@@ -10,2 +10,1 @@ second
 ten
-eleven
`,
    hidden: 3,
  })
})

test("drops whole hunks past the limit", () => {
  expect(truncatePatch(patch, 3)).toEqual({
    patch: `diff --git a/a.ts b/a.ts
--- a/a.ts
+++ b/a.ts
@@ -1,2 +1,2 @@ first
 one
-two
+TWO
`,
    hidden: 5,
  })
})
