<script lang="ts">
  import Spinner from '../feedback/Spinner.svelte';
  import type { ButtonProps } from './types';
  import { noLagTooltip } from '../overlays/no-lag-tooltip';
  let {
    children,
    variant = 'default',
    size = 'md',
    busy = false,
    iconOnly = false,
    disabled = false,
    type = 'button',
    class: className,
    element = $bindable(),
    tooltip,
    ...attributes
  }: ButtonProps = $props();
</script>

<button
  bind:this={element}
  {...attributes}
  use:noLagTooltip={tooltip}
  {type}
  disabled={disabled || busy}
  aria-busy={busy || undefined}
  class={['ui-button', `variant-${variant}`, `size-${size}`, { 'icon-only': iconOnly }, className]}
>
  {#if busy}<Spinner label="Working" size={14} />{/if}{@render children?.()}
</button>

<style>
  .ui-button {
    display: inline-flex;
    gap: 8px;
    align-items: center;
    justify-content: center;
    min-height: var(--control-height);
    padding: var(--control-padding-y) var(--control-padding-x);
    font: inherit;
    color: var(--text);
    background: linear-gradient(
      180deg,
      color-mix(in srgb, var(--panel) 75%, var(--border)),
      var(--panel)
    );
    border: 1px solid var(--border);
    border-radius: 7px;
    white-space: nowrap;
    cursor: pointer;
    user-select: none;
    box-shadow: 0 1px 2px #0002;
    transition:
      background 120ms,
      border-color 120ms,
      box-shadow 120ms,
      transform 80ms;
  }
  .ui-button:hover:enabled {
    background: var(--control-hover);
    border-color: color-mix(in srgb, var(--muted) 70%, var(--border));
    box-shadow: 0 3px 9px #0002;
  }
  .ui-button:active:enabled {
    transform: translateY(1px);
    box-shadow: 0 1px 1px #0002;
  }
  .ui-button:disabled {
    opacity: 0.45;
    cursor: default;
    box-shadow: none;
  }
  .ui-button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
    box-shadow: 0 0 0 4px color-mix(in srgb, var(--accent) 16%, transparent);
  }
  .ui-button[aria-busy='true'] {
    cursor: progress;
  }
  .size-sm {
    min-height: 28px;
    padding: 4px 8px;
    font-size: calc(12px * var(--text-scale, 1));
  }
  .variant-primary {
    background: linear-gradient(120deg, #00d9e7, #58a6ff);
    border-color: transparent;
    color: #071019;
    font-weight: 650;
    box-shadow: 0 2px 8px #009dc529;
  }
  .variant-primary:hover:enabled {
    background: linear-gradient(120deg, #6ef2fa, #a0cfff);
    border-color: transparent;
    box-shadow: 0 3px 14px #009dc54d;
  }
  .variant-danger {
    color: var(--danger);
    border-color: color-mix(in srgb, var(--danger) 50%, var(--border));
    background: color-mix(in srgb, var(--danger) 9%, var(--panel));
  }
  .variant-danger:hover:enabled {
    color: var(--danger);
    border-color: var(--danger);
    background: color-mix(in srgb, var(--danger) 20%, var(--panel));
  }
  .variant-ghost {
    border-color: transparent;
    background: transparent;
    box-shadow: none;
  }
  .variant-ghost:hover:enabled {
    border-color: transparent;
    box-shadow: none;
  }
  .icon-only {
    width: var(--control-height);
    padding: var(--field-gap);
  }
  .icon-only.size-sm {
    width: 28px;
    padding: 4px;
  }
  @media (prefers-reduced-motion: reduce) {
    .ui-button {
      transition: none;
    }
    .ui-button:active:enabled {
      transform: none;
    }
  }
</style>
