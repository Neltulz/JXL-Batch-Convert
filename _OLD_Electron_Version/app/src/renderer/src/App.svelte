<script lang="ts">
  import { onMount } from 'svelte';
  import { appModel as model, initializeAppModel } from './lib/app-model';
  import TitleBar from './components/TitleBar.svelte';
  import ApplicationMenu from './components/ApplicationMenu.svelte';
  import ConverterWorkspace from './components/workspace/ConverterWorkspace.svelte';
  import { Button } from './components/ui/controls';
  import { Alert, ProgressBar } from './components/ui/feedback';
  import { bindZoomShortcuts } from './lib/zoom-shortcuts';
  import { createConversionEventBatcher } from './lib/conversion-event-batcher';
  import { noLagTooltip } from './components/ui/overlays/no-lag-tooltip';
  import SourceReviewHost from './components/files/SourceReviewHost.svelte';
  onMount(() => {
    const conversionEvents = createConversionEventBatcher((event) => model.handleConversion(event));
    const unsubscribe = window.desktop.onConversion((event) => conversionEvents.push(event));
    void initializeAppModel();
    const unbindZoom = bindZoomShortcuts(
      window,
      (direction) => model.stepZoom(direction),
      () => model.setZoom(100)
    );
    return () => {
      unsubscribe();
      conversionEvents.dispose();
      unbindZoom();
    };
  });
  $effect(() => {
    document.documentElement.dataset.theme = model.settings.theme;
  });
</script>

<div class="application">
  <TitleBar
    info={model.info}
    onerror={(message) => {
      model.error = message;
    }}
  >
    <ApplicationMenu {model} />
  </TitleBar>
  {#if model.error}<Alert
      tone="danger"
      ondismiss={() => {
        model.error = '';
      }}
    >
      {model.error}
    </Alert>{/if}
  {#if model.ready && !model.info.encoderExists}<Alert tone="warning">
      <div class="encoder-warning">
        <span>The JPEG XL encoder is missing. Select cjxl.exe to start converting.</span><Button
          onclick={() => model.selectEncoder()}
        >
          Select encoder…
        </Button>
      </div>
    </Alert>{/if}
  <main>
    <ConverterWorkspace {model} />
  </main>
  <SourceReviewHost {model} />
  <footer class="conversion-footer">
    <div class="status">
      <span use:noLagTooltip={'Application zoom'}>{model.settings.zoomPercent}%</span>
      <span>
        {!model.ready
          ? 'Loading…'
          : model.running
            ? model.cancelling
              ? 'Stopping active jobs…'
              : model.paused
                ? 'Paused after active jobs finish'
                : `Converting ${model.completed} / ${model.total}`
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
        <ProgressBar value={model.completed} max={model.total} label="Conversion progress" />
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
        disabled={!model.ready || !model.remainingFiles.length || !model.info.encoderExists}
        onclick={() => model.start()}
      >
        Start conversion <span>({model.remainingFiles.length} files)</span>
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
