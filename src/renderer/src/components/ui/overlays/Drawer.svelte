<script lang="ts">
  import type { Snippet } from 'svelte';
  import IconButton from '../controls/IconButton.svelte';
  import { nativeDialog } from '../behaviors/native-dialog';
  const generatedId = $props.id();
  let {
    open = $bindable(false),
    title,
    side = 'left',
    id = generatedId,
    children
  }: {
    open?: boolean;
    title: string;
    side?: 'left' | 'right';
    id?: string;
    children: Snippet;
  } = $props();
  let element: HTMLDialogElement;
  function backdrop(event: MouseEvent): void {
    if (event.target !== element) return;
    const rect = element.getBoundingClientRect();
    if (
      event.clientX < rect.left ||
      event.clientX > rect.right ||
      event.clientY < rect.top ||
      event.clientY > rect.bottom
    )
      element.close();
  }
</script>

<dialog
  {id}
  bind:this={element}
  class:right={side === 'right'}
  aria-labelledby={`${id}-title`}
  use:nativeDialog={{
    open,
    onclose: () => {
      open = false;
    }
  }}
  onclick={backdrop}
>
  <header>
    <!-- svelte-ignore a11y_autofocus -->
    <h2 id={`${id}-title`} tabindex="-1" autofocus>{title}</h2>
    <IconButton label={`Close ${title}`} onclick={() => element.close()}>×</IconButton>
  </header>
  <div class="drawer-body">
    {#if open}{@render children()}{/if}
  </div>
</dialog>

<style>
  dialog {
    position: fixed;
    inset: 0 auto 0 0;
    width: min(420px, calc(100vw - 24px));
    max-width: none;
    height: 100dvh;
    max-height: 100dvh;
    margin: 0;
    padding: 0;
    border: 0;
    border-right: 1px solid var(--border);
    background: var(--panel);
    color: var(--text);
    box-shadow: 8px 0 32px #0005;
  }
  dialog[open] {
    display: flex;
    flex-direction: column;
  }
  .right {
    inset: 0 0 0 auto;
    border-right: 0;
    border-left: 1px solid var(--border);
    box-shadow: -8px 0 32px #0005;
  }
  dialog::backdrop {
    background: #0008;
  }
  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 10px 12px;
    border-bottom: 1px solid var(--border);
    flex-shrink: 0;
  }
  h2 {
    margin: 0;
    font-size: calc(12px * var(--text-scale, 1));
  }
  h2:focus { outline: none; }
  .drawer-body {
    flex: 1;
    min-height: 0;
    overflow: hidden;
  }
</style>
