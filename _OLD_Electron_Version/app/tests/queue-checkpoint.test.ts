import { expect, it } from 'vitest';
import { renameSync } from 'node:fs';
import { mkdtemp, readFile, readdir, rename, stat, utimes, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { randomUUID } from 'node:crypto';
import {
  checkpointReviewResult,
  pendingFileMatches,
  interruptedFileMatches,
  reviewFileMatches,
  QueueCheckpoint
} from '../src/main/conversion/queue-checkpoint';
import { defaultSettings } from '../src/shared/settings';
import { removeTestDirectory } from './helpers/temp';

it('records active files before work and retains the remaining queue and settings after restart', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'jxl-checkpoint-'));
  try {
    const paths = ['one.png', 'two.png'].map((name) => join(directory, name));
    for (const path of paths) await writeFile(path, 'input');
    const files = paths.map((path, index) => ({
      id: randomUUID(),
      path,
      name: `${index}.png`,
      directory,
      extension: '.png',
      size: 5,
      relativeDirectory: 'nested'
    }));
    const path = join(directory, 'queue.json');
    const journal = new QueueCheckpoint(path);
    journal.begin(files, defaultSettings());
    journal.set(files[0].id, 'active');
    const recovered = new QueueCheckpoint(path).read()!;
    expect(recovered.states[files[0].id]).toBe('active');
    expect(interruptedFileMatches(recovered, files[0])).toBe(true);
    expect(interruptedFileMatches(recovered, files[1])).toBe(false);
    expect(recovered.states[files[1].id]).toBe('pending');
    expect(recovered.files[1].relativeDirectory).toBe('nested');
    expect(recovered.modified[files[1].id]).toBeGreaterThan(0);
    expect(pendingFileMatches(recovered, files[1])).toBe(true);
    expect(pendingFileMatches(recovered, files[0])).toBe(false);
    expect(pendingFileMatches({ ...recovered, identities: undefined }, files[1])).toBe(false);
    const times = await stat(paths[1]);
    await rename(paths[1], join(directory, 'old.png'));
    await writeFile(paths[1], 'input');
    await utimes(paths[1], times.atime, times.mtime);
    expect(pendingFileMatches(recovered, files[1])).toBe(false);
    journal.set(files[0].id, 'finished');
    expect(new QueueCheckpoint(path).read()!.states[files[0].id]).toBe('finished');
  } finally {
    await removeTestDirectory(directory);
  }
});

it('preserves an interrupted queue until explicitly discarded', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'jxl-checkpoint-review-'));
  try {
    const path = join(directory, 'input.png');
    await writeFile(path, 'input');
    const file = {
      id: randomUUID(),
      path,
      name: 'input.png',
      directory,
      extension: '.png',
      size: 5
    };
    const journal = new QueueCheckpoint(join(directory, 'queue.json'));
    journal.begin([file], defaultSettings());
    expect(() => journal.begin([file], defaultSettings())).toThrow('archive the previous batch');
    expect(journal.read()?.files[0].id).toBe(file.id);
    journal.set(file.id, 'active');
    expect(() =>
      new QueueCheckpoint(join(directory, 'queue.json')).begin([file], defaultSettings())
    ).toThrow('archive the previous batch');
    const archived = journal.archive()!;
    const record = JSON.parse(await readFile(archived, 'utf8'));
    expect(record.states[file.id]).toBe('active');
    expect(() => journal.begin([file], defaultSettings())).not.toThrow();
  } finally {
    await removeTestDirectory(directory);
  }
});

