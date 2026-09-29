import { DialogSelect, type DialogSelectRef } from "../ui/dialog-select"
import { useThemes } from "../context/theme"
import { useDialog } from "../ui/dialog"
import { onCleanup } from "solid-js"
import { themeLabel, themeNames } from "./settings/theme-row"

export function DialogThemeList() {
  const themes = useThemes()
  const options = themeNames(themes.all()).map((value) => ({
    title: themeLabel(value),
    value,
  }))
  const dialog = useDialog()
  let ref: DialogSelectRef<string>

  onCleanup(() => themes.preview(undefined))

  return (
    <DialogSelect
      title="Themes"
      options={options}
      current={themes.selected}
      onMove={(opt) => themes.preview(opt.value)}
      onSelect={(opt) => {
        themes.set(opt.value)
        dialog.clear()
      }}
      ref={(r) => {
        ref = r
      }}
      onFilter={(query) => themes.preview(query.length === 0 ? undefined : ref.filtered[0]?.value)}
    />
  )
}
