<script lang="ts">
  import type { AppController } from '../../lib/controller.svelte';
  import { bytes } from '../../lib/format';
  import Button from '../ui/controls/Button.svelte';
  import { savedFlyout } from './saved-flyout';
  import ConfirmDialog from '../ui/overlays/ConfirmDialog.svelte';
  import NoLagTooltipTrigger from '../ui/overlays/NoLagTooltipTrigger.svelte';

  let { model }: { model: AppController } = $props();
  let open = $state(false);
  let page = $state(0);
  let forget = $state<{ id: string; name: string } | null>(null);
  let dismissPending = $state(false);
  let anchor = $state<HTMLDivElement>();
  const flyoutId = $props.id();
  function closeFlyout(): void {
    if (model.savedForLaterBusy) return;
    open = false;
    anchor?.querySelector<HTMLButtonElement>('button')?.focus();
  }
  const pageSize = 25;
  const unavailable = $derived(!model.ready || model.running || model.scanning || model.sessionRestoring || model.originalReviewBusy || model.savedForLaterBusy || !!model.preflight);
  const pages = $derived(Math.max(1, Math.ceil(model.savedForLater.length / pageSize)));
  const visible = $derived(model.savedForLater.slice(page * pageSize, (page + 1) * pageSize));
  const errors = $derived(new Map(model.savedForLaterErrors.flatMap((error) => [
    ...(error.fileId ? [[error.fileId, error.message] as const] : []),
    [error.path, error.message] as const
  ])));
  const generalErrors = $derived.by(() => {
    const ids = new Set(model.savedForLater.map((item) => item.id));
    const paths = new Set(model.savedForLater.map((item) => item.path));
    return model.savedForLaterErrors.filter((error) => !(error.fileId && ids.has(error.fileId)) && !paths.has(error.path));
  });
  $effect(() => { if (page >= pages) page = pages - 1; });
</script>

<div class="saved-anchor" bind:this={anchor}>
<Button size="sm" class="saved-trigger" aria-label={`Saved for later (${model.savedForLater.length})`} aria-expanded={open} aria-controls={flyoutId} disabled={!model.ready} onclick={() => { if (open && model.savedForLaterBusy) return; page = 0; open = !open; }}>
  <span class="label-full">Saved for later ({model.savedForLater.length})</span><span class="label-short" aria-hidden="true">Saved ({model.savedForLater.length})</span>
