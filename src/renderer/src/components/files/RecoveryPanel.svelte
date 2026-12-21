<script lang="ts">
  import { untrack } from 'svelte';
  import type { AppController } from '../../lib/controller.svelte';
  import Button from '../ui/controls/Button.svelte';
  import Disclosure from '../ui/layout/Disclosure.svelte';
  import RecoveryEntries from './RecoveryEntries.svelte';
  import RecycleRecovery from './RecycleRecovery.svelte';
  import OriginalReview from '../OriginalReview.svelte';
  import SavedResults from './SavedResults.svelte';
  import ConfirmDialog from '../ui/overlays/ConfirmDialog.svelte';
  import SettingsTabs from '../ui/layout/SettingsTabs.svelte';
  import RecoveryCleanup from './RecoveryCleanup.svelte';

  let { model }: { model: AppController } = $props();
  let historyTab = $state(untrack(() => model.recoveryEntries.length || model.recoverableQueue || model.recycleReviews?.length
    ? 'details' : model.previousResults.length ? 'results' : model.archivedQueues.length ? 'archives' : 'details'));
  const historyTabs = $derived([
    { id: 'details', label: `Recovery details (${model.recoveryEntries.length})` },
    { id: 'results', label: `Previous batch results (${model.previousResults.length})` },
    { id: 'archives', label: `Archived batch records (${model.archivedQueues.length})` }
  ]);
  let openArchives = $state<Record<string, boolean>>({});
  let confirmClearArchives = $state(false);
</script>

