<script lang="ts">
  import { onMount } from 'svelte';
  import type { AppController } from '../lib/controller.svelte';
  import { clampSize } from '../lib/resize/size';
  import ResizableDivider from './ResizableDivider.svelte';
  import ConversionLog from './ConversionLog.svelte';
  import { sidebarSizes, type WorkspaceMode } from '../lib/layout/workspace';
  let { model, mode = 'wide' }: { model: AppController; mode?: WorkspaceMode } = $props();
  let available = $state(document.documentElement.clientWidth || 1000);
  let draft = $state<number | null>(null);
  const bounds = $derived(
    sidebarSizes(available, model.settings.fileQueueWidth, model.settings.logPanelWidth, mode)
      .logBounds
  );
  const width = $derived(clampSize(draft ?? model.settings.logPanelWidth, bounds));
  onMount(() => {
    const resize = (): void => {
      available = document.documentElement.clientWidth;
    };
    resize();
    window.addEventListener('resize', resize);
    return () => window.removeEventListener('resize', resize);
  });
</script>

<ResizableDivider
  label="Resize conversion log"
  value={width}
  {bounds}
  direction={-1}
  oncancel={() => {
    draft = null;
  }}
  onresize={(size) => {
    draft = size;
  }}
  oncommit={(size) => {
    draft = null;
    model.updateSettings({ ...model.settings, logPanelWidth: size });
  }}
/>
<aside style:width={`${width}px`} aria-label="Conversion log panel">
  <ConversionLog {model} />
</aside>

<style>
  aside {
    flex: 0 0 auto;
    min-height: 0;
    min-width: 0;
  }
</style>
