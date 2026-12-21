<script lang="ts">
  import { onMount, onDestroy } from 'svelte';
  import Menu from './Menu.svelte';
  import MenuItem from './MenuItem.svelte';
  import { placeMenu } from './placement';
  import { nextMenuIndex, matchMenuItem } from './navigation';
  import type { MenuEntry } from './types';
  import { createHoverDelay } from './hover-delay';
  import MenuSeparator from '../ui/menus/MenuSeparator.svelte';
  import { registerMenuShortcuts } from './shortcuts';
  let {
    items,
    label,
    anchor,
    nested = false,
    last = false,
    onclose,
    onback,
    onnext
  }: {
    items: MenuEntry[];
    label: string;
    anchor: Pick<HTMLElement, 'getBoundingClientRect'>;
    nested?: boolean;
    last?: boolean;
    onclose: (restore: boolean) => void;
    onback: () => void;
    onnext: (direction: number) => void;
  } = $props();
  let active = $state(-1);
  let submenu = $state(-1);
  let buttons = $state<(HTMLButtonElement | undefined)[]>([]);
  let submenus: ({ focusFirst(): void } | undefined)[] = [];
  let search = '';
  let searchTimer: ReturnType<typeof setTimeout>;
  let menuElement: HTMLUListElement;
  const hover = createHoverDelay();
  const switchDelay = createHoverDelay(180);
  const hasIcons = $derived(items.some((entry) => entry.kind === 'item' && entry.icon));
  function cancelHover(): void {
    switchDelay.cancel();
    hover.cancel();
  }
  function hoverItem(index: number): void {
    const item = items[index];
    if (item.kind !== 'item' || item.disabled) return;
    if (submenu === index) return;
    if (submenu >= 0) {
      // Let the pointer cross sibling rows on the way into an open flyout.
      // Leaving this row cancels the switch. Clicks and keys remain immediate.
      switchDelay.schedule(item.id, () => {
        focus(index);
        if (item.children?.length) submenu = index;
      });
      return;
    }
    focus(index);
    if (item.children?.length) {
      hover.schedule(item.id, () => {
        submenu = index;
      });
    }
  }
  function focus(index: number): void {
    if (submenu !== index) submenu = -1;
    active = index;
    buttons[index]?.focus();
  }
  export function focusFirst(): void {
    focus(nextMenuIndex(items, -1, 1));
  }
  function activate(index: number): void {
    cancelHover();
    const item = items[index];
    if (!item || item.kind !== 'item' || item.disabled) return;
    if (item.children?.length) {
      if (submenu === index) submenus[index]?.focusFirst();
      else submenu = index;
      return;
    }
    onclose(true);
    item.action?.();
  }
  function keydown(event: KeyboardEvent): void {
    cancelHover();
    let handled = true;
    if (event.key === 'ArrowDown') {
      submenu = -1;
      focus(nextMenuIndex(items, active, 1));
    } else if (event.key === 'ArrowUp') {
      submenu = -1;
      focus(nextMenuIndex(items, active < 0 ? items.length : active, -1));
    } else if (event.key === 'Home') focus(nextMenuIndex(items, -1, 1));
    else if (event.key === 'End') focus(nextMenuIndex(items, items.length, -1));
    else if (event.key === 'ArrowRight') {
      const item = items[active];
      if (item?.kind === 'item' && item.children?.length) activate(active);
      else if (!nested) onnext(1);
    } else if (event.key === 'ArrowLeft') {
      if (nested) onback();
      else onnext(-1);
    } else if (event.key === 'Escape') {
      if (nested) onback();
      else onclose(true);
    } else if (event.key === 'Tab') {
      onclose(false);
      handled = false;
    } else if (event.key === 'Enter' || event.key === ' ') activate(active);
    else if (event.key.length === 1 && !event.ctrlKey && !event.altKey) {
      search += event.key;
      clearTimeout(searchTimer);
      searchTimer = setTimeout(() => {
        search = '';
      }, 700);
      const found = matchMenuItem(items, search, active);
      if (found >= 0) focus(found);
    } else handled = false;
    if (handled) {
      event.preventDefault();
      event.stopPropagation();
    }
  }
  onMount(() => {
    focus(nextMenuIndex(items, last ? items.length : -1, last ? -1 : 1));
    return registerMenuShortcuts(
      () => items,
      () => onclose(true),
      () => menuElement
    );
  });
  onDestroy(() => {
    clearTimeout(searchTimer);
    cancelHover();
  });
</script>

<ul
  bind:this={menuElement}
  class:nested
  role="menu"
  aria-label={label}
  onkeydown={keydown}
  use:placeMenu={{ anchor, nested }}
>
  {#each items as item, index (item.id)}
    {#if item.kind === 'separator'}<MenuSeparator />
    {:else}<li role="none">
        <MenuItem
          label={item.label}
          disabled={item.disabled}
          destructive={item.destructive}
          checked={item.checked}
          selection={item.selection}
          icon={item.icon}
          {hasIcons}
          shortcut={item.shortcut}
          submenu={!!item.children?.length}
          expanded={submenu === index}
          bind:element={buttons[index]}
          onactivate={() => activate(index)}
          onhover={() => hoverItem(index)}
          onleave={cancelHover}
          onfocus={() => {
            active = index;
          }}
        />
        {#if submenu === index && item.children && buttons[index]}<Menu
            bind:this={submenus[index]}
            items={item.children}
            label={item.label}
            anchor={buttons[index]!}
            nested
            {onclose}
            {onnext}
            onback={() => {
              cancelHover();
              submenu = -1;
              focus(index);
            }}
          />{/if}
      </li>{/if}
  {/each}
</ul>

<style>
  ul {
    position: fixed;
    z-index: 1000;
    width: max-content;
    min-width: min(240px, calc(100dvw - 16px));
    max-width: calc(100dvw - 16px);
    max-height: calc(100dvh - 16px);
    overflow-y: auto;
    scrollbar-gutter: stable both-edges;
    margin: 0;
    padding: 5px;
    list-style: none;
    border: 1px solid var(--border);
    border-radius: 9px;
    background: var(--panel);
    box-shadow: 0 3px 8px #0002, 0 14px 36px #0003;
    animation: menu-in 120ms ease-out;
  }
  .nested {
    min-width: min(196px, calc(100dvw - 16px));
    border-color: color-mix(in srgb, var(--accent-secondary) 18%, var(--border));
    --menu-slide: -5px;
  }
  .nested:global([data-menu-side='left']) {
    --menu-slide: 5px;
  }
  .nested > li > :global(button > span) {
    animation: row-in 155ms cubic-bezier(0.2, 0.8, 0.2, 1);
  }
  /* Transforms on the menu itself would move the containing block of fixed descendants. */
  @keyframes row-in {
    from { transform: translateX(var(--menu-slide)); }
    to { transform: translateX(0); }
  }
  @keyframes menu-in {
    from { opacity: 0; }
    to { opacity: 1; }
  }
</style>
