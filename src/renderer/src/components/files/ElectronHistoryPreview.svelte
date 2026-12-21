<script lang="ts">
  import type { ElectronHistoryPreview, Settings } from '../../../../shared/types';
  import Button from '../ui/controls/Button.svelte';
  import Disclosure from '../ui/layout/Disclosure.svelte';
  import RecoveryEntries from './RecoveryEntries.svelte';
  let { onimport }: { onimport?: (settings: Settings) => void } = $props();
  let preview = $state<ElectronHistoryPreview | null>(null);
  let busy = $state(false);
  let error = $state('');
  let imported = $state(false);
  let settingsOpen = $state(false);
  let originalsOpen = $state(false);
  let issuesOpen = $state(false);
  let originalPage = $state(0);
  let issuePage = $state(0);
  const pageSize = 50;
  const originalPages = $derived(Math.max(1, Math.ceil((preview?.originalReviews.length ?? 0) / pageSize)));
  const issuePages = $derived(Math.max(1, Math.ceil((preview?.issues.length ?? 0) / pageSize)));
  const originals = $derived(preview?.originalReviews.slice(originalPage * pageSize, (originalPage + 1) * pageSize) ?? []);
  const issues = $derived(preview?.issues.slice(issuePage * pageSize, (issuePage + 1) * pageSize) ?? []);
  async function openPreview(): Promise<void> {
    busy = true; error = ''; imported = false; preview = null;
    try {
      const result = await window.desktop.previewElectronHistory();
      if (result) { preview = result; originalPage = 0; issuePage = 0; }
    } catch (failure) {
      error = failure instanceof Error ? failure.message : typeof failure === 'string' ? failure : 'Unable to inspect the selected folder.';
    } finally { busy = false; }
  }
  async function importSettings(): Promise<void> {
    const token = preview?.settingsToken;
    if (!token || !preview) return;
    preview.settingsToken = null;
    busy = true; error = '';
    try {
      const settings = await window.desktop.importPreviewedElectronSettings(token);
      onimport?.(settings);
      imported = true;
    } catch (failure) {
      error = failure instanceof Error ? failure.message : typeof failure === 'string' ? failure : 'Unable to import settings.';
    } finally { busy = false; }
  }
</script>

<section class="electron-preview" aria-label="Electron history preview">
  <Button disabled={busy} onclick={openPreview}>{busy ? 'Opening preview…' : 'Preview Electron history…'}</Button>
  <p>Preview is read-only; Electron may still be writing.</p>
  {#if error}<p role="alert">{error}</p>{/if}
  {#if preview}
    <p><strong>Read-only preview.</strong> Electron may still be writing; consistency is unverified. This is not a complete profile inventory. No original files or recovery records are changed or resumed.</p>
    <p>Selected folder: {preview.profilePath}</p>
    {#if preview.settings}
      <Disclosure compact bind:open={settingsOpen} label={imported ? 'Electron settings (source)' : 'Saved settings (not applied)'}>
        {#if settingsOpen}<pre>{JSON.stringify(preview.settings, null, 2)}</pre>
          <p>Import keeps originals, enables protection, uses rename-new for conflicts, and selects the bundled encoder. Existing Tauri settings are never replaced.</p>
          {#if preview.settingsToken}<Button disabled={busy} onclick={importSettings}>Import these settings</Button>{/if}
          {#if imported}<p role="status">Settings imported. Conversion remains disabled.</p>{/if}
        {/if}
      </Disclosure>
    {/if}
    {#each preview.queues as queue (queue.sourcePath)}
      <Disclosure compact label={`${queue.archived ? 'Archived' : 'Current'} queue: ${queue.sourcePath}`}>
        {#if queue.entries.length}<RecoveryEntries entries={queue.entries} />{:else}<p>No queue entries.</p>{/if}
        {#if queue.unverifiedResultCount}<p>{queue.unverifiedResultCount} result record(s) are unverified and are not displayed.</p>{/if}
      </Disclosure>
    {/each}
    {#if preview.originalReviews.length}
      <Disclosure compact bind:open={originalsOpen} label={`Original-file records (${preview.originalReviews.length})`}>
        {#if originalsOpen}<ul>{#each originals as item (item.id)}<li>{item.sourcePath}<br /><span class="detail">{item.message} · {item.recordedStatus} · {item.phase}{item.dismissed ? ' · dismissed' : ''} · identity unverified</span>{#if item.outputPath}<br /><span class="detail">Output: {item.outputPath}</span>{/if}{#if item.destinationPath}<br /><span class="detail">Destination: {item.destinationPath}</span>{/if}{#if item.stagingPath}<br /><span class="detail">Staging: {item.stagingPath}</span>{/if}{#each item.reasons as reason}<br /><span class="detail">{reason}</span>{/each}</li>{/each}</ul>
          {#if originalPages > 1}<div class="pagination"><Button disabled={originalPage === 0} onclick={() => originalPage--}>Previous</Button><span>Page {originalPage + 1} of {originalPages}</span><Button disabled={originalPage + 1 >= originalPages} onclick={() => originalPage++}>Next</Button></div>{/if}
        {/if}
      </Disclosure>
    {/if}
    {#if preview.issues.length}
      <Disclosure compact bind:open={issuesOpen} label={`Uninspected or unreadable entries (${preview.issues.length})`}>
        {#if issuesOpen}<ul>{#each issues as issue}<li>{issue.name}: {issue.message}</li>{/each}</ul>
          {#if issuePages > 1}<div class="pagination"><Button disabled={issuePage === 0} onclick={() => issuePage--}>Previous</Button><span>Page {issuePage + 1} of {issuePages}</span><Button disabled={issuePage + 1 >= issuePages} onclick={() => issuePage++}>Next</Button></div>{/if}
        {/if}
      </Disclosure>
    {/if}
    {#if !preview.settings && !preview.queues.length && !preview.originalReviews.length && !preview.issues.length}<p>No recognized Electron data found in the selected folder.</p>{/if}
  {/if}
</section>

<style>
  .electron-preview { padding: 12px 18px; overflow: auto; scrollbar-gutter: stable both-edges; flex: 0 1 auto; }
  p, .detail { color: var(--muted); }
  ul { padding-inline-start: 1.2rem; }
  li, pre { overflow-wrap: anywhere; }
  li { margin-block: 0.55rem; }
  pre { white-space: pre-wrap; }
  .pagination { display: flex; align-items: center; gap: 0.5rem; }
</style>
