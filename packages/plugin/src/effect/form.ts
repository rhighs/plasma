import type { FormApi } from "@supercode/client/effect/api"
import type { Form } from "@supercode/schema/form"
import type { Effect } from "effect"

/**
 * Form failures surface as structural tagged values, so plugins can handle them
 * without importing Core. The tags mirror `Form.AlreadyExistsError`/`Form.InvalidFormError`.
 */
export type FormError =
  | { readonly _tag: "Form.AlreadyExistsError"; readonly id: Form.ID }
  | { readonly _tag: "Form.InvalidFormError"; readonly message: string }

export type FormAskInput = Omit<Form.Info, "id"> & { readonly id?: Form.ID }

export type FormTerminalState = Exclude<Form.State, { readonly status: "pending" }>

export type FormDomain = FormApi<FormError> & {
  /** Creates a form and blocks until the user answers or dismisses it. */
  readonly ask: (input: FormAskInput) => Effect.Effect<FormTerminalState, FormError>
}
