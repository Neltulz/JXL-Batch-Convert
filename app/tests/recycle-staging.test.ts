import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { mkdtemp, readFile, rename, stat, writeFile, mkdir, symlink } from 'node:fs/promises';
import { join, resolve, dirname } from 'node:path';
import { tmpdir } from 'node:os';
import { randomUUID } from 'node:crypto';
import { spawn } from 'node:child_process';
import { longPathToolArgument } from '../src/main/conversion/encoder';
import { identifyFile } from '../src/main/conversion/source-identity';
import {
  recycleStagingPath,
  withRecycleStaging,
  recoverRecycleStagingDirectory
} from '../src/main/conversion/recycle-staging';
import { OriginalFileService } from '../src/main/conversion/originals';
import { OriginalJournal } from '../src/main/conversion/original-journal';
import { defaultSettings } from '../src/shared/settings';
import { removeTestDirectory } from './helpers/temp';

vi.mock('node:child_process', async (importOriginal) => {
  const actual = await importOriginal<typeof import('node:child_process')>();
  return { ...actual, spawn: vi.fn(actual.spawn) };
});

vi.mock('../src/main/conversion/original-verification', () => ({
  verifyOriginalEligibility: vi.fn(async () => ({ verified: true, reasons: [] }))
}));

let root: string;
const helper = resolve('bin/remove-original.exe');
const signal = () => new AbortController().signal;
beforeEach(async () => {
  root = await mkdtemp(join(tmpdir(), 'jxl-recycle-test-'));
});
afterEach(async () => {
  vi.restoreAllMocks();
  await removeTestDirectory(root);
});
async function fixture(directory = root) {
  await mkdir(directory, { recursive: true });
  const source = join(directory, 'original.png'),
    output = join(directory, 'verified.jxl');
  await writeFile(source, 'original bytes');
  await writeFile(output, 'verified bytes');
  return {
    source: { path: source, identity: await identifyFile(source, signal()) },
    output: { path: output, identity: await identifyFile(output, signal()) },
    staged: recycleStagingPath(source)
  };
}
const windows = it.skipIf(process.platform !== 'win32');

windows(
  'seals staging against replacement and writes while allowing a mocked recycle and Restore to staging',
  async () => {
    const f = await fixture();
    const recycled = join(root, 'mock-recycle-bin.png');
    await withRecycleStaging(helper, f.source, f.output, f.staged, false, signal(), async () => {
      await expect(readFile(f.source.path)).rejects.toMatchObject({ code: 'ENOENT' });
      expect(await readFile(f.staged, 'utf8')).toBe('original bytes');
      await expect(writeFile(f.staged, 'replacement')).rejects.toThrow();
      await expect(writeFile(join(dirname(f.staged), 'replacement.png'), 'bad')).rejects.toThrow();
      await expect(writeFile(f.output.path, 'changed')).rejects.toThrow();
      await expect(
        recoverRecycleStagingDirectory(helper, f.source.path, f.staged)
      ).rejects.toThrow();
      await expect(writeFile(join(dirname(f.staged), 'still-sealed.png'), 'bad')).rejects.toThrow();
      await rename(f.staged, recycled); // Mock shell; never invoke the real Recycle Bin.
      await expect(writeFile(f.staged, 'replacement')).rejects.toThrow();
    });
    // A completed guard enables Restore into this owned directory again.
    expect(await readFile(recycled, 'utf8')).toBe('original bytes');
    await rename(recycled, f.staged);
    expect(await readFile(f.staged, 'utf8')).toBe('original bytes');
  }
);

windows('retains a staged original on shell failure and can safely guard it again', async () => {
  const f = await fixture();
  await expect(
    withRecycleStaging(helper, f.source, f.output, f.staged, false, signal(), async () => {
      throw new Error('mock shell unavailable');
    })
  ).rejects.toThrow(/mock shell unavailable/);
  expect(await readFile(f.staged, 'utf8')).toBe('original bytes');
  const staged = { path: f.staged, identity: await identifyFile(f.staged, signal()) };
  await withRecycleStaging(helper, staged, f.output, f.staged, true, signal(), async () => {
    expect(await readFile(f.staged, 'utf8')).toBe('original bytes');
  });
});

windows('does not start shell work after the native guard exits during journaling', async () => {
  const f = await fixture();
  const recycle = vi.fn();
  await expect(
    withRecycleStaging(
      helper,
      f.source,
      f.output,
      f.staged,
      false,
      signal(),
      async (assertGuardAlive) => {
        const guard = vi.mocked(spawn).mock.results.at(-1)!.value;
        const stopped = new Promise<void>((resolveRun) => guard.once('close', () => resolveRun()));
        guard.kill();
        await stopped;
        // The output really is writable once the guard dies. This stands in for
        // an external change while the main process awaits its durable journal.
        await writeFile(f.output.path, 'changed after guard failure');
        assertGuardAlive();
        await recycle(f.staged);
      }
    )
  ).rejects.toThrow(/guard exited/);
  expect(recycle).not.toHaveBeenCalled();
  expect(await readFile(f.staged, 'utf8')).toBe('original bytes');
  await recoverRecycleStagingDirectory(helper, f.source.path, f.staged);
});

