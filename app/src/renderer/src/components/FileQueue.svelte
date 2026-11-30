<script lang="ts">
  import type { AppController } from '../lib/controller.svelte';
  import { imageExtensions } from '../../../shared/formats';
  import Button from './ui/controls/Button.svelte';
  import FileQueueCard from './files/FileQueueCard.svelte';
  import EmptyState from './ui/feedback/EmptyState.svelte';
  let { model }: { model: AppController } = $props();
  let dragging = $state(false);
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
  ondragleave={() => {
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
      <Button disabled={model.running || !model.selectedId} onclick={() => model.removeSelected()}>
        Remove
      </Button>
      <Button disabled={model.running || !model.files.length} onclick={() => model.clearFiles()}>
        Clear
      </Button>
    </div>
  </div>
  <div class="queue-scroll">
    {#if model.files.length}<ul class="file-cards" aria-label="Files to convert">
        {#each model.files as file (file.id)}<FileQueueCard
            {file}
            status={model.statuses[file.id] ?? 'Queued'}
            selected={model.selectedId === file.id}
            disabled={model.running}
            onselect={() => {
              model.selectedId = file.id;
            }}
            onremove={() => model.removeFile(file.id)}
          />{/each}
      </ul>{/if}
    {#if !model.files.length}<EmptyState
        title="Drop your images here"
        description="AVIF · JXL · PNG · JPEG · WebP · TIFF · BMP · HEIC · more"
      >
        <small title={imageExtensions.join(', ')}>
          Drop images here or use Add images to browse supported formats.
        </small>
      </EmptyState>{/if}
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
  .dragging {
    outline: 2px solid var(--accent);
    outline-offset: -2px;
  }
  .actions {
    display: flex;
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
  .file-cards {
    display: grid;
    gap: 8px;
    list-style: none;
    padding: 0 12px 12px;
    margin: 0;
  }
  small {
    text-align: center;
    color: var(--muted);
  }
</style>
