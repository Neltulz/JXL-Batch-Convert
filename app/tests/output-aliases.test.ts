import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { link, mkdtemp, readFile, rename, stat, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { randomUUID } from 'node:crypto';
import { commitOutput, planOutputs } from '../src/main/conversion/output';
import { defaultSettings } from '../src/shared/settings';
import type { InputFile } from '../src/shared/types';
import { removeTestDirectory } from './helpers/temp';
import * as sourceIdentity from '../src/main/conversion/source-identity';

let directory: string;
beforeEach(async () => {
  directory = await mkdtemp(join(tmpdir(), 'jxl-output-alias-test-'));
});
afterEach(async () => {
  vi.restoreAllMocks();
  await removeTestDirectory(directory);
});
const input = (name: string): InputFile => ({
  id: randomUUID(),
  path: join(directory, name),
  name,
  directory,
  extension: '.png',
  size: 8
});
const settings = { ...defaultSettings(), outputMode: 'original' as const, appendNames: false };

it.each(['overwrite', 'rename-old', 'skip', 'rename-new'] as const)(
  'reserves queued source identities behind hard-link aliases under %s',
  async (existingAction) => {
    const first = input('first.png');
    const other = input('other.png');
    await writeFile(first.path, 'first source');
    await writeFile(other.path, 'other source');
    const alias = join(directory, 'first.jxl');
    await link(other.path, alias);
    const [plan] = await planOutputs([first, other], { ...settings, existingAction });
    expect(plan.destination).toBe(join(directory, 'first (1).jxl'));
    expect(plan.existingIdentity).toBeUndefined();
    expect(plan.backup).toBeUndefined();
    expect(plan.skip).toBe(false);
    const temporary = join(directory, 'new.tmp.jxl');
    await writeFile(temporary, 'converted');
    await commitOutput(temporary, plan.destination, { ...settings, existingAction });
    expect(await readFile(other.path, 'utf8')).toBe('other source');
    expect(await readFile(alias, 'utf8')).toBe('other source');
    const sourceId = await stat(other.path, { bigint: true });
    const aliasId = await stat(alias, { bigint: true });
    expect(aliasId.ino).toBe(sourceId.ino);
  }
);

it('reserves aliases between existing destinations of parallel jobs', async () => {
  const files = [input('first.png'), input('second.png')];
  for (const file of files) await writeFile(file.path, file.name);
  await writeFile(join(directory, 'first.jxl'), 'previous output');
  await link(join(directory, 'first.jxl'), join(directory, 'second.jxl'));
  const plans = await planOutputs(files, { ...settings, existingAction: 'overwrite' });
  expect(plans[0].destination).toBe(join(directory, 'first.jxl'));
  expect(plans[0].existingIdentity).toBeDefined();
  expect(plans[1].destination).toBe(join(directory, 'second (1).jxl'));
  expect(plans[1].existingIdentity).toBeUndefined();
});

it.each(['overwrite', 'rename-old'] as const)(
  'retains intentional %s of an unrelated existing output',
  async (existingAction) => {
    const file = input('photo.png');
    await writeFile(file.path, 'source');
    const destination = join(directory, 'photo.jxl');
    await writeFile(destination, 'unrelated previous output');
    const [plan] = await planOutputs([file], { ...settings, existingAction });
    expect(plan.destination).toBe(destination);
    expect(plan.existingIdentity).toBeDefined();
    expect(plan.backup).toBe(join(directory, 'photo.old.jxl'));
  }
);

it('does not replace a queued source hard link introduced after planning', async () => {
  const file = input('photo.png');
  await writeFile(file.path, 'source');
  const [plan] = await planOutputs([file], settings);
  await link(file.path, plan.destination);
  const temporary = join(directory, 'new.tmp.jxl');
  await writeFile(temporary, 'converted');
  await expect(commitOutput(temporary, plan.destination, settings)).rejects.toMatchObject({
    code: 'EEXIST'
  });
  expect(await readFile(file.path, 'utf8')).toBe('source');
  expect(await readFile(plan.destination, 'utf8')).toBe('source');
});

it.each(['overwrite', 'rename-old'] as const)(
  'reserves an alias introduced between the cheap query and full %s fingerprint',
  async (existingAction) => {
    const file = input('photo.png');
    await writeFile(file.path, 'queued source');
    const destination = join(directory, 'photo.jxl');
    await writeFile(destination, 'previous unrelated output');
    const identify = sourceIdentity.identifyFile;
    vi.spyOn(sourceIdentity, 'identifyFile').mockImplementationOnce(async (path, signal) => {
      expect(path).toBe(destination);
      await rename(destination, join(directory, 'previous-output.saved.jxl'));
      await link(file.path, destination);
      return identify(path, signal);
    });
    const [plan] = await planOutputs([file], { ...settings, existingAction });
    expect(plan.destination).toBe(join(directory, 'photo (1).jxl'));
    expect(plan.existingIdentity).toBeUndefined();
    expect(plan.backup).toBeUndefined();
    expect(await readFile(file.path, 'utf8')).toBe('queued source');
    expect(await readFile(destination, 'utf8')).toBe('queued source');
  }
);
