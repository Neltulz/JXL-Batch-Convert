# Renderer UI library

The library adds the reusable controls and interaction helpers needed for a desktop batch converter without changing its conversion workflows. It uses the existing Svelte 5 runes, typed props, snippets, CSS variables, menus and resize helpers. Components have no Electron, filesystem, conversion or settings-service dependencies.

## Audit and preservation

The application uses Electron with a sandboxed preload bridge, Svelte 5, TypeScript, electron-vite and Vite. `AppController` owns renderer application state and calls the existing typed `window.desktop` bridge. Main-process services own filesystem access, persistence and conversion processes. This work adds no IPC channels or alternative service architecture.

The existing feature components remain at their original paths and retain their public props and responsibilities:

- `TitleBar`, `ApplicationMenu` and `AboutDialog`.
- `FileQueue`, `ConversionLog`, `EncodingSettings` and `OutputSettings`.
- `ResizableLogPanel` and `ResizableDivider`.

The existing `components/menu/Menu`, `MenuItem` and `MenuBar` remain the canonical menu implementation. Their existing imports, required callbacks, radio-check behavior, recursive submenus, keyboard navigation, and square full-width items are preserved. Hover switching between menu-bar buttons waits 250 ms; recursive submenus retain a 500 ms opening delay. Optional icon snippets, shortcut strings and checkbox selection semantics were added. `MenuEntry.children` supplies submenus; `checked` with `selection: 'checkbox' | 'radio'` supplies checked items. These do not require separate implementations for every menu role.

Existing `lib/resize` pointer handling, keyboard handling, size calculations and cleanup remain canonical. The new library re-exports and composes them.

Application adoption includes shared Panel/Field/control components in EncodingSettings and OutputSettings; Button/IconButton/EmptyState in FileQueue; Dialog/Button inside AboutDialog; Alert banners and Button/ProgressBar in the main application footer. The feature components retain their existing props, controller callbacks, settings commit timing, preset logic, disabled conditions, queue selection and drag/drop behavior. Specialized titlebar buttons, log entries and persisted resize implementation remain in place. The file queue now uses three-line cards and feature-specific lazy thumbnails. Clear log now also clears the finished/stopped batch summary. Existing feature components were not renamed or moved.

## New components and organization

All paths below are relative to `src/renderer/src/components/ui/`. Each category has an `index.ts` for imports; there is no dependency on a third-party UI toolkit.

| Folder       | New components                                               | Responsibility                                                                           |
| ------------ | ------------------------------------------------------------ | ---------------------------------------------------------------------------------------- |
| `controls/`  | Button, IconButton, TextInput, NumberInput, Checkbox, Select | Native control semantics, bindings and consistent appearance                             |
| `layout/`    | Field, Panel, ScrollArea, Separator, SplitPane               | Labels/descriptions, grouping, scrolling and pane layout                                 |
| `feedback/`  | Badge, ProgressBar, Spinner, Alert, EmptyState               | Generic status and feedback presentation                                                 |
| `overlays/`  | Dialog, ConfirmDialog, Popover, Tooltip, Drawer              | Native dialog/popover presentation and lifecycle                                         |
| `menus/`     | MenuSeparator, DropdownMenu, ContextMenu                     | Adapters around the original menu primitives                                             |
| `behaviors/` | TypeScript helpers                                           | Dismissal layers, focus restoration, native overlay synchronization and context triggers |

That is 24 public Svelte components, supported by focused internal presentation helpers such as SelectOptions, InputFrame, InputActions and NumberStepper. `menus/index.ts` also re-exports the original Menu, MenuItem, MenuBar and types. `layout/index.ts` exports the original ResizableDivider as ResizeHandle, without another implementation. Existing paths remain valid.

Shared behavior relationships:

- DropdownMenu and ContextMenu render the same original Menu → MenuItem → recursive Menu tree used by MenuBar. All support disabled entries, icons, shortcut labels, separators and checked items.
- Native Popover and Tooltip reuse the menu's floating placement helper. Tooltip also reuses the existing hover-delay helper.
- DropdownMenu, ContextMenu, Popover and Tooltip share dismissal layers; only the top enabled layer handles outside clicks or Escape. Background layers defer to open native dialogs.
- Dialog and ConfirmDialog share native modal lifecycle and focus restoration. ConfirmDialog composes Dialog and Button.
- IconButton composes Button; Button composes Spinner for its busy state. Alert uses IconButton for optional dismissal.
- SplitPane composes ResizableDivider and existing size helpers; its second pane has a bindable pixel size.
- Keyboard selection/typeahead stay in the original menu navigation helper. Pointer dragging and resizing stay in the original resize behavior. There is no duplicated selection, dragging or resize framework.

