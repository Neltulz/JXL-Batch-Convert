import { afterEach } from 'vitest';

afterEach(() => {
  for (const group of ['main', 'encoding', 'output'])
    localStorage.removeItem(`jxl-batch-convert.active-tab.${group}`);
});