</Button>
</div>
{#if model.pendingSavedForLaterIds.length}
  <Button size="sm" class="saved-trigger" aria-label="Retry saving converted files for later" disabled={unavailable} onclick={() => void model.retrySaveSucceededForLater()}>
    <span class="label-full">Retry saving converted files</span><span class="label-short" aria-hidden="true">Retry save</span>
  </Button>
  <Button size="sm" variant="ghost" class="saved-trigger" aria-label="Dismiss saving reminder" disabled={unavailable} onclick={() => { dismissPending = true; }}>
    <span class="label-full">Dismiss saving reminder</span><span class="label-short" aria-hidden="true">Dismiss</span>
  </Button>
{/if}
{#if open && anchor}
  <section id={flyoutId} class="saved-flyout" popover="manual" aria-label="Saved for later" use:savedFlyout={{ anchor, close: closeFlyout }}>
    <header><h2>Saved for later</h2><Button size="sm" variant="ghost" aria-label="Close saved for later" disabled={model.savedForLaterBusy} onclick={closeFlyout}>Close</Button></header>
    <div class="saved-list">
      <p class="hint">Files saved from the queue appear here. Restore adds available originals back to the queue; it does not undo conversion or move files.</p>
      {#if model.pendingSavedForLaterIds.length}<p class="error" role="status">Some converted entries could not be saved for later. Use Retry saving converted files to try again.</p>{/if}
      {#each generalErrors as error}<p class="error" role="alert">{#if error.path}{error.path}: {/if}{error.message}</p>{/each}
      {#if !model.savedForLater.length}
        <p>No files are saved for later.</p>
      {:else}
        <div class="actions">
          <Button disabled={unavailable} onclick={() => void model.restoreSavedForLater(model.savedForLater.map((item) => item.id))}>Restore all</Button>
        </div>
        <ul aria-label="Saved files">
          {#each visible as item (item.id)}
            <li>
              <div class="item-heading">
                <strong>{item.name}</strong>
                <NoLagTooltipTrigger label={`Saved file details for ${item.name}`} text={{ heading: item.name, text: bytes(item.size), footer: item.path }} />
              </div>
              <span class="path">{item.path}</span>
              {#if errors.get(item.id) || errors.get(item.path)}<p class="error" role="status">{errors.get(item.id) ?? errors.get(item.path)}</p>{/if}
              <div class="actions">
                <Button size="sm" aria-label={`Restore ${item.name} to queue`} disabled={unavailable} onclick={() => void model.restoreSavedForLater([item.id])}>Restore</Button>
                <Button size="sm" variant="ghost" aria-label={`Remove ${item.name} from saved files`} disabled={unavailable} onclick={() => { forget = { id: item.id, name: item.name }; }}>Remove from saved</Button>
              </div>
            </li>
          {/each}
        </ul>
        {#if pages > 1}<div class="pagination" aria-label="Saved files pages">
          <Button size="sm" disabled={page === 0 || model.savedForLaterBusy} onclick={() => page--}>Previous</Button>
          <span>Page {page + 1} of {pages}</span>
          <Button size="sm" disabled={page + 1 >= pages || model.savedForLaterBusy} onclick={() => page++}>Next</Button>
        </div>{/if}
      {/if}
    </div>
  </section>
{/if}
{#if forget}
  <ConfirmDialog open title="Remove saved entry?"
    message={`Remove ${forget.name} from Saved for later? This removes only the saved entry; the image file will not be deleted.`}
    confirmLabel="Remove entry"
    oncancel={() => { forget = null; }}
    onconfirm={() => { const selected = forget; forget = null; if (selected && !unavailable) void model.forgetSavedForLater([selected.id]); }} />
{/if}
{#if dismissPending}
  <ConfirmDialog open title="Dismiss saving reminder?"
    message="Stop retrying these unsaved entries? They will not be added to Saved for later. No image files will be deleted."
    confirmLabel="Dismiss reminder"
    oncancel={() => { dismissPending = false; }}
    onconfirm={() => { dismissPending = false; if (!unavailable) model.dismissPendingSavedForLater(); }} />
{/if}

<style>
  .saved-anchor { min-width: 0; }
  .saved-flyout { position: fixed; inset: auto; margin: 0; box-sizing: border-box; padding: 0; border: 1px solid var(--border); border-radius: 8px; color: var(--text); background: var(--panel); box-shadow: 0 12px 32px #0005; overflow: auto; scrollbar-gutter: stable both-edges; overscroll-behavior: contain; }
  .saved-flyout header { display: flex; align-items: center; justify-content: space-between; gap: 8px; padding: 8px 12px; border-bottom: 1px solid var(--border); }
  .saved-flyout h2 { margin: 0; font-size: 1rem; }
  .label-short { display: none; }
  @container queue-panel (max-width: 180px) {
    .label-full { display: none; }
    .label-short { display: inline; }
    :global(.saved-trigger) { max-width: 100%; min-width: 0; font-size: max(11px, calc(11px * var(--text-scale, 1))); }
  }
  .saved-list { display: grid; gap: 10px; min-width: 0; padding: 12px; }
  p, ul { margin: 0; }
  ul { display: grid; gap: 6px; padding: 0; list-style: none; }
  li { display: grid; gap: 4px; min-width: 0; padding: 8px; border: 1px solid var(--border); border-radius: 6px; background: var(--panel); }
  .item-heading { display: flex; align-items: center; gap: 6px; min-width: 0; }
  .item-heading strong { min-width: 0; overflow-wrap: anywhere; }
  .path { color: var(--muted); overflow-wrap: anywhere; }
  .error { color: var(--danger); overflow-wrap: anywhere; }
  .actions, .pagination { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; }
</style>
