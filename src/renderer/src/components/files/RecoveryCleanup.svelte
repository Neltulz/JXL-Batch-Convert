<script lang="ts">
  import type { AppController } from '../../lib/controller.svelte';
  import type { OriginalReview, RecoveryCleanupPreview, RecoveryCleanupResult } from '../../../../shared/types';
  import { bytes } from '../../lib/format';
  import Button from '../ui/controls/Button.svelte';
  import Dialog from '../ui/overlays/Dialog.svelte';

  let { model }: { model: AppController } = $props();
  let open = $state(false);
  let loading = $state(false);
  let busy = $state(false);
  let plan = $state<RecoveryCleanupPreview | null>(null);
  let result = $state<RecoveryCleanupResult | null>(null);
  let error = $state('');
  let page = $state(0);
  let failurePage = $state(0);
  let retainedPage = $state(0);
  let retainedAfter = $state<string[]>([]);
  let sessionReviews = $state<{ key: string; review: OriginalReview; canMove: boolean }[]>([]);
  let sessionFingerprint = '';
  let clearedSessionCount = $state(0);
  let generation = 0;
  const pageSize = 50;
  const unavailable = $derived(!model.ready || model.running || model.originalReviewBusy || model.sessionRestoring || model.savedForLaterBusy);
  function captureSessionReviews(): { key: string; review: OriginalReview; canMove: boolean }[] {
    return Object.entries(model.sessionOriginalReviews)
      .sort(([a], [b]) => a.localeCompare(b))
      .map(([key, { review, canMove }]) => ({ key, canMove, review: { ...review, reasons: [...review.reasons] } }));
  }
  const sessionRows = $derived.by(() => sessionReviews.flatMap(({ key, review }) => [
    { path: review.sourcePath, label: 'In-memory review — cleared on success', detail: `${review.status} · ${review.message || 'Original action review'} (${key})` },
    ...[
      { path: review.outputPath, detail: 'Output' },
      { path: review.destinationPath, detail: 'Destination' },
      { path: review.stagingPath, detail: 'Staging' }
    ].filter((entry): entry is { path: string; detail: string } => Boolean(entry.path))
      .map((entry) => ({ path: entry.path, label: 'Referenced path — context', detail: entry.detail }))
  ]));
  const index = $derived.by(() => {
    let total = 0;
    const spans = (plan?.items ?? []).map((item) => {
      const start = total;
      total += 1 + item.entries.length;
      return { item, start, end: total };
    });
    const sessionStart = total;
    total += sessionRows.length;
    const retainedStart = total;
    total += plan?.retained.length ?? 0;
    return { spans, sessionStart, retainedStart, total };
  });
  const pages = $derived(Math.max(1, Math.ceil(index.total / pageSize)));
  const visible = $derived.by(() => {
    const begin = page * pageSize;
    const end = begin + pageSize;
    const rows: { key: string; path: string; label: string; detail: string; warning?: string }[] = [];
    for (const { item, start, end: itemEnd } of index.spans) {
      if (itemEnd <= begin) continue;
      if (start >= end) break;
      if (start >= begin) rows.push({
        key: `${start}`, path: item.path, label: item.category,
        detail: item.directory ? 'Folder in app data' : `${bytes(item.bytes)} · app data file`,
        warning: item.warning ?? undefined
      });
      const first = Math.max(0, begin - start - 1);
      const last = Math.min(item.entries.length, end - start - 1);
      for (let i = first; i < last; i++) {
        const entry = item.entries[i];
        rows.push({ key: `${start + i + 1}`, path: entry.path,
          label: 'Referenced path — context', detail: entry.state });
      }
    }
    const firstSession = Math.max(0, begin - index.sessionStart);
    const lastSession = Math.min(sessionRows.length, end - index.sessionStart);
    for (let i = firstSession; i < lastSession; i++) {
      rows.push({ key: `${index.sessionStart + i}`, ...sessionRows[i] });
    }
    const retained = plan?.retained ?? [];
    const firstRetained = Math.max(0, begin - index.retainedStart);
    const lastRetained = Math.min(retained.length, end - index.retainedStart);
    for (let i = firstRetained; i < lastRetained; i++) {
      rows.push({ key: `${index.retainedStart + i}`, path: retained[i],
        label: 'Preserved — not deleted', detail: 'Unrecognized app-data entry; kept.' });
    }
    return rows;
  });
  const failurePages = $derived(Math.max(1, Math.ceil((result?.failures.length ?? 0) / pageSize)));
  const visibleFailures = $derived(result?.failures.slice(failurePage * pageSize, (failurePage + 1) * pageSize) ?? []);
  const retainedPages = $derived(Math.max(1, Math.ceil(retainedAfter.length / pageSize)));
  const visibleRetained = $derived(retainedAfter.slice(retainedPage * pageSize, (retainedPage + 1) * pageSize));

  async function review(): Promise<void> {
    if (unavailable || loading || busy) return;
    const request = ++generation;
    plan = null; result = null; error = ''; page = 0; failurePage = 0; retainedPage = 0; retainedAfter = []; sessionReviews = []; clearedSessionCount = 0;
    open = true; loading = true;
    try {
      const response = await window.desktop.previewRecoveryCleanup();
      if (request === generation) {
        sessionReviews = captureSessionReviews();
        sessionFingerprint = JSON.stringify(sessionReviews);
        plan = response;
      }
    } catch (cause) {
      if (request === generation) error = cause instanceof Error ? cause.message : typeof cause === 'string' ? cause : 'Could not review recovery data.';
    } finally {
      if (request === generation) loading = false;
    }
  }
  async function clear(): Promise<void> {
    if (!plan || (!plan.items.length && !sessionReviews.length) || unavailable || busy || loading) return;
    if (JSON.stringify(captureSessionReviews()) !== sessionFingerprint) {
      plan = null;
      error = 'In-memory reviews changed after this review was prepared. Review the cleanup again before deleting anything.';
      return;
    }
    busy = true;
    model.originalReviewBusy = true;
    error = '';
    let complete = false;
    try {
      result = await window.desktop.commitRecoveryCleanup(plan.token);
      retainedAfter = plan.retained;
      const sessionUnchanged = JSON.stringify(captureSessionReviews()) === sessionFingerprint;
      complete = result.failures.length === 0 && sessionUnchanged;
      if (!sessionUnchanged) error = 'New or changed in-memory reviews were retained. Review the cleanup again to clear them.';
    } catch (cause) {
      const reason = cause instanceof Error ? cause.message : typeof cause === 'string' ? cause : 'The cleanup could not be completed.';
      error = `${reason} Some items may already have been removed. Refresh and review a new plan before trying again.`;
    } finally {
      model.originalReviewBusy = false;
      const refresh = model.refreshAfterRecoveryCleanup(
        complete,
        () => JSON.stringify(captureSessionReviews()) === sessionFingerprint
      );
      plan = null;
      try {
        const sessionCleared = await refresh;
        if (complete && sessionCleared) clearedSessionCount = sessionReviews.length;
        else if (complete) error = 'New or changed in-memory reviews were retained. Review the cleanup again to clear them.';
      }
      catch { error = `${error ? `${error} ` : ''}Recovery data could not be refreshed. Reopen the application to check the remaining records.`; }
      busy = false;
    }
  }
  function close(): void {
    generation++;
    loading = false;
    plan = null;
  }
