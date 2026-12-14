<script lang="ts">
  import type { AppController } from '../lib/controller.svelte';
  import { imageExtensions } from '../../../shared/formats';
  import Button from './ui/controls/Button.svelte';
  import VirtualFileCards from './files/VirtualFileCards.svelte';
  import EmptyState from './ui/feedback/EmptyState.svelte';
  import Disclosure from './ui/layout/Disclosure.svelte';
  import { bytes } from '../lib/format';
  import { noLagTooltip } from './ui/overlays/no-lag-tooltip';
  let { model }: { model: AppController } = $props();
  let dragging = $state(false);
  let scrollContainer = $state<HTMLDivElement>();
  let previousOpen = $state(false);
  let archivesOpen = $state(false);
  let openArchives = $state<Record<string, boolean>>({});
  async function drop(event: DragEvent): Promise<void> {
    event.preventDefault();
    dragging = false;
    if (!model.running && event.dataTransfer) await model.dropFiles([...event.dataTransfer.files]);
  }
</script>

<section
  class:dragging
  class="panel queue"
  aria-label="Input file queue"
  ondragover={(event) => {
    event.preventDefault();
    if (!model.running) dragging = true;
  }}
  ondragleave={(event) => {
    if (
      !(event.relatedTarget instanceof Node) ||
      !event.currentTarget.contains(event.relatedTarget)
    )
      dragging = false;
  }}
  ondrop={drop}
