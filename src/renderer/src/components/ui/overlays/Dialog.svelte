<script lang="ts">
  import type { Snippet } from 'svelte';
  import IconButton from '../controls/IconButton.svelte';
  import { nativeDialog } from '../behaviors/native-dialog';
  const generatedId = $props.id();
  let {
    open = $bindable(false),
    title,
    children,
    footer,
    dismissible = true,
    wide = false,
    onclose,
    oncancel,
    element = $bindable(),
    id = generatedId
  }: {
    open?: boolean;
    title: string;
    children: Snippet;
    footer?: Snippet;
    dismissible?: boolean;
    wide?: boolean;
    onclose?: (value: string) => void;
    oncancel?: (event: Event) => void;
    element?: HTMLDialogElement;
    id?: string;
  } = $props();
</script>

<dialog
  class:wide
  bind:this={element}
  aria-labelledby={`${id}-title`}
  use:nativeDialog={{
    open,
    onclose: (value) => {
      open = false;
      onclose?.(value);
    },
    oncancel: (event) => {
      if (!dismissible) event.preventDefault();
      oncancel?.(event);
    }
  }}
>
  <header>
    <h2 id={`${id}-title`}>{title}</h2>
    {#if dismissible}<IconButton
        label="Close dialog"
        size="sm"
        onclick={() => element?.close('cancel')}
      >
        ×
      </IconButton>{/if}
  </header>
  <div class="body">{@render children()}</div>
  {#if footer}<footer>{@render footer()}</footer>{/if}
</dialog>

<style>
  dialog {
    box-sizing: border-box;
    width: min(520px, calc(100vw - 32px));
    max-height: calc(100dvh - 32px);
    margin: auto;
    padding: 0;
    border: 1px solid var(--border);
    border-radius: 12px;
    color: var(--text);
    background: var(--panel);
    opacity: 0;
    transform: translateY(8px) scale(0.985);
    transition:
      opacity 180ms ease,
      transform 180ms ease,
      display 180ms allow-discrete,
      overlay 180ms allow-discrete;
  }
  dialog[open] {
    opacity: 1;
    transform: translateY(0) scale(1);
  }
  dialog.wide {
    width: min(900px, calc(100vw - 32px));
  }
  dialog::backdrop {
    background: rgb(0 0 0 / 0%);
    transition:
      background-color 180ms ease,
      display 180ms allow-discrete,
      overlay 180ms allow-discrete;
  }
  dialog[open]::backdrop {
    background: rgb(0 0 0 / 53%);
  }
  @starting-style {
    dialog[open] {
      opacity: 0;
      transform: translateY(8px) scale(0.985);
    }
    dialog[open]::backdrop {
      background: rgb(0 0 0 / 0%);
    }
  }
  @media (prefers-reduced-motion: reduce) {
    dialog,
    dialog::backdrop {
      transition: none;
    }
  }
  header {
    display: flex;
    gap: 16px;
    align-items: center;
    justify-content: space-between;
    padding: 16px 20px;
  }
  h2 {
    margin: 0;
    font-size: 16px;
  }
  .body {
    padding: 0 20px 20px;
    overflow: auto;
    line-height: 1.6;
  }
  footer {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 8px;
    padding: 12px 20px;
    border-top: 1px solid var(--border);
  }
</style>
