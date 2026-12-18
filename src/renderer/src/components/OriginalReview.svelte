<script lang="ts">
  import type { AppController } from '../lib/controller.svelte';
  import { Button } from './ui/controls';
  import ConfirmDialog from './ui/overlays/ConfirmDialog.svelte';
  let { model }: { model: AppController } = $props();
  let selected = $state<{ id: string; path: string }>();
  const reviews = $derived([
    ...Object.values(model.sessionOriginalReviews).map((entry) => ({ ...entry, session: true })),
    ...model.originalReviews.map((review) => ({ review, canMove: false, session: false }))
  ]);
</script>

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
          onclick={() => model.dismissAllOriginalReviews()}
        >Dismiss all</Button>
        <Button onclick={() => (model.originalReviewOpen = false)}>Close review</Button>
      </div>
    </div>
    <p class="hint">
      Retry failed actions from this session without reconverting. Each retry checks the original and published JXL again and keeps the original action and destination. Retries are available until the next batch or app restart. Restarted or uncertain actions require recovery review.
    </p>
    {#each reviews as { review: entry, canMove, session } (`${session}:${entry.id}`)}
      <article>
        <div class="review-entry-heading">
          <strong>{entry.status}: {entry.sourcePath}</strong>
          <Button
            disabled={model.originalReviewBusy}
            tooltip="Hide this review entry and keep its files and recovery record."
            onclick={() => session ? model.dismissSessionOriginalReview(entry.id) : model.dismissOriginalReviews([entry.id])}
          >Dismiss</Button>
        </div>
        <p>{entry.message}</p>
        {#if entry.destinationPath}<p>{entry.status === 'archived' ? 'Archive' : 'Preserved location'}: {entry.destinationPath}</p>{/if}
        {#if entry.stagingPath}<p>Recycle staging: {entry.stagingPath}</p>{/if}
        <p>Output: {entry.outputPath}</p>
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
