<script lang="ts">
  import type { Snippet } from 'svelte';
  let {
    label,
    disabled = false,
    checked,
    selection = 'radio',
    icon,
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
    checked?: boolean;
    selection?: 'checkbox' | 'radio';
    icon?: Snippet;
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
  onclick={onactivate}
  onpointermove={(event) => {
    // Layout/placement can fire pointerenter under a stationary cursor. Only
    // intentional pointer movement should open a submenu on hover.
    if (event.movementX !== 0 || event.movementY !== 0) onhover();
  }}
  onpointerleave={onleave}
  {onfocus}
>
  <span class="indicator" aria-hidden="true">{checked ? '✓' : ''}</span><span class="label">
    {label}
  </span>{#if icon}<span class="icon" aria-hidden="true">
      {@render icon()}
    </span>{/if}{#if shortcut}<kbd>{shortcut}</kbd>{/if}{#if submenu}<span aria-hidden="true">
      ›
    </span>{/if}
</button>

<style>
  button {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    border: 0;
    border-radius: 0;
    background: transparent;
    text-align: left;
    padding: 9px 12px;
    white-space: nowrap;
  }
  button:hover:enabled {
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
  }
  .icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 16px;
    height: 16px;
    order: -1;
  }
  kbd {
    color: var(--muted);
    font: inherit;
    font-size: 11px;
    margin-left: 16px;
  }
</style>
