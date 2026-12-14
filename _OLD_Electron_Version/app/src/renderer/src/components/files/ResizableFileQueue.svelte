<script lang="ts">
  import { onMount } from 'svelte';
  import type { AppController } from '../../lib/controller.svelte';
  import { clampSize } from '../../lib/resize/size';
  import ResizableDivider from '../ResizableDivider.svelte';
  import FileQueue from '../FileQueue.svelte';
  import { sidebarSizes } from '../../lib/layout/workspace';
  let { model, stacked = false }: { model: AppController; stacked?: boolean } = $props();
  let host: HTMLDivElement;
  let available = $state(600);
  let availableWidth = $state(document.documentElement.clientWidth || 1600);
  let draft = $state<number | null>(null);
  const bounds = $derived(
    stacked
      ? { min: 140, max: Math.max(140, available - 200 - 1) }
      : sidebarSizes(availableWidth, model.settings.fileQueueWidth, model.settings.logPanelWidth)
          .fileBounds
  );
  const size = $derived(
    clampSize(
      draft ?? (stacked ? model.settings.fileQueueHeight : model.settings.fileQueueWidth),
      bounds
    )
  );
  onMount(() => {
    const measure = (): void => {
      available = host.parentElement?.clientHeight || 600;
      availableWidth = document.documentElement.clientWidth || 1600;
    };
    measure();
    const observer = new ResizeObserver(measure);
    if (host.parentElement) observer.observe(host.parentElement);
    window.addEventListener('resize', measure);
    return () => {
      observer.disconnect();
      window.removeEventListener('resize', measure);
    };
  });
</script>

<div
  bind:this={host}
  class="queue-frame"
  style:height={stacked ? `${size}px` : undefined}
  style:width={!stacked ? `${size}px` : undefined}
>
  <FileQueue {model} />
</div>
<ResizableDivider
  axis={stacked ? 'y' : 'x'}
  label="Resize files to convert"
  value={size}
  {bounds}
  onresize={(next) => {
    draft = next;
  }}
  oncancel={() => {
    draft = null;
  }}
  oncommit={(next) => {
    draft = null;
    model.updateSettings({
      ...model.settings,
      ...(stacked ? { fileQueueHeight: next } : { fileQueueWidth: next })
    });
  }}
/>

<style>
  .queue-frame {
    flex: 0 0 auto;
    min-height: 0;
    min-width: 0;
  }
</style>
