<script lang="ts">
  import type { OriginalReview } from '../../../shared/types';
  import Button from './ui/controls/Button.svelte';
  import NoLagTooltipTrigger from './ui/overlays/NoLagTooltipTrigger.svelte';
  import { noLagTooltip, type TooltipContent } from './ui/overlays/no-lag-tooltip';

  let {
    entry, recovery, disabled, onretry, onmove, ondismiss
  }: {
    entry: OriginalReview;
    recovery: boolean;
    disabled: boolean;
    onretry?: () => void;
    onmove?: () => void;
    ondismiss: () => void;
  } = $props();

  const statuses = {
    pending: { label: 'Pending', tone: 'info' },
    kept: { label: 'Kept', tone: 'info' },
    moved: { label: 'Moved', tone: 'success' },
    archived: { label: 'Archived', tone: 'success' },
    recycled: { label: 'Recycled', tone: 'success' },
    deleted: { label: 'Deleted', tone: 'success' },
    blocked: { label: 'Blocked', tone: 'warning' },
    failed: { label: 'Failed', tone: 'danger' },
    uncertain: { label: 'Uncertain', tone: 'warning' }
  } satisfies Record<OriginalReview['status'], { label: string; tone: string }>;

  const storage = {
    interrupted: { label: 'Review only', detail: 'Interrupted · Review only' },
    restored: { label: 'Earlier batch', detail: 'Saved from an earlier batch or session' },
    saved: { label: 'Saved retry', detail: 'Current batch · Saved for later' },
    session: { label: 'Session only', detail: 'Current batch only · Could not save for later' }
  };

  const status = $derived(statuses[entry.status]);
  const retention = $derived(entry.retryStorage ? storage[entry.retryStorage] : undefined);
  const retainUnlessSmaller = $derived(entry.retryStorage && entry.keepIfNotSmaller && entry.retryAction !== 'move');
  const retainRule = 'Keep the original unless the JXL is smaller.';
  const source = $derived(entry.sourcePath || 'Saved action unavailable');
  const filename = $derived(source.split(/[\\/]/).at(-1) || source);
  const temporaryHide = $derived(Boolean(entry.retryStorage && entry.retryStorage !== 'interrupted'));
  const paths = $derived([
    { label: 'Source', value: entry.sourcePath },
    {
      label: entry.status === 'archived' ? 'Archive' : entry.retryAction === 'move' ? 'Move destination' : 'Preserved location',
      value: entry.destinationPath
    },
    { label: 'Recycle staging', value: entry.stagingPath },
    { label: 'Output', value: entry.outputPath }
  ]);
  const details: TooltipContent = $derived({
    heading: status.label,
    text: entry.message,
    rows: [
      ...paths.flatMap(({ label, value }) => value ? [{ label, value }] : []),
      ...entry.reasons.map((value) => ({ label: 'Reason', value }))
    ],
    footer: [retention?.detail, retainUnlessSmaller ? retainRule : undefined].filter(Boolean).join(' · ')
  });
</script>

