<script lang="ts">
  import { onMount } from 'svelte';
  import { AppController } from './lib/controller.svelte';
  import TitleBar from './components/TitleBar.svelte';
  import ApplicationMenu from './components/ApplicationMenu.svelte';
  import ConverterWorkspace from './components/workspace/ConverterWorkspace.svelte';
  import { Button } from './components/ui/controls';
  import { Alert, ProgressBar } from './components/ui/feedback';
  const model = new AppController();
  onMount(() => {
    const unsubscribe = window.desktop.onConversion((event) => model.handleConversion(event));
    void model.initialize();
    return unsubscribe;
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
  />
  <ApplicationMenu {model} />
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
  <footer class="conversion-footer">
    <div class="status">
      <span>
        {!model.ready
          ? 'Loading…'
          : model.running
            ? model.cancelling
              ? 'Stopping active jobs…'
              : `Converting ${model.completed} / ${model.total}`
            : 'Ready'}
      </span><small title={model.settings.cjxlPath}>JPEG XL · high-bit-depth HDR support</small>
    </div>
    {#if model.running}<div class="conversion-progress">
        <ProgressBar value={model.completed} max={model.total} label="Conversion progress" />
      </div>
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
        disabled={!model.ready || !model.files.length || !model.info.encoderExists}
        onclick={() => model.start()}
      >
        Start conversion <span>({model.files.length} files)</span>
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
    min-width: 260px;
    padding: 15px 24px;
    border: 0;
    font-weight: 700;
  }
  .conversion-footer :global(.start-conversion span) {
    font-weight: 400;
  }
  .conversion-footer :global(.stop-conversion) {
    padding: 14px 24px;
  }
  @media (max-width: 620px) {
    .conversion-footer {
      flex-wrap: wrap;
      gap: 12px;
      padding: 12px;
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