<section aria-label="Batch recovery and history">
  <OriginalReview {model} recovery>
  {#snippet children()}
  <div class="history-container">
  <div class="history-toolbar"><RecoveryCleanup {model} /></div>
  <div class="history-layout">
  <SettingsTabs orientation="vertical" tabs={historyTabs} bind:value={historyTab}
    label="Recovery history" idPrefix="recovery-history" />
  <div class="history-panel" role="tabpanel" id="recovery-history-details-panel" aria-labelledby="recovery-history-details-tab" hidden={historyTab !== 'details'}>
  {#if historyTab === 'details'}
  {#if !model.checkingOriginalRetries && !Object.keys(model.sessionOriginalReviews ?? {}).length && !model.originalReviews?.length && !model.recoverableQueue && !model.recoveryEntries.length && !model.previousResults.length && !model.archivedQueues.length && !model.recycleReviews?.length}
    <p class="hint">No previous batches to review.</p>
  {/if}
  {#if model.info.recoveryRegistryState === 'not-initialized'}
    <Button disabled={model.running} tooltip="Earlier recovered files cannot be identified automatically. Initializing keeps the conservative original and output restrictions; recovery stays unavailable." onclick={() => model.initializeRecoveryRegistry()}>
      Initialize recovery history · Earlier history unknown
    </Button>
  {:else if model.info.recoveryRegistryState === 'legacy-history-unresolved'}
    <p>Recovery history: earlier files need review.</p>
  {:else if model.info.recoveryRegistryState === 'needs-review'}
    <p>Recovery history needs review. The records have been preserved.</p>
  {/if}
  {#if model.recycleReviews?.length}<RecycleRecovery entries={model.recycleReviews} />{/if}
  {#if model.recoveryEntries.length}<RecoveryEntries entries={model.recoveryEntries} inspectable embedded />{/if}
  {#if !model.recoveryEntries.length && !model.recoverableQueue && !model.recycleReviews?.length && (model.previousResults.length || model.archivedQueues.length)}
    <p class="hint">No recovery details.</p>
  {/if}
  {#if model.recoverableQueue}
    <p>
      Previous batch: {model.recoverableQueue.finished} finished, {model.recoverableQueue.pending} not
      started, {model.recoverableQueue.uncertain} interrupted and requiring review{#if model.recoverableQueue.needsReview},
        {model.recoverableQueue.needsReview} awaiting source review{/if}.
    </p>
    {#if model.info.recoveryAvailable}
    {#if model.recoverableQueue.pending || model.recoverableQueue.needsReview}<Button
        disabled={model.running}
        onclick={() => model.recoverQueue()}
      >
        Recover not-started and review files
      </Button>{/if}
    {#if model.recoverableQueue.uncertain}<Button
        disabled={model.running}
        onclick={() => model.recoverQueue(true)}
      >
        Recover interrupted and not-started files
      </Button>
      <p>
        Interrupted files are requeued only if their recorded content identity matches. Your
        current settings stay unchanged; check output and original handling before starting.
      </p>{/if}
    {#if model.recoverySkippedIds.length}<Button disabled={model.running} onclick={() => model.retryRecoveryFailures()}>Retry failed recovery files</Button>{/if}
    <p>
      This record is preserved automatically when a new batch starts.
    </p>
    <Button disabled={model.running} onclick={() => model.archiveQueue()}>
      Archive previous batch record
    </Button>
    {:else}
      <p>Recovery actions are unavailable in this build. The batch record is retained for review.</p>
    {/if}
  {/if}
  {/if}
  </div>
  <div class="history-panel" role="tabpanel" id="recovery-history-results-panel" aria-labelledby="recovery-history-results-tab" hidden={historyTab !== 'results'}>
    {#if historyTab === 'results'}
    {#if model.previousResults.length}<SavedResults {model} results={model.previousResults} />{:else}<p class="hint">No previous batch results.</p>{/if}
    {/if}
  </div>
  <div class="history-panel" role="tabpanel" id="recovery-history-archives-panel" aria-labelledby="recovery-history-archives-tab" hidden={historyTab !== 'archives'}>
  {#if historyTab === 'archives'}
  {#if model.archivedQueues?.length}
        <Button
          variant="danger"
          disabled={model.running}
          tooltip="Hide these records and keep the archive files."
          onclick={() => (confirmClearArchives = true)}
        >
          Clear archived records
        </Button>
        {#each model.archivedQueues as archive (archive.path)}
          <Disclosure
            compact
            label={archive.path}
            open={!!openArchives[archive.path]}
            onopenchange={(open) => {
              openArchives[archive.path] = open;
            }}
          >
            {#if openArchives[archive.path]}
              {#if archive.id && model.info.recoveryAvailable}
                <Button disabled={model.running} onclick={() => model.reviewArchivedQueue(archive.id!)}>Review archive</Button>
                {#if model.archivedReview?.id === archive.id}
                  <RecoveryEntries entries={model.archivedReview.review.entries} />
                  <Button disabled={model.running} onclick={() => model.recoverArchivedQueue()}>Recover not-started files</Button>
                  <Button disabled={model.running} onclick={() => model.recoverArchivedQueue(true)}>Also recover interrupted files</Button>
                {/if}
              {/if}
              {#if archive.unreadable}<p>
                  This record could not be read; its file has been preserved.
                </p>
              {:else if !archive.files.length}<p>No pending or interrupted files.</p>
              {:else}<ul>
                  {#each archive.files as file}
                    <li>
                      {file.state === 'active'
                        ? 'Interrupted; review before retrying'
                        : 'Not started'}: {file.path}
                    </li>
                  {/each}
                </ul>{/if}
              {#if archive.results?.length}
                <SavedResults {model} results={archive.results} archivePath={archive.path} />
              {/if}
            {/if}
          </Disclosure>
        {/each}
  {:else}
    <p class="hint">No archived batch records.</p>
  {/if}
  {/if}
  </div>
  </div>
  </div>
  {/snippet}
  </OriginalReview>
</section>

{#if confirmClearArchives}
  <ConfirmDialog open destructive title="Clear archived records?"
    message="Hide the archived batch records? The archive files and image files will be kept."
    confirmLabel="Clear records" oncancel={() => (confirmClearArchives = false)}
    onconfirm={() => { confirmClearArchives = false; if (!model.running) void model.clearArchivedQueues(); }} />
{/if}

<style>
  section {
    display: flex;
    flex-direction: column;
    align-items: stretch;
    height: 100%;
    min-height: 0;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .history-container { container-type: inline-size; display: flex; flex-direction: column; min-width: 0; min-height: 0; height: 100%; }
  .history-toolbar { display: flex; justify-content: flex-end; flex: none; padding-bottom: 6px; }
  .history-layout { display: grid; grid-template-columns: minmax(130px, 180px) minmax(0, 1fr); grid-template-rows: minmax(0, 1fr); gap: var(--section-space); align-items: stretch; flex: 1; min-height: 0; }
  .history-panel:not([hidden]) { display: flex; flex-direction: column; align-items: stretch; gap: 12px; min-width: 0; min-height: 0; overflow: auto; scrollbar-gutter: stable both-edges; }
  @container (max-width: 800px) {
    .history-layout { grid-template-columns: minmax(0, 1fr); grid-template-rows: auto minmax(0, 1fr); gap: var(--row-space); }
  }
  p { margin: 0; }
</style>
