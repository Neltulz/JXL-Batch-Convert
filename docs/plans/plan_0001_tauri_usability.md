# plan_0001_tauri_usability.md

## Objective and limits

Make the Windows Tauri app usable for the normal Electron workflow: add images
or folders, arrange the queue, resize the workspace, choose supported settings,
convert, see progress/errors, pause/stop, and locate outputs.

Audit baseline: Neltulz/JXL-Batch-Convert, main commit
bc390da2018da49658e09454a0153174fa0544a0 (v0.2.15).
This is a source audit; runtime behavior has not been verified.
Full Electron feature parity remains unfinished. This pass repairs core use
and clearly marks unimplemented choices; it does not complete every port.

Use the current checkout and preserve unrelated work. Reconcile only the files
named here if they changed since the baseline. Keep _OLD_Electron_Version intact
as the behavior reference.

Budget rules:
- No builds, compilation, tests, new tests, type-check runs, dependency installs
  or upgrades, installers, benchmarks, GUI launches/control, or screenshots.
- One focused implementation pass, followed by one source/diff review.
- No framework changes, new drag libraries, broad refactors, repeated audits,
  new plans, or expansion of historical migration/security checklists.
- Preserve existing native path authorization, output verification and original
  protections. Never fake success, silently change encoding intent, or remove
  a guard merely to make an operation appear functional.

## 1. Fix external drag-and-drop first

Confirmed wiring defect:
- src-tauri/tauri.conf.json creates the standard main window with native drops on.
- src-tauri/src/lib.rs grants dropped paths only inside on_webview_event.
- The pinned tauri-runtime-wry 2.11.4 routes WindowContent drops through a
  synthesized WindowEvent::DragDrop, not WebviewEvent::DragDrop.
- FileQueue.svelte receives the frontend drop and calls dropPaths, but
  drop_intake.rs::consume requires the exact native grant. The mismatched Rust
  callback leaves this authorization missing.

Smallest repair:
- Register the grant on the correct main-window WindowEvent::DragDrop callback.
  Keep the main label check and existing DropState::grant/intake_dropped_paths.
- Keep dragDropEnabled=true. Preserve the current pointer-based internal queue
  sorting; do not switch external import to browser File.path or HTML5 DnD.
- Keep one intake per drop, exact native path authorization, file/folder support,
  visible intake errors, and listener cleanup.
- Retain physical-pixel-to-CSS hit testing in FileQueue.svelte. Do not rewrite
  coordinate handling without evidence; inspect it only if drops still miss
  the visible queue at the user's display scale/application zoom.

Primary files: src-tauri/src/lib.rs, src-tauri/src/drop_intake.rs,
src/renderer/src/components/FileQueue.svelte,
src/renderer/src/lib/tauri-bridge.ts and controller.svelte.ts.

## 2. Repair sidebar interaction without replacing the working design

Source finding: the audited resizer, sidebar wrappers, workspace layout and
styles match the included Electron code. A specific resize regression was not
established by source inspection.

Keep the investigation to this existing path:
Ready/inert -> rendered divider -> pointer capture -> draft size -> CSS size ->
commit -> persisted settings.

- Check initialization first. App.svelte makes the workspace inert until Ready.
  tauri-bridge.ts currently makes bootstrap depend on setZoom succeeding.
  Separate optional zoom failure from successful backend bootstrap/settings
  persistence and report it clearly. Never force Ready after backend failure.
- Respect existing responsive modes, measured in workspace CSS pixels:
  >=1320: two horizontal sidebar resizers;
  900-1319: upper queue resizes vertically, log resizes horizontally;
  <900: queue/log drawers, with no sidebar dividers.
- In the applicable mode, repair only a demonstrated broken handler, capture,
  size binding, hit area, clamp, or persistence connection. Preserve working
  keyboard resizing, cancellation, cleanup and central-panel accessibility.
- Do not blindly widen handles or rewrite the layout: the existing divider
  already has an expanded hit area.
- If the Ready workspace's resize failure cannot be located from source, finish
  the other repairs, identify the exact written runtime observation needed,
  and stop. Keep resizing marked unverified; do not invent a root cause.

