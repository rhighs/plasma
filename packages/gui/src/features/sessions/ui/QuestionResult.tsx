import { MessageSquare } from "../../../shared/ui/icons"
import type { QuestionResult as Result } from "../model/userQuestion"

const LABEL: Record<Result["status"], string> = {
  answered: "Answered",
  skipped: "Skipped",
  cancelled: "Cancelled",
  expired: "Expired",
}

export function QuestionResult({ result, embedded }: { result: Result; embedded?: boolean }) {
  return (
    <div className={`${embedded ? "" : "px-4"} py-2`} data-question-result={result.status}>
      <div className="rounded-lg border border-content/10 bg-content/3 px-3 py-2">
        <div className="flex items-center gap-1.5 text-[11px] text-content/50">
          <MessageSquare className="size-3.5 shrink-0" strokeWidth={1.75} />
          <span>Questions</span>
          <span className="ml-auto">{LABEL[result.status]}</span>
        </div>
        <dl className="mt-1.5 flex flex-col gap-1.5">
          {result.items.map((item) => (
            <div key={item.prompt}>
              <dt className="text-[12px] text-content/55">{item.prompt}</dt>
              <dd className="text-[13px] text-content">
                {item.answers.length > 0 ? item.answers.join(", ") : <span className="text-content/40">No answer</span>}
              </dd>
            </div>
          ))}
        </dl>
      </div>
    </div>
  )
}
