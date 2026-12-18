import { afterEach, expect, it, vi } from 'vitest';
import { flushSync, createRawSnippet } from 'svelte';
import {
  DropdownMenu,
  ContextMenu,
  MenuBar,
  type MenuEntry
} from '../../src/renderer/src/components/ui/menus';
import { cleanup, keyboard, render, text } from './helpers';
import { placeMenu } from '../../src/renderer/src/components/menu/placement';
afterEach(async () => {
  await cleanup();
  vi.useRealTimers();
});
it('uses the shared recursive menu with disabled entries, check/radio roles, icons and shortcuts', () => {
  const chosen = vi.fn();
  const items: MenuEntry[] = [
    { kind: 'item', id: 'disabled', label: 'Disabled', disabled: true },
    {
      kind: 'item',
      id: 'sub',
      label: 'More',
      children: [{ kind: 'item', id: 'deep', label: 'Deep action', action: chosen }]
    },
    { kind: 'separator', id: 'sep' },
    {
      kind: 'item',
      id: 'check',
      label: 'Checked option',
      checked: true,
      selection: 'checkbox',
      icon: text('＋')
    },
    { kind: 'item', id: 'radio', label: 'Radio option', checked: false },
    { kind: 'item', id: 'shortcut', label: 'Quick action', shortcut: 'Ctrl+K', action: chosen }
  ];
  const root = render(DropdownMenu, { label: 'Actions', items });
  const trigger = root.querySelector('button')!;
  flushSync(() => trigger.click());
  const more = [...root.querySelectorAll('[role="menuitem"]')].find((node) =>
    node.textContent?.includes('More')
  ) as HTMLElement;
  expect(document.activeElement).toBe(more);
  expect(more.getAttribute('aria-expanded')).toBe('false');
  expect(root.querySelector('[role="menuitemcheckbox"]')?.getAttribute('aria-checked')).toBe(
    'true'
  );
  expect(root.querySelector('[role="menuitemradio"]')?.getAttribute('aria-checked')).toBe('false');
  expect(root.querySelector('kbd')?.textContent).toBe('Ctrl+K');
  expect(root.querySelector('[role="separator"]')).not.toBeNull();
  keyboard(more, 'ArrowRight');
  expect(root.querySelectorAll('[role="menu"]')).toHaveLength(2);
  keyboard(document.activeElement as HTMLElement, 'Enter');
  expect(chosen).toHaveBeenCalledOnce();
  expect(root.querySelector('[role="menu"]')).toBeNull();
  expect(document.activeElement).toBe(trigger);
});
it('delays submenu hover by 500ms and restores the submenu parent on Escape', () => {
  vi.useFakeTimers();
  const root = render(DropdownMenu, {
    label: 'Actions',
    items: [
      {
        kind: 'item',
        id: 'parent',
        label: 'Parent',
        children: [{ kind: 'item', id: 'child', label: 'Child' }]
      }
    ]
  });
  flushSync(() => root.querySelector('button')!.click());
  const parent = root.querySelector('[role="menuitem"]') as HTMLElement;
  const move = new PointerEvent('pointermove', { bubbles: true });
  Object.defineProperty(move, 'movementY', { value: 1 });
  flushSync(() => parent.dispatchEvent(move));
  flushSync(() => vi.advanceTimersByTime(499));
  expect(root.querySelectorAll('[role="menu"]')).toHaveLength(1);
  flushSync(() => vi.advanceTimersByTime(1));
  expect(root.querySelectorAll('[role="menu"]')).toHaveLength(2);
  keyboard(document.activeElement as HTMLElement, 'Escape');
  expect(root.querySelectorAll('[role="menu"]')).toHaveLength(1);
  expect(document.activeElement).toBe(parent);
});
it('keeps a submenu open while crossing a sibling, then switches on deliberate hover', () => {
  vi.useFakeTimers();
  const root = render(DropdownMenu, {
    label: 'Actions',
    items: [
      { kind: 'item', id: 'one', label: 'One', children: [{ kind: 'item', id: 'a', label: 'A' }] },
      { kind: 'item', id: 'two', label: 'Two', children: [{ kind: 'item', id: 'b', label: 'B' }] }
    ]
  });
  flushSync(() => root.querySelector('button')!.click());
  const [one, two] = root.querySelectorAll<HTMLButtonElement>('[role="menuitem"]');
  keyboard(one, 'ArrowRight');
  const move = new PointerEvent('pointermove', { bubbles: true });
  Object.defineProperty(move, 'movementX', { value: 1 });
  flushSync(() => two.dispatchEvent(move));
  flushSync(() => vi.advanceTimersByTime(100));
  flushSync(() => two.dispatchEvent(new PointerEvent('pointerleave')));
  flushSync(() => vi.advanceTimersByTime(500));
  expect(one.getAttribute('aria-expanded')).toBe('true');
  expect(document.activeElement?.textContent?.trim()).toBe('A');
  flushSync(() => two.dispatchEvent(move));
  flushSync(() => vi.advanceTimersByTime(180));
  expect(one.getAttribute('aria-expanded')).toBe('false');
  expect(document.activeElement?.textContent?.trim()).toBe('B');
  flushSync(() => two.focus());
  keyboard(two, 'ArrowRight');
  expect(document.activeElement?.textContent?.trim()).toBe('B');
  keyboard(document.activeElement as HTMLElement, 'ArrowLeft');
  expect(document.activeElement).toBe(two);
  expect(two.getAttribute('aria-expanded')).toBe('false');
});
it('aligns nested rows and opens toward the available viewport space', () => {
  const menu = document.createElement('ul');
  const row = menu.appendChild(document.createElement('li'));
  Object.defineProperty(row, 'offsetTop', { value: 5 });
  menu.getBoundingClientRect = () => new DOMRect(0, 0, 200, 150);
  const anchor = { getBoundingClientRect: () => new DOMRect(window.innerWidth - 120, 100, 100, 32) };
  const placement = placeMenu(menu, { anchor, nested: true });
  try {
    expect(menu.dataset.menuSide).toBe('left');
    expect(menu.style.top).toBe('95px');
    expect(menu.style.left).toBe(`${window.innerWidth - 318}px`);
    anchor.getBoundingClientRect = () => new DOMRect(10, 100, 100, 32);
    placement.update({ anchor, nested: true });
    expect(menu.dataset.menuSide).toBe('right');
    expect(menu.style.left).toBe('108px');
  } finally {
    placement.destroy();
  }
});
it('activates menu-bar shortcuts, skips disabled actions, and removes shortcut subscriptions on unmount', async () => {
  const action = vi.fn();
  const disabled = vi.fn();
  const root = render(MenuBar, {
    menus: [
      {
        id: 'file',
        label: 'File',
        items: [
          { kind: 'item', id: 'run', label: 'Run', shortcut: 'Ctrl+K', action },
          {
            kind: 'item',
            id: 'off',
            label: 'Off',
            shortcut: 'Ctrl+J',
            disabled: true,
            action: disabled
          }
        ]
      }
    ]
  });
  keyboard(document.body, 'k', { ctrlKey: true });
  keyboard(document.body, 'j', { ctrlKey: true });
  expect(action).toHaveBeenCalledOnce();
  expect(disabled).not.toHaveBeenCalled();
  flushSync(() => root.querySelector('button')!.click());
  keyboard(document.activeElement as HTMLElement, 'k', { ctrlKey: true });
  expect(action).toHaveBeenCalledTimes(2);
  expect(root.querySelector('[role="menu"]')).toBeNull();
  const modal = document.createElement('dialog');
  document.body.append(modal);
  modal.showModal();
  keyboard(modal, 'k', { ctrlKey: true });
  keyboard(modal, 'f', { altKey: true });
  expect(action).toHaveBeenCalledTimes(2);
  expect(root.querySelector('[role="menu"]')).toBeNull();
  modal.close();
  await cleanup();
  keyboard(document.body, 'k', { ctrlKey: true });
  expect(action).toHaveBeenCalledTimes(2);
});
it('opens a context menu using Shift+F10 and shares nested keyboard behavior', () => {
  const root = render(ContextMenu, {
    label: 'Context actions',
    items: [{ kind: 'item', id: 'copy', label: 'Example action' }],
    children: createRawSnippet(() => ({ render: () => '<button>Context target</button>' }))
  });
  const target = root.querySelector('button')!;
  target.focus();
  keyboard(target, 'F10', { shiftKey: true });
  expect(root.querySelector('[role="menu"]')).not.toBeNull();
  keyboard(document.activeElement as HTMLElement, 'Escape');
  expect(root.querySelector('[role="menu"]')).toBeNull();
  expect(document.activeElement).toBe(target);
});
it.each(['nav', '[role="menubar"]', 'outside'])(
  'closes the menu on a pointer press in %s whitespace without stealing focus',
  (area) => {
    const root = render(MenuBar, {
      menus: [
        { id: 'file', label: 'File', items: [{ kind: 'item', id: 'action', label: 'Action' }] }
      ]
    });
    const trigger = root.querySelector('button')!;
    flushSync(() => trigger.click());
    expect(root.querySelector('[role="menu"]')).not.toBeNull();
    const outside = document.createElement('button');
    document.body.append(outside);
    outside.focus();
    const target = area === 'outside' ? outside : root.querySelector(area)!;
    flushSync(() => target.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true })));
    expect(root.querySelector('[role="menu"]')).toBeNull();
    expect(trigger.getAttribute('aria-expanded')).toBe('false');
    expect(document.activeElement).toBe(outside);
  }
);
it('keeps menu/submenu presses inside and preserves trigger toggling', () => {
  const root = render(MenuBar, {
    menus: [
      {
        id: 'view',
        label: 'View',
        items: [
          {
            kind: 'item',
            id: 'theme',
            label: 'Theme',
            children: [{ kind: 'item', id: 'dark', label: 'Dark' }]
          }
        ]
      }
    ]
  });
  const trigger = root.querySelector('button')!;
  flushSync(() => trigger.click());
  const item = root.querySelector('[role="menu"] button') as HTMLElement;
  keyboard(item, 'ArrowRight');
  const menus = root.querySelectorAll('[role="menu"]');
  expect(menus).toHaveLength(2);
  flushSync(() => menus[1].dispatchEvent(new PointerEvent('pointerdown', { bubbles: true })));
  expect(root.querySelectorAll('[role="menu"]')).toHaveLength(2);
  flushSync(() => {
    trigger.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }));
    trigger.click();
  });
  expect(root.querySelector('[role="menu"]')).toBeNull();
});
