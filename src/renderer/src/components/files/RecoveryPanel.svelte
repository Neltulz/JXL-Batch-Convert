<script lang="ts">
  import type { AppController } from '../../lib/controller.svelte';
  import Button from '../ui/controls/Button.svelte';
  import Disclosure from '../ui/layout/Disclosure.svelte';
  import RecoveryEntries from './RecoveryEntries.svelte';
  import RecycleRecovery from './RecycleRecovery.svelte';
  import OriginalReview from '../OriginalReview.svelte';
  import SavedResults from './SavedResults.svelte';

  let { model }: { model: AppController } = $props();
  let previousOpen = $state(false);
  let archivesOpen = $state(false);
  let openArchives = $state<Record<string, boolean>>({});
</script>

<section aria-label="Batch recovery and history">
  <OriginalReview {model} recovery />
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
  {#if model.recoveryEntries.length}<RecoveryEntries entries={model.recoveryEntries} inspectable />{/if}
  {#if model.previousResults.length}
    <Disclosure
      compact
      bind:open={previousOpen}
      label={`Previous batch results (${model.previousResults.length})`}
    >
      {#if previousOpen}
        <SavedResults {model} results={model.previousResults} />
      {/if}
    </Disclosure>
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
  {#if model.archivedQueues?.length}
    <Disclosure
      compact
      bind:open={archivesOpen}
      label={`Archived batch records (${model.archivedQueues.length})`}
    >
      {#if archivesOpen}
        <Button
          disabled={model.running}
          tooltip="Hide these records and keep the archive files."
          onclick={() => model.clearArchivedQueues()}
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
      {/if}
    </Disclosure>
  {/if}
</section>

<style>
  section {
    display: flex;
    flex-direction: column;
    align-items: stretch;
    gap: 12px;
    overflow-wrap: anywhere;
  }
  p { margin: 0; }
</style>
