# Responsive converter workspace

ConverterWorkspace owns presentation layout only; AppController retains files, conversion state and settings. Changing layout remounts views without changing queued files, selected file, logs or conversion jobs.

| Workspace width | Layout                                                                                  |
| --------------- | --------------------------------------------------------------------------------------- |
| 1320 px or more | Resizable files sidebar on the left, settings in the center, resizable log on the right |
| 900–1319 px     | Resizable file panel above settings and the right-hand log                              |
| Below 900 px    | Settings fill the workspace; Files and Log buttons reveal modal drawers                 |

The file queue's title/actions are a fixed sibling above its scrolling cards in every mode. Only cards scroll. Sidebar widths and the top-panel height are separate saved settings: fileQueueWidth (default 360), logPanelWidth (default 400), and fileQueueHeight (default 220). Older settings receive defaults automatically. Dimensions clamp to available space without replacing saved preferred sizes. The shared sidebar size calculator reserves center space and accounts for the one-pixel dividers.

The existing ResizableDivider and resizable TypeScript helper provide dragging, keyboard resizing, bounds, commit/cancel and listener cleanup. Each divider draws one pixel but has a transparent pseudo-element extending five pixels either side, giving an 11-pixel hit target. This applies to the files sidebar's right edge, the stacked queue's bottom edge and the log sidebar's left edge.

Compact drawers use the shared native-dialog lifecycle with close buttons, Escape/backdrop dismissal and focus restoration. Native modal semantics keep underlying controls inert. Leaving compact mode closes open drawers. No global mouse/screen automation is involved.

The Electron minimum is 480×500 so compact mode is reachable. Settings fields wrap into fewer columns and conversion footer controls wrap on narrow windows. Layout tests cover breakpoint transitions, drawer reveal/close and focus return, queue-toolbar placement, sidebar/top-panel keyboard resizing, preferred-size clamping and backward-compatible settings.
