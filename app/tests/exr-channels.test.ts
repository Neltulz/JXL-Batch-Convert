import { expect, it } from 'vitest';
import { randomUUID } from 'node:crypto';
import { mkdtemp, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import {
  discoverExrChannels,
  inspectExrChannels
} from '../src/main/conversion/exr-channel-discovery';
import { identifyFile, sameIdentity } from '../src/main/conversion/source-identity';
import { removeTestDirectory } from './helpers/temp';
import { applyExrSelections, exrChannelSelectionSchema } from '../src/shared/exr-selection';
import { hasFileOverrides } from '../src/shared/reviewed-source';
import type { InputFile } from '../src/shared/types';

function header(
  channels: { name: string; type?: number; sampling?: number }[],
  version = 2
): Buffer {
  const i32 = (value: number) => {
    const buffer = Buffer.alloc(4);
    buffer.writeInt32LE(value);
    return buffer;
  };
  const list = Buffer.concat([
    ...channels.map(({ name, type = 2, sampling = 1 }) =>
      Buffer.concat([
        Buffer.from(name + '\0'),
        i32(type),
        Buffer.alloc(4),
        i32(sampling),
        i32(sampling)
      ])
    ),
    Buffer.alloc(1)
  ]);
  return Buffer.concat([
    i32(20000630),
    i32(version),
    Buffer.from('channels\0chlist\0'),
    i32(list.length),
    list,
    Buffer.alloc(1)
  ]);
}

it('discovers root and layered RGB groups and reports every omitted channel', () => {
  const result = discoverExrChannels(
    header(
      ['R', 'G', 'B', 'beauty.R', 'beauty.G', 'beauty.B', 'beauty.A', 'Z'].map((name) => ({
        name,
        type: name === 'Z' ? 0 : 2
      }))
    )
  );
  expect(result.groups).toEqual([
    {
      layer: '',
      channels: ['R', 'G', 'B'],
      omittedChannels: ['beauty.R', 'beauty.G', 'beauty.B', 'beauty.A', 'Z']
    },
    {
      layer: 'beauty',
      channels: ['beauty.R', 'beauty.G', 'beauty.B', 'beauty.A'],
      omittedChannels: ['R', 'G', 'B', 'Z']
    }
  ]);
});

it('excludes incomplete, integer, subsampled and incompatible-alpha groups', () => {
  expect(discoverExrChannels(header([{ name: 'R' }, { name: 'G' }])).groups).toEqual([]);
  for (const invalid of [{ type: 0 }, { sampling: 2 }]) {
    expect(
      discoverExrChannels(header([{ name: 'R', ...invalid }, { name: 'G' }, { name: 'B' }])).groups
    ).toEqual([]);
    expect(
      discoverExrChannels(
        header([{ name: 'R' }, { name: 'G' }, { name: 'B' }, { name: 'A', ...invalid }])
      ).groups
    ).toEqual([]);
  }
});

it('rejects multipart, tiled, deep and malformed channel headers', () => {
  const channels = ['R', 'G', 'B'].map((name) => ({ name }));
  for (const flag of [0x200, 0x800, 0x1000])
    expect(() => discoverExrChannels(header(channels, 2 | flag))).toThrow(/multipart/);
  const image = header(channels);
  expect(() => discoverExrChannels(image.subarray(0, image.length - 2))).toThrow();
  expect(() => discoverExrChannels(header([{ name: 'R' }, { name: 'R' }]))).toThrow(/Duplicate/);
});

it('validates source-scoped selections and treats a layer choice as a reviewed override', () => {
  const file: InputFile = {
    id: randomUUID(),
    path: 'C:\\input.exr',
    name: 'input.exr',
    extension: '.exr',
    directory: 'C:\\',
    size: 1
  };
  const [chosen] = applyExrSelections([file], { [file.id]: { layer: 'beauty' } });
  expect(chosen.exrSelection).toEqual({ layer: 'beauty' });
  expect(hasFileOverrides(chosen)).toBe(true);
  expect(file.exrSelection).toBeUndefined();
  expect(applyExrSelections([chosen], { [file.id]: null })[0].exrSelection).toBeUndefined();
  expect(() => applyExrSelections([file], { [randomUUID()]: { layer: '' } })).toThrow(/outside/);
  expect(() =>
    applyExrSelections([{ ...file, path: 'C:\\image.png' }], { [file.id]: { layer: '' } })
  ).toThrow(/EXR source/);
  expect(exrChannelSelectionSchema.safeParse({ layer: 'a,b' }).success).toBe(false);
  expect(exrChannelSelectionSchema.safeParse({ layer: 'x', extra: true }).success).toBe(false);
});

it('binds the discovered omissions to exact source bytes and invalidates them when channels change', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'jxl-exr-discovery-'));
  try {
    const path = join(directory, 'source.exr');
    await writeFile(path, header(['R', 'G', 'B', 'Z'].map((name) => ({ name }))));
    const discovered = await inspectExrChannels(path);
    expect(discovered.groups[0].omittedChannels).toEqual(['Z']);
    expect(discovered.sourceIdentity).toEqual(await identifyFile(path, AbortSignal.timeout(12000)));
    await writeFile(path, header(['R', 'G', 'B', 'normal.X'].map((name) => ({ name }))));
    const changed = await inspectExrChannels(path);
    expect(changed.groups[0].omittedChannels).toEqual(['normal.X']);
    expect(sameIdentity(discovered.sourceIdentity!, changed.sourceIdentity!)).toBe(false);
  } finally {
    await removeTestDirectory(directory);
  }
});
