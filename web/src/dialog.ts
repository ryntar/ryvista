let pressed: EventTarget | null = null

/** Beside a dialog one clicks to close it. Not when the mouse was pressed in it, as with a text that is being selected. */
export const beside = {
  onPointerDown: (e: PointerEvent) => { pressed = e.target },
  onClick: (e: MouseEvent) => {
    const dialog = e.currentTarget as HTMLDialogElement
    if (e.target === dialog && pressed === dialog) dialog.close()
  },
}
