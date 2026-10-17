import { projectKey, projectName } from "../../../shared/lib/paths";
import {
  loadTabGroupColors,
  loadTabGroupCustomColors,
  loadTabGroupLabels,
  loadTabGroupMascots,
  resolveTabGroupColor,
  resolveTabGroupLabel,
  resolveTabGroupMascot,
  TAB_GROUP_COLORS,
} from "../../workspace/model/tabGroups";
import {
  hasPendingApproval,
  type Block,
  type Session,
} from "../../sessions/model/session";
import {
  PROJECT_MASCOTS,
  projectMascot,
} from "../../projects/model/projectMascots";
import { removeAssistantBackground } from "./assistantBackground";

/** The project palette's colors, plus indigo for an Assistant's ninth preset. */
export const ASSISTANT_COLORS = [
  ...TAB_GROUP_COLORS.slice(1),
  "hsl(245 75% 65%)",
] as const;

/**
 * An Assistant is a long-lived agent of its own: a name, a mascot and a color, one
 * conversation, and the projects it works on. It is not tied to any one of
 * them; it lives on the rail beside the projects and can be given more.
 */
export type Assistant = {
  id: string;
  /** Its conversation; absent until it is first opened. */
  sessionId?: string;
  /** Replaces the mascot's own name. */
  name?: string;
  mascot: string;
  color: string;
  /** Project folders it works on, in the order they were added. */
  projects: string[];
  /** New sessions stay out of the project sidebar unless turned on. */
  showStartedSessionsInSidebar?: boolean;
  /** Files the sessions it starts into a sidebar folder named after it. */
  useSidebarFolders?: boolean;
  /** Superseded by SOUL.md; only read once, to seed it. */
  instructions?: string;
  /**
   * From when each project had its own Assistant: the project whose agent folder
   * it inherits. The folder moves under its id the first time it is read.
   */
  legacyProject?: string;
};

const ROSTER_KEY = "supercode:assistant-roster";
const ASSISTANTS_CHANGED = "supercode:assistants-changed";
export const HANDED_KEY = "supercode:assistant-handed";

/** Storage from when each project had one Assistant, keyed by project. */
const LEGACY_AGENTS_KEY = "supercode:assistants";
const LEGACY_PROFILES_KEY = "supercode:assistant-profiles";
/** And from before Assistants had their name. */
const LEGACY_KEYS: [string, string][] = [
  ["supercode:project-agents", LEGACY_AGENTS_KEY],
  ["supercode:project-agent-profiles", LEGACY_PROFILES_KEY],
  ["supercode:project-agent-handed", HANDED_KEY],
];

function readJson(key: string): unknown {
  try {
    const raw = localStorage.getItem(key);
    return raw ? (JSON.parse(raw) as unknown) : undefined;
  } catch {
    return undefined;
  }
}

function record(value: unknown): Record<string, unknown> {
  return value && typeof value === "object" && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : {};
}

let migrated = false;

/**
 * Turns each project's Assistant into one of its own that works on that project,
 * keeping its conversation, name and look. One never claimed is dropped.
 */
export function migrateLegacyAssistantStorage(): void {
  if (migrated) return;
  migrated = true;
  try {
    for (const [legacy, key] of LEGACY_KEYS) {
      const value = localStorage.getItem(legacy);
      if (value == null) continue;
      if (localStorage.getItem(key) == null) localStorage.setItem(key, value);
      localStorage.removeItem?.(legacy);
    }
    if (localStorage.getItem(ROSTER_KEY) != null) return;
    const agents = record(readJson(LEGACY_AGENTS_KEY));
    const profiles = record(readJson(LEGACY_PROFILES_KEY));
    const mascots = loadTabGroupMascots();
    const colors = loadTabGroupColors();
    const customColors = loadTabGroupCustomColors();
    const roster: Assistant[] = [];
    for (const project of new Set([
      ...Object.keys(agents),
      ...Object.keys(profiles),
    ])) {
      const sessionId = agents[project];
      const profile = record(profiles[project]);
      if (typeof sessionId !== "string" && profile.claim !== "claimed")
        continue;
      const seed = projectName(project);
      roster.push({
        id: newAssistantId(),
        ...(typeof sessionId === "string" ? { sessionId } : {}),
        ...(typeof profile.name === "string" && profile.name.trim()
          ? { name: profile.name }
          : {}),
        mascot: projectMascot(seed, resolveTabGroupMascot(project, mascots))
          .name,
        color: resolveTabGroupColor(project, colors, customColors, seed),
        projects: [project],
        ...(typeof profile.instructions === "string" &&
        profile.instructions.trim()
          ? { instructions: profile.instructions }
          : {}),
        legacyProject: project,
      });
    }
    localStorage.setItem(ROSTER_KEY, JSON.stringify(roster));
    localStorage.removeItem?.(LEGACY_AGENTS_KEY);
    localStorage.removeItem?.(LEGACY_PROFILES_KEY);
  } catch {
    // Storage unavailable: there is nothing to move either.
  }
}

