import { expect, it } from 'vitest';
import { toggleMaximize } from '../src/main/window/controls';

it('toggles maximize and restore using the current native window state', () => {
  let maximized = false;
  const window = {
    isMaximized: () => maximized,
    maximize: () => {
      maximized = true;
    },
    unmaximize: () => {
      maximized = false;
    }
  };
  expect(toggleMaximize(window)).toEqual({ maximized: true });
  expect(toggleMaximize(window)).toEqual({ maximized: false });
});
