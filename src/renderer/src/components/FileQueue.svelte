<script lang="ts">
  import { onMount } from 'svelte';
  import { getCurrentWebview } from '@tauri-apps/api/webview';
  import { backendMigrationComplete } from '../lib/migration-status';
  import type { AppController } from '../lib/controller.svelte';
  import { imageExtensions } from '../../../shared/formats';
  import type { AuthorizedDrop } from '../../../shared/types';
  import QueueActions from './files/QueueActions.svelte';
  import SavedForLater from './files/SavedForLater.svelte';
  import Switch from './ui/controls/Switch.svelte';
  import VirtualFileCards from './files/VirtualFileCards.svelte';
  import EmptyState from './ui/feedback/EmptyState.svelte';
  import { noLagTooltip } from './ui/overlays/no-lag-tooltip';
  import ConfirmDialog from './ui/overlays/ConfirmDialog.svelte';
  let { model }: { model: AppController } = $props();
  let dragging = $state(false);
  const canDrop = $derived(model.ready && !model.running && !model.sessionRestoring && !model.savedForLaterBusy);
  const selectedCount = $derived(model.selectedIds.length || (model.selectedId ? 1 : 0));
  let scrollContainer = $state<HTMLDivElement>();
  let above = $state(0);
  let below = $state(0);
  let pendingAction = $state<{ kind: 'remove'; id: string; name: string } | { kind: 'remove-selected'; ids: string[] } | { kind: 'clear' | 'load'; count: number } | null>(null);
  function requestRemove(id: string): void {
    const file = model.files.find((item) => item.id === id);
    if (file && !model.running && !model.originalReviewBusy && !model.savedForLaterBusy) pendingAction = { kind: 'remove', id, name: file.name };
  }
  function requestRemoveSelected(): void {
    if (model.running || model.originalReviewBusy || model.savedForLaterBusy) return;
    const ids = [...model.selectedFileIds];
    if (ids.length) pendingAction = { kind: 'remove-selected', ids };
  }
  function confirmQueueAction(): void {
    const pending = pendingAction;
    pendingAction = null;
    if (!pending || model.running || model.originalReviewBusy || model.savedForLaterBusy) return;
    if (pending.kind === 'remove') void model.removeFile(pending.id);
    else if (pending.kind === 'remove-selected') {
      const selected = new Set(model.selectedFileIds);
      if (selected.size === pending.ids.length && pending.ids.every((id) => selected.has(id))) void model.removeSelected();
      else model.error = 'Selection changed. Review the selected files and try again.';
    }
    else if (pending.kind === 'clear') void model.clearFiles();
    else void model.loadQueue();
  }
  let queue: HTMLElement;
  let cards = $state<VirtualFileCards>();
  let backgroundPress: { x: number; y: number } | null = null;
  function isQueueBackground(target: EventTarget | null): boolean {
    if (!(target instanceof Element) || target.closest('button, input, select, textarea, a, [role="button"], [role="menu"], dialog, .saved-flyout, .file-card')) return false;
    return target.matches('.queue, .panel-heading, .queue-viewport, .queue-scroll, .file-cards, .spacer, .drop-zone, .actions') || !!target.closest('.drop-zone');
  }
  function onQueueKeydown(event: KeyboardEvent): void {
    if (event.defaultPrevented || !(event.target instanceof HTMLElement) || !model.files.length || model.running || model.savedForLaterBusy || model.originalReviewBusy) return;
    if (event.target.closest('input, textarea, select, [contenteditable]:not([contenteditable="false"]), dialog, [role="menu"], .saved-flyout')) return;
    const modifier = event.ctrlKey || event.metaKey;
    if (!event.altKey && modifier && !event.shiftKey && event.key.toLowerCase() === 'a') {
      event.preventDefault();
      model.selectAllFiles();
    } else if (!event.altKey && !modifier && !event.shiftKey && event.key === 'Escape' && !queue.querySelector('.saved-flyout')) {
      event.preventDefault();
      model.deselectFiles();
    } else if (!event.target.matches('.file-select') && cards?.navigateFromSidebar(event)) {
      event.preventDefault();
      event.stopPropagation();
    }
  }
  function focusQueueBackground(event: PointerEvent): void {
    backgroundPress = event.button === 0 && isQueueBackground(event.target) ? { x: event.clientX, y: event.clientY } : null;
    if (!(event.target instanceof HTMLElement) || event.target.closest('button, input, select, textarea, a, [role="button"], [role="menu"], dialog, .saved-flyout, .file-card')) return;
    queue.focus({ preventScroll: true });
  }
  function onQueueClick(event: MouseEvent): void {
    const start = backgroundPress;
    backgroundPress = null;
    if (!start || event.button !== 0 || model.running || model.savedForLaterBusy || model.originalReviewBusy || !isQueueBackground(event.target)) return;
    if (Math.hypot(event.clientX - start.x, event.clientY - start.y) <= 5) model.deselectFiles();
  }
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

<!-- Shortcuts are handled for focused controls within this labeled sidebar. -->
<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<section
  bind:this={queue}
  class:dragging={dragging && canDrop}
  class="panel queue"
  aria-label="Input file queue"
  tabindex="-1"
  onkeydown={onQueueKeydown}
  onpointerdown={focusQueueBackground}
  onpointercancel={() => { backgroundPress = null; }}
  onclick={onQueueClick}
