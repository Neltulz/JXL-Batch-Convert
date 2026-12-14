<script lang="ts">
  import type { RecycleReview } from '../../../../shared/types';
  import Button from '../ui/controls/Button.svelte';
  import Disclosure from '../ui/layout/Disclosure.svelte';
  let { entries }: { entries: RecycleReview[] } = $props();
  let open = $state(false);
  let page = $state(0);
  const size = 50;
  const pages = $derived(Math.max(1, Math.ceil(entries.length / size)));
  const visible = $derived(entries.slice(page * size, (page + 1) * size));
  $effect(() => { if (page >= pages) page = pages - 1; });
  const labels: Record<RecycleReview['disposition'], string> = {
    'intent-outcome-unknown': 'Intent recorded · staging outcome unknown',
    'staged-needs-review': 'Staging recorded · review required',
    'handoff-attempted-unknown': 'Handoff attempted · outcome unknown',
    'handoff-returned-unverified': 'Handoff returned · recycle status unverified',
    'invalid-needs-review': 'Invalid or incomplete record · review required'
  };
</script>

<Disclosure compact bind:open label={`Recycle staging records (${entries.length})`}>
  {#if open}
    <p>Records are unverified and read-only. No action has resumed automatically.</p>
    <ul aria-label="Recycle staging records">
      {#each visible as record, index (`${record.id}-${page * size + index}`)}
        <li>
          <span>{record.sourcePath ?? record.id}</span><br />
          <span class="detail">{labels[record.disposition]}</span>
          {#if record.outputPath}<br /><span class="detail">Output: {record.outputPath}</span>{/if}
          {#if record.stagingPath}<br /><span class="detail">Staging: {record.stagingPath}</span>{/if}
          {#each record.issues as issue}<br /><span class="detail">{issue}</span>{/each}
        </li>
      {/each}
    </ul>
    {#if pages > 1}<div class="pagination"><Button disabled={page === 0} onclick={() => page--}>Previous</Button><span>Page {page + 1} of {pages}</span><Button disabled={page + 1 >= pages} onclick={() => page++}>Next</Button></div>{/if}
  {/if}
</Disclosure>

<style>
  ul { padding-inline-start: 1.2rem; }
  li { margin-block: 0.55rem; overflow-wrap: anywhere; }
  .detail { color: var(--muted); }
  .pagination { display: flex; align-items: center; gap: 0.5rem; }
</style>