function newAssistantId(): string {
  return typeof crypto !== "undefined" && "randomUUID" in crypto
    ? crypto.randomUUID()
    : `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;
}

function parseAssistant(value: unknown): Assistant | undefined {
  const entry = record(value);
  if (typeof entry.id !== "string" || !/^[A-Za-z0-9-]+$/.test(entry.id))
    return undefined;
  const text = (key: string) =>
    typeof entry[key] === "string" ? (entry[key] as string) : undefined;
  const sessionId = text("sessionId");
  const name = text("name");
  const instructions = text("instructions");
  const legacyProject = text("legacyProject");
  return {
    id: entry.id,
    ...(sessionId ? { sessionId } : {}),
    ...(name ? { name } : {}),
    mascot: text("mascot") ?? PROJECT_MASCOTS[0].name,
    color: text("color") ?? TAB_GROUP_COLORS[1],
    projects: Array.isArray(entry.projects)
      ? entry.projects.filter(
          (path): path is string => typeof path === "string" && !!path,
        )
      : [],
    ...(typeof entry.showStartedSessionsInSidebar === "boolean"
      ? { showStartedSessionsInSidebar: entry.showStartedSessionsInSidebar }
      : {}),
    ...(entry.useSidebarFolders === true ? { useSidebarFolders: true } : {}),
    ...(instructions ? { instructions } : {}),
    ...(legacyProject ? { legacyProject } : {}),
  };
}

/** Every Assistant, in the order the rail shows them. */
export function listAssistants(): Assistant[] {
  migrateLegacyAssistantStorage();
  const parsed = readJson(ROSTER_KEY);
  if (!Array.isArray(parsed)) return [];
  return parsed.flatMap((entry) => parseAssistant(entry) ?? []);
}

function saveRoster(roster: readonly Assistant[]): void {
  try {
    localStorage.setItem(ROSTER_KEY, JSON.stringify(roster));
  } catch {
    return;
  }
  window.dispatchEvent(new CustomEvent(ASSISTANTS_CHANGED));
}

export function findAssistant(id: string): Assistant | undefined {
  return listAssistants().find((assistant) => assistant.id === id);
}

/** The Assistant whose conversation this is. */
export function assistantForSession(sessionId: string): Assistant | undefined {
  return listAssistants().find((assistant) => assistant.sessionId === sessionId);
}

export function isAssistantSession(sessionId: string): boolean {
  return !!assistantForSession(sessionId);
}

/**
 * The mascot and color the next Assistant gets: ones the others are not using yet,
 * where any are left.
 */
export function nextAssistantLook(
  roster: readonly Pick<Assistant, "mascot" | "color">[] = listAssistants(),
): { mascot: string; color: string } {
  const mascots = new Set(roster.map((assistant) => assistant.mascot));
  const colors = new Set(roster.map((assistant) => assistant.color));
  const palette = ASSISTANT_COLORS;
  return {
    mascot: (
      PROJECT_MASCOTS.find((mascot) => !mascots.has(mascot.name)) ??
      PROJECT_MASCOTS[roster.length % PROJECT_MASCOTS.length]
    ).name,
    color:
      palette.find((color) => !colors.has(color)) ??
      palette[roster.length % palette.length],
  };
}

/** A new Assistant with the next look, starting with the projects given, if any. */
export function createAssistant(projects: readonly string[] = []): Assistant {
  const roster = listAssistants();
  const assistant: Assistant = {
    id: newAssistantId(),
    ...nextAssistantLook(roster),
    projects: uniqueProjects(projects),
  };
  saveRoster([...roster, assistant]);
  return assistant;
}

const OPEN_ASSISTANT_KEY = "supercode:open-assistant";

/** The Assistant whose conversation was open, so the next launch reopens it. */
export function loadOpenAssistant(): string | undefined {
  try {
    return localStorage.getItem(OPEN_ASSISTANT_KEY) ?? undefined;
  } catch {
    return undefined;
  }
}

export function saveOpenAssistant(assistantId: string | undefined): void {
  try {
    if (assistantId) localStorage.setItem(OPEN_ASSISTANT_KEY, assistantId);
    else localStorage.removeItem(OPEN_ASSISTANT_KEY);
  } catch {
    // The next launch opens the workspace instead; harmless.
  }
}

function uniqueProjects(paths: readonly string[]): string[] {
  const seen = new Set<string>();
  return paths.filter((path) => {
    const key = projectKey(path);
    if (seen.has(key)) return false;
    seen.add(key);
    return true;
  });
}

export function updateAssistant(
  id: string,
  change: (assistant: Assistant) => Assistant,
): Assistant | undefined {
  const roster = listAssistants();
  const index = roster.findIndex((assistant) => assistant.id === id);
  if (index < 0) return undefined;
  const next = change(roster[index]);
  if (!next.name?.trim()) delete next.name;
  if (!next.instructions?.trim()) delete next.instructions;
  next.projects = uniqueProjects(next.projects);
  roster[index] = next;
  saveRoster(roster);
  return next;
}

/** Forgets the Assistant and its background. Its folder of files stays on disk. */
export function removeAssistant(id: string): void {
  removeAssistantBackground(id);
  saveRoster(listAssistants().filter((assistant) => assistant.id !== id));
}

export function reorderAssistants(ids: readonly string[]): void {
  const roster = listAssistants();
  const order = new Map(ids.map((id, index) => [id, index]));
  saveRoster(
    [...roster].sort(
      (a, b) =>
        (order.get(a.id) ?? Number.MAX_SAFE_INTEGER) -
        (order.get(b.id) ?? Number.MAX_SAFE_INTEGER),
    ),
  );
}

export function saveAssistantSessionId(assistantId: string, sessionId: string): void {
  updateAssistant(assistantId, (assistant) => ({ ...assistant, sessionId }));
}

export function saveAssistantName(assistantId: string, name: string): void {
  updateAssistant(assistantId, (assistant) => ({ ...assistant, name }));
}

export function saveAssistantMascot(assistantId: string, mascot: string): void {
  updateAssistant(assistantId, (assistant) => ({ ...assistant, mascot }));
}

export function addAssistantProject(assistantId: string, path: string): void {
  updateAssistant(assistantId, (assistant) => ({
    ...assistant,
    projects: [...assistant.projects, path],
  }));
}

export function removeAssistantProject(assistantId: string, path: string): void {
  const key = projectKey(path);
  updateAssistant(assistantId, (assistant) => ({
    ...assistant,
    projects: assistant.projects.filter((project) => projectKey(project) !== key),
  }));
}

/** Whether the Assistant has been given this project. */
export function assistantWorksOn(assistant: Pick<Assistant, "projects">, path: string) {
  const key = projectKey(path);
  return assistant.projects.some((project) => projectKey(project) === key);
}

export function subscribeAssistants(onChange: () => void): () => void {
  window.addEventListener(ASSISTANTS_CHANGED, onChange);
  return () => window.removeEventListener(ASSISTANTS_CHANGED, onChange);
}

/**
 * Snapshot for `useSyncExternalStore`; stable while storage is unchanged.
 * Project labels are part of it, since an Assistant's look names its projects.
 */
export function assistantsSnapshot(): string {
  migrateLegacyAssistantStorage();
  try {
    return `${localStorage.getItem(ROSTER_KEY) ?? ""}|${JSON.stringify(
      loadTabGroupLabels(),
    )}`;
  } catch {
    return "";
  }
}

/** Mascots whose Assistant name is shorter than the mascot's. */
const ASSISTANT_NAME: Record<string, string> = { mushroom: "Shroom" };

/** The name an Assistant goes by until the user names it: "AssistantCrab", "AssistantShroom". */
export function defaultAssistantName(mascot: string): string {
  return `Assistant${ASSISTANT_NAME[mascot] ?? mascot.charAt(0).toUpperCase() + mascot.slice(1)}`;
}

/** One project an Assistant works on, as the rail labels it. */
export type AssistantProject = { path: string; name: string };

export type AssistantLook = {
  /** The user's name for it, or its default: "AssistantInvader", "AssistantGhost". */
  name: string;
  mascot: string;
  color: string;
  projects: AssistantProject[];
};

/** How an Assistant looks, and the projects it works on by their rail labels. */
export function assistantLook(assistant: Assistant): AssistantLook {
  const labels = loadTabGroupLabels();
  return {
    name: assistant.name?.trim() || defaultAssistantName(assistant.mascot),
    mascot: assistant.mascot,
    color: assistant.color,
    projects: assistant.projects.map((path) => ({
      path,
      name: resolveTabGroupLabel(projectKey(path), labels, projectName(path)),
    })),
  };
}

/** Its projects as a phrase: "app", "app and site", "app, site and api". */
export function assistantProjectsPhrase(projects: readonly AssistantProject[]): string {
  const names = projects.map((project) => project.name);
  if (names.length <= 1) return names[0] ?? "";
  return `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`;
}

/** Plain one-line take on a step's title, for the Assistant's status. */
function plainLine(text: string): string {
  return text
    .replace(/```[\s\S]*?```/g, " ")
    .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
    .replace(/^\s*(?:#{1,6}|>)\s*/gm, "")
    .replace(/[`*_]/g, "")
    .replace(/^\s*[-\d.]+\s+/gm, "")
    .replace(/\s+/g, " ")
    .trim();
}

