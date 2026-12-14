import { expect, it } from 'vitest';
import { renameSync } from 'node:fs';
import { mkdtemp, readFile, readdir, rename, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomUUID } from 'node:crypto';
import { QueueCheckpoint, pendingFileMatches } from '../src/main/conversion/queue-checkpoint';
import { defaultSettings } from '../src/shared/settings';
import { removeTestDirectory } from './helpers/temp';

it('coalesces simultaneous activations while awaiting durable snapshots and isolates later results', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'jxl-checkpoint-async-'));
  let release!: () => void;
  let entered!: () => void;
  const gate = new Promise<void>((resolve) => {
    release = resolve;
  });
  const started = new Promise<void>((resolve) => {
    entered = resolve;
  });
  try {
    const files = [];
    for (let index = 0; index < 8; index++) {
      const name = `${index}.png`;
      const path = join(directory, name);
      await writeFile(path, 'source');
      files.push({ id: randomUUID(), name, path, directory, extension: '.png', size: 6 });
    }
    const path = join(directory, 'queue.json');
    const snapshots: any[] = [];
    const delayedRename = (async (from, to) => {
      snapshots.push(JSON.parse(await readFile(from, 'utf8')));
      if (snapshots.length === 2) {
        entered();
        await gate;
      }
      await rename(from, to);
    }) as typeof rename;
    const checkpoint = new QueueCheckpoint(path, renameSync, delayedRename);
    await checkpoint.beginDurably(files, defaultSettings());
    let acknowledged = false;
    const active = Promise.all(files.map((file) => checkpoint.setDurably(file.id, 'active'))).then(
      () => {
        acknowledged = true;
      }
    );
    await started;
    expect(acknowledged).toBe(false);
    expect(Object.values(new QueueCheckpoint(path).read()!.states)).toEqual(
      Array(8).fill('pending')
    );
    const result = checkpoint.recordDurably(
      files[0].id,
      { name: files[0].name, status: 'success' },
      'succeeded'
    );
    release();
    await Promise.all([active, result]);
    expect(snapshots).toHaveLength(3);
    expect(Object.values(snapshots[1].states)).toEqual(Array(8).fill('active'));
    expect(snapshots[1].results[files[0].id]).toBeUndefined();
    expect(snapshots[2].states[files[0].id]).toBe('succeeded');
    expect(new QueueCheckpoint(path).read()?.results?.[files[0].id]?.status).toBe('success');
  } finally {
    release?.();
    await removeTestDirectory(directory);
  }
});

it('rejects locked writes without acknowledging progress, preserves old checkpoint, and permits retries', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'jxl-checkpoint-async-lock-'));
  try {
    const path = join(directory, 'queue.json');
    const source = join(directory, 'image.png');
    await writeFile(source, 'source');
    const file = {
      id: randomUUID(),
      name: 'image.png',
      path: source,
      directory,
      extension: '.png',
      size: 6
    };
    let fail = false;
    const conditionalRename = (async (from, to) => {
      if (fail) throw Object.assign(new Error('locked'), { code: 'EPERM' });
      await rename(from, to);
    }) as typeof rename;
    const checkpoint = new QueueCheckpoint(path, renameSync, conditionalRename);
    await checkpoint.beginDurably([file], defaultSettings());
    const before = await readFile(path);
    fail = true;
    const outcomes = await Promise.allSettled([
      checkpoint.setDurably(file.id, 'active'),
      checkpoint.recordDurably(file.id, { name: file.name, status: 'success' }, 'succeeded')
    ]);
    expect(outcomes.every((outcome) => outcome.status === 'rejected')).toBe(true);
    expect(await readFile(path)).toEqual(before);
    expect((await readdir(directory)).filter((name) => name.endsWith('.tmp'))).toEqual([]);
    fail = false;
    await checkpoint.setDurably(file.id, 'active');
    expect(new QueueCheckpoint(path).read()?.states[file.id]).toBe('active');
    await checkpoint.recordDurably(file.id, { name: file.name, status: 'success' }, 'succeeded');
    expect(new QueueCheckpoint(path).read()?.states[file.id]).toBe('succeeded');
  } finally {
    await removeTestDirectory(directory);
  }
});