## Using the library

Use category imports, for example:

```svelte
<script lang="ts">
  import { Button, NumberInput, Checkbox } from './components/ui/controls';
  import { Field } from './components/ui/layout';
  import { Dialog } from './components/ui/overlays';

  let effort = $state<number | undefined>(7);
  let selected = $state(false);
  let mixed = $state(true);
  let open = $state(false);
</script>

<Field label="Effort" hint="Choose 1–10">
  {#snippet children(attributes)}
    <NumberInput {...attributes} bind:value={effort} min={1} max={10} step={1} />
  {/snippet}
</Field>
<Checkbox label="Select files" bind:checked={selected} bind:indeterminate={mixed} />
<Button onclick={() => (open = true)}>Details</Button>
<Dialog bind:open title="Details"><p>Presentation supplied by the caller.</p></Dialog>
```

Field passes the control ID, `aria-describedby` and `aria-invalid` to its child snippet. Apply these to the actual input. Error text replaces hint text and is announced as an alert. Controls also accept native attributes and events, such as `required`, `disabled`, `min`, `max`, `step`, `oninput` and `onchange`. Native validity remains available; domain validation belongs in the feature/service layer.

TextInput supports `type="search"` as well as text/email/url/tel/password. NumberInput returns `undefined` for an empty/invalid numeric entry. Select binds string values and accepts typed options or an options/optgroups snippet. Checkbox binds both checked and indeterminate states. User changes clear its indeterminate state. `onvaluechange`/`oncheckedchange` callbacks are optional alternatives to bindings and describe user changes, not programmatic updates.

Select renders a custom select-only combobox/listbox in a native manual popover. Its hidden native select remains the source for option snippets, form data, required validation and existing native change callbacks. The visible trigger receives the control ID, label/descriptions and invalid/required ARIA attributes. Arrow keys, Home/End and typeahead move the active choice; Enter/Space commits; Escape cancels; Tab closes without trapping focus. Disabled options/groups are skipped. Option text and disabled ancestors are observed with cleanup. Popup width follows the trigger, flips above when space permits and uses shared floating placement/dismissal. Selection has a checkmark and accent stripe; option rows retain square, full-width edges. No backend calls are involved.

TextInput and NumberInput share InputFrame and icon-only InputActions. Both accept `resetValue`, `clearable` and `resettable`; defaults enable Clear and Reset for editable fields. Without `resetValue`, Reset uses the value captured on initial mount. Application settings supply explicit defaults from defaultSettings, so loading a saved effort of 10 still resets to 7. Read-only inputs omit mutating actions. NumberStepper uses native stepUp/stepDown for aligned numeric stepping, with a bounded one-unit fallback for `step="any"`. Clear/Reset/Step dispatch native input/change events so bindings and existing callbacks stay in sync. Numeric settings validate before persisting; an empty draft does not replace the last valid saved value. Native text/number keyboard editing remains available, and built-in number spinner/search-clear affordances are hidden to avoid duplication.

Quiet NumberInput actions use a top-layer flyout that opens on hover or keyboard focus. `flyoutPlacement` accepts `auto` (default), `right`, `left`, `top` or `bottom`. Automatic placement tries right, left, bottom, then top; an explicit preference tries that side and its opposite before the remaining sides. Placement follows scrolling and resizing, keeps the actions inside the viewport when space permits, and points the arrow toward the field. For example, `<NumberInput quiet flyoutPlacement="top" bind:value={effort} />` prefers the space above the field.

Button defaults to `type="button"`; set `type="submit"` when appropriate. It offers default/primary/danger/ghost variants, sm/md sizes, native attributes and a busy state that disables activation. IconButton requires an accessible label. Feature components manage asynchronous work and pass `busy`; buttons never invoke services themselves.

Dialogs expose `bind:open`, optional `bind:element`, footer snippets, dismissal control and close/cancel callbacks. Native `showModal()` supplies modal semantics and focus containment. Closing restores the opener where it still exists. ConfirmDialog reports confirm/cancel through callbacks; callers own any resulting domain action. Escape and the close button dismiss a dismissible dialog; clicking its backdrop does not dismiss it.

Popover has a labeled button trigger and a content snippet. It is nonmodal and does not trap focus; supply normal focusable content. Tooltip expects one focusable child and preserves any existing `aria-describedby`. It opens on focus or delayed hover and closes on blur, pointer leave or Escape. Both use native manual popovers and shared dismissal, rather than relying on a browser's automatic popover dismissal.

Menu definitions use the existing types:

