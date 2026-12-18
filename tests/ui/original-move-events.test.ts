import { expect, it } from 'vitest';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';

it('updates a moved path, clears stale review evidence and removes invalidated entries', () => {
  const model = new AppController();
  model.files = [{ id:'one', path:'C:\\images\\a.iff', name:'a.iff', directory:'C:\\images', extension:'.iff', size:42,
    colorInterpretation:'srgb', sourceTimes:{ accessNs:'1',modifiedNs:'1',inode:'1',size:42 } }];
  model.handleConversion({type:'original-moved',fileId:'one',oldPath:'\\\\?\\C:\\images\\a.iff',newPath:'C:\\images\\_Originals\\a.iff'});
  expect(model.files[0].path).toBe('C:\\images\\_Originals\\a.iff');
  expect(model.files[0].directory).toBe('C:\\images\\_Originals');
  expect(model.files[0].sourceTimes).toBeUndefined();
  expect(model.files[0].colorInterpretation).toBeUndefined();
  model.selectedId='one';model.handleConversion({type:'original-invalidated',fileId:'one'});
  expect(model.files).toHaveLength(0);expect(model.selectedId).toBe('');
});
it('invalidates rather than applying a stale moved-path event', () => {
  const model = new AppController();
  model.files = [{ id:'one', path:'C:\\images\\other.png', name:'other.png', directory:'C:\\images', extension:'.png', size:1 }];
  model.handleConversion({type:'original-moved',fileId:'one',oldPath:'C:\\images\\a.png',newPath:'C:\\images\\moved.png'});
  expect(model.files).toHaveLength(0);
});
it('retains selection while discarding identity-bound EXR review after a move', () => {
  const model = new AppController();
  model.files = [{ id:'one', path:'C:\\images\\a.exr', name:'a.exr', directory:'C:\\images', extension:'.exr', size:1,
    colorInterpretation:'linear-srgb', reviewedSourceIdentity:{device:'1',inode:'2',size:1,modified:'3',changed:'4',sha256:'a'.repeat(64)} }];
  model.selectedId = 'one';
  model.handleConversion({type:'original-moved',fileId:'one',oldPath:'C:\\images\\a.exr',newPath:'C:\\images\\_JXLBC_Originals\\a.exr'});
  expect(model.selectedId).toBe('one');
  expect(model.files[0].reviewedSourceIdentity).toBeUndefined();
  expect(model.files[0].colorInterpretation).toBeUndefined();
  expect(model.files[0].relativeDirectory).toBe('');
});

it('records archive success while keeping the retained original in the queue', () => {
  const model = new AppController();
  const source = 'C:\\images\\a.png';
  const archive = 'C:\\archives\\a.7z';
  model.files = [{ id: 'one', path: source, name: 'a.png', directory: 'C:\\images', extension: '.png', size: 100 }];
  model.handleConversion({ type: 'file', fileId: 'one', name: 'a.png', status: 'success', message: 'Converted.', outputPath: 'C:\\images\\a.jxl' });
  model.handleConversion({ type: 'original-action-result', fileId: 'one', sourcePath: source, status: 'archived', message: 'Archive verified; original retained for review.', destinationPath: archive, canMove: false });
  expect(model.files.map((file) => file.path)).toEqual([source]);
  expect(model.results.one).toMatchObject({ status: 'success', original: { status: 'archived', destinationPath: archive } });
  expect(model.sessionOriginalReviews.one.canMove).toBe(false);
});
