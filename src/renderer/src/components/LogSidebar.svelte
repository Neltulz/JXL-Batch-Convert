<script lang="ts">
  import type { AppController } from '../lib/controller.svelte';
  import ActiveConversionPanel from './ActiveConversionPanel.svelte';
  import ConversionLog from './ConversionLog.svelte';
  import LogHistory from './LogHistory.svelte';
  import OriginalReview from './OriginalReview.svelte';
  import SettingsTabs from './ui/layout/SettingsTabs.svelte';
  import { originalReviewList } from '../lib/original-review-list';
  import { onMount } from 'svelte';
  import { clampSize } from '../lib/resize/size';
  import { cacheActivePanelHeight, readActivePanelHeight } from '../lib/preferences/active-panel-height';
  import ResizableDivider from './ResizableDivider.svelte';

  let { model }: { model: AppController } = $props();
  let tab = $state('log');
  let sidebar: HTMLDivElement;
  let availableHeight = $state(800);
  let activeHeight = $state(readActivePanelHeight());
  let activeDraft = $state<number | null>(null);
  const activeBounds = $derived({ min: 100, max: Math.max(100, availableHeight - 360) });
  const displayedActiveHeight = $derived(clampSize(activeDraft ?? activeHeight, activeBounds));
  onMount(() => {
    const update = () => { if (sidebar.clientHeight > 0) availableHeight = sidebar.clientHeight; };
    const observer = new ResizeObserver(update);
    observer.observe(sidebar);
    update();
    return () => observer.disconnect();
  });
  let logCount = $state(0);
  const outputCount = $derived(originalReviewList(model.sessionOriginalReviews, model.originalReviews).length);
  const tabs = $derived([
    { id: 'log', label: 'Conversion log', count: logCount },
    { id: 'history', label: 'Log History', count: model.logHistory?.length ?? 0 },
    { id: 'output', label: 'Output', count: outputCount }
  ]);
</script>

<div class="sidebar" bind:this={sidebar}>
  <SettingsTabs {tabs} bind:value={tab} label="Conversion sidebar" idPrefix="conversion-sidebar" />
  <div class="tab-panel" role="tabpanel" id="conversion-sidebar-log-panel"
    aria-labelledby="conversion-sidebar-log-tab" hidden={tab !== 'log'}>
    <ConversionLog {model} bind:visibleCount={logCount} />
  </div>
  <div class="tab-panel output-panel" role="tabpanel" id="conversion-sidebar-output-panel"
    aria-labelledby="conversion-sidebar-output-tab" hidden={tab !== 'output'}>
    {#if tab === 'output'}<OriginalReview {model} />{/if}
  </div>
  <div class="tab-panel" role="tabpanel" id="conversion-sidebar-history-panel"
    aria-labelledby="conversion-sidebar-history-tab" hidden={tab !== 'history'}>
    {#if tab === 'history'}<LogHistory {model} />{/if}
  </div>
  {#if model.running}
    <ResizableDivider axis="y" direction={-1} label="Resize active conversions" value={displayedActiveHeight} bounds={activeBounds}
      onresize={(height) => { activeDraft = height; }}
      oncommit={(height) => { activeDraft = null; activeHeight = height; cacheActivePanelHeight(height); }}
      oncancel={() => { activeDraft = null; }} />
  {/if}
  <ActiveConversionPanel {model} height={displayedActiveHeight} />
</div>

<style>
  .sidebar { container: log-sidebar / inline-size; display: flex; flex-direction: column; height: 100%; min-height: 0; min-width: 0; overflow-y: auto; scrollbar-gutter: auto; background: var(--panel); }
  .tab-panel { flex: 1 0 320px; min-height: 320px; min-width: 0; }
  .tab-panel[hidden] { display: none; }
  .output-panel { overflow: auto; scrollbar-gutter: stable both-edges; padding: 8px 10px; }
  @container log-sidebar (max-width: 240px) {
    .sidebar :global(.settings-tabs) { flex-direction: column; align-items: stretch; gap: 0; }
    .sidebar :global(.settings-tabs button) { width: 100%; min-width: 0; max-width: 100%; justify-content: space-between; text-align: left; font-size: max(11px, calc(11px * var(--text-scale, 1))); }
    .sidebar :global(.settings-tabs .tab-label) { min-width: 0; overflow-wrap: anywhere; }
    .output-panel { padding: 4px; scrollbar-gutter: stable; }
  }
</style>
