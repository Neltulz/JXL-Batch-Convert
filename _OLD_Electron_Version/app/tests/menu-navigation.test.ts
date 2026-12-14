import { expect, it } from 'vitest';
import { nextMenuIndex, matchMenuItem } from '../src/renderer/src/components/menu/navigation';
import type { MenuEntry } from '../src/renderer/src/components/menu/types';
const items: MenuEntry[] = [
  { kind: 'item', id: 'a', label: 'Add images' },
  { kind: 'separator', id: 's' },
  { kind: 'item', id: 'd', label: 'Disabled', disabled: true },
  { kind: 'item', id: 'e', label: 'Exit' }
];
it('wraps menu navigation while skipping separators and disabled items', () => {
  expect(nextMenuIndex(items, 0, 1)).toBe(3);
  expect(nextMenuIndex(items, 3, 1)).toBe(0);
  expect(nextMenuIndex(items, 0, -1)).toBe(3);
  expect(nextMenuIndex([], -1, 1)).toBe(-1);
});
it('matches enabled items for keyboard typeahead', () => {
  expect(matchMenuItem(items, 'ex', 0)).toBe(3);
  expect(matchMenuItem(items, 'dis', 0)).toBe(-1);
});
