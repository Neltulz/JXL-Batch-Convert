import { open } from 'node:fs/promises';
import type { ExrChannelDiscovery } from '../../shared/types';
import { exrChannelSelectionSchema } from '../../shared/exr-selection';
import { SourceSnapshot } from './source-identity';

/** Header-only discovery. No channel is silently selected for conversion. */
export function discoverExrChannels(data: Buffer): ExrChannelDiscovery {
  if (data.length < 9 || data.readUInt32LE(0) !== 20000630) throw new Error('Invalid EXR file.');
  const version = data.readUInt32LE(4);
  if ((version & 255) !== 2 || (version & ~0x000004ff) !== 0)
    throw new Error('EXR multipart, tiled, and deep files are not supported. Keep the original.');
  let offset = 8;
  const string = (): string => {
    const end = data.indexOf(0, offset);
    if (end < 0 || end - offset > 255) throw new Error('Invalid EXR header.');
    const value = data.toString('ascii', offset, end);
    offset = end + 1;
    return value;
  };
  const names = new Set<string>();
  let channels: Buffer | undefined;
  while (true) {
    const name = string();
    if (!name) break;
    const type = string();
    if (offset + 4 > data.length || names.has(name)) throw new Error('Invalid EXR attribute.');
    names.add(name);
    const length = data.readUInt32LE(offset);
    offset += 4;
    if (length > data.length - offset) throw new Error('Truncated EXR header.');
    if (name === 'channels') {
      if (type !== 'chlist') throw new Error('Invalid EXR channels.');
      channels = data.subarray(offset, offset + length);
    }
    offset += length;
  }
  if (!channels) throw new Error('Missing EXR channels.');
  const entries = new Map<string, boolean>();
  let position = 0;
  while (position < channels.length && channels[position]) {
    const end = channels.indexOf(0, position);
    if (end < 0 || end - position > 255 || end + 17 > channels.length)
      throw new Error('Invalid EXR channels.');
    const name = channels.toString('ascii', position, end);
    if (entries.has(name)) throw new Error('Duplicate EXR channel.');
    const start = end + 1;
    entries.set(
      name,
      [1, 2].includes(channels.readInt32LE(start)) &&
        channels.readInt32LE(start + 8) === 1 &&
        channels.readInt32LE(start + 12) === 1
    );
    position = start + 16;
  }
  if (position !== channels.length - 1) throw new Error('Invalid EXR channels.');
  const all = [...entries.keys()];
  const layers = new Set<string>();
  for (const name of all) {
    if (name === 'R') layers.add('');
    else if (name.endsWith('.R')) layers.add(name.slice(0, -2));
  }
  const groups = [...layers].sort().flatMap((layer) => {
    if (!exrChannelSelectionSchema.safeParse({ layer }).success) return [];
    const prefix = layer ? `${layer}.` : '';
    const selected = ['R', 'G', 'B'].map((name) => prefix + name);
    if (!selected.every((name) => entries.get(name))) return [];
    if (entries.has(prefix + 'A')) {
      if (!entries.get(prefix + 'A')) return [];
      selected.push(prefix + 'A');
    }
    return [
      { layer, channels: selected, omittedChannels: all.filter((name) => !selected.includes(name)) }
    ];
  });
  return { groups, channels: all };
}

export async function inspectExrChannels(path: string): Promise<ExrChannelDiscovery> {
  if (!/\.exr$/i.test(path)) throw new Error('Channel inspection requires an EXR source.');
  const signal = AbortSignal.timeout(120000);
  const source = await SourceSnapshot.capture(path, signal);
  try {
    const file = await open(path, 'r');
    let result: ExrChannelDiscovery;
    try {
      const buffer = Buffer.alloc(Math.min(source.identity.size, 1024 * 1024));
      const { bytesRead } = await file.read(buffer, 0, buffer.length, 0);
      result = discoverExrChannels(buffer.subarray(0, bytesRead));
    } finally {
      await file.close();
    }
    await source.assertUnchanged(signal);
    return { ...result, sourceIdentity: source.identity };
  } finally {
    await source.close();
  }
}
