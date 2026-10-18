import { describe, expect, it } from "vitest"
import type { FormField } from "@supercode/client"
import { providerFormAnswer } from "./supercodeProviders"

describe("provider authentication forms", () => {
  it("uses hidden defaults and strips answers that became inactive", () => {
    const fields: FormField[] = [
      { key: "audience", type: "string", hidden: true, default: "supercode" },
      {
        key: "deployment",
        type: "string",
        default: "public",
        options: [
          { value: "public", label: "Public" },
          { value: "enterprise", label: "Enterprise" },
        ],
      },
      { key: "host", type: "string", required: true, when: [{ key: "deployment", op: "eq", value: "enterprise" }] },
      { key: "dependent", type: "string", default: "hidden", when: [{ key: "host", op: "neq", value: "example.com" }] },
      { key: "docs", type: "external", url: "https://example.com" },
    ]
    expect(providerFormAnswer(fields, { host: "company.example", unused: "secret" })).toEqual({
      audience: "supercode",
      deployment: "public",
    })
    expect(providerFormAnswer(fields, { deployment: "enterprise", host: "company.example" })).toEqual({
      audience: "supercode",
      deployment: "enterprise",
      host: "company.example",
      dependent: "hidden",
    })
  })

  it("preserves false, zero and multiselect answers and evaluates their conditions", () => {
    const fields: FormField[] = [
      { key: "enabled", type: "boolean", default: true },
      { key: "count", type: "integer", default: 2 },
      { key: "scopes", type: "multiselect", options: [{ value: "models", label: "Models" }] },
      { key: "region", type: "string", default: "eu", when: [{ key: "scopes", op: "eq", value: "models" }] },
    ]
    expect(providerFormAnswer(fields, { enabled: false, count: 0, scopes: ["models"] })).toEqual({
      enabled: false,
      count: 0,
      scopes: ["models"],
      region: "eu",
    })
  })
})