>
  <div class="panel-heading">
    <h2 aria-label={`Files to convert: ${model.files.length}; ${selectedCount} selected`}><span class="heading-label"><span class="heading-full">Files to convert</span><span class="heading-short" aria-hidden="true">Files</span></span> <span class="file-count">{model.files.length}</span>{#if selectedCount}<span class="selection-count">{selectedCount} selected</span>{/if}</h2>
    <QueueActions {model} onremove={requestRemoveSelected} onclear={() => { pendingAction = { kind: 'clear', count: model.files.length }; }} onload={() => { pendingAction = { kind: 'load', count: model.files.length }; }} />
    <div class="clear-setting"><Switch label="Remove converted files after batch" checked={model.clearSuccessful} disabled={model.savedForLaterBusy}
      oncheckedchange={(value) => model.setClearSuccessful(value)} /><span class="short-caption" aria-hidden="true">Clear done</span></div>
    <SavedForLater {model} />
  </div>
  <div class="queue-viewport">
  <div class="queue-scroll" bind:this={scrollContainer}>
    {#if model.files.length}
      <VirtualFileCards bind:this={cards} {model} {scrollContainer} onremove={requestRemove} bind:above bind:below />
    {:else}<div class="drop-zone">
        <EmptyState
          title="Drop images here"
          description="AVIF · JXL · JXR · PNG · JPEG · WebP · TIFF · BMP · HEIC · more"
        >
          <small use:noLagTooltip={imageExtensions.join(', ')}>
            Drop images here or use Add images to browse supported formats.
          </small>
        </EmptyState>
      </div>{/if}
  </div>
  {#if model.files.length && above > 0}<div class="scroll-count top" aria-hidden="true">↑ {above} above</div>{/if}
  {#if model.files.length && below > 0}<div class="scroll-count bottom" aria-hidden="true">↓ {below} below</div>{/if}
  </div>
  {#if model.files.length}
    <div class="drop-zone compact">
      {model.running ? 'Adding images is unavailable during conversion' : 'Drop more images here'}
    </div>
  {/if}
</section>
{#if pendingAction}
  <ConfirmDialog open destructive
    title={pendingAction.kind === 'remove' ? 'Remove file from queue?' : pendingAction.kind === 'remove-selected' ? 'Remove selected files?' : pendingAction.kind === 'clear' ? 'Clear the queue?' : 'Replace the current queue?'}
    message={pendingAction.kind === 'remove' ? `Remove ${pendingAction.name} from the queue? Its queue results will also be removed. The source file will not be deleted.` : pendingAction.kind === 'remove-selected' ? `Remove ${pendingAction.ids.length} selected ${pendingAction.ids.length === 1 ? 'file' : 'files'} and their queue results? Source files will not be deleted.` : pendingAction.kind === 'clear' ? `Remove all ${pendingAction.count} files and their results from the queue? Source files will not be deleted.` : `Loading a queue will replace the ${pendingAction.count} files, results, and current settings. Source files will not be deleted.`}
    confirmLabel={pendingAction.kind === 'remove' ? 'Remove file' : pendingAction.kind === 'remove-selected' ? 'Remove selected' : pendingAction.kind === 'clear' ? 'Clear queue' : 'Load queue…'}
    oncancel={() => { pendingAction = null; }} onconfirm={confirmQueueAction} />
{/if}

<style>
  .queue {
    container: queue-panel / inline-size;
    font-size: max(11px, calc(12px * var(--text-scale, 1)));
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
  .short-caption { display: none; }
  .heading-short { display: none; }
  .panel-heading h2 { display: flex; align-items: baseline; gap: 4px; min-width: 0; white-space: nowrap; }
  .heading-label { min-width: 0; overflow: hidden; text-overflow: ellipsis; }
  .file-count { flex-shrink: 0; }
  .selection-count { color: var(--accent-secondary); font-size: max(11px, .9em); }
  .clear-setting { min-width: 0; }
  .panel-heading {
    flex-shrink: 0;
    flex-wrap: wrap;
    padding: var(--row-space);
    gap: var(--row-space);
  }
  .queue-viewport {
    position: relative;
    flex: 1;
    min-height: 0;
  }
  .queue-scroll { overflow: auto; scrollbar-gutter: stable both-edges; height: 100%; }
  .scroll-count {
    position: absolute;
    left: 50%;
    transform: translateX(-50%);
    z-index: 1;
    padding: 3px 9px;
    border: 1px solid var(--border);
    border-radius: 999px;
    background: var(--panel);
    color: var(--text);
    box-shadow: 0 2px 6px #0004;
    white-space: nowrap;
    pointer-events: none;
  }
  .scroll-count.top { top: 4px; }
  .scroll-count.bottom { bottom: 4px; }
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
    flex-shrink: 0;
    padding: var(--row-space);
    text-align: center;
    color: var(--muted);
    font-size: calc(12px * var(--text-scale, 1));
  }
  small {
    text-align: center;
    color: var(--muted);
    text-wrap: balance;
  }
  .drop-zone :global(.empty-state p) { text-wrap: balance; }
  @container queue-panel (max-width: 180px) {
    .panel-heading { padding: 4px; gap: 4px; }
    .panel-heading h2 { font-size: max(11px, calc(12px * var(--text-scale, 1))); }
    .heading-full { display: none; }
    .heading-short { display: inline; }
    .selection-count { display: none; }
    .short-caption { display: inline; }
    .clear-setting { display: flex; align-items: center; flex-wrap: nowrap; gap: 3px; }
    .clear-setting .short-caption { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: 10px; }
    .clear-setting :global(.switch > span:last-child) { display: none; }
    .drop-zone { overflow-wrap: anywhere; padding: 10px 4px; }
    .drop-zone :global(.empty-state) { padding: 12px 4px; }
    .drop-zone :global(.empty-state p), .drop-zone small { display: none; }
    .drop-zone.compact { font-size: max(11px, calc(11px * var(--text-scale, 1))); }
  }
</style>