>
  <div class="panel-heading">
    <h2>Files to convert <span>{model.files.length}</span></h2>
    <div class="actions">
      <Button disabled={!model.ready || model.running} onclick={() => model.addFiles()}>
        ＋ Add images
      </Button>
      {#if model.scanning}<Button onclick={() => model.cancelIntake()}>
          Cancel scan
        </Button>{:else}<Button
          disabled={!model.ready || model.running}
          onclick={() => model.addFolder()}
        >
          Add folder
        </Button>{/if}
      <Button disabled={model.running || !model.selectedId} onclick={() => model.removeSelected()}>
        Remove
      </Button>
      <Button disabled={model.running || !model.files.length} onclick={() => model.clearFiles()}>
        Clear
      </Button>
      <Button
        disabled={model.running || !model.files.length}
        onclick={() => model.savePendingQueue()}
      >
        Save queue…
      </Button>
      <Button disabled={model.running} onclick={() => model.loadQueue()}>Load queue…</Button>
    </div>
  </div>
  <div class="queue-scroll" bind:this={scrollContainer}>
    {#if model.previousResults.length}
      <Disclosure
        compact
        bind:open={previousOpen}
        label={`Previous batch results (${model.previousResults.length})`}
      >
        {#if previousOpen}
          <Button onclick={() => model.exportResults(model.previousResults)}>
            Export results…
          </Button>
          <Button
            disabled={model.running}
            tooltip="Hide these results from the sidebar; recovery records are retained."
            onclick={() => model.clearPreviousResults()}
          >
            Clear previous results
          </Button>
          <ul>
            {#each model.previousResults as result, resultIndex}<li>
                {result.name}: {result.status}{#if result.message}
                  — {result.message}{/if}{#if result.outputPath}
                  — {result.outputPath}{/if}
                {#if result.inputBytes !== undefined && result.outputBytes !== undefined}
                  ({bytes(result.inputBytes)} → {bytes(result.outputBytes)}){/if}
                {#if result.original}
                  — Original: {result.original.status}, {result.original.message}{/if}
                {#if result.status === 'success' && result.outputPath}
                  <Button
                    onclick={() =>
                      model.perform(() =>
                        window.desktop.revealSavedOutput({
                          resultIndex,
                          expectedOutputPath: result.outputPath!
                        })
                      )}
                  >
                    Show output
                  </Button>
                {/if}
              </li>{/each}
          </ul>
        {/if}
      </Disclosure>
    {/if}
    {#if model.recoverableQueue}
      <p>
        Previous batch: {model.recoverableQueue.finished} finished, {model.recoverableQueue.pending} not
        started, {model.recoverableQueue.uncertain} interrupted and requiring review{#if model.recoverableQueue.needsReview},
          {model.recoverableQueue.needsReview} awaiting source review{/if}.
      </p>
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
          Interrupted files are requeued only if unchanged. Check their existing outputs; recovery
          selects rename-new and keeps originals.
        </p>{/if}
      <p>
        Recover not-started and review files first. Archive the record to start a new batch;
        interrupted files remain listed in the archived record for review.
      </p>
      <Button disabled={model.running} onclick={() => model.archiveQueue()}>
        Archive previous batch record
      </Button>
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
            tooltip="Hide these records from the sidebar; the archive files are retained."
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
                  <Button onclick={() => model.exportResults(archive.results)}>
                    Export results…
                  </Button>
                  <ul>
                    {#each archive.results as result, resultIndex}<li>
                        {result.name}: {result.status}{#if result.message}
                          — {result.message}{/if}{#if result.outputPath}
                          — {result.outputPath}{/if}
                        {#if result.inputBytes !== undefined && result.outputBytes !== undefined}
                          ({bytes(result.inputBytes)} → {bytes(result.outputBytes)}){/if}
                        {#if result.original}
                          — Original: {result.original.status}, {result.original.message}{/if}
                        {#if result.status === 'success' && result.outputPath}
                          <Button
                            onclick={() =>
                              model.perform(() =>
                                window.desktop.revealSavedOutput({
                                  archivePath: archive.path,
                                  resultIndex,
                                  expectedOutputPath: result.outputPath!
                                })
                              )}
                          >
                            Show output
                          </Button>
                        {/if}
                      </li>{/each}
                  </ul>
                {/if}
              {/if}
            </Disclosure>
          {/each}
        {/if}
      </Disclosure>
    {/if}
    {#if model.files.length}<VirtualFileCards {model} {scrollContainer} />{/if}
    {#if model.files.length}
      <div class="drop-zone compact">
        {model.running ? 'Adding images is unavailable during conversion' : 'Drop more images here'}
      </div>
    {:else}<div class="drop-zone">
        <EmptyState
          title="Drop your images here"
          description="AVIF · JXL · JXR · PNG · JPEG · WebP · TIFF · BMP · HEIC · more"
        >
          <small use:noLagTooltip={imageExtensions.join(', ')}>
            Drop images here or use Add images to browse supported formats.
          </small>
        </EmptyState>
      </div>{/if}
  </div>
</section>

<style>
  .queue {
    min-height: 0;
    height: 100%;
    display: flex;
    flex-direction: column;
    border: 0;
    border-radius: 0;
  }
  .dragging:has(:global(.file-cards)) {
    outline: 2px solid var(--accent);
    outline-offset: -2px;
  }
  .actions {
    display: flex;
    flex: 1 1 100%;
    flex-wrap: wrap;
    min-width: 0;
    gap: 6px;
  }
  .panel-heading {
    flex-shrink: 0;
    flex-wrap: wrap;
    padding: 14px 12px;
    gap: 10px;
  }
  .queue-scroll {
    overflow: auto;
    flex: 1;
    min-height: 0;
  }
  .drop-zone {
    margin: 12px;
    padding: 44px 12px;
    border: 2px dashed var(--border);
    border-radius: 12px;
    transition:
      border-color 120ms,
      background 120ms;
  }
  .dragging .drop-zone {
    border-color: var(--accent);
    background: color-mix(in srgb, var(--accent) 8%, transparent);
  }
  .drop-zone.compact {
    margin-top: 0;
    padding: 12px;
    text-align: center;
    color: var(--muted);
    font-size: 12px;
  }
  small {
    text-align: center;
    color: var(--muted);
  }
</style>
