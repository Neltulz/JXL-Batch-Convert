<script lang="ts">
  import type { Snippet } from 'svelte';
  let {
    label,
    disabled = false,
    destructive = false,
    checked,
    selection = 'radio',
    icon,
    hasIcons = false,
    shortcut,
    submenu = false,
    expanded = false,
    element = $bindable(),
    onactivate,
    onhover,
    onleave,
    onfocus
  }: {
    label: string;
    disabled?: boolean;
    destructive?: boolean;
    checked?: boolean;
    selection?: 'checkbox' | 'radio';
    icon?: Snippet;
    hasIcons?: boolean;
    shortcut?: string;
    submenu?: boolean;
    expanded?: boolean;
    element?: HTMLButtonElement;
    onactivate: () => void;
    onhover: () => void;
    onleave: () => void;
    onfocus: () => void;
  } = $props();
</script>

<button
  bind:this={element}
  type="button"
  role={checked === undefined
    ? 'menuitem'
    : selection === 'checkbox'
      ? 'menuitemcheckbox'
      : 'menuitemradio'}
  aria-checked={checked}
  aria-haspopup={submenu ? 'menu' : undefined}
  aria-expanded={submenu ? expanded : undefined}
  tabindex="-1"
  {disabled}
  class:destructive
  onclick={onactivate}
  onpointermove={(event) => {
    // Layout/placement can fire pointerenter under a stationary cursor. Only
    // intentional pointer movement should open a submenu on hover.
    if (event.pointerType !== 'touch' && (event.movementX !== 0 || event.movementY !== 0)) onhover();
  }}
  onpointerleave={onleave}
  {onfocus}
>
  {#if hasIcons}
    <span class="icon" aria-hidden="true">{@render icon?.()}</span>
  {/if}
  <span class="label">{label}</span>
  {#if checked !== undefined}
    <span class="indicator" aria-hidden="true">{checked ? '✓' : ''}</span>
  {/if}
  {#if shortcut}<kbd>{shortcut}</kbd>{/if}
  {#if submenu}
    <svg class="chevron" aria-hidden="true" width="16" height="16" viewBox="0 0 16 16" fill="none">
      <path d="m6 4 4 4-4 4" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" />
    </svg>
  {/if}
</button>

<style>
  button {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    border: 0;
    border-radius: 5px;
    background: transparent;
    text-align: left;
    padding: 8px 10px;
    transition: background-color 100ms ease-out;
  }
  button:hover:enabled,
  button:focus-visible,
  button[aria-expanded='true'] {
    background: var(--control-hover);
  }
  button:focus-visible {
    outline-offset: -2px;
  }
  .indicator {
    width: 14px;
    color: var(--accent-secondary);
  }
  .label {
    flex: 1;
    overflow-wrap: anywhere;
  }
  .icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 16px;
    height: 16px;
    color: var(--muted);
    transition: color 120ms ease;
  }
  button.destructive, button.destructive .icon { color: var(--danger); }
  button.destructive:is(:hover:enabled, :focus-visible) .icon { color: var(--danger); }
  .chevron {
    color: var(--muted);
    transition: transform 140ms ease-out, color 120ms ease;
  }
  button:is(:hover:enabled, :focus-visible, [aria-expanded='true']) :is(.icon, .chevron) {
    color: var(--accent-secondary);
  }
  button[aria-expanded='true'] .chevron {
    transform: translateX(2px);
  }
  kbd {
    color: var(--muted);
    font: inherit;
    font-size: calc(11px * var(--text-scale, 1));
    margin-left: 16px;
  }
</style>
