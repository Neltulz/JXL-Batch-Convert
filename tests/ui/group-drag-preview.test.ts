import { afterEach, expect, it } from 'vitest';
import GroupDragPreview from '../../src/renderer/src/components/files/GroupDragPreview.svelte';
import { cleanup, render } from './helpers';

afterEach(cleanup);

it('shows selected files with available thumbnails and counts the rest', () => {
  const root = render(GroupDragPreview, { total: 27, files: [
    { id: 'a', name: 'one.png', format: 'PNG', thumbnail: 'data:image/png;base64,AA==' },
    { id: 'b', name: 'two.jpg', format: 'JPG' }
  ] });
  expect(root.textContent).toContain('Moving 27 files');
  expect(root.textContent).toContain('one.png');
  expect(root.textContent).toContain('two.jpg');
  expect(root.textContent).toContain('+25 more');
  expect(root.querySelector('img')?.getAttribute('src')).toBe('data:image/png;base64,AA==');
  expect(root.textContent).toContain('JPG');
});
