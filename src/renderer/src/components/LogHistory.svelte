<script lang="ts">
  import { onMount } from 'svelte';
  import type { AppController } from '../lib/controller.svelte';
  import { clampSize } from '../lib/resize/size';
  import { readLogHistoryWidth, saveLogHistoryWidth } from '../lib/preferences/log-history-width';
  import { readLogHistoryHeight, saveLogHistoryHeight } from '../lib/preferences/log-history-height';
  import { toasts } from '../lib/toasts';
  import Button from './ui/controls/Button.svelte';
  import ConfirmDialog from './ui/overlays/ConfirmDialog.svelte';
  import ResizableDivider from './ResizableDivider.svelte';
  import HistoryLog from './HistoryLog.svelte';

  let { model }: { model: AppController } = $props();
  let root: HTMLElement;
  let width = $state(readLogHistoryWidth());
  let height = $state(readLogHistoryHeight());
  let draft = $state<number | null>(null);
  let availableWidth = $state(800);
  let availableHeight = $state(800);
  let selectedId = $state('');
  let confirm = $state<'one' | 'all' | null>(null);
  let pendingId = $state('');
  let pendingIds: string[] = [];
  const histories = $derived(model.logHistory ?? []);
  const narrow = $derived(availableWidth < 560);
  const bounds = $derived(narrow
    ? { min: 120, max: Math.max(120, availableHeight - 150) }
    : { min: 72, max: Math.max(72, availableWidth - 150) });
  const displayedSize = $derived(clampSize(draft ?? (narrow ? height : width), bounds));
  const selected = $derived(histories.find((item) => item.id === selectedId) ?? histories[0]);

  onMount(() => {
    const update = () => {
      if (root.clientWidth > 0) {
        if ((availableWidth < 560) !== (root.clientWidth < 560)) draft = null;
        availableWidth = root.clientWidth;
      }
      if (root.clientHeight > 0) availableHeight = root.clientHeight;
    };
    const observer = new ResizeObserver(update);
    observer.observe(root); update();
    return () => observer.disconnect();
  });
  function dateLabel(value: number): string {
    const date = new Date(value);
    return Number.isFinite(date.getTime()) ? date.toLocaleString() : 'Previous batch';
  }
  function askDelete() { if (selected) { pendingId = selected.id; confirm = 'one'; } }
  function askDeleteAll() { pendingIds = histories.map(({ id }) => id); confirm = 'all'; }
  function remove() {
    if (confirm === 'all' && (pendingIds.length !== histories.length ||
      pendingIds.some((id, index) => id !== histories[index]?.id))) {
      toasts.show({ message: 'Log history changed. Review the list and try deleting again.', tone: 'warning' });
    }
    else if (confirm === 'all') model.clearLogHistory();
    else if (confirm === 'one' && pendingId) model.deleteLogHistory(pendingId);
    confirm = null; pendingId = ''; pendingIds = [];
  }
</script>

<section class="history" class:narrow bind:this={root} aria-label="Log history">
  <nav class="navigation" aria-label="Saved conversion logs" style:width={narrow ? '100%' : `${displayedSize}px`} style:height={narrow ? `${displayedSize}px` : '100%'}>
    <div class="nav-heading"><strong>Saved logs</strong><span>{histories.length}/20</span></div>
    {#if histories.length}
      <div class="nav-list">
        {#each histories as item (item.id)}
          <button type="button" class:selected={selected?.id === item.id} aria-current={selected?.id === item.id ? 'true' : undefined}
            onclick={() => { selectedId = item.id; }}>
            <span>{dateLabel(item.startedAt)}</span>
            <small>{item.total.toLocaleString()} {item.total === 1 ? 'file' : 'files'}</small>
          </button>
        {/each}
      </div>
      <div class="nav-actions">
        <Button size="sm" variant="danger" onclick={askDelete}>Delete log</Button>
        <Button size="sm" variant="danger" onclick={askDeleteAll}>Delete all</Button>
      </div>
    {:else}
      <p class="empty">Previous conversion logs will appear here.</p>
    {/if}
  </nav>
  {#key narrow}
    <ResizableDivider axis={narrow ? 'y' : 'x'} label="Resize log history navigation" value={displayedSize} {bounds}
      onresize={(value) => { draft = value; }}
      oncommit={(value) => {
        draft = null;
        if (narrow) { height = value; saveLogHistoryHeight(value); }
        else { width = value; saveLogHistoryWidth(value); }
      }}
      oncancel={() => { draft = null; }} />
  {/key}
  <div class="content">
    {#if selected}
      {#key selected.id}<HistoryLog history={selected} fontScalePercent={model.settings.fontScalePercent} />{/key}
    {:else}
      <p class="empty">No saved logs yet. The current log moves here when the next conversion starts.</p>
    {/if}
  </div>
</section>

<ConfirmDialog open={confirm !== null} title={confirm === 'all' ? 'Delete all saved logs?' : 'Delete this saved log?'}
  message={confirm === 'all' ? 'Permanently delete all saved conversion logs? Image files are not affected.' : 'Permanently delete this saved conversion log? Image files are not affected.'}
  confirmLabel={confirm === 'all' ? 'Delete all logs' : 'Delete log'} destructive onconfirm={remove} oncancel={() => { confirm = null; pendingId = ''; }} />

<style>
  .history { display: flex; height: 100%; min-height: 0; min-width: 0; overflow: hidden; }
  .history.narrow { flex-direction: column; }
  .navigation { flex: none; display: flex; flex-direction: column; min-width: 0; min-height: 0; overflow: hidden; }
  .history.narrow .navigation { overflow-y: auto; }
  .history.narrow .nav-list { flex: 1 0 60px; }
  .nav-heading { display: flex; justify-content: space-between; gap: 4px; padding: 8px; color: var(--muted); }
  .nav-heading strong { color: var(--text); }
  .nav-list { flex: 1; min-height: 0; overflow: auto; scrollbar-gutter: stable; }
  .nav-list button { display: flex; flex-direction: column; gap: 3px; width: 100%; min-width: 0; padding: 7px 8px; border: 0; border-bottom: 1px solid var(--border); background: transparent; color: var(--text); text-align: left; cursor: pointer; }
  .nav-list button:hover { background: var(--hover); }
  .nav-list button.selected { background: color-mix(in srgb, var(--accent-secondary) 17%, var(--panel)); box-shadow: inset 2px 0 var(--accent-secondary); }
  .nav-list button:focus-visible { outline: 2px solid var(--accent-secondary); outline-offset: -2px; }
  .nav-list button span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .nav-list small { color: var(--muted); }
  .nav-actions { display: flex; flex-wrap: wrap; gap: 4px; padding: 6px; }
  .empty { margin: 0; padding: 10px; color: var(--muted); }
  .content { flex: 1; min-width: 0; min-height: 0; overflow: auto; }
</style>
