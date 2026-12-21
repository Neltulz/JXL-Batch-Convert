import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import BatchPreflightDialog from '../../src/renderer/src/components/BatchPreflightDialog.svelte';
import { comparisonFilename, jpegTranscodeComparisonFilename, plannedFilename } from '../../src/renderer/src/lib/preflight-output';
import { formatIssue } from '../../src/renderer/src/lib/preflight-formats';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import type { InputFile, Settings } from '../../src/shared/types';
import { cleanup, render } from './helpers';

afterEach(async () => {
  await cleanup();
  Reflect.deleteProperty(window, 'desktop');
});

function batch(names: string[], settings: Partial<Settings> = {}) {
  const model = new AppController();
  const startBatch = vi.fn(async () => {});
  Object.defineProperty(window, 'desktop', { configurable: true, value: { outputPublicationBlocked: async () => false, startBatch } });
  model.files = names.map((name): InputFile => ({
    id: name, name, extension: name.slice(name.lastIndexOf('.')), path: 'D:/' + name, directory: 'D:/', size: 12
  }));
  model.settings = { ...model.settings, ...settings };
  return { model, startBatch };
}

it('reviews a mixed queue before submission and cancels without changing prior results or progress', async () => {
  const { model, startBatch } = batch(['ready.PNG', 'check.exr', 'unsupported.apng', 'done.jpg']);
  model.statuses = { 'done.jpg': 'success' };
  model.inspected.set(model.files[1], { metadata: {}, reviewIssue: 'exr-channels' });
  model.completed = 8;
  const root = render(BatchPreflightDialog, { model });
  const button = (label: string) => [...root.querySelectorAll('button')].find(b => b.textContent?.trim() === label)!;
  await model.start();
  flushSync();
  expect(model.preflight).toMatchObject({ ready: 1, review: 1, unsupported: 1 });
  expect(root.textContent).toContain('D:/check.exr');
  expect(root.textContent).toContain('Review the EXR channels');
  expect(root.textContent).toContain('Cannot convert .apng');
  expect(root.textContent).toContain('Move eligible originals');
  expect(root.textContent).toContain('Unsupported files may fail if you continue.');
  expect(model.running).toBe(false);
  expect(startBatch).not.toHaveBeenCalled();
  flushSync(() => button('Cancel').click());
  expect(model.preflight).toBeNull();
  expect(model.completed).toBe(8);
  expect(model.statuses['done.jpg']).toBe('success');
  expect(startBatch).not.toHaveBeenCalled();
  await model.start();
  flushSync();
  flushSync(() => button('Continue').click());
  await vi.waitFor(() => expect(startBatch).toHaveBeenCalledOnce());
  expect(startBatch).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({
    fileIds: ['ready.PNG', 'check.exr', 'unsupported.apng']
  }));
});

it.each<[string, Partial<Settings>, string]>([
  ['a.gif', { noise: true }, 'photon noise'],
  ['a.jpe', { noise: true, forceVardct: false }, 'pixel re-encoding'],
  ['a.wdp', {}, 'JPEG XR'],
  ['photo [d1 e7 VarDCT].jxl', { outputMode: 'original', existingAction: 'skip' }, 'cannot replace'],
  ['a.jxl', { outputMode: 'original', appendNames: false, existingAction: 'overwrite' }, 'cannot replace']
])('blocks the whole batch for %s with an actionable reason', async (name, settings, reason) => {
  const { model, startBatch } = batch(['other.png', name], settings);
  await model.start();
  expect(model.preflight?.issues[0]).toMatchObject({ path: 'D:/' + name, reason: expect.stringContaining(reason) });
  expect(model.preflight?.blockers.length).toBeGreaterThan(0);
  await model.continueBatch();
  expect(startBatch).not.toHaveBeenCalled();
});

