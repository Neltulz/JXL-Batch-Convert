import { afterEach, beforeEach, expect, it } from 'vitest';
import Showcase from '../../src/renderer/src/showcase/Showcase.svelte';
import { cleanup, installPopoverStub, render } from './helpers';

let restore: () => void;
beforeEach(() => {
  restore = installPopoverStub();
});
afterEach(async () => {
  await cleanup();
  restore();
  delete document.documentElement.dataset.theme;
});
it('composes the library in the development showcase without a backend bridge', () => {
  const root = render(Showcase, {});
  expect(root.querySelector('h1')?.textContent).toContain('JXL UI library');
  expect(root.querySelector('[role="menubar"]')).not.toBeNull();
  expect(root.querySelector('[aria-label="Resize panels"]')).not.toBeNull();
  expect(root.querySelectorAll('progress')).toHaveLength(2);
});