Primary files: src/renderer/src/components/ResizableDivider.svelte,
ResizableLogPanel.svelte, files/ResizableFileQueue.svelte,
workspace/ConverterWorkspace.svelte; lib/resize/resizable.ts, size.ts,
lib/layout/workspace.ts, App.svelte and lib/tauri-bridge.ts.

## 3. Remove confirmed blockers to ordinary conversion

A. Show useful failures and recover controls.
- controller.svelte.ts::start discards string IPC errors. Preserve nonempty
  string errors and Error.message using the existing error-handling pattern.
- cancel sets cancelling before IPC and never clears it on rejection. Restore
  the stop controls if cancellation fails; retain the normal completion flow.
- Do not add a new logging/recovery framework.

B. Match visible settings to current Rust support.
- OutputSettings offers Overwrite and Rename old, but
  batch_service.rs::PngBatchSettings::from_global_mixed accepts only Skip and
  Rename new. Disable the unsupported choices with a short explanation.
- The shared batch validation also reaches pixel_conversion.rs::PngEncoding::new.
  It rejects progressive/noise, nonzero faster decoding/alpha distance,
  keepInvisible=false, non-auto group order/buffering, and output bit depths
  outside Auto/8/16. Align those controls with actual backend support;
  cjxl capability alone is insufficient.
- Surface incompatible saved/imported values before starting and offer a
  deliberate reset of the affected settings. Preserve supported values.
- Keep working conversion/settings paths. Do not implement the missing
  encoding options or output replacement policies in this pass.

C. Remove dead original-review actions.
- OriginalReview.svelte exposes Dismiss/Retry, but their bridge commands are
  unregistered. review_original currently implements only Move.
- Disable/hide unsupported review actions; retain Close review and supported
  receipt-authorized Move. Correct any retained archive wording: the supported
  protected-archive path retains the source.
- Keep automatic original handling separate from review actions. Do not remove
  a supported automatic path because its manual review counterpart is missing.
- Keep originals by default. Do not port Recycle, additional deletion/archive
  review actions, retry machinery or recovery cleanup in this pass.

Primary files: src/renderer/src/lib/controller.svelte.ts,
components/OutputSettings.svelte, EncodingSettings.svelte,
encoding/AdvancedEncoding.svelte, OriginalReview.svelte;
src-tauri/src/batch_adapter.rs, batch_service.rs, pixel_conversion.rs,
original_review_commands.rs, lib.rs and capabilities/default.json.

## 4. One finish-line review, then hand off

Read the changed code and diff once. Confirm:
- The native drop callback and exact-path intake authorization connect.
- Internal reorder and sidebar pointer handling remain separate from OS drops.
- Enabled controls correspond to implemented commands/accepted settings.
- Errors remain visible; ordinary failure does not leave controls stuck.
- Existing source/output protection remains intact.

Fix another issue only when it directly blocks this normal workflow.
Defer cosmetic polish, new formats, advanced encoding parity, output overwrite,
full original/recovery parity, installer work and speculative edge cases.

User-only Windows check after the user launches the updated app:
1. Drop images and one folder from Explorer/Directory Opus; files appear once.
   Reorder queue items internally. Use the normal display scale/app zoom.
2. Resize the applicable queue/log dividers; release, resize the window and
   restart once. Sizes persist, controls remain reachable, no stuck cursor.
3. Convert one JPEG and one PNG with supported defaults and Keep originals.
   Progress finishes, outputs are present, originals remain.
4. On a small batch, exercise Pause/Resume/Stop. Check that rejected starts
   display a useful reason and unsupported choices explain their limitation.

These are handoff steps, not authorization for agent-run tests or GUI access.
Report source-reviewed changes separately from runtime-unverified behavior.
Give a concise changed-file summary, remaining blockers and at most five
deferred items. Do not claim runtime success or complete Electron parity.
Stop after this handoff; do not restart an audit loop.

## Supporting source references

Repository source paths above are relative to the pinned audit commit.
Native event routing:
https://github.com/tauri-apps/tauri/blob/tauri-runtime-wry-v2.11.4/crates/tauri-runtime-wry/src/lib.rs#L4888-L4895

Tauri native drag/drop configuration:
https://v2.tauri.app/reference/config/#dragdropenabled