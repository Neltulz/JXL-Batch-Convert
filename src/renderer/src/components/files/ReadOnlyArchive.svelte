<script lang="ts">
  import type { ArchivedQueue } from '../../../../shared/types';
  import Button from '../ui/controls/Button.svelte';
  import Disclosure from '../ui/layout/Disclosure.svelte';
  import RecoveryEntries from './RecoveryEntries.svelte';
  let { archive }: { archive: ArchivedQueue } = $props();
  let open = $state(false);
  let page = $state(0);
  const pageSize = 50;
  const results = $derived(archive.results ?? []);
  const pages = $derived(Math.max(1, Math.ceil(results.length / pageSize)));
  const visible = $derived(results.slice(page * pageSize, (page + 1) * pageSize));
  $effect(() => { if (page >= pages) page = pages - 1; });
</script>

<Disclosure compact bind:open label={archive.path}>
  {#if open}
    {#if archive.recoveryEntries?.length}<RecoveryEntries entries={archive.recoveryEntries} />{/if}
    {#if results.length}
      <ul aria-label="Archived results">
        {#each visible as result}
          <li>{result.name}: {result.status}{#if result.message} — {result.message}{/if}{#if result.outputPath}<br /><span class="detail">Output: {result.outputPath}</span>{/if}{#if result.reviewIssue}<br /><span class="detail">Source review: {result.reviewIssue}</span>{/if}{#if result.original}<br /><span class="detail">Original: {result.original.sourcePath} · {result.original.message}</span>{#if result.original.destinationPath}<br /><span class="detail">Destination: {result.original.destinationPath}</span>{/if}{#each result.original.reasons as reason}<br /><span class="detail">{reason}</span>{/each}{/if}</li>
        {/each}
      </ul>
      {#if pages > 1}<div class="pagination"><Button disabled={page === 0} onclick={() => page--}>Previous</Button><span>Page {page + 1} of {pages}</span><Button disabled={page + 1 >= pages} onclick={() => page++}>Next</Button></div>{/if}
    {/if}
    {#if !archive.recoveryEntries?.length && !results.length}<p>This archived queue contains no entries.</p>{/if}
  {/if}
</Disclosure>

<style>
  ul { padding-inline-start: 1.2rem; }
  li { margin-block: 0.55rem; overflow-wrap: anywhere; }
  .detail { color: var(--muted); }
  .pagination { display: flex; align-items: center; gap: 0.5rem; }
</style>
