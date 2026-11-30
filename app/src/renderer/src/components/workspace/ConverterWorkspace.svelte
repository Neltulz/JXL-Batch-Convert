<script lang="ts">
  import { onMount } from 'svelte';
  import type { AppController } from '../../lib/controller.svelte';
  import { workspaceMode } from '../../lib/layout/workspace';
  import ResizableFileQueue from '../files/ResizableFileQueue.svelte';
  import ResizableLogPanel from '../ResizableLogPanel.svelte';
  import FileQueue from '../FileQueue.svelte';
  import ConversionLog from '../ConversionLog.svelte';
  import EncodingSettings from '../EncodingSettings.svelte';
  import OutputSettings from '../OutputSettings.svelte';
  import Button from '../ui/controls/Button.svelte';
  import Drawer from '../ui/overlays/Drawer.svelte';
  let { model }: { model: AppController } = $props();
  let host: HTMLDivElement;
  let mode = $state(workspaceMode(document.documentElement.clientWidth || window.innerWidth));
  let filesOpen = $state(false);
  let logOpen = $state(false);
  $effect(() => {
    if (mode !== 'compact') {
      filesOpen = false;
      logOpen = false;
    }
  });
  onMount(() => {
    const measure = (): void => {
      mode = workspaceMode(
        host.clientWidth || document.documentElement.clientWidth || window.innerWidth
      );
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(host);
    window.addEventListener('resize', measure);
    return () => {
      observer.disconnect();
      window.removeEventListener('resize', measure);
    };
  });
</script>

{#snippet settings()}
  <div class="settings-scroll">
    <EncodingSettings
      settings={model.settings}
      disabled={!model.ready || model.running}
      onchange={(next) => model.updateSettings(next)}
    />
    <OutputSettings {model} />
  </div>
{/snippet}
<div
  bind:this={host}
  class="converter-workspace"
  class:stacked={mode === 'stacked'}
  class:compact={mode === 'compact'}
  data-layout={mode}
>
  {#if mode === 'wide'}
    <ResizableFileQueue {model} />
    <div class="settings-pane">{@render settings()}</div>
    <ResizableLogPanel {model} {mode} />
  {:else if mode === 'stacked'}
    <ResizableFileQueue {model} stacked />
    <div class="content-row">
      <div class="settings-pane">{@render settings()}</div>
      <ResizableLogPanel {model} {mode} />
    </div>
  {:else}
    <div class="panel-toggles" aria-label="Collapsed panels">
      <Button
        aria-haspopup="dialog"
        aria-controls="files-drawer"
        aria-expanded={filesOpen}
        onclick={() => {
          logOpen = false;
          filesOpen = true;
        }}
      >
        Files to convert ({model.files.length})
      </Button>
      <Button
        aria-haspopup="dialog"
        aria-controls="log-drawer"
        aria-expanded={logOpen}
        onclick={() => {
          filesOpen = false;
          logOpen = true;
        }}
      >
        Conversion log
      </Button>
    </div>
    <div class="settings-pane">{@render settings()}</div>
    <Drawer id="files-drawer" title="Files to convert" bind:open={filesOpen}>
      <FileQueue {model} />
    </Drawer>
    <Drawer id="log-drawer" title="Conversion log" side="right" bind:open={logOpen}>
      <ConversionLog {model} />
    </Drawer>
  {/if}
</div>

<style>
  .converter-workspace {
    display: flex;
    width: 100%;
    flex: 1;
    min-width: 0;
    min-height: 0;
    overflow: hidden;
  }
  .stacked,
  .compact {
    flex-direction: column;
  }
  .content-row {
    display: flex;
    flex: 1;
    min-height: 0;
    min-width: 0;
  }
  .settings-pane {
    display: flex;
    flex: 1;
    min-height: 0;
    min-width: 0;
    overflow: hidden;
  }
  .panel-toggles {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    padding: 10px 12px;
    flex-shrink: 0;
    border-bottom: 1px solid var(--border);
    background: var(--panel);
  }
</style>
