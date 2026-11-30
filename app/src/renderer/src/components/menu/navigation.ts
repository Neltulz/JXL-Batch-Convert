import type { MenuEntry } from './types';

export function nextMenuIndex(items: MenuEntry[], current: number, direction: number): number {
  for (let offset = 1; offset <= items.length; offset++) {
    const index = (current + direction * offset + items.length * 2) % items.length;
    const item = items[index];
    if (item.kind === 'item' && !item.disabled) return index;
  }
  return -1;
}
export function matchMenuItem(items: MenuEntry[], text: string, current: number): number {
  for (let offset = 1; offset <= items.length; offset++) {
    const index = (current + offset + items.length) % items.length;
    const item = items[index];
    if (
      item.kind === 'item' &&
      !item.disabled &&
      item.label.toLowerCase().startsWith(text.toLowerCase())
    )
      return index;
  }
  return -1;
}
