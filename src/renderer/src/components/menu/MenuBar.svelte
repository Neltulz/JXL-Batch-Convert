<script lang="ts">
  import { onMount } from 'svelte';
  import Menu from './Menu.svelte';
  import type { MenuDefinition } from './types';
  import { createHoverDelay } from './hover-delay';
  import { registerMenuShortcuts } from './shortcuts';
  let { menus, compact = false }: { menus: MenuDefinition[]; compact?: boolean } = $props();
  let opened = $state(-1);
  let selected = $state(0);
  let last = $state(false);
  let root: HTMLElement;
  let buttons = $state<HTMLButtonElement[]>([]);
  const hover = createHoverDelay(250);
  function close(restore = true): void {
    hover.cancel();
    const previous = opened;
    opened = -1;
    if (restore && previous >= 0) buttons[previous]?.focus();
  }
  function open(index: number, fromEnd = false): void {
    hover.cancel();
    selected = index;
    last = fromEnd;
    opened = index;
  }
  function next(direction: number): void {
    open((selected + direction + menus.length) % menus.length);
  }
  function keydown(event: KeyboardEvent, index: number): void {
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault();
      open(index, event.key === 'ArrowUp');
    }
    if (event.key === 'ArrowLeft' || event.key === 'ArrowRight') {
      event.preventDefault();
      selected = (index + (event.key === 'ArrowRight' ? 1 : -1) + menus.length) % menus.length;
      buttons[selected]?.focus();
    }
    if (event.key === 'Escape') close();
  }
  onMount(() => {
    const stopShortcuts = registerMenuShortcuts(
      () => menus.flatMap((menu) => menu.items),
      () => close(true),
      () => root
    );
    const outside = (event: PointerEvent): void => {
      // The navigation strip fills the window width. Its empty space is
      // outside the menus, even though it is a descendant of this root.
      const path = event.composedPath();
      const inside =
        buttons.some((button) => path.includes(button)) ||
        [...root.querySelectorAll('[role="menu"]')].some((menu) => path.includes(menu));
      if (!inside) close(false);
    };
    const shortcut = (event: KeyboardEvent): void => {
      if (event.defaultPrevented) return;
      const modal = [...document.querySelectorAll<HTMLDialogElement>('dialog[open]')].at(-1);
      if (modal && !modal.contains(root)) return;
      if (event.key === 'F10' && !event.shiftKey) {
        event.preventDefault();
        buttons[selected]?.focus();
      } else if (event.altKey && !event.ctrlKey && event.key.length === 1) {
        const index = menus.findIndex((menu) =>
          menu.label.toLowerCase().startsWith(event.key.toLowerCase())
        );
        if (index >= 0) {
          event.preventDefault();
          open(index);
        }
      }
    };
    window.addEventListener('pointerdown', outside, true);
    window.addEventListener('keydown', shortcut);
    return () => {
      stopShortcuts();
      hover.cancel();
      window.removeEventListener('pointerdown', outside, true);
      window.removeEventListener('keydown', shortcut);
    };
  });
</script>

<nav aria-label="Application menu" class:compact bind:this={root}>
  <div role="menubar" aria-label="Application">
    {#each menus as menu, index (menu.id)}
      <button
        bind:this={buttons[index]}
        type="button"
        role="menuitem"
        aria-haspopup="menu"
        aria-expanded={opened === index}
        tabindex={selected === index ? 0 : -1}
        class:opened={opened === index}
        onclick={() => (opened === index ? close() : open(index))}
        onpointerenter={() => {
          if (opened >= 0 && opened !== index) hover.schedule(menu.id, () => open(index));
        }}
        onpointerleave={() => hover.cancel()}
        onfocus={() => {
          selected = index;
        }}
        onkeydown={(event) => keydown(event, index)}
      >
        {menu.label}
      </button>
      {#if opened === index && buttons[index]}<Menu
          items={menu.items}
          label={menu.label}
          anchor={buttons[index]}
          {last}
          onclose={close}
          onback={() => close()}
          onnext={next}
        />{/if}
    {/each}
  </div>
</nav>

<style>
  nav {
    min-height: 38px;
    flex-shrink: 0;
    padding: 3px 8px;
    background: var(--panel);
    border-bottom: 1px solid var(--border);
  }
  [role='menubar'] {
    display: flex;
    gap: 2px;
  }
  nav.compact {
    min-height: 0;
    padding: 0;
    border: 0;
    -webkit-app-region: no-drag;
  }
  .compact button {
    padding: 6px 9px;
  }
  button {
    border: 0;
    background: transparent;
    padding: 7px 12px;
    border-radius: 4px;
  }
  button.opened {
    background: var(--control-hover);
  }
</style>
