<script lang="ts">
  import { onMount } from 'svelte';
  import { getVersion } from '@tauri-apps/api/app';
  import { appModel as model, initializeAppModel, sessionCursor } from './lib/app-model';
  import TitleBar from './components/TitleBar.svelte';
  import ApplicationMenu from './components/ApplicationMenu.svelte';
  import ConverterWorkspace from './components/workspace/ConverterWorkspace.svelte';
  import { Button } from './components/ui/controls';
  import { Alert, ProgressBar } from './components/ui/feedback';
  import { bindZoomShortcuts } from './lib/zoom-shortcuts';
  import { restoreRendererSession } from './lib/restore-renderer-session';
  import { saveSessionQueue } from './lib/preferences/session-queue';
  import { noLagTooltip } from './components/ui/overlays/no-lag-tooltip';
  import BatchPreflightDialog from './components/BatchPreflightDialog.svelte';
  import SourceReviewHost from './components/files/SourceReviewHost.svelte';
  import ReadOnlyRecovery from './components/files/ReadOnlyRecovery.svelte';
  import ElectronHistoryPreview from './components/files/ElectronHistoryPreview.svelte';
  import { backendMigrationComplete } from './lib/migration-status';
  let sessionReady = $state(false);
  let sessionFailed = $state(false);
  let retrySession = $state.raw<() => void>(() => {});
  onMount(() => {
    const zoomError = () => { model.error = 'The saved zoom could not be applied. Other settings are available.'; };
    window.addEventListener('jxl-zoom-error', zoomError);
    void getVersion().then((version) => { model.info = { ...model.info, version }; }).catch(() => {});
    if (!backendMigrationComplete) { if (!model.ready) void model.initializeReadOnly(); return () => window.removeEventListener('jxl-zoom-error', zoomError); }
    let detach = () => {};
    retrySession = () => {
      detach();
      sessionReady = false;
      sessionFailed = false;
      model.sessionRestoring = true;
      detach = restoreRendererSession(model, initializeAppModel, sessionCursor,
        () => { model.sessionRestoring = false; sessionReady = true; if (model.error.startsWith('Could not restore the conversion session.')) model.error = ''; },
        () => { sessionFailed = true; if (!model.error) model.error = 'Could not restore the conversion session. Retry before starting or changing the queue.'; });
    };
    retrySession();
    const saveQueueBeforeReload = () => {
      if (sessionReady) saveSessionQueue(model.files.map((file) => file.id), model.selectedId);
    };
    window.addEventListener('beforeunload', saveQueueBeforeReload);
    const unbindZoom = bindZoomShortcuts(
      window,
      (direction) => model.stepZoom(direction),
      () => model.setZoom(100)
    );
    return () => {
      saveQueueBeforeReload();
      detach();
      window.removeEventListener('beforeunload', saveQueueBeforeReload);
      unbindZoom();
      window.removeEventListener('jxl-zoom-error', zoomError);
    };
  });
  $effect(() => {
    document.documentElement.dataset.theme = model.settings.theme;
    document.documentElement.dataset.density = model.settings.density;
    document.documentElement.dataset.reduceMotion = String(model.settings.reduceMotion);
    document.documentElement.style.setProperty('--text-scale', String(model.settings.fontScalePercent / 100));
  });
  $effect(() => {
    if (sessionReady) saveSessionQueue(model.files.map((file) => file.id), model.selectedId);
  });
</script>

