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
  let search = '';
  let searchTimer: ReturnType<typeof setTimeout>;
  let menuElement: HTMLUListElement;
  const hover = createHoverDelay();
  function focus(index: number): void {
    if (submenu !== index) submenu = -1;
    active = index;
    buttons[index]?.focus({ preventScroll: true });
  }
  function activate(index: number): void {
    hover.cancel();
    const item = items[index];
    if (!item || item.kind !== 'item' || item.disabled) return;
    if (item.children?.length) {
      submenu = index;
      return;
    }
    onclose(true);
    item.action?.();
  }
  function keydown(event: KeyboardEvent): void {
    hover.cancel();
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
      if (item?.kind === 'item' && item.children?.length) submenu = active;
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
    hover.cancel();
  });
</script>

<ul
  bind:this={menuElement}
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
          checked={item.checked}
          selection={item.selection}
          icon={item.icon}
          shortcut={item.shortcut}
          submenu={!!item.children?.length}
          expanded={submenu === index}
          bind:element={buttons[index]}
          onactivate={() => activate(index)}
          onhover={() => {
            if (!item.disabled) {
              focus(index);
              if (item.children?.length) {
                if (submenu !== index)
                  hover.schedule(item.id, () => {
                    submenu = index;
                  });
              } else {
                hover.cancel();
                submenu = -1;
              }
            }
          }}
          onleave={() => hover.cancel()}
          onfocus={() => {
            active = index;
          }}
        />
        {#if submenu === index && item.children && buttons[index]}<Menu
            items={item.children}
            label={item.label}
            anchor={buttons[index]!}
            nested
            {onclose}
            {onnext}
            onback={() => {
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
    min-width: 240px;
    max-height: calc(100dvh - 16px);
    overflow-y: auto;
    margin: 0;
    padding: 5px 0;
    list-style: none;
    border: 1px solid var(--border);
    border-radius: 7px;
    background: var(--panel);
    box-shadow: 0 12px 32px #0005;
  }
</style>
