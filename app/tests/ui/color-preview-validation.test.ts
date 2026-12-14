import { expect, it } from 'vitest';
import { validColorPreview, validThumbnail } from '../../src/renderer/src/lib/thumbnails';

it('allows bounded review previews while keeping queue thumbnail limits', () => {
  const image = { dataUrl: 'data:image/png;base64,AA==', width: 1024, height: 768 };
  expect(validColorPreview(image)).toBe(true);
  expect(validThumbnail(image)).toBe(false);
  expect(validColorPreview({ ...image, width: 1025 })).toBe(false);
  expect(validColorPreview({ ...image, dataUrl: 'data:image/svg+xml;base64,AA==' })).toBe(false);
  expect(
    validColorPreview({ ...image, dataUrl: 'data:image/png;base64,' + 'A'.repeat(11200001) })
  ).toBe(false);
});