<article class:compact={!recovery} data-tone={status.tone}>
  <div class="entry-heading">
    <span class="review-status"><span aria-hidden="true">{status.tone === 'warning' ? '⚠' : status.tone === 'danger' ? '!' : status.tone === 'success' ? '✓' : '●'}</span> {status.label}</span>
    <strong use:noLagTooltip={recovery ? undefined : details}>{filename}</strong>
    {#if !recovery}<NoLagTooltipTrigger text={details} label={'Original file details for ' + filename} />{/if}
    <Button
      class="hide-action"
      size="sm"
      variant="ghost"
      {disabled}
      tooltip={temporaryHide
        ? 'Hide this entry. Refresh original actions in Recovery to see any saved retry.'
        : 'Hide this review entry and keep its files and recovery record.'}
      onclick={ondismiss}
    >{temporaryHide ? 'Hide until refresh' : 'Dismiss'}</Button>
  </div>

  {#if recovery}
    {#if retention}<p class="retention">{retention.detail}</p>{/if}
    {#if retainUnlessSmaller}<p class="retain-rule">{retainRule}</p>{/if}
    {#if entry.message}<p class="review-message">{entry.message}</p>{/if}
    <dl class="review-paths">
      {#each paths as { label, value } (label)}
        {#if value}<div><dt>{label}</dt><dd>{value}</dd></div>{/if}
      {/each}
    </dl>
    {#if entry.reasons.length}
      <ul>
        {#each entry.reasons as reason}<li>{reason}</li>{/each}
      </ul>
    {/if}
  {:else if retention || entry.message}
    <p class="entry-summary" use:noLagTooltip={details}>
      {#if retention}<span>{retention.label}</span>{/if}
      {#if retention && entry.message}<span aria-hidden="true"> · </span>{/if}
      {entry.message}
    </p>
  {/if}

  {#if !recovery}
    <details class="full-details">
      <summary>Details</summary>
      {#if entry.message}<p>{entry.message}</p>{/if}
      {#each paths as { label, value } (label)}
        {#if value}<p><strong>{label}:</strong> {value}</p>{/if}
      {/each}
      {#each entry.reasons as reason}<p><strong>Reason:</strong> {reason}</p>{/each}
      {#if retention}<p>{retention.detail}</p>{/if}
      {#if retainUnlessSmaller}<p>{retainRule}</p>{/if}
    </details>
  {/if}

  {#if onretry || onmove}<div class="entry-actions">
    {#if onretry}
      <Button
        size="sm"
        {disabled}
        tooltip="Retry this action without reconverting. You’ll confirm the original action and destination before both files are checked again."
        onclick={onretry}
      >Retry {recovery ? 'original ' : ''}{entry.retryAction}…</Button>
    {/if}
    {#if onmove}
      <Button size="sm" {disabled} onclick={onmove}>
        {recovery ? 'Choose folder to move original…' : 'Move to folder…'}
      </Button>
    {/if}
  </div>{/if}
</article>

<style>
  article {
    --entry-tone: color-mix(in srgb, var(--text) 55%, var(--accent-secondary));
    display: grid;
    gap: 5px;
    min-width: 0;
    padding: 7px 8px;
    border: 1px solid var(--border);
    border-inline-start: 3px solid var(--entry-tone);
    border-radius: 6px;
    background: color-mix(in srgb, var(--entry-tone) 5%, var(--panel));
    font-size: calc(12px * var(--text-scale, 1));
    overflow-wrap: anywhere;
  }
  article[data-tone='warning'] { --entry-tone: var(--warning, light-dark(#8a5d00, #e3b341)); }
  article[data-tone='danger'] { --entry-tone: var(--danger); }
  article[data-tone='success'] { --entry-tone: var(--success); }
  .entry-heading {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }
  .entry-heading strong {
    flex: 1;
    min-width: 0;
  }
  .entry-heading :global(.hide-action) {
    flex: none;
    min-height: 24px;
    padding: 2px 4px;
    color: var(--muted);
  }
  .entry-heading :global(.hide-action:hover:enabled) { color: var(--text); }
  .review-status {
    display: inline-flex;
    flex: none;
    align-items: center;
    gap: 3px;
    padding: 2px 7px;
    border: 1px solid color-mix(in srgb, var(--entry-tone) 40%, transparent);
    border-radius: 4px;
    color: var(--entry-tone);
    background: color-mix(in srgb, var(--entry-tone) 13%, transparent);
    font-size: .92em;
    font-weight: 650;
  }
  .retention { color: var(--muted); font-size: .92em; }
  .retain-rule { color: var(--text); }
  .review-message {
    padding: 6px 8px;
    border-radius: 4px;
    border-inline-start: 2px solid var(--entry-tone);
    background: color-mix(in srgb, var(--entry-tone) 9%, var(--bg));
    color: var(--text);
    line-height: 1.45;
  }
  .review-paths { display: grid; gap: 3px; margin: 0; min-width: 0; }
  .review-paths div { display: grid; grid-template-columns: minmax(90px, max-content) minmax(0, 1fr); gap: 3px 10px; }
  .review-paths dt { color: var(--muted); font-size: .92em; }
  .review-paths dd { margin: 0; min-width: 0; overflow-wrap: anywhere; color: var(--text); }
  p, ul { margin: 0; }
  .full-details { min-width: 0; color: var(--muted); overflow-wrap: anywhere; }
  .full-details summary { cursor: pointer; color: var(--accent-secondary); }
  .full-details p { margin-top: 4px; }
  .compact .entry-heading strong,
  .entry-summary {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .entry-summary { color: var(--muted); }
  .entry-summary span { color: var(--entry-tone); }
  .entry-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }
  .compact .entry-actions :global(.ui-button) {
    min-height: 24px;
    padding: 2px 6px;
    font-size: calc(11px * var(--text-scale, 1));
  }
</style>