</script>

<Button size="sm" variant="danger" disabled={unavailable || busy} onclick={review}>Permanently clear recovery history…</Button>
{#if open}
<Dialog bind:open title="Permanently clear recovery history?" wide dismissible={!busy} onclose={close}>
  <div class="cleanup-review">
    <p class="warning">This permanently deletes the listed app-owned recovery records and retained artifacts. Interrupted operations can no longer be recovered from those records. Source images and published output files outside app data are not deleted.</p>
    {#if loading}<p role="status">Preparing the itemized review…</p>{/if}
    {#if error}<p role="alert" class="error">{error}</p>{/if}
    {#if plan}
      <p>{plan.items.length.toLocaleString()} app-data items to delete · {sessionReviews.length.toLocaleString()} in-memory reviews to clear · {plan.retained.length.toLocaleString()} unrecognized entries kept · {index.total.toLocaleString()} total review rows. Referenced paths are shown for context; any app-data item separately listed in the plan will be deleted.</p>
      {#if !plan.items.length && !sessionReviews.length}<p>No recovery data is available to delete.</p>{/if}
      {#if index.total}
        <ol class="items" aria-label="Items in the cleanup plan" start={page * pageSize + 1}>
          {#each visible as row (row.key)}
            <li><strong>{row.label}</strong><span class="path">{row.path}</span><small>{row.detail}</small>{#if row.warning}<span class="item-warning">{row.warning}</span>{/if}</li>
          {/each}
        </ol>
        <div class="pagination" aria-label="Cleanup review pages">
          <Button size="sm" disabled={busy || page === 0} onclick={() => page--}>Previous</Button>
          <span>Page {page + 1} of {pages}</span>
          <Button size="sm" disabled={busy || page + 1 >= pages} onclick={() => page++}>Next</Button>
        </div>
      {/if}
    {/if}
    {#if result}
      <p role="status">{result.deleted.toLocaleString()} app-data items deleted. {result.failures.length.toLocaleString()} could not be deleted.</p>
      {#if clearedSessionCount}<p>{clearedSessionCount.toLocaleString()} in-memory reviews cleared.</p>{/if}
      {#if result.failures.length}
        <ol class="items failures" aria-label="Items not deleted" start={failurePage * pageSize + 1}>
          {#each visibleFailures as failure}<li><strong>{failure.path}</strong><span>{failure.error}</span></li>{/each}
        </ol>
        {#if failurePages > 1}<div class="pagination" aria-label="Cleanup failure pages">
          <Button size="sm" disabled={failurePage === 0} onclick={() => failurePage--}>Previous</Button>
          <span>Page {failurePage + 1} of {failurePages}</span>
          <Button size="sm" disabled={failurePage + 1 >= failurePages} onclick={() => failurePage++}>Next</Button>
        </div>{/if}
      {/if}
      {#if retainedAfter.length}
        <p>{retainedAfter.length.toLocaleString()} unrecognized app-data entries were left untouched.</p>
        <ol class="items" aria-label="Entries left untouched" start={retainedPage * pageSize + 1}>
          {#each visibleRetained as path}<li><strong>Preserved — not deleted</strong><span>{path}</span></li>{/each}
        </ol>
        {#if retainedPages > 1}<div class="pagination" aria-label="Preserved entries pages">
          <Button size="sm" disabled={retainedPage === 0} onclick={() => retainedPage--}>Previous</Button>
          <span>Page {retainedPage + 1} of {retainedPages}</span>
          <Button size="sm" disabled={retainedPage + 1 >= retainedPages} onclick={() => retainedPage++}>Next</Button>
        </div>{/if}
      {/if}
    {/if}
  </div>
  {#snippet footer()}
    <Button disabled={busy} onclick={() => { open = false; close(); }}>{result || error ? 'Close' : 'Cancel'}</Button>
    {#if plan}<Button variant="danger" disabled={busy || unavailable || (!plan.items.length && !sessionReviews.length)} onclick={clear}>{busy ? 'Deleting…' : 'Delete permanently'}</Button>{/if}
  {/snippet}
</Dialog>
{/if}

<style>
  .cleanup-review { display: grid; gap: 10px; min-width: 0; }
  p { margin: 0; }
  .warning { border-inline-start: 3px solid var(--warning, light-dark(#805400, #e3b341)); padding: 7px 10px; background: color-mix(in srgb, var(--warning, #d29922) 10%, var(--bg)); }
  .error { color: var(--danger); overflow-wrap: anywhere; }
  .items { display: grid; gap: 4px; max-height: min(42vh, 420px); overflow: auto; scrollbar-gutter: stable both-edges; margin: 0; padding: 0 0 0 26px; }
  li { min-width: 0; padding: 4px 6px; border: 1px solid var(--border); border-radius: 5px; overflow-wrap: anywhere; }
  li strong, li span, li small { display: block; }
  li strong { color: var(--accent-secondary); }
  li small { color: var(--muted); }
  .item-warning { color: var(--warning, light-dark(#805400, #e3b341)); }
  .failures strong { color: var(--danger); }
  .pagination { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }
</style>
