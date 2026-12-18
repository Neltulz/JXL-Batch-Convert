<script lang="ts">
  import { onMount } from 'svelte';
  import { getCurrentWebview } from '@tauri-apps/api/webview';
  import { backendMigrationComplete } from '../lib/migration-status';
  import type { AppController } from '../lib/controller.svelte';
  import { imageExtensions } from '../../../shared/formats';
  import type { AuthorizedDrop } from '../../../shared/types';
  import Button from './ui/controls/Button.svelte';
  import Switch from './ui/controls/Switch.svelte';
  import VirtualFileCards from './files/VirtualFileCards.svelte';
  import EmptyState from './ui/feedback/EmptyState.svelte';
  import { noLagTooltip } from './ui/overlays/no-lag-tooltip';
  let { model }: { model: AppController } = $props();
  let dragging = $state(false);
  const canDrop = $derived(model.ready && !model.running && !model.sessionRestoring);
  let scrollContainer = $state<HTMLDivElement>();
  let queue: HTMLElement;
  onMount(() => {
    if (!backendMigrationComplete) return;
    let disposed = false;
    const listeners: (() => void)[] = [];
    const remember = (cleanup: () => void) => { if (disposed) cleanup(); else listeners.push(cleanup); };
    const overQueue = (position: { x: number; y: number }) => {
      const bounds = queue.getBoundingClientRect();
      const scale = window.devicePixelRatio || 1;
      const x = position.x / scale;
      const y = position.y / scale;
      return x >= bounds.left && x < bounds.right && y >= bounds.top && y < bounds.bottom;
    };
    const webview = getCurrentWebview();
    const reportFailure = () => {
      if (!disposed && !model.error) model.error = 'Could not enable native file drag and drop.';
    };
    void webview.onDragDropEvent(({ payload }) => {
      if (disposed) return;
      dragging = (payload.type === 'enter' || payload.type === 'over') && overQueue(payload.position);
    }).then(remember).catch(reportFailure);
    // This event is sent after the backend has registered the native file grants.
    void webview.listen<AuthorizedDrop>('jxl://authorized-drop', ({ payload }) => {
      if (disposed) return;
      dragging = false;
      if (!overQueue(payload.position)) return;
      if (!model.ready && !model.error) model.error = 'Wait for the application to finish loading before dropping files.';
      if (canDrop) void model.dropPaths(payload.paths);
    }).then(remember).catch(reportFailure);
    return () => { disposed = true; listeners.forEach((cleanup) => cleanup()); };
  });
</script>

<section
  bind:this={queue}
  class:dragging={dragging && canDrop}
  class="panel queue"
  aria-label="Input file queue"
>
  <div class="panel-heading">
    <h2>Files to convert <span>{model.files.length}</span></h2>
    <div class="actions">
      <Button disabled={!model.ready || model.running || model.scanning} onclick={() => model.addFiles()}>
        ＋ Add images
      </Button>
      {#if model.scanning}<Button onclick={() => model.cancelIntake()}>
          Cancel scan
        </Button>{:else}<Button
          disabled={!model.ready || model.running}
          onclick={() => model.addFolder()}
        >
          Add folder
        </Button>{/if}
      <Button disabled={model.running || !model.selectedId} onclick={() => model.removeSelected()}>
        Remove
      </Button>
      <Button disabled={model.running || !model.files.length} onclick={() => model.clearFiles()}>
        Clear
      </Button>
      <Button
        disabled={model.running || !model.files.length}
        onclick={() => model.savePendingQueue()}
      >
        Save queue…
      </Button>
      <Button disabled={model.running} onclick={() => model.loadQueue()}>Load queue…</Button>
    </div>
    <Switch label="Remove converted files after batch" checked={model.clearSuccessful}
      oncheckedchange={(value) => model.setClearSuccessful(value)} />
  </div>
  <div class="queue-scroll" bind:this={scrollContainer}>
    {#if model.files.length}<VirtualFileCards {model} {scrollContainer} />{/if}
    {#if model.files.length}
      <div class="drop-zone compact">
        {model.running ? 'Adding images is unavailable during conversion' : 'Drop more images here'}
      </div>
    {:else}<div class="drop-zone">
        <EmptyState
          title="Drop your images here"
          description="AVIF · JXL · JXR · PNG · JPEG · WebP · TIFF · BMP · HEIC · more"
        >
          <small use:noLagTooltip={imageExtensions.join(', ')}>
            Drop images here or use Add images to browse supported formats.
          </small>
        </EmptyState>
      </div>{/if}
  </div>
</section>

<style>
  .queue {
    min-height: 0;
    height: 100%;
    display: flex;
    flex-direction: column;
    border: 0;
    border-radius: 0;
  }
  .dragging:has(:global(.file-cards)) {
    outline: 2px solid var(--accent);
    outline-offset: -2px;
  }
  .actions {
    display: flex;
    flex: 1 1 100%;
    flex-wrap: wrap;
    min-width: 0;
    gap: var(--field-gap);
  }
  .panel-heading {
    flex-shrink: 0;
    flex-wrap: wrap;
    padding: var(--row-space);
    gap: var(--row-space);
  }
  .queue-scroll {
    overflow: auto;
    flex: 1;
    min-height: 0;
  }
  .drop-zone {
    margin: var(--row-space);
    padding: 44px 12px;
    border: 2px dashed var(--border);
    border-radius: 12px;
    transition:
      border-color 120ms,
      background 120ms;
  }
  .dragging .drop-zone {
    border-color: var(--accent);
    background: color-mix(in srgb, var(--accent) 8%, transparent);
  }
  .drop-zone.compact {
    margin-top: 0;
    padding: var(--row-space);
    text-align: center;
    color: var(--muted);
    font-size: calc(12px * var(--text-scale, 1));
  }
  small {
    text-align: center;
    color: var(--muted);
  }
</style>