it('applies effective IFF settings and keeps per-file failures separate from admission errors', () => {
  const { model } = batch(['a.iff', 'b.iff', 'c.psd'], { mathMode: 'modular', forceVardct: false, effort: 10 });
  model.files[0].encodingOverrides = { distance: 0, effort: 4 };
  model.files[0].reviewedSourceIdentity = { device: '1', inode: '2', size: 12, modified: '3', changed: '4', sha256: 'a'.repeat(64) };
  model.start();
  expect(model.preflight).toMatchObject({ ready: 1, unsupported: 2, blockers: [] });
  expect(model.preflight?.issues.map(i => i.path)).toEqual(['D:/b.iff', 'D:/c.psd']);
});

it('does not submit changed settings or a changed selection after confirmation', async () => {
  const { model, startBatch } = batch(['a.png', 'b.png']);
  await model.start();
  const pending = model.continueBatch();
  model.settings.originalAction = 'delete';
  await pending;
  expect(model.error).toContain('changed');
  expect(model.preflight).toBeNull();
  model.start();
  expect(model.preflight?.originals.join(' ')).toContain('Permanently delete');
  model.files.reverse();
  await model.continueBatch();
  expect(startBatch).not.toHaveBeenCalled();
});

it('keeps recycling, protected archiving and the size condition visible', () => {
  const { model } = batch(['a.jpg'], {
    originalAction: 'recycle', protectedOriginalAction: 'archive', protectedOriginalDestination: 'input'
  });
  model.start();
  expect(model.preflight?.originals).toEqual([
    expect.stringContaining('Recycle Bin. Restore returns them to a separate folder beside the source'),
    expect.stringContaining('as .7z in each input folder and retain the originals'),
    'Only recycle or archive when the output is smaller.',
    expect.stringContaining('stay protected')
  ]);
  expect(model.preflight?.originalDetails[0]).toContain('qualify after verification of image data and metadata');
  expect(model.preflight?.originalAction).toBe('recycle');
});

it('shows both move destinations and the protected policy for EXR and IFF', () => {
  const { model } = batch(['a.exr', 'b.iff'], {
    originalAction: 'move', originalSubfolder: 'Moved', protectedOriginalAction: 'move',
    protectedOriginalDestination: 'custom', protectedCustomSubfolder: 'Review', keepOriginalIfNotSmaller: true
  });
  model.start();
  expect(model.preflight?.originals).toEqual([
    'Move eligible originals to “Moved” under each input folder.',
    'Move eligible protected originals to “Review” under each input folder.',
    expect.stringContaining('stay protected')
  ]);
  expect(model.preflight?.originalDetails).toContain('EXR and IFF files use the protected-original policy.');
});

it('describes protected moves to the input folder as keeping originals in place', () => {
  const { model } = batch(['a.png'], {
    originalAction: 'keep', protectedOriginalAction: 'move', protectedOriginalDestination: 'input'
  });
  model.start();
  expect(model.preflight).toMatchObject({ originals: ['Keep all originals in place.'], originalDetails: [] });
});

it('combines verified and protected moves to the same destination', () => {
  const { model } = batch(['a.png'], {
    originalAction: 'move', originalSubfolder: 'Moved',
    protectedOriginalAction: 'move', protectedOriginalDestination: 'configured'
  });
  model.start();
  expect(model.preflight?.originals).toEqual([
    'Move eligible originals, including protected files, to “Moved” under each input folder.',
    expect.stringContaining('stay protected')
  ]);
});

it.each([
  ['skip', 'Skip when an output exists.'],
  ['overwrite', 'Overwrite existing outputs.'],
  ['rename-old', 'Rename the existing output on conflict.'],
  ['rename-new', 'Rename the new output on conflict.']
] as const)('describes the destination and the %s output policy', (existingAction, description) => {
  const { model } = batch(['a.png'], { outputMode: 'specific', outputDir: 'D:/out', existingAction });
  model.files[0].relativeDirectory = 'incoming';
  model.start();
  expect(model.preflight?.output).toBe(`D:/out (preserves relative folders). ${description}`);
  expect(model.preflight?.outputOverwrite).toBe(existingAction === 'overwrite');
});

