import { expect, it } from 'vitest';
import { mkdtemp, mkdir, rename, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { FileCatalog } from '../src/main/files/catalog';
import { inputErrorMessage } from '../src/main/files/input-errors';
import { GeneratedOutputs } from '../src/main/files/generated-outputs';
import { identifyFile } from '../src/main/conversion/source-identity';
import { outputPath } from '../src/main/conversion/output';
import { defaultSettings } from '../src/shared/settings';
import { removeTestDirectory } from './helpers/temp';

it('updates newly cataloged IDs after an original action from a previous session', async () => {
  const root = await mkdtemp(join(tmpdir(), 'jxl-catalog-review-'));
  try {
    const path = join(root, 'photo.png');
    await writeFile(path, 'input');
    const catalog = new FileCatalog();
    const [file] = await catalog.add([path]);
    const moved = join(root, 'Originals', 'photo [original].png');
    catalog.applyOriginalReview({
      id: 'review',
      fileId: 'previous-session-id',
      sourcePath: path,
      outputPath: join(root, 'photo.jxl'),
      destinationPath: moved,
      status: 'moved',
      reasons: [],
      message: 'Moved.'
    });
    expect(catalog.resolve([file.id])[0].path).toBe(moved);
    catalog.applyOriginalReview({
      id: 'review',
      fileId: 'previous-session-id',
      sourcePath: moved,
      outputPath: join(root, 'photo.jxl'),
      status: 'deleted',
      reasons: [],
      message: 'Deleted.'
    });
    expect(() => catalog.resolve([file.id])).toThrow('no longer available');
  } finally {
    await removeTestDirectory(root);
  }
});

it('continues after unreadable paths, deduplicates, and skips configured output folders', async () => {
  const root = await mkdtemp(join(tmpdir(), 'jxl-intake-'));
  try {
    const output = join(root, 'out');
    await mkdir(output);
    await writeFile(join(root, 'image.png'), 'image');
    await writeFile(join(output, 'generated.jxl'), 'output');
    const catalog = new FileCatalog();
    const result = await catalog.intake(
      [join(root, 'missing.png'), root, join(root, 'image.png')],
      { exclude: [output] }
    );
    expect(result.errors).toHaveLength(1);
    expect(result.files.map((file) => file.name)).toEqual(['image.png']);
    expect(result.cancelled).toBe(false);
    const controller = new AbortController();
    controller.abort();
    expect((await catalog.intake([root], { signal: controller.signal })).cancelled).toBe(true);
  } finally {
    await removeTestDirectory(root);
  }
});

it('reuses IDs for the same full path across intakes but distinguishes matching names', async () => {
  const root = await mkdtemp(join(tmpdir(), 'jxl-intake-paths-'));
  try {
    const first = join(root, 'first');
    const second = join(root, 'second');
    await mkdir(first);
    await mkdir(second);
    const firstPath = join(first, 'photo.png');
    const secondPath = join(second, 'photo.png');
    await writeFile(firstPath, 'first');
    await writeFile(secondPath, 'second');
    const catalog = new FileCatalog();
    const initial = await catalog.intake([firstPath]);
    const repeated = await catalog.intake([firstPath, secondPath, firstPath]);
    expect(repeated.files).toHaveLength(2);
    expect(repeated.files[0].id).toBe(initial.files[0].id);
    expect(repeated.files[1].id).not.toBe(initial.files[0].id);
    expect(repeated.files.map((file) => file.path)).toEqual([firstPath, secondPath]);
  } finally {
    await removeTestDirectory(root);
  }
});

it('preserves input folder structure for a specific output and excludes generated nested folders', async () => {
  const root = await mkdtemp(join(tmpdir(), 'jxl-tree-'));
  try {
    await mkdir(join(root, 'nested', 'jxl_output'), { recursive: true });
    await writeFile(join(root, 'nested', 'photo.png'), 'input');
    await writeFile(join(root, 'nested', 'jxl_output', 'generated.jxl'), 'output');
    const result = await new FileCatalog().intake([root], { excludeNames: ['jxl_output'] });
    expect(result.files).toHaveLength(1);
    expect(result.files[0].relativeDirectory).toBe('nested');
    expect(
      outputPath(result.files[0], {
        ...defaultSettings(),
        outputMode: 'specific',
        outputDir: join(root, 'target'),
        appendNames: false
      })
    ).toBe(join(root, 'target', 'nested', 'photo.jxl'));
  } finally {
    await removeTestDirectory(root);
  }
});

it('reports identifiable offline cloud provider errors without treating them as locks', () => {
  expect(
    inputErrorMessage(
      Object.assign(new Error('unavailable'), { code: 'ERROR_CLOUD_FILE_PROVIDER_NOT_RUNNING' })
    )
  ).toContain('provider is unavailable');
  expect(inputErrorMessage(Object.assign(new Error('denied'), { code: 'EACCES' }))).toBe('denied');
});

it('excludes only unchanged inventoried outputs from recursive scans after restart', async () => {
  const root = await mkdtemp(join(tmpdir(), 'jxl-inventory-'));
  try {
    const input = join(root, 'input.png');
    const generated = join(root, 'generated.jxl');
    const userJxl = join(root, 'user.jxl');
    const inventoryFile = join(root, 'records', 'outputs.jsonl');
    await writeFile(input, 'input');
    await writeFile(generated, 'generated');
    await writeFile(userJxl, 'user');
    new GeneratedOutputs(inventoryFile).record(
      generated,
      await identifyFile(generated, new AbortController().signal)
    );
    const inventory = new GeneratedOutputs(inventoryFile);
    const options = { isGenerated: (path: string) => inventory.contains(path) };
    const catalog = new FileCatalog();
    expect((await catalog.intake([root], options)).files.map((file) => file.name).sort()).toEqual([
      'input.png',
      'user.jxl'
    ]);
    expect((await catalog.intake([generated], options)).files.map((file) => file.name)).toEqual([
      'generated.jxl'
    ]);
    await rename(generated, join(root, 'former-output.dat'));
    await writeFile(generated, 'user replacement');
    expect(
      (await new FileCatalog().intake([root], options)).files.map((file) => file.name).sort()
    ).toEqual(['generated.jxl', 'input.png', 'user.jxl']);
  } finally {
    await removeTestDirectory(root);
  }
});
