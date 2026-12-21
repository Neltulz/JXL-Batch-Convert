<script lang="ts">
  import { onMount } from 'svelte';
  import type { Snippet } from 'svelte';
  import type { AppInfo } from '../../../shared/types';
  import { noLagTooltip } from './ui/overlays/no-lag-tooltip';
  let {
    info,
    onerror,
    onclose,
    children
  }: { info: AppInfo; onerror: (message: string) => void; onclose?: () => void; children: Snippet } = $props();
  let maximized = $state(false);
  async function control(action: () => Promise<unknown>): Promise<void> {
    try {
      await action();
    } catch (error) {
      onerror(error instanceof Error ? error.message : 'Window action failed.');
    }
  }
  onMount(() => {
    const unsubscribe = window.desktop.onWindowState((state) => {
      maximized = state.maximized;
    });
    void window.desktop
      .bootstrap()
      .then((initial) => {
        maximized = initial.window.maximized;
      })
      .catch(() => {});
    return unsubscribe;
  });
</script>

<!-- Native drag regions handle dragging and double-click maximize/restore on Windows.
     Do not add a competing DOM dblclick handler: drag regions consume pointer events. -->
<header class="titlebar">
  <div class="brand">
    <span class="brand-icon" aria-hidden="true">▥</span><span class="brand-title">
      {info.title}
    </span><span class="version">
      {info.version ? `v${info.version}` : ''}
    </span>
  </div>
  <div class="title-menu">{@render children()}</div>
  <div class="drag-space" data-tauri-drag-region></div>
  <div class="window-controls">
    <button
      aria-label="Minimize"
      use:noLagTooltip={'Minimize'}
      onclick={() => control(() => window.desktop.minimize())}
    >
      <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M1 6.5h10" /></svg>
    </button>
    <button
      aria-label={maximized ? 'Restore' : 'Maximize'}
      use:noLagTooltip={maximized ? 'Restore' : 'Maximize'}
      onclick={() =>
        control(async () => {
          maximized = (await window.desktop.toggleMaximize()).maximized;
        })}
    >
      <svg viewBox="0 0 12 12" aria-hidden="true">
        {#if maximized}<path d="M3 1.5h7.5V9M1.5 3.5H9V11H1.5z" />{:else}<path
            d="M1.5 1.5h9v9h-9z"
          />{/if}
      </svg>
    </button>
    <button
      class="close"
      aria-label="Close"
      use:noLagTooltip={'Close'}
      onclick={() => onclose ? onclose() : control(() => window.desktop.close())}
    >
      <svg viewBox="0 0 12 12" aria-hidden="true"><path d="m1.5 1.5 9 9m0-9-9 9" /></svg>
    </button>
  </div>
</header>

<style>
  .titlebar {
    height: 38px;
    flex-shrink: 0;
    display: flex;
    align-items: center;
    background: var(--panel);
    border-bottom: 1px solid var(--border);
    user-select: none;
    -webkit-app-region: drag;
  }
  .brand {
    display: flex;
    gap: 8px;
    align-items: center;
    padding: 0 8px 0 12px;
    white-space: nowrap;
    font-size: calc(12px * var(--text-scale, 1));
    font-weight: 650;
    letter-spacing: 0.04em;
  }
  .brand-icon {
    display: grid;
    place-items: center;
    width: 25px;
    height: 25px;
    border-radius: 7px;
    background: linear-gradient(135deg, var(--accent), var(--accent-secondary));
    color: #071019;
    font-size: 21px;
  }
  .version {
    color: var(--muted);
    font-size: calc(12px * var(--text-scale, 1));
    font-weight: 400;
    letter-spacing: 0;
  }
  .title-menu {
    flex-shrink: 0;
    -webkit-app-region: no-drag;
  }
  .drag-space {
    flex: 1;
    min-width: 8px;
    height: 100%;
  }
  .window-controls {
    height: 100%;
    display: flex;
    -webkit-app-region: no-drag;
  }
  .window-controls button {
    width: 40px;
    height: 100%;
    border: 0;
    border-radius: 0;
    background: transparent;
    color: var(--text);
    -webkit-app-region: no-drag;
  }
  .window-controls button:hover {
    background: var(--control-hover);
  }
  .window-controls .close:hover {
    background: #e5483b;
    color: white;
  }
  svg {
    width: 12px;
    height: 12px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1;
  }
  @media (max-width: 600px) {
    .brand-title {
      display: none;
    }
  }
  @media (max-width: 420px) {
    .version {
      display: none;
    }
    .window-controls button {
      width: 32px;
    }
  }
</style>
