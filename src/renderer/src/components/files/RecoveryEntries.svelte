<script lang="ts">
  import type { RecoveryEntry } from '../../../../shared/types';
  import Disclosure from '../ui/layout/Disclosure.svelte';
  import Button from '../ui/controls/Button.svelte';

  let { entries, inspectable = false, embedded = false }: { entries: RecoveryEntry[]; inspectable?: boolean; embedded?: boolean } = $props();
  let open = $state(false);
  let page = $state(0);
  let inspected = $state<Record<string, RecoveryEntry>>({});
  let inspecting = $state<string | null>(null);
  let inspectionError = $state('');
  const pageSize = 50;
  const pages = $derived(Math.max(1, Math.ceil(entries.length / pageSize)));
  const visible = $derived(entries.slice(page * pageSize, (page + 1) * pageSize));
  $effect(() => { if (page >= pages) page = pages - 1; });

  const disposition: Record<RecoveryEntry['disposition'], string> = {
    pendingNeedsApproval: 'Not started · review required',
    interruptedNeedsApproval: 'Interrupted · review required',
    sourceNeedsReview: 'Source needs review',
    sourceChangedNeedsReview: 'Source changed · review required',
    identityUnverified: 'Source identity not verified',
    completedForReview: 'Finished · available for review',
    artifactNeedsReview: 'Retained batch artifact · review required'
  };
  async function inspect(id: string) {
    inspecting = id;
    inspectionError = '';
    try {
      const result = await window.desktop.inspectRecoveryEntry(id);
      inspected = { ...inspected, [id]: result };
    } catch {
      inspectionError = 'The recovery entry could not be inspected safely.';
    } finally {
      inspecting = null;
    }
  }
</script>

{#snippet content()}
    <p>These records are read-only. No file action has been resumed.</p>
    {#if inspectionError}<p role="alert">{inspectionError}</p>{/if}
    <ul aria-label="Recovery records">
      {#each visible as entry (entry.id)}
        <li><span class="path">{entry.path}</span><br /><span class="detail">{disposition[inspected[entry.id]?.disposition ?? entry.disposition]}{#if entry.artifactKind} · {entry.artifactKind}{:else} · {entry.state}{/if}{#if entry.reviewIssue} · {entry.reviewIssue === 'output-uncertain' ? 'Output publication requires review' : 'Source review required'}{/if}</span>{#if inspectable && !entry.artifactKind && ['pending', 'active', 'failed'].includes(entry.state)} <Button disabled={inspecting !== null} onclick={() => inspect(entry.id)}>{inspecting === entry.id ? 'Checking…' : 'Verify source'}</Button>{/if}</li>
      {/each}
    </ul>
    {#if pages > 1}
      <div class="pagination" aria-label="Recovery pages">
        <Button disabled={page === 0} onclick={() => page--}>Previous</Button>
        <span>Page {page + 1} of {pages}</span>
        <Button disabled={page + 1 >= pages} onclick={() => page++}>Next</Button>
      </div>
    {/if}
{/snippet}
{#if embedded}
  {@render content()}
{:else}
  <Disclosure compact bind:open label={`Recovery details (${entries.length})`}>
    {#if open}{@render content()}{/if}
  </Disclosure>
{/if}

<style>
  ul { padding-inline-start: 1.2rem; }
  li { margin-block: 0.55rem; overflow-wrap: anywhere; }
  .detail { color: var(--muted); }
  .pagination { display: flex; align-items: center; gap: 0.5rem; }
</style>
