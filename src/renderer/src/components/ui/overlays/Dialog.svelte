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
    <!-- Focus the title on open so the close button's tooltip only appears on interaction. -->
    <!-- svelte-ignore a11y_autofocus -->
    <h2 id={`${id}-title`} tabindex="-1" autofocus>{title}</h2>
    {#if dismissible}
      <IconButton label="Close dialog" onclick={() => element?.close('cancel')}>
        <svg width="16" height="16" viewBox="0 0 16 16" aria-hidden="true">
          <path
            d="M3.5 3.5l9 9m0-9-9 9"
            stroke="currentColor"
            stroke-width="1.6"
            stroke-linecap="round"
          />
        </svg>
      </IconButton>
    {/if}
  </header>
  <div class="body">{@render children()}</div>
  {#if footer}<footer>{@render footer()}</footer>{/if}
</dialog>

<style>
  dialog {
    --inset: clamp(12px, 4vw, 20px);
    --clearance: clamp(16px, 5vmin, 32px);
    width: 520px;
    max-width: calc(100vw - var(--clearance));
    max-height: calc(100dvh - var(--clearance));
    flex-direction: column;
    overflow: hidden;
    overscroll-behavior: contain;
    margin: auto;
    padding: 0;
    border: 1px solid color-mix(in srgb, var(--border) 78%, var(--muted));
    border-radius: 14px;
    color: var(--text);
    background: var(--panel);
    box-shadow:
      0 24px 72px rgb(0 0 0 / 28%),
      0 6px 18px rgb(0 0 0 / 16%);
    opacity: 0;
    transform: translateY(8px) scale(0.985);
    transition:
      opacity 180ms ease,
      transform 180ms ease,
      display 180ms allow-discrete,
      overlay 180ms allow-discrete;
  }
  dialog[open] {
    display: flex;
    opacity: 1;
    transform: none;
  }
  dialog.wide {
    width: 900px;
  }
  dialog::backdrop {
    background: rgb(0 0 0 / 0%);
    transition:
      background-color 180ms ease,
      display 180ms allow-discrete,
      overlay 180ms allow-discrete;
  }
  dialog[open]::backdrop {
    background: rgb(4 10 19 / 54%);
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
    flex: none;
    gap: 12px;
    align-items: center;
    justify-content: space-between;
    padding: var(--row-space) var(--inset);
    border-bottom: 1px solid var(--border);
    background: var(--panel);
  }
  h2 {
    min-width: 0;
    margin: 0;
    padding-block: 4px;
    font-size: 1.25rem;
    font-weight: 650;
    line-height: 1.35;
    overflow-wrap: anywhere;
    text-wrap: balance;
  }
  h2:focus { outline: none; }
  header :global(button) {
    flex: none;
  }
  .body {
    min-height: 0;
    padding: var(--section-space) var(--inset);
    overflow: auto;
    scrollbar-gutter: stable both-edges;
    scroll-padding-block: var(--section-space);
    overflow-wrap: anywhere;
    line-height: 1.6;
  }
  footer {
    display: flex;
    flex: none;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 8px;
    padding: calc(var(--row-space) + 3px) var(--inset);
    border-top: 1px solid var(--border);
    background: color-mix(in srgb, var(--bg) 55%, var(--panel));
  }
  footer :global(button.ui-button) {
    max-width: 100%;
    white-space: normal;
    overflow-wrap: anywhere;
  }
  /* Let the entire dialog scroll when the fixed rows would crowd out the body. */
  @media (max-height: 360px) {
    dialog[open] {
      display: block;
      overflow: auto;
      scrollbar-gutter: stable both-edges;
    }
    .body {
      overflow: visible;
    }
  }
</style>