it('preserves the previous archived results and retries a locked initial checkpoint write', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'jxl-checkpoint-async-begin-'));
  try {
    const path = join(directory, 'queue.json');
    const source = join(directory, 'image.png');
    await writeFile(source, 'source');
    const file = {
      id: randomUUID(),
      name: 'image.png',
      path: source,
      directory,
      extension: '.png',
      size: 6
    };
    const previous = new QueueCheckpoint(path);
    previous.begin([file], defaultSettings());
    previous.record(file.id, { name: file.name, status: 'success' }, 'succeeded');
    let fail = true;
    const conditionalRename = (async (from, to) => {
      if (fail) throw Object.assign(new Error('locked'), { code: 'EPERM' });
      await rename(from, to);
    }) as typeof rename;
    const checkpoint = new QueueCheckpoint(path, renameSync, conditionalRename);
    await expect(checkpoint.beginDurably([file], defaultSettings())).rejects.toThrow('locked');
    expect(checkpoint.archives()).toHaveLength(1);
    expect(checkpoint.archives()[0].results).toMatchObject([{ status: 'success' }]);
    expect(checkpoint.read()).toBeUndefined();
    fail = false;
    await checkpoint.beginDurably([file], defaultSettings());
    expect(checkpoint.read()?.states[file.id]).toBe('pending');
    expect(checkpoint.archives()).toHaveLength(1);
  } finally {
    await removeTestDirectory(directory);
  }
});

it('rejects synchronous mutation and archival while a durable write is in flight', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'jxl-checkpoint-async-exclusive-'));
  let release!: () => void;
  const gate = new Promise<void>((resolve) => {
    release = resolve;
  });
  let entered!: () => void;
  const started = new Promise<void>((resolve) => {
    entered = resolve;
  });
  try {
    const source = join(directory, 'image.png');
    await writeFile(source, 'source');
    const file = {
      id: randomUUID(),
      name: 'image.png',
      path: source,
      directory,
      extension: '.png',
      size: 6
    };
    let count = 0;
    const delayedRename = (async (from, to) => {
      if (++count === 2) {
        entered();
        await gate;
      }
      await rename(from, to);
    }) as typeof rename;
    const checkpoint = new QueueCheckpoint(
      join(directory, 'queue.json'),
      renameSync,
      delayedRename
    );
    await checkpoint.beginDurably([file], defaultSettings());
    const pending = checkpoint.setDurably(file.id, 'active');
    await started;
    expect(() => checkpoint.set(file.id, 'finished')).toThrow('writes are still in progress');
    expect(() => checkpoint.archive()).toThrow('writes are still in progress');
    expect(() => checkpoint.begin([file], defaultSettings())).toThrow(
      'writes are still in progress'
    );
    release();
    await pending;
    expect(checkpoint.read()?.states[file.id]).toBe('active');
  } finally {
    release?.();
    await removeTestDirectory(directory);
  }
});

it('coalesces a burst of updates with a 2500-file checkpoint', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'jxl-checkpoint-large-'));
  try {
    const source = join(directory, 'image.png');
    await writeFile(source, 'source');
    const files = Array.from({ length: 2500 }, (_, index) => ({
      id: randomUUID(),
      name: `image-${index}.png`,
      path: source,
      directory,
      extension: '.png',
      size: 6
    }));
    let writes = 0;
    const trackedRename = (async (from, to) => {
      writes++;
      await rename(from, to);
    }) as typeof rename;
    const checkpoint = new QueueCheckpoint(
      join(directory, 'queue.json'),
      renameSync,
      trackedRename
    );
    let eventLoopTicks = 0;
    const timer = setInterval(() => {
      eventLoopTicks++;
    }, 1);
    try {
      await checkpoint.beginDurably(files, defaultSettings());
    } finally {
      clearInterval(timer);
    }
    expect(eventLoopTicks).toBeGreaterThan(0);
    expect(pendingFileMatches(checkpoint.read()!, files[0])).toBe(true);
    await Promise.all(files.slice(0, 128).map((file) => checkpoint.setDurably(file.id, 'active')));
    expect(writes).toBe(2);
    const recovered = checkpoint.read()!;
    expect(Object.values(recovered.states).filter((state) => state === 'active')).toHaveLength(128);
    expect(Object.values(recovered.states).filter((state) => state === 'pending')).toHaveLength(
      2372
    );
  } finally {
    await removeTestDirectory(directory);
  }
}, 30000);