/** What the agent is doing right now, as the Assistants roster shows it. */
export type AssistantStatus = "working" | "needs-you" | "idle";

export type AssistantState = {
  status: AssistantStatus;
  /** Short present-tense note while working or waiting. */
  activity?: string;
};

export const ASSISTANT_STATUS_LABEL: Record<AssistantStatus, string> = {
  working: "Working",
  "needs-you": "Needs you",
  idle: "Idle",
};

/** The agent's state, with the step it is on or the call it is waiting for. */
export function assistantState(
  session: Pick<
    Session,
    "blocks" | "busy" | "pendingQuestion" | "worktreeRemoved" | "usageLimit"
  >,
): AssistantState {
  const { blocks, pendingQuestion: question } = session;
  if (!session.worktreeRemoved && question) {
    return {
      status: "needs-you",
      activity: question.title?.trim() || question.questions[0]?.prompt.trim(),
    };
  }
  if (!session.worktreeRemoved && hasPendingApproval(blocks)) {
    const approval = latest(
      blocks,
      (block) => !!block.approval && !block.approval.decided,
    );
    return {
      status: "needs-you",
      activity: approval?.tool?.title
        ? `Approve ${plainLine(approval.tool.title)}`
        : "Waiting for approval",
    };
  }
  if (!session.worktreeRemoved && session.usageLimit) {
    return { status: "needs-you", activity: "Usage limit reached" };
  }
  if (!session.busy) return { status: "idle" };
  const last = blocks[blocks.length - 1];
  if (last?.role === "assistant" && !last.tool && last.streaming) {
    return { status: "working", activity: "Writing a reply" };
  }
  // Only a step from the current turn says what it is doing now.
  for (let i = blocks.length - 1; i >= 0; i--) {
    const block = blocks[i];
    if (block.role === "user") break;
    if (block.tool?.title) {
      return { status: "working", activity: plainLine(block.tool.title) };
    }
  }
  return { status: "working", activity: "Thinking" };
}

function latest(
  blocks: readonly Block[],
  match: (block: Block) => boolean,
): Block | undefined {
  for (let i = blocks.length - 1; i >= 0; i--) {
    if (match(blocks[i])) return blocks[i];
  }
  return undefined;
}
