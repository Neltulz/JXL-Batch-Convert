<script lang="ts">
  import type { ArchivedQueue, ConversionResult, OriginalReview, RecoveryEntry, RecycleReview } from '../../../../shared/types';
  import Button from '../ui/controls/Button.svelte';
  import Disclosure from '../ui/layout/Disclosure.svelte';
  import RecoveryEntries from './RecoveryEntries.svelte';
  import ReadOnlyArchive from './ReadOnlyArchive.svelte';
  import RecycleRecovery from './RecycleRecovery.svelte';
  let { entries, originals, results, archives = [], recycle = [] }: { entries: RecoveryEntry[]; originals: OriginalReview[]; results: ConversionResult[]; archives?: ArchivedQueue[]; recycle?: RecycleReview[] } = $props();
  let originalsOpen = $state(false);
  let resultsOpen = $state(false);
  let archivesOpen = $state(false);
  let originalPage = $state(0);
  let resultPage = $state(0);
  const pageSize = 50;
  const originalPages = $derived(Math.max(1, Math.ceil(originals.length / pageSize)));
  const resultPages = $derived(Math.max(1, Math.ceil(results.length / pageSize)));
  const visibleOriginals = $derived(originals.slice(originalPage * pageSize, (originalPage + 1) * pageSize));
  const visibleResults = $derived(results.slice(resultPage * pageSize, (resultPage + 1) * pageSize));
  $effect(() => { if (originalPage >= originalPages) originalPage = originalPages - 1; });
  $effect(() => { if (resultPage >= resultPages) resultPage = resultPages - 1; });
</script>

<section class="recovery" aria-label="Read-only recovery information">
  <h2>Recovery information</h2>
  <p>Read-only while the migration is in progress. No file actions are available.</p>
  {#if entries.length}<RecoveryEntries {entries} />{/if}
  {#if recycle.length}<RecycleRecovery entries={recycle} />{/if}
  {#if originals.length}
    <Disclosure compact bind:open={originalsOpen} label={`Original-file records (${originals.length})`}>
      {#if originalsOpen}
        <ul aria-label="Original-file records">
          {#each visibleOriginals as record (record.id)}
            <li><span>{record.sourcePath}</span><br /><span class="detail">{record.message}</span>{#if record.outputPath}<br /><span class="detail">Output: {record.outputPath}</span>{/if}{#if record.destinationPath}<br /><span class="detail">Destination: {record.destinationPath}</span>{/if}{#each record.reasons as reason}<br /><span class="detail">{reason}</span>{/each}</li>
          {/each}
        </ul>
        {#if originalPages > 1}<div class="pagination"><Button disabled={originalPage === 0} onclick={() => originalPage--}>Previous</Button><span>Page {originalPage + 1} of {originalPages}</span><Button disabled={originalPage + 1 >= originalPages} onclick={() => originalPage++}>Next</Button></div>{/if}
      {/if}
    </Disclosure>
  {/if}
  {#if results.length}
    <Disclosure compact bind:open={resultsOpen} label={`Previous results (${results.length})`}>
      {#if resultsOpen}
        <ul aria-label="Previous results">
          {#each visibleResults as result}<li>{result.name}: {result.status}{#if result.message} — {result.message}{/if}{#if result.outputPath}<br /><span class="detail">Output: {result.outputPath}</span>{/if}{#if result.reviewIssue}<br /><span class="detail">Source review: {result.reviewIssue}</span>{/if}{#if result.original}<br /><span class="detail">Original: {result.original.sourcePath} · {result.original.message}</span>{#if result.original.destinationPath}<br /><span class="detail">Destination: {result.original.destinationPath}</span>{/if}{#each result.original.reasons as reason}<br /><span class="detail">{reason}</span>{/each}{/if}</li>{/each}
        </ul>
        {#if resultPages > 1}<div class="pagination"><Button disabled={resultPage === 0} onclick={() => resultPage--}>Previous</Button><span>Page {resultPage + 1} of {resultPages}</span><Button disabled={resultPage + 1 >= resultPages} onclick={() => resultPage++}>Next</Button></div>{/if}
      {/if}
    </Disclosure>
  {/if}
  {#if archives.length}
    <Disclosure compact bind:open={archivesOpen} label={`Archived batch records (${archives.length})`}>
      {#if archivesOpen}{#each archives as archive (archive.path)}<ReadOnlyArchive {archive} />{/each}{/if}
    </Disclosure>
  {/if}
  {#if !entries.length && !originals.length && !results.length && !archives.length}<p>No Tauri recovery records found.</p>{/if}
</section>

<style>
  .recovery { padding: 12px 18px; overflow: auto; scrollbar-gutter: stable both-edges; flex: 0 1 auto; }
  h2 { font-size: 1rem; margin: 0 0 0.5rem; }
  p { color: var(--muted); }
  ul { padding-inline-start: 1.2rem; }
  li { margin-block: 0.55rem; overflow-wrap: anywhere; }
  .detail { color: var(--muted); }
  .pagination { display: flex; align-items: center; gap: 0.5rem; }
</style>