windows(
  'rejects changed staged contents and changed output without invoking shell work',
  async () => {
    const f = await fixture();
    await withRecycleStaging(helper, f.source, f.output, f.staged, false, signal(), async () => {});
    const staged = { path: f.staged, identity: await identifyFile(f.staged, signal()) };
    await writeFile(f.staged, 'changed staged bytes');
    const recycle = vi.fn();
    await expect(
      withRecycleStaging(helper, staged, f.output, f.staged, true, signal(), recycle)
    ).rejects.toThrow(/Source/);
    expect(recycle).not.toHaveBeenCalled();
    expect(await readFile(f.staged, 'utf8')).toBe('changed staged bytes');
  }
);

windows('does not overwrite a staging directory that appeared externally', async () => {
  const f = await fixture();
  await mkdir(dirname(f.staged));
  await writeFile(f.staged, 'external');
  const recycle = vi.fn();
  await expect(
    withRecycleStaging(helper, f.source, f.output, f.staged, false, signal(), recycle)
  ).rejects.toThrow();
  expect(recycle).not.toHaveBeenCalled();
  expect(await readFile(f.source.path, 'utf8')).toBe('original bytes');
  expect(await readFile(f.staged, 'utf8')).toBe('external');
});

windows('supports long source and staging paths', async () => {
  let directory = root;
  while (directory.length < 280) directory = join(directory, 'long-directory-name-123456789');
  const f = await fixture(directory);
  await withRecycleStaging(helper, f.source, f.output, f.staged, false, signal(), async () => {
    expect(await readFile(f.staged, 'utf8')).toBe('original bytes');
  });
});

windows.each(['source', 'output'] as const)(
  'retains the original when the %s is exclusively locked',
  async (locked) => {
    const f = await fixture();
    const locker = spawn(
      'powershell.exe',
      [
        '-NoProfile',
        '-NonInteractive',
        '-Command',
        "$stream=[System.IO.File]::Open($env:JXL_TEST_LOCK_PATH,[System.IO.FileMode]::Open,[System.IO.FileAccess]::Read,[System.IO.FileShare]::None); [Console]::WriteLine('LOCKED'); [Console]::In.ReadLine() | Out-Null; $stream.Dispose()"
      ],
      {
        windowsHide: true,
        env: { ...process.env, JXL_TEST_LOCK_PATH: f[locked].path },
        stdio: ['pipe', 'pipe', 'pipe']
      }
    );
    const finished = new Promise<void>((resolveRun) => locker.once('close', () => resolveRun()));
    try {
      await new Promise<void>((resolveRun, rejectRun) => {
        let text = '';
        locker.stdout.on('data', (data: Buffer) => {
          text += data.toString();
          if (text.includes('LOCKED')) resolveRun();
        });
        locker.once('error', rejectRun);
        locker.once('close', () =>
          rejectRun(new Error('Fixture lock process ended before readiness.'))
        );
      });
      const recycle = vi.fn();
      await expect(
        withRecycleStaging(helper, f.source, f.output, f.staged, false, signal(), recycle)
      ).rejects.toThrow();
      expect(recycle).not.toHaveBeenCalled();
    } finally {
      locker.stdin.end('\n');
      await finished;
    }
    expect(await readFile(f.source.path, 'utf8')).toBe('original bytes');
  }
);

windows(
  'cancellation after staged journaling preserves staging and never starts shell recycling',
  async () => {
    const f = await fixture();
    const controller = new AbortController();
    const originals = new OriginalFileService(
      { decoder: 'decoder', inspector: 'inspector' },
      resolve('bin/imagemagick/magick.exe')
    );
    const recycle = vi.fn();
    originals.configure({
      journalDirectory: join(root, 'journal'),
      recycle,
      safeRecycle: true,
      quiesceSource: async () => () => {}
    });
    const context = await originals.begin(
      {
        id: randomUUID(),
        path: f.source.path,
        name: 'original.png',
        directory: root,
        extension: '.png',
        size: f.source.identity.size
      },
      f.output.path,
      {
        ...defaultSettings(),
        originalAction: 'recycle',
        protectOriginals: false,
        keepOriginalIfNotSmaller: false
      },
      signal()
    );
    const write = OriginalJournal.prototype.write;
    vi.spyOn(OriginalJournal.prototype, 'write').mockImplementation(async function (
      this: OriginalJournal,
      record
    ) {
      await write.call(this, record);
      if (record.phase === 'destination-written') controller.abort();
    });
    const result = await originals.finish(context, 100, 10, controller.signal);
    expect(result.status).toBe('kept');
    expect(result.stagingPath).toBeDefined();
    expect(recycle).not.toHaveBeenCalled();
    expect(await readFile(result.stagingPath!, 'utf8')).toBe('original bytes');
  }
);