it('allows deliberately retrying a recovered file with its selected policy', async () => {
  const { model, startBatch } = batch(['a.png'], { originalAction: 'move' });
  window.desktop.recoverQueue = vi.fn().mockResolvedValue({
    intake: { files: [{ ...model.files[0], id: 'recovered', path: 'D:/recovered.png' }], errors: [] }
  });
  await model.recoverQueue();
  model.start();
  expect(model.preflight?.blockers).toEqual([]);
  await model.continueBatch();
  expect(startBatch).toHaveBeenCalledOnce();
  expect(model.settings.originalAction).toBe('move');
});

it('paginates issues and counts every input in a full queue', () => {
  const { model } = batch(Array.from({ length: 10000 }, (_, i) => i + '.dds'));
  model.start();
  const root = render(BatchPreflightDialog, { model });
  expect(model.preflight?.unsupported).toBe(10000);
  expect(root.querySelectorAll('li')).toHaveLength(20);
  flushSync(() => [...root.querySelectorAll('button')].find(b => b.textContent?.trim() === 'Next')!.click());
  expect(root.textContent).toContain('D:/20.dds');
  expect(root.querySelector('[role="status"][aria-live="polite"]')?.textContent).toContain('Issues 21–40 of 10000');
});

it('warns only about capabilities reported by the configured encoder', () => {
  const { model } = batch(['a.png'], { progressive: true, cjxlPath: 'selected.exe' });
  model.encoderCapabilities = { encoderPath: 'previous.exe', supportedOptions: [] };
  model.start();
  expect(model.preflight?.encoderWarning).toBeUndefined();
  model.cancelPreflight();
  model.encoderCapabilities.encoderPath = 'selected.exe';
  model.start();
  expect(model.preflight?.encoderWarning).toContain('progressive encoding');
});

it('honors cancellation during a pending settings save and ignores duplicate confirmation', async () => {
  const { model, startBatch } = batch(['a.png']);
  let finish!: () => void;
  window.desktop.saveSettings = vi.fn(() => new Promise<void>(resolve => { finish = resolve; }));
  model.updateSettings({ ...model.settings, effort: 6 });
  await model.start();
  const submission = model.continueBatch();
  await model.continueBatch();
  expect(model.confirming).toBe(true);
  model.cancelPreflight();
  finish();
  await submission;
  expect(startBatch).not.toHaveBeenCalled();
  expect(model.running).toBe(false);
});

it.each(['skip', 'overwrite', 'rename-old'] as const)('blocks duplicate planned names under %s', async existingAction => {
  const { model, startBatch } = batch(['photo [A].png', 'PHOTO [B].png'], {
    existingAction, stripFilenameBrackets: true, appendNames: false
  });
  await model.start();
  const conflict = expect.objectContaining({ blocking: true, reason: expect.stringContaining('Duplicate planned output') });
  expect(model.preflight?.issues).toEqual([conflict, conflict]);
  await model.continueBatch();
  expect(startBatch).not.toHaveBeenCalled();
});

it('only blocks known identical destinations and lets Rename new choose unique names', () => {
  const { model } = batch(['photo [A].png', 'photo [B].png'], {
    existingAction: 'skip', stripFilenameBrackets: true, appendNames: false,
    outputMode: 'specific', outputDir: 'D:/output'
  });
  const blocked = () => {
    model.cancelPreflight();
    model.start();
    return !!model.preflight?.blockers.length;
  };
  expect(blocked()).toBe(false);
  model.files[0].relativeDirectory = 'first';
  model.files[1].relativeDirectory = 'second';
  expect(blocked()).toBe(false);
  model.files[1].relativeDirectory = 'FIRST';
  expect(blocked()).toBe(true);
  model.settings.appendNames = true;
  expect(blocked()).toBe(false);
  model.settings.appendNames = false;
  model.settings.stripFilenameBrackets = false;
  expect(blocked()).toBe(false);
  model.settings.stripFilenameBrackets = true;
  model.settings.existingAction = 'rename-new';
  expect(blocked()).toBe(false);
});

it('distinguishes a failed source inspection from a file not yet inspected', () => {
  const { model } = batch(['failed.png', 'unknown.png']);
  model.inspected.set(model.files[0], { metadata: {}, metadataError: 'Invalid header' });
  model.start();
  const root = render(BatchPreflightDialog, { model });
  expect(model.preflight).toMatchObject({ review: 1, uninspected: 1, ready: 1, blockers: [] });
  expect(root.textContent).toContain('Could not read file details. Invalid header');
  expect(root.textContent).toContain('File details unchecked for 1 of 2');
});

