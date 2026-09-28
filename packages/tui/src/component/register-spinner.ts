import { getComponentCatalogue } from "@opentui/solid/components"
import { registerSpinner } from "opentui-spinner/solid"

export function registerSupercodeSpinner() {
  if (!getComponentCatalogue().spinner) registerSpinner()
}