windows(
  'journals staging before mocked shell, preserves failures, and retries without reconverting',
  async () => {
    const f = await fixture();
    const recycle = vi
      .fn()
      .mockRejectedValueOnce(new Error('mock shell failed'))
      .mockResolvedValueOnce(undefined);
    const originals = new OriginalFileService(
      { decoder: 'decoder', inspector: 'inspector' },
      resolve('bin/imagemagick/magick.exe')
    );
    originals.configure({
      journalDirectory: join(root, 'journal'),
      recycle,
      safeRecycle: true,
      quiesceSource: async () => () => {}
    });
    const context = await originals.begin(
      {
        id: randomUUID(),
        path: f.source.path,
        name: 'original.png',
        directory: root,
        extension: '.png',
        size: f.source.identity.size
      },
      f.output.path,
      {
        ...defaultSettings(),
        originalAction: 'recycle',
        protectOriginals: false,
        keepOriginalIfNotSmaller: false
      },
      signal()
    );
    recycle.mockImplementationOnce(async (stagedPath: string) => {
      const record = await new OriginalJournal(join(root, 'journal')).read(context.record.id);
      expect(record.phase).toBe('destination-written');
      expect(record.stagedIdentity).toBeDefined();
      expect(record.destinationPath).toBe(stagedPath);
      throw new Error('mock shell failed');
    });
    const first = await originals.finish(context, 100, 10, signal());
    expect(first.status).toBe('blocked');
    expect(first.stagingPath).toBeDefined();
    expect(await readFile(first.stagingPath!, 'utf8')).toBe('original bytes');
    const second = await originals.retry(first.id, signal());
    expect(second.status).toBe('recycled');
    expect(second.destinationPath).toBe(first.destinationPath);
    expect(second.message).toMatch(/Restore returns it to staging/);
    expect(recycle).toHaveBeenCalledTimes(2);
  }
);

