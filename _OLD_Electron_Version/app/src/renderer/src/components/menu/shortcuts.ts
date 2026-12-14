import type { MenuEntry } from './types';

export function matchesShortcut(event: KeyboardEvent, shortcut: string): boolean {
  const parts = shortcut
    .toLowerCase()
    .split('+')
    .map((part) => part.trim());
  let key = parts.pop() ?? '';
  if (key === 'esc') key = 'escape';
  if (key === 'space') key = ' ';
  const primary = parts.includes('mod') || parts.includes('cmdorctrl');
  const ctrl = parts.includes('ctrl') || parts.includes('control');
  const meta = parts.includes('cmd') || parts.includes('meta') || parts.includes('command');
  return (
    event.key.toLowerCase() === key &&
    (primary ? event.ctrlKey || event.metaKey : event.ctrlKey === ctrl && event.metaKey === meta) &&
    event.altKey === parts.includes('alt') &&
    event.shiftKey === parts.includes('shift')
  );
}
function findShortcut(
  items: MenuEntry[],
  event: KeyboardEvent
): Extract<MenuEntry, { kind: 'item' }> | undefined {
  for (const item of items) {
    if (item.kind !== 'item' || item.disabled) continue;
    if (item.shortcut && item.action && matchesShortcut(event, item.shortcut)) return item;
    if (item.children) {
      const child = findShortcut(item.children, event);
      if (child) return child;
    }
  }
}
export function registerMenuShortcuts(
  items: () => MenuEntry[],
  onselect?: () => void,
  owner?: () => HTMLElement | undefined
): () => void {
  const keydown = (event: KeyboardEvent): void => {
    if (event.defaultPrevented || event.repeat || event.isComposing) return;
    const modal = [...document.querySelectorAll<HTMLDialogElement>('dialog[open]')].at(-1);
    const element = owner?.();
    if (modal && (!element || !modal.contains(element))) return;
    const target = event.target;
    if (
      !event.ctrlKey &&
      !event.metaKey &&
      !event.altKey &&
      target instanceof HTMLElement &&
      (target.isContentEditable || target.matches('input, textarea, select'))
    )
      return;
    const item = findShortcut(items(), event);
    if (item) {
      event.preventDefault();
      onselect?.();
      item.action?.();
    }
  };
  window.addEventListener('keydown', keydown);
  return () => window.removeEventListener('keydown', keydown);
}