```ts
const items: MenuEntry[] = [
  { kind: 'item', id: 'add', label: 'Add images', shortcut: 'Ctrl+O', action: onAdd },
  { kind: 'separator', id: 'separator' },
  {
    kind: 'item',
    id: 'option',
    label: 'Option',
    checked: enabled,
    selection: 'checkbox',
    action: onToggle
  },
  { kind: 'item', id: 'more', label: 'More', children: nestedItems }
];
```

An optional `icon` is a Svelte snippet. Callers own checked values and update them after actions. Shortcut matching supports Ctrl/Control, Meta/Cmd/Command, Alt, Shift and Mod/CmdOrCtrl, plus the key. MenuBar registers shortcuts for its definitions while mounted; popup adapters register theirs while open. Disabled entries/branches cannot activate. Shortcuts unsubscribe on destruction, close an open menu after activation and defer to native modals. Keep shortcut assignments unique within the active menu definitions.

SplitPane takes `first`/`second` snippets, `bind:secondSize` in pixels, `minFirst`/`minSecond`, an x/y axis, an accessible resize label and an optional commit callback. The parent must provide a definite available height for a vertical split. Arrow keys and pointer resizing use the existing helper; Escape cancels a pointer drag. Persistence belongs to callers. On containers smaller than the requested minimum sizes, minimum sizes take precedence; use a responsive parent layout or smaller minima where appropriate.

## Styling and accessibility

Load the application's existing `styles.css` once at the renderer entry. Components use its `--bg`, `--panel`, `--border`, `--text`, `--muted`, `--accent`, `--danger` and hover tokens, so they inherit dark/light/system themes. Styles are scoped to components. Inputs, checkboxes and progress retain native semantics; Select implements the select-only combobox keyboard pattern described above. Buttons have focus-visible outlines, disabled states and brighter hover states matching the application. Menu keyboard focus does not imply a hovered background. Control transitions respect reduced motion.

Spinner stops rotating for reduced motion. No new transition animations are introduced. ProgressBar requires a label and uses native progress; omit its value for indeterminate progress. Alert announces danger/warning statuses; quieter informational/success feedback uses a status role. Panel headings, ScrollArea labels and separators provide structural semantics. Callers remain responsible for meaningful labels, appropriate heading hierarchy and application-specific announcements.

## Development showcase and verification

The separate development page is `src/renderer/showcase.html`, with source in `src/renderer/src/showcase/`. When the project's Vite development server is already running, manually open its printed renderer origin followed by `/showcase.html`. It demonstrates the controls, nested/checked menus, native overlays, feedback, themes and resizable panes without a preload bridge. The normal application does not import it. Production builds have only `index.html` as their renderer entry, and showcase mounting is additionally gated by `import.meta.env.DEV`.

Run from the repository root using the project's isolated package manager:

```powershell
.\app\pnpm.ps1 check
.\app\pnpm.ps1 test
.\app\pnpm.ps1 lint:ui
.\app\pnpm.ps1 build
.\app\pnpm.ps1 verify:hmr
```

`test:ui` runs only the component suite. The existing terminal tests remain in the Node environment; UI tests use a separate Svelte/Happy DOM config. Happy DOM is an exact-pinned development dependency, with no runtime UI dependencies added. Component tests cover two-way bindings, disabled/busy controls, mixed checkboxes, labels, progress, keyboard resizing, recursive/checked menus, 500 ms submenu hover, shortcut cleanup/modal isolation, overlay dismissal/focus restoration and showcase composition. A source-boundary test rejects backend dependencies in generic UI code.

These tests operate on an in-memory DOM, without launching or controlling a browser/application window. Popover methods are stubbed because Happy DOM does not implement the native top layer. Real Chromium top-layer stacking, modal focus containment, pointer capture geometry and visual layout still need manual verification. No screenshots or screen access are required. The HMR check starts an isolated ephemeral localhost Vite server, edits a temporary Svelte probe, validates the update over WebSocket and removes the probe; it does not launch Electron.

Manual checks, when using the app/showcase: confirm dark/light contrast and visible keyboard focus; open menus with mouse and keyboard; verify delayed adjacent/submenu hover, Escape and focus return; check modal Tab containment; drag/keyboard-resize panes; verify popovers near viewport edges and reduced-motion behavior. Report any issue in writing.

## Deliberately deferred inventory

