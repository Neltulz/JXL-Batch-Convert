import { expect, it } from 'vitest';
import { existsSync } from 'node:fs';
import {
  lstat,
  mkdtemp,
  readFile,
  realpath,
  rm,
  symlink,
  unlink,
  writeFile
} from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { basename, dirname, join, parse, resolve } from 'node:path';
import { BatchService } from '../src/main/conversion/batch';
import { runTool } from '../src/main/conversion/encoder';
import { FileCatalog } from '../src/main/files/catalog';
import { identifyFile } from '../src/main/conversion/source-identity';
import { defaultSettings } from '../src/shared/settings';
import type { ConversionEvent } from '../src/shared/types';
import { withSrgbChunk } from './helpers/png-color';

const workspace = resolve('.');
const bin = join(workspace, 'bin');
const magick = join(bin, 'imagemagick/magick.exe');
const cjxl = join(bin, 'cjxl.exe');
const inspector = join(bin, 'jxlinfo.exe');
const djxl = join(bin, 'djxl.exe');

/** Check both the lexical and filesystem-resolved parent before recursive cleanup. */
async function removeOwnedDirectory(directory: string, parent: string): Promise<void> {
  const absolute = resolve(directory);
  if (
    dirname(absolute).toLowerCase() !== resolve(parent).toLowerCase() ||
    !basename(absolute).startsWith('jxl-cross-volume-') ||
    dirname(await realpath(absolute)).toLowerCase() !== (await realpath(parent)).toLowerCase() ||
    (await lstat(absolute)).isSymbolicLink()
  )
    throw new Error('Refusing to remove an unrecognized cross-volume test directory.');
  await rm(absolute, { recursive: true, force: true });
}

it.skipIf(
  process.platform !== 'win32' ||
    parse(tmpdir()).root.toLowerCase() === parse(workspace).root.toLowerCase() ||
    ![magick, cjxl, inspector, djxl].every(existsSync)
)(
  'retains source and preserved copy when a cross-volume junction prevents safe identity validation',
  async () => {
    const sourceDirectory = await mkdtemp(join(tmpdir(), 'jxl-cross-volume-source-'));
    const destinationDirectory = await mkdtemp(join(workspace, 'jxl-cross-volume-destination-'));
    const junction = join(sourceDirectory, '_JXLBC_Originals');
    let junctionCreated = false;
    try {
      // Real volumes are used: this exercises COPYFILE_EXCL across devices rather
      // than mocking rename's EXDEV error on a single filesystem.
      await symlink(destinationDirectory, junction, 'junction');
      junctionCreated = true;
      const source = join(sourceDirectory, 'source.png');
      await runTool(
        magick,
        ['-size', '4x3', 'xc:red', '-strip', `PNG24:${source}`],
        new AbortController().signal
      );
      await writeFile(source, withSrgbChunk(await readFile(source)));
      const original = await readFile(source);
      // Windows pathname stat can return device 0 for different drives. The
      // handle-based identity used by the application reports the actual volume.
      const probe = join(destinationDirectory, 'volume-probe');
      await writeFile(probe, 'probe');
      const sourceIdentity = await identifyFile(source, new AbortController().signal);
      const destinationIdentity = await identifyFile(probe, new AbortController().signal);
      expect(sourceIdentity.device).not.toBe(destinationIdentity.device);
      await unlink(probe);
      const files = await new FileCatalog().add([source]);
      const events: ConversionEvent[] = [];
      const batch = new BatchService(
        (event) => events.push(event),
        undefined,
        { decoder: join(bin, 'avifdec.exe'), inspector },
        magick
      );
      batch.configureOriginals({
        journalDirectory: join(sourceDirectory, 'journal'),
        quiesceSource: async () => () => {}
      });
      await batch.run(files, {
        ...defaultSettings(cjxl),
        effort: 1,
        originalAction: 'move',
        protectOriginals: false,
        keepOriginalIfNotSmaller: false
      });
      const success = events.find((event) => event.type === 'file' && event.status === 'success');
      expect(success, JSON.stringify(events)).toMatchObject({ original: { status: 'blocked' } });
      if (!success || success.type !== 'file') throw new Error(JSON.stringify(events));
      expect(success.original?.message).toMatch(/identity is uncertain.*alias/i);
      expect(await readFile(source)).toEqual(original);
      expect(await readFile(join(destinationDirectory, 'source [original].png'))).toEqual(original);
      const review = await batch.recovery();
      expect(review).toHaveLength(1);
      expect(review[0]).toMatchObject({ status: 'pending' });
      expect(review[0].message).toMatch(/No original-file action was resumed/);
      // Recovery preserves both copies for review instead of resuming source removal.
      expect(await readFile(source)).toEqual(original);
      expect(await readFile(join(destinationDirectory, 'source [original].png'))).toEqual(original);
    } finally {
      if (junctionCreated) {
        if (
          !(await lstat(junction)).isSymbolicLink() ||
          (await realpath(junction)).toLowerCase() !==
            (await realpath(destinationDirectory)).toLowerCase()
        )
          throw new Error('Refusing to unlink an unexpected test junction.');
        await unlink(junction);
      }
      await removeOwnedDirectory(sourceDirectory, tmpdir());
      await removeOwnedDirectory(destinationDirectory, workspace);
    }
  }
);
