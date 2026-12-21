<script lang="ts">
  import type { AppController } from '../lib/controller.svelte';
  import type { Snippet } from 'svelte';
  import { Button } from './ui/controls';
  import ConfirmDialog from './ui/overlays/ConfirmDialog.svelte';
  import OriginalReviewEntry from './OriginalReviewEntry.svelte';
  import ResizableDivider from './ResizableDivider.svelte';
  import { clampSize } from '../lib/resize/size';
  import { originalReviewList } from '../lib/original-review-list';

  let { model, recovery = false, children }: { model: AppController; recovery?: boolean; children?: Snippet } = $props();
  let selected = $state<{ id: string; path: string }>();
  let dismiss = $state<{ kind: 'all' } | { kind: 'one'; id: string; session: boolean; interrupted: boolean; path: string }>();
  let recoveryBody = $state<HTMLDivElement>();
  let recoveryHeight = $state(400);
  let draftHeight = $state<number | null>(null);
  const historyBounds = $derived.by(() => {
    const max = Math.max(0, recoveryHeight - 101);
    return { min: Math.min(96, max), max };
  });
  const displayedHistoryHeight = $derived(clampSize(draftHeight ?? model.settings.recoveryHistoryHeight, historyBounds));
  $effect(() => {
    const body = recoveryBody;
    if (!recovery || !body) return;
    const measure = () => { if (body.clientHeight > 0) recoveryHeight = body.clientHeight; };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(body);
    return () => observer.disconnect();
  });
  const actionsDisabled = $derived(model.running || model.originalReviewBusy);
  const visible = $derived(!recovery || !model.running);
  const reviews = $derived(originalReviewList(model.sessionOriginalReviews ?? {}, model.originalReviews ?? [], recovery));

  $effect(() => {
    if (actionsDisabled) selected = undefined;
  });
</script>

