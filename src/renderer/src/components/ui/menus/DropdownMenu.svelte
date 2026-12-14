<script lang="ts">
  import Menu from '../../menu/Menu.svelte';
  import type { MenuEntry } from '../../menu/types';
  import Button from '../controls/Button.svelte';
  import { dismissLayer } from '../behaviors/dismiss';
  import { restoreFocus } from '../behaviors/focus';
  let {
    label,
    ariaLabel = label,
    items,
    disabled = false,
    open = $bindable(false)
  }: {
    label: string;
    ariaLabel?: string;
    items: MenuEntry[];
    disabled?: boolean;
    open?: boolean;
  } = $props();
  let trigger = $state<HTMLButtonElement>();
  let last = $state(false);
  $effect(() => {
    if (disabled) open = false;
  });
  function close(restore = true): void {
    open = false;
    if (restore) restoreFocus(trigger);
  }
</script>

<div
  class="dropdown"
  use:dismissLayer={{ enabled: open, ondismiss: (reason) => close(reason === 'escape') }}
>
  <Button
    bind:element={trigger}
    {disabled}
    aria-label={ariaLabel}
    aria-haspopup="menu"
    aria-expanded={open}
    onclick={() => {
      last = false;
      open = !open;
    }}
    onkeydown={(event) => {
      if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
        event.preventDefault();
        last = event.key === 'ArrowUp';
        open = true;
      }
    }}
  >
    {label}
  </Button>
  {#if open && !disabled && trigger}<Menu
      {items}
      {label}
      anchor={trigger}
      {last}
      onclose={close}
      onback={() => close()}
      onnext={() => {}}
    />{/if}
</div>

<style>
  .dropdown {
    display: inline-block;
  }
</style>