- ToggleButton, ButtonGroup, SplitButton, Switch, radio/group wrappers and SegmentedControl: current controls and checked menus cover the existing settings. Add specialized controls when a real interaction needs them.
- Slider/RangeSlider, MultiSelect and ComboBox: no current workflow needs continuous ranges or searchable multi-selection. Native Select and NumberInput cover the current settings.
- Separate SearchInput, SettingsField, Card and Collapsible wrappers: TextInput's search type, Field and Panel provide the useful foundation. Avoid synonymous components until there is additional behavior to encapsulate.
- MenuGroup/MenuSubmenu/MenuCheckboxItem/MenuRadioItem wrappers: the existing typed recursive menu model already expresses these roles. A wrapper is only warranted for a new composition requirement.
- AlertDialog and PromptDialog: Dialog/ConfirmDialog cover the immediate overlay needs. Add these when a concrete interaction defines validation and dismissal requirements.
- Toast/ToastHost: current conversion logs and banners already supply persistent feedback. There is no notification queue requirement yet.
- Tabs, Toolbar, StatusBar, Accordion and more navigation: current application structure works; introducing these would redesign it or add unused wrappers.
- List, ListItem, DataTable, VirtualList and Skeleton: retain the existing file cards and log rendering. Virtualization should follow measured performance needs and preserve queue selection semantics.
- FilePicker, FolderPicker, DropZone, FileQueue, LogViewer and ConversionProgress composites: working feature components/controller already own these workflows. Generic components must not acquire filesystem or IPC responsibilities.
- Full ImagePreview: deferred until a larger viewing workflow is needed. Small queue thumbnails are now implemented as feature components using catalog-ID IPC; generic UI still has no file access.

The library is an incremental foundation for these future needs, rather than a second application framework.

## Application adoption checks

Feature-level tests cover encoding presets and change callbacks, disabled settings, output-directory actions, individual queue removal, About dialog version/closing, and Clear log resetting both entries and completed/stopped summaries. Settings still commit on their original change events; generic controls do not persist settings or call IPC.

Panel accepts optional `bodyPadding` for layouts that already provide native fieldsets, allowing settings panels to preserve their existing content insets without nesting extra padding. Application-specific large conversion-button dimensions remain scoped in App.svelte. Styling previously owned by replaced native markup has been removed from the global stylesheet.

## Log sidebar persistence

Resize commits still update `Settings.logPanelWidth` through the existing typed settings IPC and durable main-process SettingsStore. A renderer-only localStorage cache (`jxl-batch-convert.log-panel-width`) records committed width synchronously before the asynchronous save. AppController reads it at construction and bootstrap, covering HMR remounts, reloads and renderer/browser restarts while a save is pending. Reset/import settings update the cache explicitly. Cache values must be finite and between 260 and 10000 pixels; unavailable/corrupt storage falls back to durable settings. Viewport clamping changes displayed width without replacing the preferred saved width. An unfinished drag is a draft; persistence happens on commit. The cache uses the application's own origin and adds no IPC methods or global package/environment changes.

## File cards and previews

`components/files/FileQueueCard.svelte` presents a thumbnail and three lines: filename; size/format/status; folder. There are no column headers. The selection button and remove action are siblings, so removal does not change selection accidentally. Full filenames and folders remain available as native titles; long text truncates to fit. The queue header stays above its independently scrolling list.

`FileThumbnail.svelte` loads near-visible cards using IntersectionObserver, disconnects on destruction and ignores late responses after removal. `lib/thumbnails.ts` is the renderer's typed adapter. Generic controls never call preview IPC. Thumbnail failure leaves a file-format placeholder and does not raise a conversion error or disable the file.

The explicit `getThumbnail(fileId)` bridge method accepts a UUID, resolves only catalog-authorized inputs and uses the existing main-frame sender validation. No caller-supplied filesystem path is accepted. Main-process ThumbnailService limits rendering to two concurrent jobs, caps outstanding requests at 64, coalesces duplicates and caches up to 128 previews. File size/mtime changes invalidate cached content; failed previews have a short cache lifetime. Closing the window aborts active rendering and resolves queued requests. Inputs larger than 1 GiB do not receive previews.

The separate preview pipeline uses an allowlisted input coder, first-frame/composite decoding, orientation correction and a maximum 192×192 PNG at 8-bit display precision. Native decoder resource limits, a 12-second process deadline and a 256 KiB output cap bound the work. Temporary preview directories are verified and removed. Source files and conversion settings/output are untouched. The existing `img-src data:` policy permits only returned PNG data URLs without adding file URLs or relaxing CSP. Detected PQ/HLG previews now receive an explicit SDR transform; see [HDR thumbnails](hdr-thumbnails.md). Conversion retains its existing high-bit-depth/HDR pipeline. Native-codec tests cover PNG, AVIF, JXL and TIFF preview dimensions and source preservation; additional tests cover authorization, concurrency, caching, lazy loading and card selection/removal.

## Responsive workspace

See [workspace layout](workspace-layout.md) for the left sidebar, stacked top-panel and compact drawer modes, saved dimensions, one-pixel dividers and wider invisible resize targets. The queue toolbar remains outside the scrolling cards.
