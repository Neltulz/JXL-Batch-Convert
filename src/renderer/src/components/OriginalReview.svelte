<script lang="ts">
  import type { AppController } from '../lib/controller.svelte';
  import { Button } from './ui/controls';
  import ConfirmDialog from './ui/overlays/ConfirmDialog.svelte';
  let { model }: { model: AppController } = $props();
  let selected = $state<{
    id: string;
    path: string;
    action: 'move' | 'archive' | 'recycle' | 'delete';
  }>();
</script>

{#if !model.running && model.originalReviews.length && !model.originalReviewOpen}
  <Button onclick={() => (model.originalReviewOpen = true)}>
    Open original file review ({model.originalReviews.length})
  </Button>
{/if}
{#if !model.running && model.originalReviews.length && model.originalReviewOpen}
  <section class="original-review" aria-label="Original file review">
    <div class="review-heading">
      <h3>Original file review</h3>
      <div class="review-actions">
        <Button
          disabled={model.originalReviewBusy}
          onclick={() =>
            void model.dismissOriginalReviews(model.originalReviews.map((entry) => entry.id))}
        >
          Dismiss all
        </Button>
        <Button onclick={() => (model.originalReviewOpen = false)}>Close review</Button>
      </div>
    </div>
    <p class="hint">
      Review protected originals and interrupted actions below. Closing this review preserves all
      files. Recovery never resumes original actions automatically.
    </p>
    {#each model.originalReviews as entry (entry.id)}
      <article>
        <div class="review-entry-heading">
          <strong>{entry.status}: {entry.sourcePath}</strong>
          <Button
            disabled={model.originalReviewBusy}
            onclick={() => void model.dismissOriginalReviews([entry.id])}
          >
            Dismiss
          </Button>
        </div>
        <p>{entry.message}</p>
        {#if entry.destinationPath}<p>Preserved location: {entry.destinationPath}</p>{/if}
        <p>Output: {entry.outputPath}</p>
        {#if entry.status === 'pending' || entry.status === 'failed' || entry.status === 'blocked'}
          <Button onclick={() => model.retryOriginal(entry.id)}>Retry original action</Button>
        {/if}
        {#if entry.status === 'kept' && entry.reasons.length}
          <Button
            onclick={() => (selected = { id: entry.id, path: entry.sourcePath, action: 'archive' })}
          >
            Archive original with 7-Zip Ultra
          </Button>
          <Button
            onclick={() => (selected = { id: entry.id, path: entry.sourcePath, action: 'move' })}
          >
            Move to preserved folder
          </Button>
          <Button
            onclick={() => (selected = { id: entry.id, path: entry.sourcePath, action: 'recycle' })}
          >
            Move to Recycle Bin
          </Button>
          <Button
            variant="danger"
            onclick={() => (selected = { id: entry.id, path: entry.sourcePath, action: 'delete' })}
          >
            Delete original permanently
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
    title="Confirm original action"
    message={`${selected.action === 'delete' ? 'Permanently delete' : selected.action === 'recycle' ? 'Recycle through a private staging folder' : selected.action === 'archive' ? 'Archive with 7-Zip Ultra and remove the source after verification' : 'Move to the preserved folder'}: ${selected.path}? The source and converted output will be checked again.${selected.action === 'recycle' ? ' Recycle Bin Restore returns the original to staging; failed recycling preserves it there for review.' : ''}`}
    confirmLabel={selected.action === 'delete'
      ? 'Delete permanently'
      : selected.action === 'archive'
        ? 'Archive original'
        : selected.action === 'recycle'
          ? 'Recycle original'
          : 'Move original'}
    destructive={selected.action === 'delete'}
    oncancel={() => (selected = undefined)}
    onconfirm={() => {
      const action = selected;
      selected = undefined;
      if (action) void model.reviewOriginal(action.id, action.action);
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
    font-size: 14px;
  }
  article {
    margin-top: 12px;
    overflow-wrap: anywhere;
  }
  article p,
  article ul {
    margin: 6px 0;
    font-size: 12px;
  }
</style>