<div class="review-toolbar" class:recovery-toolbar={recovery}>
{#if recovery && !model.running}
  <Button disabled={model.checkingOriginalRetries || model.originalReviewBusy}
    tooltip="Recheck saved actions and show temporarily hidden retries. This does not change any files."
    onclick={() => model.refreshOriginalRetries()}>
    {model.checkingOriginalRetries ? 'Checking original files…' : 'Refresh original actions'}
  </Button>
{/if}
{#if visible && reviews.length && !model.originalReviewOpen}
  <Button size="sm" onclick={() => (model.originalReviewOpen = true)}>
    Open original file review ({reviews.length})
  </Button>
{:else if visible && reviews.length}
    <div class="review-heading">
      <h3>Original file review <span class="review-count">({reviews.length})</span></h3>
      <div class="review-actions">
        <Button
          size="sm"
          variant="danger"
          disabled={actionsDisabled}
          tooltip="Hide these review entries and keep all files and recovery records."
          onclick={() => (dismiss = { kind: 'all' })}
        >Dismiss all</Button>
        <Button
          size="sm"
          variant="ghost"
          tooltip="Collapse this review. You can open it again at any time."
          onclick={() => (model.originalReviewOpen = false)}
        >Close review</Button>
      </div>
    </div>
{/if}
</div>
{#snippet reviewContent()}
{#if visible && reviews.length && model.originalReviewOpen}
  <section class="original-review" aria-label="Original file review">
    {#if recovery}
      <p class="hint">
        Retry failed actions without reconverting. Saved actions remain in Recovery across batches and restarts.
      </p>
    {:else if model.running}
      <p class="hint">Actions are available after the batch ends.</p>
    {/if}
    <div class="review-entries">
      {#each reviews as { review: entry, canMove, session } (`${session}:${entry.id}`)}
        <OriginalReviewEntry
          {entry}
          {recovery}
          disabled={actionsDisabled}
          onretry={session && entry.retryAction ? () => model.retryOriginal(entry.id) : undefined}
          onmove={canMove ? () => (selected = { id: entry.id, path: entry.sourcePath }) : undefined}
          ondismiss={() => (dismiss = { kind: 'one', id: entry.id, session, interrupted: entry.retryStorage === 'interrupted', path: entry.sourcePath })}
        />
      {/each}
    </div>
  </section>
{:else if !recovery}
  <section class="original-review" aria-label="Original file review">
    <h3>Original file review</h3>
    <p class="hint">No original files to review. Retained originals that need review and failed original actions appear here.</p>
  </section>
{/if}
{/snippet}
{#if recovery}
  <div class="recovery-body" bind:this={recoveryBody}>
    <div class="recovery-scroll">{@render reviewContent()}</div>
    <ResizableDivider axis="y" direction={-1} label="Resize recovery history"
      value={displayedHistoryHeight} bounds={historyBounds}
      onresize={(size) => { draftHeight = size; }}
      oncommit={(size) => {
        draftHeight = null;
        if (size >= 96) model.updateSettings({ ...model.settings, recoveryHistoryHeight: size });
      }}
      oncancel={() => { draftHeight = null; }} />
    <div class="recovery-history" role="region" aria-label="Recovery history" style:height={`${displayedHistoryHeight}px`}>
      {@render children?.()}
    </div>
  </div>
{:else}
  {@render reviewContent()}
{/if}
{#if dismiss}
  <ConfirmDialog open destructive
    title={dismiss.kind === 'all' ? 'Dismiss all review entries?' : 'Dismiss review entry?'}
    message={dismiss.kind === 'all'
      ? 'Hide these review entries? Files and recovery records are kept. Session-only entries cannot be restored after dismissal; saved retry actions can be shown again using Refresh original actions.'
      : `Hide the review entry for ${dismiss.path}? Files and recovery records are kept. A saved retry action can be shown again using Refresh original actions; session-only entries cannot be restored after dismissal.`}
    confirmLabel={dismiss.kind === 'all' ? 'Dismiss all' : 'Dismiss entry'}
    oncancel={() => (dismiss = undefined)}
    onconfirm={() => {
      const action = dismiss;
      dismiss = undefined;
      if (!action || actionsDisabled) return;
      if (action.kind === 'all') {
        if (reviews.length) void model.dismissAllOriginalReviews(recovery);
      } else if (reviews.some(({ review, session }) => review.id === action.id && session === action.session && (review.retryStorage === 'interrupted') === action.interrupted)) {
        if (action.session && !action.interrupted) model.dismissSessionOriginalReview(action.id);
        else void model.dismissOriginalReviews([action.id]);
      }
    }} />
{/if}
{#if selected && !actionsDisabled}
  <ConfirmDialog
    open
    title="Choose a folder for the original"
    message={`Select a folder for ${selected.path}. You’ll confirm the destination before the source and converted output are checked again.`}
    confirmLabel="Choose folder"
    oncancel={() => (selected = undefined)}
    onconfirm={() => {
      const action = selected;
      selected = undefined;
      if (action && !actionsDisabled) void model.reviewOriginal(action.id, 'move');
    }}
  />
{/if}

<style>
  .review-toolbar {
    display: grid;
    gap: 8px;
    min-width: 0;
  }
  .recovery-toolbar {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    flex: none;
    padding: var(--section-space) var(--section-space) 8px;
  }
  .recovery-toolbar .review-heading {
    flex: 1;
    min-width: 0;
  }
  .recovery-scroll {
    flex: 1;
    min-height: 0;
    min-width: 0;
    overflow: auto;
    scrollbar-gutter: stable both-edges;
    padding: 0 var(--section-space) var(--section-space);
  }
  .recovery-body { display: flex; flex-direction: column; flex: 1; min-width: 0; min-height: 0; }
  .recovery-history {
    flex: none;
    min-width: 0;
    min-height: 0;
    overflow: hidden;
    padding: var(--section-space);
  }
  .original-review {
    display: grid;
    min-width: 0;
    gap: 8px;
  }
  .review-heading {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 4px 8px;
  }
  .review-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }
  .review-entries {
    display: grid;
    min-width: 0;
    gap: 6px;
  }
  .review-count {
    color: var(--muted);
    font-variant-numeric: tabular-nums;
    font-weight: 400;
  }
  h3 {
    margin: 0;
    font-size: calc(12px * var(--text-scale, 1));
  }
  .hint { margin: 0; }
</style>