it('does not block a new batch on old uncertain output history', async () => {
  const { model, startBatch } = batch(['new.png']);
  model.statuses = { 'new.png': 'error' };
  model.archivedQueues = [{ path: 'archive', files: [], recoveryEntries: [{
    id: 'prior', path: 'old.png', state: 'failed', disposition: 'completedForReview', reviewIssue: 'output-uncertain'
  }] }];
  model.recoveryEntries = model.archivedQueues[0].recoveryEntries!;
  model.previousResults = [{ name: 'old.png', status: 'needs-review', reviewIssue: 'output-uncertain' }];
  window.desktop.outputPublicationBlocked = vi.fn().mockResolvedValueOnce(true).mockResolvedValueOnce(false);
  await model.start(true);
  const root = render(BatchPreflightDialog, { model });
  expect(root.textContent).not.toContain('Check Recovery for unfinished or unverified outputs');
  expect(window.desktop.outputPublicationBlocked).not.toHaveBeenCalled();
  expect(model.preflight?.blockers).toEqual([]);
  await model.continueBatch();
  expect(startBatch).toHaveBeenCalledOnce();
});

it('does not block new work on an old unverified recovery registry', () => {
  const { model } = batch(['new.png'], { existingAction: 'skip' });
  model.recoverableQueue = { pending: 0, uncertain: 1, finished: 0 };
  model.info.recoveryRegistryState = 'legacy-history-unresolved';
  model.start();
  expect(model.preflight?.blockers).toEqual([]);
  model.cancelPreflight();
  model.settings.existingAction = 'rename-new';
  model.start();
  expect(model.preflight?.blockers).toEqual([]);
});

it.each([false, true])('does not block on old journal artifacts (retry=%s)', async failedOnly => {
  const { model, startBatch } = batch(['new.png']);
  model.statuses = { 'new.png': 'error' };
  model.recoveryEntries = [{
    id: 'batch-artifact-' + 'a'.repeat(64), path: 'D:/batch-journal/1816b715-594f-4958-88b5-94a792de0398.intent.json',
    state: 'failed', disposition: 'artifactNeedsReview', reviewIssue: null, artifactKind: 'Unverified journal record'
  }, {
    id: 'batch-artifact-' + 'b'.repeat(64), path: 'D:/batch-scratch/temp',
    state: 'failed', disposition: 'artifactNeedsReview', reviewIssue: null, artifactKind: 'Retained scratch artifact'
  }];
  window.desktop.outputPublicationBlocked = vi.fn().mockResolvedValueOnce(true).mockResolvedValueOnce(false);
  await model.start(failedOnly);
  const root = render(BatchPreflightDialog, { model });
  expect(root.textContent).not.toContain('before starting or retrying any batch');
  expect(window.desktop.outputPublicationBlocked).not.toHaveBeenCalled();
  expect(model.preflight?.blockers).toEqual([]);
  await model.continueBatch();
  expect(startBatch).toHaveBeenCalledOnce();
});

it('does not query old publication history before starting', async () => {
  const { model, startBatch } = batch(['new.png']);
  window.desktop.outputPublicationBlocked = vi.fn().mockRejectedValue(new Error('offline'));
  await model.start();
  expect(model.preflight?.blockers).toEqual([]);
  expect(window.desktop.outputPublicationBlocked).not.toHaveBeenCalled();
  await model.continueBatch();
  expect(startBatch).toHaveBeenCalledOnce();
});

