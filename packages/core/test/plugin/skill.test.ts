import { describe, expect } from "bun:test"
import { AppNodeBuilder } from "@supercode/core/effect/app-node-builder"
import { Config } from "@supercode/core/config"
import { Document, Info } from "@supercode/schema/config"
import { Effect, Layer, Stream } from "effect"
import { SkillPlugin } from "@supercode/core/plugin/skill"
import { AbsolutePath } from "@supercode/core/schema"
import { Skill } from "@supercode/core/skill"
import { testEffect } from "../lib/effect"
import { host } from "./host"

const it = testEffect(AppNodeBuilder.build(Skill.node))
const config = (plugins: Info["plugins"] = []) =>
  Layer.succeed(
    Config.Service,
    Config.Service.of({
      entries: () => Effect.succeed([new Document({ type: "document", info: new Info({ plugins }) })]),
      changes: () => Stream.never,
    }),
  )

describe("SkillPlugin.Plugin", () => {
  it.effect("registers built-in skills", () =>
    Effect.gen(function* () {
      const skill = yield* Skill.Service
      yield* SkillPlugin.Plugin.effect(
        host({
          app: { name: "test", version: "1.2.3", channel: "beta" },
          skill: {
            list: () => Effect.die("unused skill.list"),
            roots: () => Effect.die("unused skill.roots"),
            transform: skill.transform,
            reload: skill.reload,
          },
        }),
      ).pipe(Effect.provide(config()))
      const skills = yield* skill.list()
      const report = skills.find((item) => item.id === "report")

      expect(skills.map((item) => item.id)).not.toContain("supercode")
      expect(skills).toContainEqual(
        expect.objectContaining({
          id: "report",
          name: "Report",
          description: expect.stringContaining("supercode issue"),
        }),
      )
      expect(report?.content).toContain("- supercode version: 1.2.3")
      expect(report?.content).toContain("- install/channel: beta")
      expect(report?.scope).toBe("bundled")
    }),
  )

  it.effect("lets a user skill replace the bundled one with the same id", () =>
    Effect.gen(function* () {
      const skill = yield* Skill.Service
      yield* skill.transform((editor) => {
        editor.add(
          Skill.Info.make({
            id: Skill.ID.make("report"),
            name: Skill.Name.make("Report"),
            scope: "user",
            path: AbsolutePath.make("/home/report.md"),
            content: "mine",
          }),
        )
      })
      yield* SkillPlugin.Plugin.effect(
        host({
          app: { name: "test", version: "1.2.3", channel: "beta" },
          skill: {
            list: () => Effect.die("unused skill.list"),
            roots: () => Effect.die("unused skill.roots"),
            transform: skill.transform,
            reload: skill.reload,
          },
        }),
      ).pipe(Effect.provide(config()))
      expect((yield* skill.get(Skill.ID.make("report")))?.content).toBe("mine")
    }),
  )

  it.effect("reports canonical configured plugin sources with existing labels and ordering", () =>
    Effect.gen(function* () {
      const skill = yield* Skill.Service
      yield* SkillPlugin.Plugin.effect(
        host({
          skill: {
            list: () => Effect.die("unused skill.list"),
            roots: () => Effect.die("unused skill.roots"),
            transform: skill.transform,
            reload: skill.reload,
          },
        }),
      )
      const report = (yield* skill.list()).find((item) => item.id === "report")
      expect(report?.content).toContain("- Active plugins: -disabled, local.ts, package-plugin, package-plugin")
    }).pipe(
      Effect.provide(
        config(["package-plugin", "-disabled", "local.ts", { package: "package-plugin", options: { enabled: true } }]),
      ),
    ),
  )
})
