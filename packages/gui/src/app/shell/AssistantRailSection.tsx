import {
  useEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { ImagePlus, MoreHorizontal, Plus, Trash2 } from "../../shared/ui/icons";
import { Popover, type PopoverAnchor } from "../../shared/ui/Popover";
import { Shimmer } from "../../shared/ui/Shimmer";
import { useAnimatedReorder } from "../../shared/hooks/useAnimatedReorder";
import { AssistantRailMascot } from "../../features/assistants/ui/AssistantRailMascot";
import { AssistantIntroCard } from "../../features/assistants/ui/AssistantIntro";
import { saveAssistantsEnabled } from "../../features/settings/model/settings";
import { ProjectBackgroundDialog } from "../../features/projects/ui/ProjectBackgroundDialog";
import { assistantBackgroundKey } from "../../features/assistants/model/assistantBackground";
import {
  ColorPicker,
  MascotPicker,
} from "../../features/assistants/ui/assistantPanelParts";
import {
  defaultAssistantName,
  findAssistant,
  listAssistants,
  ASSISTANT_STATUS_LABEL,
  nextAssistantLook,
  assistantLook,
  assistantProjectsPhrase,
  assistantsSnapshot,
  reorderAssistants,
  saveAssistantMascot,
  saveAssistantName,
  subscribeAssistants,
  updateAssistant,
  type AssistantState,
} from "../../features/assistants/model/assistant";

export type AssistantRailProps = {
  /** The Assistant open in the main area, if any. */
  activeId?: string;
  /** What each Assistant is doing, by Assistant id; missing reads as idle. */
  states: ReadonlyMap<string, AssistantState>;
  /** Replies each Assistant has that the user has not looked at yet, by Assistant id. */
  unseenCounts?: ReadonlyMap<string, number>;
  onOpen: (assistantId: string) => void;
  onCreate: () => void;
  onDelete: (assistantId: string) => void;
};

const IDLE: AssistantState = { status: "idle" };

/** An Assistant's unread count as its badge shows it. */
export function unreadBadge(count: number): string {
  return count > 99 ? "99+" : String(count);
}

export function unreadLabel(count: number): string {
  return count === 1 ? "1 new reply" : `${count} new replies`;
}

/**
 * The user's Assistants, above the projects. Each opens like a project does, but
 * into its conversation; none belongs to a project, so they get a section of
 * their own and the shaded mascot rather than a project's flat one.
 */
export function AssistantRailSection({
  activeId,
  states,
  unseenCounts,
  onOpen,
  onCreate,
  onDelete,
}: AssistantRailProps) {
  const snapshot = useSyncExternalStore(subscribeAssistants, assistantsSnapshot);
  const assistants = useMemo(() => listAssistants(), [snapshot]);
  const ids = assistants.map((assistant) => assistant.id);
  const sortable = useAnimatedReorder(ids, reorderAssistants, "y");
  const [menu, setMenu] = useState<{ id: string; anchor: PopoverAnchor }>();
  const [background, setBackground] = useState<string>();
  const backgroundAssistant = background ? findAssistant(background) : undefined;

  // With no Assistant yet, the card stands in for the section.
  if (assistants.length === 0)
    return (
      <div className="mb-2 shrink-0" data-assistant-rail>
        <AssistantIntroCard
          look={nextAssistantLook(assistants)}
          onCreate={onCreate}
          onHide={() => saveAssistantsEnabled(false)}
        />
      </div>
    );

  return (
    <div className="mb-2 shrink-0" data-assistant-rail>
      <div className="flex items-center gap-1 px-3 pb-1.5 pt-1">
        <span className="min-w-0 flex-1 truncate px-1 text-xs leading-5 text-content/50">
          Assistants
        </span>
        <button
          type="button"
          title="New assistant"
          aria-label="New assistant"
          onClick={onCreate}
          className="grid size-5 shrink-0 place-items-center rounded-md text-content/50 hover:bg-content/8 hover:text-content"
        >
          <Plus className="size-3.5" strokeWidth={1.75} />
        </button>
      </div>
      <div className="flex flex-col gap-px px-2">
        {assistants.map((assistant) => {
          const look = assistantLook(assistant);
          const state = states.get(assistant.id) ?? IDLE;
          const selected = assistant.id === activeId;
          const unseen = selected ? 0 : (unseenCounts?.get(assistant.id) ?? 0);
          const projects = look.projects.length
            ? assistantProjectsPhrase(look.projects)
            : "No projects yet";
          const status =
            state.status === "idle"
              ? undefined
              : (state.activity ?? ASSISTANT_STATUS_LABEL[state.status]);
          return (
            <div
              key={assistant.id}
              ref={(el) => sortable.setItemRef(assistant.id, el)}
              data-selected={selected || undefined}
              data-assistant-status={state.status}
              className={`reorder-item project-reorder-item group relative flex h-8 cursor-default touch-none items-stretch rounded-md px-2 ${
                selected ? "bg-selection-strong text-content" : "opacity-65"
              }`}
              onPointerDown={(event) => {
                if (event.button !== 0) return;
                if (
                  (event.target as HTMLElement | null)?.closest(
                    "[data-no-drag]",
                  )
                )
                  return;
                sortable.onItemPointerDown(assistant.id, event);
              }}
              onClick={(event) => {
                if (
                  (event.target as HTMLElement | null)?.closest(
                    "[data-no-drag]",
                  )
                )
                  return;
                if (sortable.consumeClick()) return;
                onOpen(assistant.id);
              }}
              onContextMenu={(event) => {
                event.preventDefault();
                setMenu({
                  id: assistant.id,
                  anchor: { x: event.clientX, y: event.clientY },
                });
              }}
            >
              <button
                type="button"
                title={[look.name, projects, status].filter(Boolean).join("\n")}
                aria-label={[
                  look.name,
                  status ?? "idle",
                  unseen ? unreadLabel(unseen) : undefined,
                  projects,
                ]
                  .filter(Boolean)
                  .join(", ")}
                aria-current={selected ? "true" : undefined}
                className="flex min-w-0 flex-1 cursor-default items-center gap-2 text-left transition-[padding] duration-150 motion-reduce:transition-none group-hover:pr-6 group-has-[button:focus-visible]:pr-6"
              >
                <AssistantRailMascot
                  name={look.mascot}
                  color={look.color}
                  status={state.status}
                />
                {state.status === "working" ? (
                  <Shimmer
                    as="span"
                    duration={1.4}
                    className="min-w-0 flex-1 truncate text-sm font-medium leading-tight"
                  >
                    {look.name}
                  </Shimmer>
                ) : (
                  <span className="min-w-0 flex-1 truncate text-sm font-medium leading-tight">
                    {look.name}
                  </span>
                )}
                {unseen ? (
                  <span
                    aria-hidden
                    data-assistant-unread={unseen}
                    className="grid h-4 min-w-4 shrink-0 place-items-center rounded-full bg-accent px-1 text-[10px] font-medium tabular-nums leading-none text-white group-hover:hidden group-has-[button:focus-visible]:hidden"
                  >
                    {unreadBadge(unseen)}
                  </span>
                ) : null}
              </button>
              <button
                type="button"
                data-no-drag
                title="Assistant options"
                aria-label={`${look.name} options`}
                aria-haspopup="menu"
                onPointerDown={(event) => event.stopPropagation()}
                onClick={(event) => {
                  event.stopPropagation();
                  setMenu({ id: assistant.id, anchor: event.currentTarget });
                }}
                className="absolute right-1 top-1/2 hidden size-6 -translate-y-1/2 place-items-center rounded-md text-content/55 hover:bg-content/8 hover:text-content group-hover:grid group-has-[button:focus-visible]:grid"
              >
                <MoreHorizontal className="size-4" strokeWidth={1.75} />
              </button>
            </div>
          );
        })}
      </div>
      {menu ? (
        <AssistantMenu
          key={menu.id}
          assistantId={menu.id}
          anchor={menu.anchor}
          onBackground={() => {
            setMenu(undefined);
            setBackground(menu.id);
          }}
          onDelete={() => {
            setMenu(undefined);
            onDelete(menu.id);
          }}
          onClose={() => setMenu(undefined)}
        />
      ) : null}
      {backgroundAssistant ? (
        <ProjectBackgroundDialog
          project={assistantBackgroundKey(backgroundAssistant.id)}
          name={assistantLook(backgroundAssistant).name}
          locked
          onClose={() => setBackground(undefined)}
        />
      ) : null}
    </div>
  );
}

/**
 * Right-click menu for an Assistant, like a project's: its name, mascot and color
 * up top, edited in place, then the actions.
 */
function AssistantMenu({
  assistantId,
  anchor,
  onBackground,
  onDelete,
  onClose,
}: {
  assistantId: string;
  anchor: PopoverAnchor;
  onBackground: () => void;
  onDelete: () => void;
  onClose: () => void;
}) {
  useSyncExternalStore(subscribeAssistants, assistantsSnapshot);
  const assistant = findAssistant(assistantId);
  const input = useRef<HTMLInputElement>(null);
  const [name, setName] = useState(assistant?.name ?? "");

  useEffect(() => {
    input.current?.focus();
    input.current?.select();
  }, []);

  if (!assistant) return null;
  const look = assistantLook(assistant);
  const commitName = () => {
    const next = name.trim().slice(0, 40);
    if (next !== (findAssistant(assistantId)?.name ?? "")) saveAssistantName(assistantId, next);
  };

  return (
    <Popover
      anchor={anchor}
      side="right"
      align="start"
      gap={0}
      width={280}
      constrainHeight={false}
      onDismiss={() => {
        commitName();
        onClose();
      }}
      role="menu"
      aria-label="Assistant options"
      onContextMenu={(event) => event.preventDefault()}
      className="p-2"
    >
      <input
        ref={input}
        value={name}
        placeholder={defaultAssistantName(assistant.mascot)}
        maxLength={40}
        aria-label="Assistant name"
        onChange={(event) => setName(event.target.value)}
        onBlur={commitName}
        onKeyDown={(event) => {
          if (event.key !== "Enter") return;
          event.preventDefault();
          commitName();
          onClose();
        }}
        className="mb-2 w-full rounded-lg border border-content/10 bg-content/5 px-2.5 py-1.5 text-[13px] text-content outline-none ring-accent/40 placeholder:text-content/45 focus:ring-1"
      />
      <div className="mb-2 flex flex-col gap-2">
        <MascotPicker
          current={look.mascot}
          color={look.color}
          onPick={(mascot) => saveAssistantMascot(assistantId, mascot)}
        />
        <ColorPicker
          inline
          current={look.color}
          onPick={(color) => updateAssistant(assistantId, (assistant) => ({ ...assistant, color }))}
        />
      </div>
      <div role="separator" className="my-1 h-px bg-content/10" />
      <button
        type="button"
        role="menuitem"
        onClick={() => {
          commitName();
          onBackground();
        }}
        className="flex w-full items-center gap-2.5 rounded-lg px-2.5 py-1.5 text-left text-[13px] text-content/85 hover:bg-content/8"
      >
        <ImagePlus className="size-3.5 shrink-0" strokeWidth={1.75} />
        Background image
      </button>
      <button
        type="button"
        role="menuitem"
        onClick={onDelete}
        className="flex w-full items-center gap-2.5 rounded-lg px-2.5 py-1.5 text-left text-[13px] text-red-400 hover:bg-content/8"
      >
        <Trash2 className="size-3.5 shrink-0" strokeWidth={1.75} />
        Delete assistant…
      </button>
    </Popover>
  );
}
