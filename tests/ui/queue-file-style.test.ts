import { expect, it } from 'vitest';
import { fileFormatColor, fileSizeCategory } from '../../src/renderer/src/components/files/queue-file-style';

it('uses consistent binary-size thresholds for the file-size colors', () => {
  expect(fileSizeCategory(1024 * 1024 - 1)).toBe('small');
  expect(fileSizeCategory(1024 * 1024)).toBe('medium');
  expect(fileSizeCategory(20 * 1024 * 1024 - 1)).toBe('medium');
  expect(fileSizeCategory(20 * 1024 * 1024)).toBe('large');
});

it('gives common formats distinct colors and groups equivalent extensions', () => {
  expect(new Set(['PNG', 'JXL', 'JPG', 'WEBP', 'AVIF'].map(fileFormatColor)).size).toBe(5);
  expect(fileFormatColor('jpg')).toBe(fileFormatColor('JPEG'));
  expect(fileFormatColor('unknown')).toBe('var(--muted)');
});