it.each([false, true])('blocks duplicate tagged JPEG destinations (forceVarDCT=%s)', async forceVardct => {
  const { model, startBatch } = batch(['photo.jpg', 'photo.jpeg'], { existingAction: 'skip', forceVardct });
  const expected = forceVardct ? 'photo [d1 e7 VarDCT out-8bit] [sRGB-assumed].jxl' : 'photo [JPEG transcode e7].jxl';
  expect(model.files.map(file => plannedFilename(file, model.settings))).toEqual([expected, expected]);
  await model.start();
  expect(model.preflight?.issues.filter(issue => issue.reason.includes('Duplicate planned output'))).toHaveLength(2);
  await model.continueBatch();
  expect(startBatch).not.toHaveBeenCalled();
  model.cancelPreflight();
  model.settings.existingAction = 'rename-new';
  await model.start();
  expect(model.preflight?.blockers).toEqual([]);
});

it.each(['skip', 'rename-new'] as const)('rejects an empty stripped name under %s even with tags and prefix', async existingAction => {
  const { model, startBatch } = batch(['[photo].png'], { existingAction, outputPrefix: 'prefix' });
  await model.start();
  expect(model.preflight?.issues[0].reason).toContain('empty filename');
  await model.continueBatch();
  expect(startBatch).not.toHaveBeenCalled();
});

it('compares PNG tags only when source properties cannot affect the filename', async () => {
  const { model } = batch(['photo [A].png', 'photo [B].png'], { existingAction: 'skip' });
  await model.start();
  expect(model.preflight?.blockers).toEqual([]);
  model.cancelPreflight();
  model.settings.filenameBitDepth = false;
  model.settings.filenameColor = false;
  await model.start();
  expect(model.preflight?.issues[0].reason).toContain('Duplicate planned output');
});

it.each(['overwrite', 'rename-old'] as const)('reserves the fixed e7 JPEG fallback under %s', async existingAction => {
  const { model, startBatch } = batch(['photo.jpg', 'photo [JPEG transcode e7].png'], {
    existingAction, appendNames: false, stripFilenameBrackets: false, effort: 5,
    forceVardct: true, jpegFallback: true, compareNearLossless: false, compareJpegTranscode: false, distance: 1, outputBitDepth: 'auto'
  });
  await model.start();
  expect(model.preflight?.issues.filter(issue => issue.reason.includes('Duplicate planned output'))).toHaveLength(2);
  await model.continueBatch();
  expect(startBatch).not.toHaveBeenCalled();
});

it.each([true, false])('accepts a JPEG with the Lossless preset and fallback=%s', async (jpegFallback) => {
  const { model, startBatch } = batch(['photo.jpg'], {
    preset: 'lossless', distance: 0, effort: 7, mathMode: 'modular',
    forceVardct: true, jpegFallback, outputBitDepth: 'auto'
  });
  await model.start();
  expect(model.preflight).toMatchObject({ ready: 1, unsupported: 0, blockers: [] });
  await model.continueBatch();
  expect(startBatch).toHaveBeenCalledOnce();
});

it.each(['overwrite', 'rename-old'] as const)('reserves the Lossless JPEG fallback destination under %s', async existingAction => {
  const { model, startBatch } = batch(['photo.jpg', 'photo [JPEG transcode e7].png'], {
    existingAction, appendNames: false, stripFilenameBrackets: false,
    preset: 'lossless', distance: 0, effort: 7, mathMode: 'modular',
    forceVardct: true, jpegFallback: true, outputBitDepth: 'auto'
  });
  await model.start();
  expect(model.preflight?.issues.filter(issue => issue.reason.includes('Duplicate planned output'))).toHaveLength(2);
  await model.continueBatch();
  expect(startBatch).not.toHaveBeenCalled();
});

it.each<Partial<Settings>>([
  { existingAction: 'skip' }, { jpegFallback: false }, { distance: 0 },
  { outputBitDepth: 8 }, { forceVardct: false }, { outputMode: 'specific', outputDir: 'D:/out' },
  { appendNames: true, filenameBitDepth: true }
])('does not infer a JPEG fallback conflict for %o', async settings => {
  const { model } = batch(['photo.jpg', 'photo [JPEG transcode e7].png'], {
    existingAction: 'overwrite', appendNames: false, stripFilenameBrackets: false,
    forceVardct: true, jpegFallback: true, distance: 1, ...settings
  });
  await model.start();
  expect(model.preflight?.issues.some(issue => issue.reason.includes('Duplicate planned output'))).toBe(false);
});

