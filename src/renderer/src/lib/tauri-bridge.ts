import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import type { DesktopApi, ConversionEvent, SequencedConversionEvent } from "../../../shared/types";

// Tauri rejects commands that the Rust backend has not registered. Never emulate a
// successful filesystem operation in this adapter: safety checks belong in Rust.
function subscribe<T>(name: string, listener: (value: T) => void): () => void {
  let disposed = false;
  let unlisten: UnlistenFn | undefined;
  void listen<T>(name, ({ payload }) => {
    if (!disposed) listener(payload);
  })
    .then((cleanup) => {
      if (disposed) cleanup();
      else unlisten = cleanup;
    })
    .catch(() => {});
  return () => {
    disposed = true;
    unlisten?.();
  };
}

async function applyZoom(percent: number): Promise<void> {
  try { await getCurrentWebview().setZoom(percent / 100); }
  catch { window.dispatchEvent(new CustomEvent('jxl-zoom-error')); }
}

export function installTauriBridge(): void {
  const appWindow = getCurrentWindow();
  const api: DesktopApi = {
    previewElectronHistory: () => invoke('preview_electron_history'),
    importPreviewedElectronSettings: (token) => invoke('import_previewed_electron_settings', { token }),
    bootstrap: async () => {
      const initial =
        await invoke<Awaited<ReturnType<DesktopApi["bootstrap"]>>>("bootstrap");
      await applyZoom(initial.settings.zoomPercent);
      return initial;
    },
    copyDiagnostics: (request) => invoke("copy_diagnostics", { request }),
    saveSettings: async (settings) => {
      const saved = await invoke<
        Awaited<ReturnType<DesktopApi["saveSettings"]>>
      >("save_settings", { settings });
      await applyZoom(saved.zoomPercent);
      return saved;
    },
    resetSettings: async () => {
      const saved =
        await invoke<Awaited<ReturnType<DesktopApi["resetSettings"]>>>(
          "reset_settings",
        );
      await applyZoom(saved.zoomPercent);
      return saved;
    },
    importSettings: () => invoke("import_settings"),
    openSettings: () => invoke("open_settings"),
    openUserData: () => invoke("open_user_data"),
    openHelpLink: (destination) => invoke("open_help_link", { destination }),
    selectEncoder: () => invoke("select_encoder"),
    getEncoderCapabilities: () => invoke("encoder_capabilities"),
    selectOutputDirectory: () => invoke("select_output_directory"),
    authorizeOutputDirectory: (path) => invoke("authorize_output_directory", { path }),
    authorizeSelectedInputDirectory: (fileId) => invoke("authorize_selected_input_directory", { fileId }),
    selectFiles: () => invoke("select_files"),
    selectFolder: () => invoke("select_folder"),
    cancelIntake: () => invoke("cancel_intake"),
    addDroppedFiles: async () => {
      throw new Error("Use the native Tauri file-drop handler.");
    },
    addDroppedPaths: (paths) => invoke("intake_dropped_paths", { paths }),
    getThumbnail: (fileId) => invoke("thumbnail", { fileId }),
    getFileDetails: (fileId) => invoke("file_details", { fileId }),
    getPreviewDetails: (fileId) => invoke("preview_details", { fileId }),
    getColorPreviews: (request) => invoke("color_previews", { request }),
    getExrChannels: (fileId) => invoke("exr_channels", { fileId }),
    cancelColorPreviews: (fileId) =>
      invoke("cancel_color_previews", { fileId }),
    outputPublicationBlocked: () => invoke("output_publication_blocked"),
    restoreRendererSession: (request) => invoke("restore_renderer_session", { request }),
    startBatch: (request) => invoke("start_batch", { request }),
    cancelBatch: () => invoke("cancel_batch"),
    setBatchPaused: (paused) => invoke("pause_batch", { paused }),
    revealOutput: (fileId) => invoke("reveal_output", { fileId }),
    revealSavedOutput: (request) => invoke("reveal_saved_output", { request }),
    saveQueue: (request) => invoke("save_queue", { request }),
    loadQueue: () => invoke("load_queue"),
    listSavedForLater: () => invoke('list_saved_for_later'),
    saveForLater: (ids) => invoke('save_for_later', { ids }),
    saveQueuedForLater: (request) => invoke('save_queued_for_later', { request }),
    restoreSavedForLater: (ids, activeIds) => invoke('restore_saved_for_later', { ids, activeIds }),
    forgetSavedForLater: (ids) => invoke('forget_saved_for_later', { ids }),
    dismissOriginalReviews: (ids) =>
      invoke("dismiss_original_reviews", { ids }),
    retryOriginal: (id) => invoke('retry_original', { id }),
    retryOriginalMoves: (ids) => invoke('retry_original_moves', { ids }),
    cancelBackgroundMoves: (fileIds) => invoke('cancel_background_moves', { fileIds }),
    listRetryOriginals: () => invoke('list_retry_originals'),
    reviewOriginal: (id, action) => invoke("review_original", { id, action }),
    recoverQueue: (includeInterrupted, excludeIds) =>
      invoke("recover_queue", { includeInterrupted, excludeIds }),
    initializeRecoveryRegistry: (choice) => invoke("initialize_recovery_registry", { choice }),
    inspectRecoveryEntry: (id) => invoke("inspect_recovery_entry", { id }),
    reviewArchivedQueue: (id) => invoke("review_archived_queue", { id }),
    recoverArchivedQueue: (token, includeInterrupted, excludeIds) => invoke("recover_archived_queue", { token, includeInterrupted, excludeIds }),
    archiveQueue: () => invoke("archive_queue"),
    clearPreviousResults: () => invoke("clear_previous_results"),
    clearArchivedQueues: () => invoke("clear_archived_queues"),
    previewRecoveryCleanup: () => invoke("preview_recovery_cleanup"),
    commitRecoveryCleanup: (token) => invoke("commit_recovery_cleanup", { token }),
    exportResults: (entries) => invoke("export_results", { entries }),
    minimize: () => appWindow.minimize(),
    toggleMaximize: async () => {
      await appWindow.toggleMaximize();
      return { maximized: await appWindow.isMaximized() };
    },
    close: () => appWindow.close(),
    onWindowState: (listener) => {
      let disposed = false;
      let unlisten: UnlistenFn | undefined;
      void appWindow
        .onResized(async () => {
          const maximized = await appWindow.isMaximized();
          if (!disposed) listener({ maximized });
        })
        .then((cleanup) => {
          if (disposed) cleanup();
          else unlisten = cleanup;
        })
        .catch(() => {});
      return () => {
        disposed = true;
        unlisten?.();
      };
    },
    onConversion: (listener) =>
      subscribe<ConversionEvent>("conversion-event", listener),
    subscribeConversion: async (listener) =>
      listen<SequencedConversionEvent>("conversion-event", ({ payload }) => listener(payload)),
  };
  window.desktop = api;
}
