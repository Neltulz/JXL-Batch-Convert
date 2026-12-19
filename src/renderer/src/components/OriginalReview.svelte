<script lang="ts">
  import type { AppController } from '../lib/controller.svelte';
  import { Button } from './ui/controls';
  import ConfirmDialog from './ui/overlays/ConfirmDialog.svelte';
  let { model, recovery = false }: { model: AppController; recovery?: boolean } = $props();
  let selected = $state<{ id: string; path: string }>();
  const active = $derived(Object.values(model.sessionOriginalReviews ?? {}));
  const activeIds = $derived(new Set(active.map(({ review }) => review.id)));
  const savedPairs = $derived(new Set(active.filter(({ review }) => review.retryStorage)
    .map(({ review }) => JSON.stringify([review.fileId, review.sourcePath, review.outputPath]))));
  const storageLabels = {
    interrupted: 'Interrupted · Review only',
    restored: 'Saved from an earlier batch or session',
    saved: 'Current batch · Saved for later',
    session: 'Current batch only · Could not save for later'
  };
  const reviews = $derived([
    ...active.filter(({ review }) => recovery || (review.retryStorage !== 'restored' && review.retryStorage !== 'interrupted'))
      .map((entry) => ({ ...entry, session: true })),
    ...(model.originalReviews ?? []).filter((review) => !activeIds.has(review.id) &&
      !savedPairs.has(JSON.stringify([review.fileId, review.sourcePath, review.outputPath])))
      .map((review) => ({ review, canMove: false, session: false }))
  ]);
</script>

{#if recovery && !model.running}
  <Button disabled={model.checkingOriginalRetries || model.originalReviewBusy}
    tooltip="Recheck saved actions and show temporarily hidden retries. This does not change any files."
    onclick={() => model.refreshOriginalRetries()}>
    {model.checkingOriginalRetries ? 'Checking original files…' : 'Refresh original actions'}
  </Button>
{/if}
{#if !model.running && reviews.length && !model.originalReviewOpen}
  <Button onclick={() => (model.originalReviewOpen = true)}>
    Open original file review ({reviews.length})
  </Button>
{/if}
{#if !model.running && reviews.length && model.originalReviewOpen}
  <section class="original-review" aria-label="Original file review">
    <div class="review-heading">
      <h3>Original file review</h3>
      <div class="review-actions">
        <Button
          disabled={model.originalReviewBusy}
          tooltip="Hide these review entries and keep all files and recovery records."
          onclick={() => model.dismissAllOriginalReviews(recovery)}
        >Dismiss all</Button>
        <Button onclick={() => (model.originalReviewOpen = false)}>Close review</Button>
      </div>
    </div>
    <p class="hint">
      Retry failed actions without reconverting. You’ll confirm the original action and destination before both files are checked again. Saved actions remain in Recovery across batches and restarts. Uncertain actions require review.
    </p>
    {#each reviews as { review: entry, canMove, session } (`${session}:${entry.id}`)}
      <article>
        <div class="review-entry-heading">
          <strong>{entry.status}: {entry.sourcePath || 'Saved action unavailable'}</strong>
          <Button
            disabled={model.originalReviewBusy}
            tooltip="Hide this review entry and keep its files and recovery record."
            onclick={() => session && entry.retryStorage !== 'interrupted' ? model.dismissSessionOriginalReview(entry.id) : model.dismissOriginalReviews([entry.id])}
          >{entry.retryStorage && entry.retryStorage !== 'interrupted' ? 'Hide until refresh' : 'Dismiss'}</Button>
        </div>
        {#if entry.retryStorage}
          <p class="hint">{storageLabels[entry.retryStorage]}</p>
          {#if entry.keepIfNotSmaller && entry.retryAction !== 'move'}<p>Keep the original unless the JXL is smaller.</p>{/if}
        {/if}
        <p>{entry.message}</p>
        {#if entry.destinationPath}<p>{entry.status === 'archived' ? 'Archive' : entry.retryStorage ? 'Move destination' : 'Preserved location'}: {entry.destinationPath}</p>{/if}
        {#if entry.stagingPath}<p>Recycle staging: {entry.stagingPath}</p>{/if}
        {#if entry.outputPath}<p>Output: {entry.outputPath}</p>{/if}
        {#if session && entry.retryAction}
          <Button
            disabled={model.originalReviewBusy}
            tooltip="Retry this original action after checking both files again. No conversion runs. You will confirm the same action and destination."
            onclick={() => model.retryOriginal(entry.id)}
          >Retry original {entry.retryAction}…</Button>
        {/if}
        {#if canMove}
          <Button
            disabled={model.originalReviewBusy}
            onclick={() => (selected = { id: entry.id, path: entry.sourcePath })}
          >
            Choose folder to move original…
          </Button>
        {/if}
        {#if entry.reasons.length}<ul>
            {#each entry.reasons as reason}<li>{reason}</li>{/each}
          </ul>{/if}
      </article>
    {/each}
  </section>
{/if}
{#if selected}
  <ConfirmDialog
    open
    title="Choose a folder for the original"
    message={`Select a folder for ${selected.path}. You’ll confirm the destination before the source and converted output are checked again.`}
    confirmLabel="Choose folder"
    oncancel={() => (selected = undefined)}
    onconfirm={() => {
      const action = selected;
      selected = undefined;
      if (action) void model.reviewOriginal(action.id, 'move');
    }}
  />
{/if}

<style>
  .original-review {
    margin-top: 18px;
    border-top: 1px solid var(--border, #555);
    padding-top: 12px;
  }
  .review-heading {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }
  .review-actions,
  .review-entry-heading {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }
  h3 {
    margin: 0;
    font-size: calc(12px * var(--text-scale, 1));
  }
  article {
    margin-top: 12px;
    overflow-wrap: anywhere;
  }
  article p,
  article ul {
    margin: 6px 0;
    font-size: calc(12px * var(--text-scale, 1));
  }
</style>
