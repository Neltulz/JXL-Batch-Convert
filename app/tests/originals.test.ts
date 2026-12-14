import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { mkdir, mkdtemp, readFile, rename, stat, utimes, writeFile } from 'node:fs/promises';
import { dirname, join, resolve } from 'node:path';
import { tmpdir } from 'node:os';
import { randomUUID } from 'node:crypto';
import { runTool } from '../src/main/conversion/encoder';
import { defaultSettings } from '../src/shared/settings';
import type { InputFile, Settings } from '../src/shared/types';
import {
  OriginalFileService,
  originalDecision,
  type OriginalContext
} from '../src/main/conversion/originals';
import { OriginalJournal } from '../src/main/conversion/original-journal';
import { identifyFile, SourceSnapshot } from '../src/main/conversion/source-identity';
import * as sourceIdentity from '../src/main/conversion/source-identity';
import { protectionReasons } from '../src/main/conversion/original-protection';
import { verifyOriginalEligibility } from '../src/main/conversion/original-verification';
import { removeTestDirectory } from './helpers/temp';

vi.mock('../src/main/conversion/original-verification', () => ({
  verifyOriginalEligibility: vi.fn(async () => ({ verified: true, reasons: [] }))
}));

let directory: string;
let settings: Settings;
let file: InputFile;
let output: string;
let contexts: OriginalContext[];
const signal = (): AbortSignal => new AbortController().signal;
beforeEach(async () => {
  directory = await mkdtemp(join(tmpdir(), 'jxl-originals-test-'));
  settings = {
    ...defaultSettings(),
    originalAction: 'move',
    protectOriginals: false,
    keepOriginalIfNotSmaller: false
  };
  file = {
    id: randomUUID(),
    path: join(directory, 'photo.png'),
    directory,
    name: 'photo.png',
    extension: '.png',
    size: 8
  };
  output = join(directory, 'converted.jxl');
  await writeFile(file.path, 'original');
  await writeFile(output, 'jxl');
  contexts = [];
});
afterEach(async () => {
  vi.restoreAllMocks();
  await Promise.all(contexts.map((context) => context.source?.close().catch(() => {})));
  await removeTestDirectory(directory);
});
function service(recycle?: (path: string) => Promise<void>): OriginalFileService {
  const originals = new OriginalFileService(
    { decoder: 'decoder', inspector: 'inspector' },
    resolve('bin/imagemagick/magick.exe')
  );
  originals.configure({
    journalDirectory: join(directory, 'journal'),
    recycle,
    safeRecycle: true,
    quiesceSource: async () => () => {}
  });
  return originals;
}
async function begin(originals: OriginalFileService): Promise<OriginalContext> {
  const context = await originals.begin(file, output, settings, signal());
  contexts.push(context);
  return context;
}

describe('original rule precedence and protection', () => {
  it('applies keep-if-not-smaller before protected and ordinary handling', () => {
    const protectedSettings = {
      ...settings,
      originalAction: 'delete' as const,
      protectedOriginalAction: 'move' as const,
      protectOriginals: true,
      keepOriginalIfNotSmaller: true
    };
    expect(originalDecision(protectedSettings, 10, 10, ['layers'])).toBe('keep');
    expect(originalDecision(protectedSettings, 10, 9, ['layers'])).toBe('move');
    expect(originalDecision(protectedSettings, 10, 9, [])).toBe('delete');
  });
  it('protects inconclusive, layered, metadata, precision and discarded transparency content', () => {
    expect(protectionReasons('image.psd', undefined, settings).join(' ')).toMatch(
      /layers.*inconclusive/i
    );
    expect(
      protectionReasons(
        'image.tif',
        {
          width: 1,
          height: 1,
          depth: 16,
          frames: 2,
          alpha: true,
          orientation: 1,
          colorspace: 'CMYK',
          profiles: ['exif']
        },
        { ...settings, outputBitDepth: 8, keepInvisible: false, alphaDistance: 1 }
      ).join(' ')
    ).toMatch(/metadata[\s\S]*precision[\s\S]*transparent[\s\S]*Alpha/);
  });
  it.skipIf(process.platform !== 'win32')(
    'removes only a validated original using the native handle',
    async () => {
      settings.originalAction = 'delete';
      const originals = service();
      const result = await originals.finish(await begin(originals), 8, 3, signal());
      expect(result.status).toBe('deleted');
      await expect(stat(file.path)).rejects.toMatchObject({ code: 'ENOENT' });
    }
  );
});

