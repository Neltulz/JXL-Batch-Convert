<script lang="ts">
  import type { ConversionResult } from '../../../../shared/types';
  import type { AppController } from '../../lib/controller.svelte';
  import { bytes } from '../../lib/format';
  import Button from '../ui/controls/Button.svelte';

  let { model, results, archivePath }: {
    model: AppController;
    results: ConversionResult[];
    archivePath?: string;
  } = $props();
</script>

<Button onclick={() => model.exportResults(results)}>
  Export results…
</Button>
{#if !archivePath}
  <Button
    disabled={model.running}
    tooltip="Hide these results and keep the recovery records."
    onclick={() => model.clearPreviousResults()}
  >
    Clear previous results
  </Button>
{/if}
<ul>
  {#each results as result, resultIndex}<li>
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
                archivePath,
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