it('persists completed outcomes across restart and archives them before a new batch', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'jxl-checkpoint-results-'));
  try {
    const path = join(directory, 'input.png');
    await writeFile(path, 'input');
    const file = {
      id: randomUUID(),
      path,
      name: 'input.png',
      directory,
      extension: '.png',
      size: 5
    };
    const checkpoint = join(directory, 'queue.json');
    const journal = new QueueCheckpoint(checkpoint);
    journal.begin([file], defaultSettings());
    journal.set(file.id, 'active');
    const result = {
      name: file.name,
      status: 'success',
      outputPath: join(directory, 'out.jxl'),
      inputBytes: 5,
      outputBytes: 3
    };
    journal.record(file.id, result, 'succeeded');
    const restarted = new QueueCheckpoint(checkpoint);
    expect(restarted.read()?.results?.[file.id]).toEqual(result);
    expect(restarted.read()?.states[file.id]).toBe('succeeded');
    restarted.begin([file], defaultSettings());
    expect(restarted.archives()[0].results).toEqual([result]);
    expect(restarted.read()?.states[file.id]).toBe('pending');
  } finally {
    await removeTestDirectory(directory);
  }
});

it('reads and archives checkpoints containing preview-era file metadata', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'jxl-checkpoint-metadata-'));
  try {
    const path = join(directory, 'image.png');
    await writeFile(path, 'input');
    const file = {
      id: randomUUID(),
      path,
      name: 'image.png',
      directory,
      extension: '.png',
      size: 5,
      alphaChannel: 'present' as const,
      sourceTimes: { accessNs: '123', modifiedNs: '456', inode: '789', size: 5 }
    };
    const journal = new QueueCheckpoint(join(directory, 'queue.json'));
    journal.begin([file], defaultSettings());
    journal.record(
      file.id,
      { name: file.name, status: 'error', message: 'Example failure' },
      'failed'
    );
    const restarted = new QueueCheckpoint(join(directory, 'queue.json'));
    expect(restarted.read()?.files[0]).toMatchObject({
      sourceTimes: file.sourceTimes,
      alphaChannel: 'present'
    });
    expect(restarted.inspect()).toMatchObject({
      status: 'valid',
      stateCounts: { failed: 1 },
      recentResults: [{ message: 'Example failure' }]
    });
    expect(() => restarted.begin([file], defaultSettings())).not.toThrow();
    expect(restarted.archives()).toHaveLength(1);
  } finally {
    await removeTestDirectory(directory);
  }
});