windows(
  'recovers a crash between native staging and recording staged identity without touching a replacement original',
  async () => {
    const f = await fixture();
    const originals = new OriginalFileService(
      { decoder: 'decoder', inspector: 'inspector' },
      resolve('bin/imagemagick/magick.exe')
    );
    const recycle = vi.fn();
    originals.configure({
      journalDirectory: join(root, 'journal'),
      recycle,
      safeRecycle: true,
      quiesceSource: async () => () => {}
    });
    const context = await originals.begin(
      {
        id: randomUUID(),
        path: f.source.path,
        name: 'original.png',
        directory: root,
        extension: '.png',
        size: f.source.identity.size
      },
      f.output.path,
      {
        ...defaultSettings(),
        originalAction: 'recycle',
        protectOriginals: false,
        keepOriginalIfNotSmaller: false
      },
      signal()
    );
    await context.source?.close();
    context.record.conversion = 'committed';
    context.record.phase = 'action-intent';
    context.record.destinationPath = f.staged;
    context.record.outputIdentity = f.output.identity;
    await new OriginalJournal(join(root, 'journal')).write(context.record);
    // Kill the real native guard after rename, before any staged identity write,
    // simulating process interruption with its private directory still sealed.
    const fields = (identity: typeof f.source.identity) => [
      identity.device,
      identity.inode,
      String(identity.size),
      identity.sha256
    ];
    const guard = spawn(
      helper,
      [
        '--stage-recycle',
        f.source.path,
        ...fields(f.source.identity),
        f.output.path,
        ...fields(f.output.identity),
        f.staged
      ].map(longPathToolArgument),
      { windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'] }
    );
    const stopped = new Promise<void>((resolveRun) => guard.once('close', () => resolveRun()));
    await new Promise<void>((resolveRun, rejectRun) => {
      let text = '';
      guard.stdout.on('data', (data: Buffer) => {
        text += data.toString();
        if (/STAGED\r?\n/.test(text)) resolveRun();
      });
      guard.once('error', rejectRun);
      guard.once('close', () => rejectRun(new Error('Guard ended before staging.')));
    });
    guard.kill();
    await stopped;
    await writeFile(f.source.path, 'new unrelated original');
    expect((await originals.recovery())[0]).toMatchObject({
      status: 'pending',
      destinationPath: f.staged,
      stagingPath: f.staged
    });
    const restored = join(dirname(f.staged), 'restore-permission-probe');
    await writeFile(restored, 'startup restored owner permissions');
    expect(await readFile(f.staged, 'utf8')).toBe('original bytes');
    const result = await originals.retry(context.record.id, signal());
    expect(result.status).toBe('recycled');
    expect(recycle).toHaveBeenCalledWith(f.staged);
    expect(await readFile(f.source.path, 'utf8')).toBe('new unrelated original');
  }
);

windows(
  'startup permissions recovery enables Restore after recycling succeeded but the guard crashed',
  async () => {
    const f = await fixture();
    const originals = new OriginalFileService(
      { decoder: 'decoder', inspector: 'inspector' },
      resolve('bin/imagemagick/magick.exe')
    );
    originals.configure({
      journalDirectory: join(root, 'journal'),
      quiesceSource: async () => () => {}
    });
    const context = await originals.begin(
      {
        id: randomUUID(),
        path: f.source.path,
        name: 'original.png',
        directory: root,
        extension: '.png',
        size: f.source.identity.size
      },
      f.output.path,
      {
        ...defaultSettings(),
        originalAction: 'recycle',
        protectOriginals: false,
        keepOriginalIfNotSmaller: false
      },
      signal()
    );
    await context.source?.close();
    context.record.conversion = 'committed';
    context.record.phase = 'destination-written';
    context.record.destinationPath = f.staged;
    context.record.outputIdentity = f.output.identity;
    const fields = (identity: typeof f.source.identity) => [
      identity.device,
      identity.inode,
      String(identity.size),
      identity.sha256
    ];
    const guard = spawn(
      helper,
      [
        '--stage-recycle',
        f.source.path,
        ...fields(f.source.identity),
        f.output.path,
        ...fields(f.output.identity),
        f.staged
      ].map(longPathToolArgument),
      { windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'] }
    );
    const stopped = new Promise<void>((resolveRun) => guard.once('close', () => resolveRun()));
    await new Promise<void>((resolveRun, rejectRun) => {
      let text = '';
      guard.stdout.on('data', (data: Buffer) => {
        text += data.toString();
        if (/STAGED\r?\n/.test(text)) resolveRun();
      });
      guard.once('error', rejectRun);
      guard.once('close', () => rejectRun(new Error('Guard ended before staging.')));
    });
    context.record.stagedIdentity = await identifyFile(f.staged, signal());
    await new OriginalJournal(join(root, 'journal')).write(context.record);
    const recycled = join(root, 'mock-recycled.png');
    await rename(f.staged, recycled);
    guard.kill();
    await stopped;
    await expect(rename(recycled, f.staged)).rejects.toThrow();
    const reviews = await originals.recovery();
    expect(reviews[0].message).not.toMatch(/permissions could not be recovered/);
    await rename(recycled, f.staged); // Mock Windows Restore into the recorded location.
    expect(await readFile(f.staged, 'utf8')).toBe('original bytes');
    expect(await readFile(f.output.path, 'utf8')).toBe('verified bytes');
  }
);

windows(
  'permissions recovery rejects unmarked, copied-marker and reparse staging directories',
  async () => {
    const f = await fixture();
    await withRecycleStaging(helper, f.source, f.output, f.staged, false, signal(), async () => {});
    const unmarked = recycleStagingPath(f.source.path);
    await mkdir(dirname(unmarked));
    await expect(recoverRecycleStagingDirectory(helper, f.source.path, unmarked)).rejects.toThrow();
    await writeFile(
      join(dirname(unmarked), '.jxl-recycle-owned'),
      await readFile(join(dirname(f.staged), '.jxl-recycle-owned'))
    );
    await expect(recoverRecycleStagingDirectory(helper, f.source.path, unmarked)).rejects.toThrow();
    const alias = recycleStagingPath(f.source.path);
    await symlink(dirname(f.staged), dirname(alias), 'junction');
    await expect(recoverRecycleStagingDirectory(helper, f.source.path, alias)).rejects.toThrow();
    expect(await readFile(f.staged, 'utf8')).toBe('original bytes');
  }
);

it.skipIf(process.platform !== 'win32' || process.env.JXL_TEST_REAL_RECYCLE !== '1')(
  'recycles only a temp-owned fixture inside the native guard without creating any window',
  async () => {
    const f = await fixture();
    await withRecycleStaging(
      helper,
      f.source,
      f.output,
      f.staged,
      false,
      signal(),
      async (_assertGuardAlive, recycleNative) => {
        await expect(writeFile(f.output.path, 'blocked before recycling')).rejects.toThrow();
        await recycleNative();
      }
    );
    await expect(stat(f.staged)).rejects.toMatchObject({ code: 'ENOENT' });
    expect(await readFile(f.output.path, 'utf8')).toBe('verified bytes');
    expect((await stat(dirname(f.staged))).isDirectory()).toBe(true);
  },
  30000
);
