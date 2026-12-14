<script lang="ts">
  import type { Snippet } from 'svelte';
  import Menu from '../../menu/Menu.svelte';
  import type { MenuEntry } from '../../menu/types';
  import { contextTrigger } from '../behaviors/context-trigger';
  import { dismissLayer } from '../behaviors/dismiss';
  import { restoreFocus } from '../behaviors/focus';
  let {
    label,
    items,
    children,
    disabled = false
  }: { label: string; items: MenuEntry[]; children: Snippet; disabled?: boolean } = $props();
  let position = $state<{ x: number; y: number } | null>(null);
  $effect(() => {
    if (disabled) position = null;
  });
  let opener: HTMLElement | null = null;
  function close(restore = true): void {
    position = null;
    if (restore) restoreFocus(opener);
  }
  const anchor = {
    getBoundingClientRect: () => new DOMRect(position?.x ?? 0, position?.y ?? 0, 0, 0)
  };
</script>

<div
  use:contextTrigger={{
    disabled,
    onopen: (x, y, target) => {
      opener = target;
      position = { x, y };
    }
  }}
  use:dismissLayer={{ enabled: !!position, ondismiss: (reason) => close(reason === 'escape') }}
>
  {@render children()}
  {#if position && !disabled}<Menu
      {items}
      {label}
      {anchor}
      onclose={close}
      onback={() => close()}
      onnext={() => {}}
    />{/if}
</div>
