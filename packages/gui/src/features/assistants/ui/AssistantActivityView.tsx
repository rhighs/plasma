import type { ComponentProps } from "react";
import { workSummaryLine } from "../../sessions/model/transcriptActivity";
import { AssistantActivityTrail } from "../../sessions/ui/AgentTranscript";

/** A selected turn's trail, in the order it happened. */
export function AssistantActivityView(
  trail: ComponentProps<typeof AssistantActivityTrail>,
) {
  // A settled turn sums up its work; a live one's steps speak for themselves.
  const summary = trail.live ? "" : workSummaryLine(trail.blocks);
  return (
    <>
      <p className="flex min-w-0 items-center gap-1.5 px-2 pb-3 pt-1 text-[11px] leading-4 text-content/45">
        <span
          aria-hidden
          className={`size-1.5 shrink-0 rounded-full ${
            trail.live
              ? "animate-pulse bg-[var(--assistant-color)]"
              : "bg-content/30"
          }`}
        />
        <span className="shrink-0 text-content/70">
          {trail.live ? "Working" : "Finished"}
        </span>
        {summary ? <span className="truncate">· {summary}</span> : null}
      </p>
      <div className="px-1 pb-2">
        <AssistantActivityTrail {...trail} />
      </div>
    </>
  );
}