describe('original actions and recovery', () => {
  it('uses the protected-only custom folder when moving a protected original', async () => {
    settings.protectOriginals = true;
    settings.protectedOriginalAction = 'move';
    settings.originalSubfolder = 'Ordinary';
    settings.protectedOriginalDestination = 'custom';
    settings.protectedCustomSubfolder = 'Protected only';
    const originals = service();
    const result = await originals.finish(await begin(originals), 8, 3, signal());
    expect(result.status).toBe('moved');
    expect(result.destinationPath).toBe(join(directory, 'Protected only', 'photo [original].png'));
    expect(await readFile(result.destinationPath!, 'utf8')).toBe('original');
  });
  it('keeps a protected original untouched when its destination is the input folder', async () => {
    settings.protectOriginals = true;
    settings.protectedOriginalAction = 'move';
    settings.protectedOriginalDestination = 'input';
    const originals = service();
    const result = await originals.finish(await begin(originals), 8, 3, signal());
    expect(result.status).toBe('kept');
    expect(await readFile(file.path, 'utf8')).toBe('original');
    expect(result.destinationPath).toBeUndefined();
  });
  it('requires an explicit choice and revalidates a protected kept original before moving it', async () => {
    settings.protectOriginals = true;
    settings.protectedOriginalAction = 'keep';
    settings.originalSubfolder = 'My originals';
    const originals = service();
    const context = await begin(originals);
    const first = await originals.finish(context, 8, 3, signal());
    await context.source?.close();
    expect(first.status).toBe('kept');
    expect(first.reasons.length).toBeGreaterThan(0);
    const result = await originals.retry(first.id, signal(), 'move');
    expect(result.status).toBe('moved');
    expect(result.destinationPath).toBe(join(directory, 'My originals', 'photo [original].png'));
    expect(await readFile(result.destinationPath!, 'utf8')).toBe('original');
    await expect(originals.retry(first.id, signal(), 'delete')).rejects.toThrow();
  });
  it('rejects a changed output when explicitly reviewing a protected original', async () => {
    settings.protectOriginals = true;
    settings.protectedOriginalAction = 'keep';
    const originals = service();
    const first = await originals.finish(await begin(originals), 8, 3, signal());
    await writeFile(output, 'changed');
    await expect(originals.retry(first.id, signal(), 'delete')).rejects.toThrow(/output changed/i);
    expect(await readFile(file.path, 'utf8')).toBe('original');
  });
  it('cleans only old journal fragments superseded by completed records', async () => {
    const journal = new OriginalJournal(join(directory, 'journal'));
    const originals = service();
    const context = await begin(originals);
    context.record.phase = 'complete';
    context.record.status = 'kept';
    await journal.write(context.record);
    const temp = join(directory, 'journal', `${context.record.id}.${randomUUID()}.tmp`);
    const fresh = join(directory, 'journal', `${context.record.id}.${randomUUID()}.tmp`);
    const unmatched = join(directory, 'journal', `${randomUUID()}.${randomUUID()}.tmp`);
    await Promise.all(
      [temp, fresh, unmatched].map((path) => writeFile(path, JSON.stringify(context.record)))
    );
    const old = new Date(Date.now() - 8 * 24 * 60 * 60 * 1000);
    await Promise.all([temp, unmatched].map((path) => utimes(path, old, old)));
    await journal.recover();
    await expect(stat(temp)).rejects.toMatchObject({ code: 'ENOENT' });
    expect((await stat(fresh)).isFile()).toBe(true);
    expect((await stat(unmatched)).isFile()).toBe(true);
  });
  it('blocks pathname-only recycling rather than risking a replaced source', async () => {
    settings.originalAction = 'recycle';
    const recycle = vi.fn();
    const originals = new OriginalFileService({ decoder: 'decoder', inspector: 'inspector' });
    originals.configure({
      journalDirectory: join(directory, 'journal'),
      recycle,
      quiesceSource: async () => () => {}
    });
    const result = await originals.finish(await begin(originals), 8, 3, signal());
    expect(result.status).toBe('blocked');
    expect(result.message).toMatch(/Safe Recycle Bin handling is unavailable/);
    expect(recycle).not.toHaveBeenCalled();
    expect(await readFile(file.path, 'utf8')).toBe('original');
  });
  it('retries a failed original action only after revalidating the source and output', async () => {
    settings.originalAction = 'recycle';
    const recycle = vi
      .fn()
      .mockRejectedValueOnce(new Error('locked'))
      .mockResolvedValueOnce(undefined);
    const originals = service(recycle);
    const first = await originals.finish(await begin(originals), 8, 3, signal());
    expect(first.status).toBe('blocked');
    const retried = await originals.retry(first.id, signal());
    expect(retried.status).toBe('recycled');
    expect(recycle).toHaveBeenCalledTimes(2);
  });
  it('refuses recovery retry when the converted output has changed', async () => {
    settings.originalAction = 'recycle';
    const recycle = vi.fn().mockRejectedValue(new Error('locked'));
    const originals = service(recycle);
    const first = await originals.finish(await begin(originals), 8, 3, signal());
    await writeFile(output, 'changed');
    await expect(originals.retry(first.id, signal())).rejects.toThrow(/output changed/i);
    expect(recycle).toHaveBeenCalledTimes(1);
  });
  it.skipIf(process.platform !== 'win32')(
    'native removal rejects changed contents and retains the source',
    async () => {
      const snapshot = await SourceSnapshot.capture(file.path, signal());
      try {
        await writeFile(file.path, 'modified');
        const identity = snapshot.identity;
        const outputIdentity = await identifyFile(output, signal());
        await expect(
          runTool(
            resolve('bin/remove-original.exe'),
            [
              file.path,
              identity.device,
              identity.inode,
              String(identity.size),
              identity.sha256,
              output,
              outputIdentity.device,
              outputIdentity.inode,
              String(outputIdentity.size),
              outputIdentity.sha256
            ],
            signal()
          )
        ).rejects.toThrow();
        expect(await readFile(file.path, 'utf8')).toBe('modified');
      } finally {
        await snapshot.close();
      }
    }
  );
  it.skipIf(process.platform !== 'win32').each(['missing', 'changed', 'replaced'])(
    'retains the original if verified output is %s after the durable action intent',
    async (change) => {
      settings.originalAction = 'delete';
      const write = OriginalJournal.prototype.write;
      let changed = false;
      vi.spyOn(OriginalJournal.prototype, 'write').mockImplementation(async function (
        this: OriginalJournal,
        record
      ) {
        await write.call(this, record);
        if (record.phase !== 'action-intent' || changed) return;
        changed = true;
        if (change === 'changed') await writeFile(output, 'bad');
        else {
          await rename(output, join(directory, 'previous-output.jxl'));
          // Equal bytes in a replacement still do not match the verified file ID.
          if (change === 'replaced') await writeFile(output, 'jxl');
        }
      });
      const originals = service();
      const result = await originals.finish(await begin(originals), 8, 3, signal());
      expect(changed).toBe(true);
      expect(result.status).toBe('blocked');
      expect(result.message).toMatch(/(?:verified output|output identity|output contents|ENOENT)/i);
      expect(await readFile(file.path, 'utf8')).toBe('original');
    }
  );
  it.skipIf(process.platform !== 'win32').each(['missing', 'changed', 'replaced'])(
    'native removal rejects a %s output while retaining the source',
    async (change) => {
      const sourceIdentity = await identifyFile(file.path, signal());
      const outputIdentity = await identifyFile(output, signal());
      if (change === 'changed') await writeFile(output, 'bad');
      else {
        await rename(output, join(directory, 'previous-output.jxl'));
        if (change === 'replaced') await writeFile(output, 'jxl');
      }
      await expect(
        runTool(
          resolve('bin/remove-original.exe'),
          [
            file.path,
            sourceIdentity.device,
            sourceIdentity.inode,
            String(sourceIdentity.size),
            sourceIdentity.sha256,
            output,
            outputIdentity.device,
            outputIdentity.inode,
            String(outputIdentity.size),
            outputIdentity.sha256
          ],
          signal()
        )
      ).rejects.toThrow(/verified output/i);
      expect(await readFile(file.path, 'utf8')).toBe('original');
    }
  );
  it('verifies and flushes a preserved copy before removing the source, keeping its extension', async () => {
    const originals = service();
    await originals.reserve([file.path, output]);
    const result = await originals.finish(await begin(originals), 8, 3, signal());
    expect(result.status).toBe('moved');
    expect(result.destinationPath).toBe(
      join(directory, '_JXLBC_Originals', 'photo [original].png')
    );
    expect(await readFile(result.destinationPath!, 'utf8')).toBe('original');
    await expect(stat(file.path)).rejects.toMatchObject({ code: 'ENOENT' });
    expect(await originals.recovery()).toMatchObject([
      { status: 'moved', destinationPath: result.destinationPath }
    ]);
  });
  it('does not overwrite an external destination created after planning', async () => {
    const write = OriginalJournal.prototype.write;
    vi.spyOn(OriginalJournal.prototype, 'write').mockImplementation(async function (
      this: OriginalJournal,
      record
    ) {
      if (record.phase === 'action-intent') {
        await mkdir(dirname(record.destinationPath!), { recursive: true });
        await writeFile(record.destinationPath!, 'foreign');
      }
      return write.call(this, record);
    });
    const originals = service();
    const result = await originals.finish(await begin(originals), 8, 3, signal());
    expect(result.status).toBe('blocked');
    expect(await readFile(file.path, 'utf8')).toBe('original');
    expect(await readFile(result.destinationPath!, 'utf8')).toBe('foreign');
  });
  it.skipIf(process.platform !== 'win32').each(['missing', 'changed', 'replaced'])(
    'retains the source if the preserved copy is %s after being journaled',
    async (change) => {
      const write = OriginalJournal.prototype.write;
      let changed = false;
      vi.spyOn(OriginalJournal.prototype, 'write').mockImplementation(async function (
        this: OriginalJournal,
        record
      ) {
        await write.call(this, record);
        if (record.phase !== 'destination-written' || changed) return;
        changed = true;
        const path = record.destinationPath!;
        if (change === 'changed') await writeFile(path, 'modified');
        else {
          await rename(path, join(directory, 'previous-preserved.png'));
          if (change === 'replaced') await writeFile(path, 'original');
        }
      });
      const originals = service();
      const result = await originals.finish(await begin(originals), 8, 3, signal());
      expect(changed).toBe(true);
      expect(result.status).toBe('blocked');
      expect(result.message).toMatch(/preserved original/i);
      expect(await readFile(file.path, 'utf8')).toBe('original');
    }
  );
  it('blocks a replaced source even if the original handle still reads the old file', async () => {
    const recycle = vi.fn(async () => {});
    settings.originalAction = 'recycle';
    const originals = service(recycle);
    const context = await begin(originals);
    await rename(file.path, join(directory, 'old-source.png'));
    await writeFile(file.path, 'replacement');
    const result = await originals.finish(context, 8, 3, signal());
    expect(result.status).toBe('blocked');
    expect(recycle).not.toHaveBeenCalled();
    expect(await readFile(file.path, 'utf8')).toBe('replacement');
  });
  it('keeps the source if the Recycle Bin fails and does not substitute deletion', async () => {
    settings.originalAction = 'recycle';
    const recycle = vi.fn(async () => {
      throw new Error('Recycle Bin unavailable');
    });
    const originals = service(recycle);
    const result = await originals.finish(await begin(originals), 8, 3, signal());
    expect(result.status).toBe('blocked');
    expect(recycle).toHaveBeenCalledWith(result.stagingPath);
    expect(await readFile(result.stagingPath!, 'utf8')).toBe('original');
    await expect(stat(file.path)).rejects.toMatchObject({ code: 'ENOENT' });
  });
  it('retains both files when journal persistence fails between copy and source removal', async () => {
    const write = OriginalJournal.prototype.write;
    vi.spyOn(OriginalJournal.prototype, 'write').mockImplementation(async function (
      this: OriginalJournal,
      record
    ) {
      if (record.phase === 'destination-written') throw new Error('disk full');
      return write.call(this, record);
    });
    const originals = service();
    const result = await originals.finish(await begin(originals), 8, 3, signal());
    expect(result.status).toBe('blocked');
    expect(await readFile(file.path, 'utf8')).toBe('original');
    expect(await readFile(result.destinationPath!, 'utf8')).toBe('original');
    expect(await originals.recovery()).toMatchObject([
      { status: 'pending', message: expect.stringContaining('No original-file action was resumed') }
    ]);
  });
  it('cancels actions that have not started', async () => {
    const originals = service();
    const context = await begin(originals);
    const controller = new AbortController();
    controller.abort();
    expect(await originals.finish(context, 8, 3, controller.signal)).toMatchObject({
      status: 'kept'
    });
    expect(await readFile(file.path, 'utf8')).toBe('original');
  });
  it('checks changes through the held handle and hashes, including same-length rewrites', async () => {
    const source = await SourceSnapshot.capture(file.path, signal());
    try {
      await writeFile(file.path, 'modified');
      await expect(source.assertUnchanged(signal())).rejects.toThrow(/changed/);
    } finally {
      await source.close();
    }
  });
});

it('retains the original if the committed output changes during verification', async () => {
  const originals = service();
  const context = await begin(originals);
  vi.mocked(verifyOriginalEligibility).mockImplementationOnce(async () => {
    await writeFile(output, 'replacement output');
    return { verified: true, reasons: [] };
  });
  const result = await originals.finish(context, 8, 3, signal());
  expect(result.status).toBe('blocked');
  expect(result.message).toMatch(/changed during verification/);
  expect(await readFile(file.path, 'utf8')).toBe('original');
});

it.skipIf(process.platform !== 'win32')(
  'allows metadata-only output change times during original verification',
  async () => {
    const originals = service();
    const context = await begin(originals);
    const real = sourceIdentity.identifyFile;
    let sequence = 0;
    const spy = vi
      .spyOn(sourceIdentity, 'identifyFile')
      .mockImplementation(async (path, currentSignal) => {
        const identity = await real(path, currentSignal);
        return path === output ? { ...identity, changed: String(++sequence) } : identity;
      });
    try {
      const result = await originals.finish(context, 8, 3, signal());
      expect(result.status, result.message).toBe('moved');
      expect(await readFile(result.destinationPath!, 'utf8')).toBe('original');
    } finally {
      spy.mockRestore();
    }
  }
);