it('explains an invalid checkpoint without exposing or replacing its contents', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'jxl-checkpoint-invalid-'));
  try {
    const path = join(directory, 'queue.json');
    await writeFile(path, '{ invalid');
    const journal = new QueueCheckpoint(path);
    expect(journal.inspect()).toMatchObject({ status: 'invalid', detail: expect.any(String) });
    expect(await readFile(path, 'utf8')).toBe('{ invalid');
  } finally {
    await removeTestDirectory(directory);
  }
});
it('recognizes only structured needs-review outcomes for explicit recovery', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'jxl-checkpoint-review-only-'));
  try {
    const file = {
      id: randomUUID(),
      path: join(directory, 'source.iff'),
      name: 'source.iff',
      directory,
      extension: '.iff',
      size: 5
    };
    await writeFile(file.path, 'input');
    const checkpoint = new QueueCheckpoint(join(directory, 'queue.json'));
    checkpoint.begin([file], defaultSettings());
    checkpoint.record(
      file.id,
      { name: file.name, status: 'needs-review', reviewIssue: 'iff-unknown-color' },
      'failed'
    );
    const saved = checkpoint.read()!;
    expect(checkpointReviewResult(saved, file.id)).toMatchObject({
      reviewIssue: 'iff-unknown-color'
    });
    expect(reviewFileMatches(saved, file)).toBe(true);
    expect(pendingFileMatches(saved, file)).toBe(false);
    expect(
      checkpointReviewResult({ ...saved, states: { [file.id]: 'active' } }, file.id)
    ).toBeUndefined();
    expect(
      checkpointReviewResult(
        { ...saved, results: { [file.id]: { name: file.name, status: 'error' } } },
        file.id
      )
    ).toBeUndefined();
    expect(
      checkpointReviewResult(
        { ...saved, results: { [file.id]: { name: file.name, status: 'needs-review' } } },
        file.id
      )
    ).toBeUndefined();
    await writeFile(file.path, 'changed source');
    expect(reviewFileMatches(saved, file)).toBe(false);
    expect(checkpointReviewResult(saved, file.id)).toBeDefined();
  } finally {
    await removeTestDirectory(directory);
  }
});
it('preserves unresolved review checkpoints until explicit archival or a complete same-session retry', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'jxl-checkpoint-review-preserve-'));
  try {
    const files = ['one.iff', 'two.iff', 'unrelated.png'].map((name) => ({
      id: randomUUID(),
      path: join(directory, name),
      name,
      directory,
      extension: name.slice(name.lastIndexOf('.')),
      size: 5
    }));
    for (const file of files) await writeFile(file.path, 'input');
    const path = join(directory, 'queue.json');
    const checkpoint = new QueueCheckpoint(path);
    checkpoint.begin(files.slice(0, 2), defaultSettings());
    for (const file of files.slice(0, 2))
      checkpoint.record(
        file.id,
        {
          name: file.name,
          status: 'needs-review',
          reviewIssue: 'iff-unknown-color'
        },
        'failed'
      );
    const saved = await readFile(path, 'utf8');
    expect(() => checkpoint.begin([files[2]], defaultSettings())).toThrow('files needing review');
    expect(() => checkpoint.begin([files[0]], defaultSettings())).toThrow('files needing review');
    expect(await readFile(path, 'utf8')).toBe(saved);
    expect(checkpoint.archives()).toHaveLength(0);
    // New catalog IDs after restart need explicit archive, even for identical paths.
    expect(() =>
      new QueueCheckpoint(path).begin(
        files.slice(0, 2).map((file) => ({ ...file, id: randomUUID() })),
        defaultSettings()
      )
    ).toThrow('files needing review');
    // A retry retaining every previous ID carries unresolved files into the new checkpoint.
    expect(() => checkpoint.begin(files.slice(0, 2), defaultSettings())).not.toThrow();
    expect(checkpoint.archives()).toHaveLength(1);
    expect(checkpoint.read()?.files.map((file) => file.id)).toEqual(
      files.slice(0, 2).map((file) => file.id)
    );
    for (const file of files.slice(0, 2))
      checkpoint.record(
        file.id,
        {
          name: file.name,
          status: 'needs-review',
          reviewIssue: 'iff-unknown-color'
        },
        'failed'
      );
    checkpoint.archive();
    expect(() => checkpoint.begin([files[2]], defaultSettings())).not.toThrow();
  } finally {
    await removeTestDirectory(directory);
  }
});

it('retains the valid checkpoint and removes its own temp when atomic rename is locked', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'jxl-checkpoint-rename-lock-'));
  try {
    const source = join(directory, 'source.png');
    await writeFile(source, 'source');
    const file = {
      id: randomUUID(),
      path: source,
      name: 'source.png',
      directory,
      extension: '.png',
      size: 6
    };
    let locked = false;
    const checkpointPath = join(directory, 'queue.json');
    const checkpoint = new QueueCheckpoint(checkpointPath, ((from, to) => {
      if (locked) throw Object.assign(new Error('locked'), { code: 'EPERM' });
      return renameSync(from, to);
    }) as typeof renameSync);
    checkpoint.begin([file], defaultSettings());
    const before = await readFile(checkpointPath);
    locked = true;
    expect(() => checkpoint.set(file.id, 'active')).toThrow('locked');
    expect(await readFile(checkpointPath)).toEqual(before);
    expect((await readdir(directory)).filter((name) => name.endsWith('.tmp'))).toEqual([]);
    locked = false;
    checkpoint.set(file.id, 'active');
    expect(new QueueCheckpoint(checkpointPath).read()?.states[file.id]).toBe('active');
  } finally {
    await removeTestDirectory(directory);
  }
});
