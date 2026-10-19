export * as RepoSet from "./repo-set.js"

import { Schema } from "effect"
import { AbsolutePath, NonNegativeInt, optional } from "./schema.js"
import { Project } from "./project.js"

const Text = Schema.Trim.pipe(Schema.check(Schema.isNonEmpty()))

export const ID = Text.pipe(Schema.brand("RepoSet.ID"))
export type ID = typeof ID.Type

export const TaskID = Text.pipe(Schema.brand("RepoSet.TaskID"))
export type TaskID = typeof TaskID.Type

export const Member = Schema.Struct({
  projectID: Project.ID,
  branch: optional(Text),
}).annotate({ identifier: "RepoSet.Member" })
export interface Member extends Schema.Schema.Type<typeof Member> {}

export const Info = Schema.Struct({
  id: ID,
  name: Text,
  members: Schema.Array(Member),
  timeCreated: NonNegativeInt,
}).annotate({ identifier: "RepoSet.Info" })
export interface Info extends Schema.Schema.Type<typeof Info> {}

export const CreateInput = Schema.Struct({
  name: Text,
  members: Schema.Array(Member).check(Schema.isNonEmpty()),
}).annotate({ identifier: "RepoSet.CreateInput" })
export interface CreateInput extends Schema.Schema.Type<typeof CreateInput> {}

export const StartInput = Schema.Struct({
  setID: ID,
  name: optional(Text.check(Schema.isPattern(/^[A-Za-z0-9][A-Za-z0-9._-]*$/))),
  setup: optional(Schema.Boolean),
}).annotate({ identifier: "RepoSet.StartInput" })
export interface StartInput extends Schema.Schema.Type<typeof StartInput> {}

export const TaskMember = Schema.Struct({
  projectID: Project.ID,
  directory: AbsolutePath,
  branch: optional(Text),
}).annotate({ identifier: "RepoSet.TaskMember" })
export interface TaskMember extends Schema.Schema.Type<typeof TaskMember> {}

export const Task = Schema.Struct({
  id: TaskID,
  setID: ID,
  name: Text,
  members: Schema.Array(TaskMember),
  timeCreated: NonNegativeInt,
}).annotate({ identifier: "RepoSet.Task" })
export interface Task extends Schema.Schema.Type<typeof Task> {}
