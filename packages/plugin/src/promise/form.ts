import type { FormApi } from "@supercode/client/promise/api"
import type { Form } from "@supercode/schema/form"

export type FormAskInput = Omit<Form.Info, "id"> & { readonly id?: Form.ID }

export type FormTerminalState = Exclude<Form.State, { readonly status: "pending" }>

export type FormDomain = FormApi & {
  /** Creates a form and blocks until the user answers or dismisses it. */
  readonly ask: (input: FormAskInput) => Promise<FormTerminalState>
}