it('preflights the supported pixel pipelines with comparison enabled', async () => {
  const { model } = batch(['a.jpg', 'b.webp', 'c.gif', 'd.bmp', 'e.png', 'f.jxl', 'g.exr',
    'h.iff', 'i.tiff', 'j.avif', 'k.heic', 'l.ppm', 'm.tga'], { preset: 'near-lossless', distance: 0.1, compareNearLossless: true });
  await model.start();
  expect(model.preflight).toMatchObject({ ready: 13, unsupported: 0, blockers: [] });
});

it('detects collisions between lossless candidates even when requested efforts differ', async () => {
  const { model } = batch(['same.exr', 'same.ppm'], {
    preset: 'near-lossless', distance: 0.1, compareNearLossless: true, existingAction: 'skip', effort: 4,
    filenameColor: false
  });
  model.files[0].encodingOverrides = { effort: 7 };
  model.files[0].reviewedSourceIdentity = { device: '1', inode: '2', size: 12, modified: '3', changed: '4', sha256: 'a'.repeat(64) };
  expect(plannedFilename(model.files[0], model.settings)).not.toBe(plannedFilename(model.files[1], model.settings));
  await model.start();
  expect(model.preflight?.blockers.length).toBeGreaterThan(0);
});

it('checks the lossless candidate for the default lossy preset', async () => {
  const { model } = batch(['same.exr', 'same.ppm'], {
    preset: 'default', distance: 1, compareNearLossless: true, existingAction: 'skip', effort: 4,
    filenameColor: false
  });
  model.files[0].encodingOverrides = { effort: 7 };
  model.files[0].reviewedSourceIdentity = { device: '1', inode: '2', size: 12, modified: '3', changed: '4', sha256: 'a'.repeat(64) };
  await model.start();
  expect(model.preflight?.blockers.length).toBeGreaterThan(0);
});

it('plans the JPEG transcode comparison independently of pixel comparison', () => {
  const { model } = batch(['photo.jpg', 'other.png'], {
    distance: 1, forceVardct: true, appendNames: true, compareJpegTranscode: true,
    compareNearLossless: false, effort: 4
  });
  expect(jpegTranscodeComparisonFilename(model.files[0], model.settings)).toBe('photo [JPEG transcode e7].jxl');
  expect(jpegTranscodeComparisonFilename(model.files[1], model.settings)).toBeUndefined();
  model.settings.compareJpegTranscode = false;
  expect(jpegTranscodeComparisonFilename(model.files[0], model.settings)).toBeUndefined();
});

it('uses each JPEG’s distance and bit-depth overrides when planning transcode comparison', () => {
  const { model } = batch(['photo.jpg'], {
    distance: 0, forceVardct: true, outputBitDepth: 'auto', appendNames: true,
    compareJpegTranscode: true, compareNearLossless: false
  });
  const file = model.files[0];
  file.encodingOverrides = { distance: 1, outputBitDepth: 8 };
  model.settings.preset = 'lossless';
  model.settings.mathMode = 'vardct';
  expect(formatIssue(file, model.settings)).toBeUndefined();
  expect(jpegTranscodeComparisonFilename(file, model.settings)).toBe('photo [JPEG transcode e7].jxl');
  model.settings.compareNearLossless = true;
  expect(comparisonFilename(file, model.settings)).toContain('pixel lossless d0');
  expect(comparisonFilename(file, model.settings)).not.toContain('JPEG transcode');
  expect(plannedFilename(file, model.settings)).toContain('d1');
  file.encodingOverrides = { distance: 0 };
  model.settings.distance = 1;
  expect(jpegTranscodeComparisonFilename(file, model.settings)).toBeUndefined();
  model.settings.forceVardct = false;
  file.encodingOverrides = { distance: 1, outputBitDepth: 8 };
  expect(jpegTranscodeComparisonFilename(file, model.settings)).toBe('photo [JPEG transcode e7].jxl');
  model.settings.outputBitDepth = 8;
  file.encodingOverrides = { distance: 1, outputBitDepth: 'auto' };
  expect(jpegTranscodeComparisonFilename(file, model.settings)).toBeUndefined();
});