<div class="application">
  <TitleBar
    info={model.info}
    onerror={(message) => {
      model.error = message;
    }}
  >
    {#if backendMigrationComplete && model.ready && sessionReady}<ApplicationMenu {model} />{/if}
  </TitleBar>
  {#if !backendMigrationComplete}
    <Alert tone="warning">Tauri migration in progress. Conversion and file operations are unavailable; use the Electron version for work.</Alert>
  {/if}
  {#if model.error}<Alert
      tone="danger"
      ondismiss={() => {
        model.error = '';
      }}
    >
      {model.error}
    </Alert>{/if}
  {#if sessionFailed}<Button onclick={retrySession}>Retry session restoration</Button>{/if}
  {#if !backendMigrationComplete && model.info.warning}<Alert tone="warning">{model.info.warning}</Alert>{/if}
  {#if !backendMigrationComplete}<ElectronHistoryPreview onimport={(settings) => { model.settings = settings; }} />{/if}
  {#if !backendMigrationComplete && model.ready}<ReadOnlyRecovery entries={model.recoveryEntries} originals={model.originalReviews} results={model.previousResults} archives={model.archivedQueues} recycle={model.recycleReviews} />{/if}
  {#if backendMigrationComplete && model.ready && !model.info.encoderExists}<Alert tone="warning">
      <div class="encoder-warning">
        <span>The encoder is unavailable or needs authorization. Select it again, or use File → Advanced → Reset settings to restore the bundled encoder.</span><Button onclick={() => model.selectEncoder()}>Select encoder…</Button>
      </div>
    </Alert>{/if}
  <main inert={!backendMigrationComplete || !model.ready || !sessionReady}>
    <ConverterWorkspace {model} />
  </main>
  {#if backendMigrationComplete && model.ready && sessionReady}<SourceReviewHost {model} /><BatchPreflightDialog {model} />{/if}
  <footer class="conversion-footer" inert={!backendMigrationComplete || !model.ready || !sessionReady}>
    <div class="status">
      <span use:noLagTooltip={'Application zoom'}>{model.settings.zoomPercent}%</span>
      <span>
        {!backendMigrationComplete ? 'Migration in progress' : !model.ready
          ? 'Loading…'
          : model.running
            ? model.cancelling
              ? 'Stopping active jobs…'
              : model.paused
                ? 'Paused after active jobs finish'
                : model.staging
                  ? `Converting ${model.staged} / ${model.total}`
                  : `Moving outputs ${model.completed} / ${model.total}`
            : 'Ready'}
      </span><small use:noLagTooltip={model.settings.cjxlPath}>
        JPEG XL · high-bit-depth HDR support
      </small>
      {#if model.ready && !model.running}
        <small>
          {model.settings.distance > 0
            ? 'Pixel re-encoding is lossy'
            : 'Pixel distance is lossless; reduced bit depth can lose detail'}
          · Originals: {model.settings.originalAction === 'delete'
            ? 'permanent deletion'
            : model.settings.originalAction === 'move'
              ? 'move to subfolder'
              : model.settings.originalAction === 'recycle'
                ? 'Recycle Bin via staging'
                : 'keep'}
        </small>
      {/if}
    </div>
    {#if model.running}<div class="conversion-progress">
        <ProgressBar value={model.staging ? model.staged : model.completed} max={model.total} label={model.staging ? 'Conversion progress' : 'Output publication progress'} />
      </div>
      <Button disabled={model.cancelling} onclick={() => model.togglePause()}>
        {model.paused ? 'Resume' : 'Pause after active jobs'}
      </Button>
      <Button
        variant="danger"
        class="stop-conversion"
        disabled={model.cancelling}
        onclick={() => model.cancel()}
      >
        {model.cancelling ? 'Stopping…' : 'Stop conversion'}
      </Button>
    {:else}<Button
        variant="primary"
        class="start-conversion"
        disabled={!model.ready || model.scanning || model.originalReviewBusy || !model.startableFiles.length || !model.info.encoderExists}
        onclick={() => model.start()}
      >
        Start conversion <span>({model.startableFiles.length} files)</span>
      </Button>{/if}
  </footer>
</div>

<style>
  .encoder-warning {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 16px;
  }
  .conversion-progress {
    width: 180px;
  }
  .conversion-footer :global(.start-conversion) {
    min-width: 180px;
    padding: 7px 16px;
    border: 0;
    font-weight: 700;
  }
  .conversion-footer :global(.start-conversion span) {
    font-weight: 400;
  }
  .conversion-footer :global(.stop-conversion) {
    padding: 7px 16px;
  }
  @media (max-width: 620px) {
    .conversion-footer {
      flex-wrap: wrap;
      gap: 8px;
      padding: 8px 12px;
    }
    .conversion-footer :global(.status) {
      flex-basis: 100%;
    }
    .conversion-footer :global(.start-conversion),
    .conversion-footer :global(.stop-conversion) {
      min-width: 0;
      flex: 1;
    }
    .conversion-progress {
      flex: 1;
    }
  }
</style>
