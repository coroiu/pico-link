// "Hide USB audio" strings (bead pico-link-dag6.6). Copy of record: `.planning/design/2026-12-16-usb-audio-hide-copy.md`
// with the copy-editor's changes applied.
export const USB_HIDE_COPY = {
  toggleLabel: "Hide USB audio when no headphones are connected",
  help: "Removes Pico Link from the computer's sound devices 30 seconds after the last headphones disconnect. It comes back when headphones connect. Works in Standard and Compatible.",
  statusHidden: "Hidden until headphones connect.",
  confirmTitle: "Hide USB audio when no headphones are connected?",
  confirmBody1: "The computer removes Pico Link as a sound device each time it hides.",
  confirmBody2: "A playing app may switch to the computer's speakers. Windows may play a sound.",
  confirmBody3: "This page reconnects by itself.",
  confirmGo: "Turn on",
  confirmCancel: "Cancel",
} as const;
