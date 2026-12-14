import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { existsSync } from 'node:fs';
import { mkdtemp, readFile, rename, writeFile } from 'node:fs/promises';
import { join, resolve } from 'node:path';
import { tmpdir } from 'node:os';
import { randomUUID } from 'node:crypto';
import { commitOutput, planOutputs } from '../src/main/conversion/output';
import { identifyFile } from '../src/main/conversion/source-identity';
import { defaultSettings } from '../src/shared/settings';
import * as encoder from '../src/main/conversion/encoder';
import { removeTestDirectory } from './helpers/temp';

const helper = resolve('bin/remove-original.exe');
let directory: string;
beforeEach(async () => {
  directory = await mkdtemp(join(tmpdir(), 'jxl-output-replacement-test-'));
});
afterEach(async () => {
  vi.restoreAllMocks();
  await removeTestDirectory(directory);
});

async function planned(action: 'overwrite' | 'rename-old', existing = true) {
  const destination = join(directory, 'photo.jxl');
  const temporary = join(directory, 'verified.tmp.jxl');
  if (existing) await writeFile(destination, 'old output');
  await writeFile(temporary, 'new verified output');
  const settings = {
    ...defaultSettings(resolve('bin/cjxl.exe')),
    outputMode: 'original' as const,
    appendNames: false,
    existingAction: action
  };
  const [plan] = await planOutputs(
    [
      {
        id: randomUUID(),
        path: join(directory, 'photo.png'),
        name: 'photo.png',
        directory,
        extension: '.png',
        size: 10
      }
    ],
    settings
  );
  const controller = new AbortController();
  const signal = controller.signal;
  const safety = plan.existingIdentity
    ? {
        expected: plan.existingIdentity,
        verifiedOutput: await identifyFile(temporary, signal),
        helper,
        signal
      }
    : undefined;
  return {
    plan,
    destination,
    temporary,
    safety,
    controller,
    commit: () => commitOutput(temporary, destination, settings, plan.backup, safety)
  };
}

it.each(['overwrite', 'rename-old'] as const)(
  'does not replace a destination created externally after planning under %s',
  async (action) => {
    const { commit, destination, temporary } = await planned(action, false);
    await writeFile(destination, 'external original');
    await expect(commit()).rejects.toMatchObject({ code: 'EEXIST' });
    expect(await readFile(destination, 'utf8')).toBe('external original');
    expect(await readFile(temporary, 'utf8')).toBe('new verified output');
  }
);

describe.skipIf(process.platform !== 'win32' || !existsSync(helper))('verified replacement', () => {
  it.each(['overwrite', 'rename-old'] as const)(
    'preserves intentional %s behavior',
    async (action) => {
      const { commit, destination, temporary, plan } = await planned(action);
      const retained = await commit();
      expect(await readFile(destination, 'utf8')).toBe('new verified output');
      expect(existsSync(temporary)).toBe(false);
      if (action === 'rename-old') {
        expect(retained).toBe(plan.backup);
        expect(await readFile(plan.backup!, 'utf8')).toBe('old output');
      } else {
        expect(retained).toBeUndefined();
        expect(existsSync(plan.backup!)).toBe(false);
      }
    }
  );

  it.each(['overwrite', 'rename-old'] as const)(
    'rejects a changed planned destination under %s',
    async (action) => {
      const { commit, destination, plan } = await planned(action);
      await rename(destination, join(directory, 'old-saved.jxl'));
      await writeFile(destination, 'external original');
      await expect(commit()).rejects.toThrow(/changed since planning/);
      expect(await readFile(destination, 'utf8')).toBe('external original');
      expect(existsSync(plan.backup!)).toBe(false);
    }
  );

  it('does not overwrite an externally occupied recovery copy', async () => {
    const { commit, destination, plan } = await planned('overwrite');
    await writeFile(plan.backup!, 'external original');
    await expect(commit()).rejects.toMatchObject({ code: 'EEXIST' });
    expect(await readFile(destination, 'utf8')).toBe('old output');
    expect(await readFile(plan.backup!, 'utf8')).toBe('external original');
  });

  it.each(['destination', 'temporary', 'backup'] as const)(
    'retains the old output when %s changes immediately before native removal',
    async (change) => {
      const { commit, destination, temporary, plan } = await planned('overwrite');
      const run = encoder.runTool;
      vi.spyOn(encoder, 'runTool').mockImplementationOnce(async (...args) => {
        const path =
          change === 'destination'
            ? destination
            : change === 'temporary'
              ? temporary
              : plan.backup!;
        await rename(path, `${path}.saved`);
        await writeFile(path, 'external replacement');
        return run(...args);
      });
      await expect(commit()).rejects.toThrow(/recovery copy was retained/);
      expect(await readFile(destination, 'utf8')).toBe(
        change === 'destination' ? 'external replacement' : 'old output'
      );
      expect(await readFile(plan.backup!, 'utf8')).toBe(
        change === 'backup' ? 'external replacement' : 'old output'
      );
    }
  );

  it('retains the recovery copy if an external file appears after removing the old destination', async () => {
    const { commit, destination, plan } = await planned('overwrite');
    const run = encoder.runTool;
    vi.spyOn(encoder, 'runTool').mockImplementationOnce(async (...args) => {
      const result = await run(...args);
      await writeFile(destination, 'external newcomer');
      return result;
    });
    await expect(commit()).rejects.toThrow(/recovery copy was retained/);
    expect(await readFile(destination, 'utf8')).toBe('external newcomer');
    expect(await readFile(plan.backup!, 'utf8')).toBe('old output');
  });

  it('restores the previous output without removing its recovery copy after interruption', async () => {
    const { commit, destination, plan } = await planned('overwrite');
    const run = encoder.runTool;
    vi.spyOn(encoder, 'runTool').mockImplementationOnce(async (...args) => {
      await run(...args);
      throw new Error('Simulated interruption.');
    });
    await expect(commit()).rejects.toThrow(/recovery copy was retained/);
    expect(await readFile(destination, 'utf8')).toBe('old output');
    expect(await readFile(plan.backup!, 'utf8')).toBe('old output');
  });

  it('restores the previous output after cancellation immediately following old removal', async () => {
    const { commit, destination, plan, controller } = await planned('overwrite');
    const run = encoder.runTool;
    vi.spyOn(encoder, 'runTool').mockImplementationOnce(async (...args) => {
      const result = await run(...args);
      controller.abort();
      return result;
    });
    await expect(commit()).rejects.toThrow(/previous output was restored/);
    expect(await readFile(destination, 'utf8')).toBe('old output');
    expect(await readFile(plan.backup!, 'utf8')).toBe('old output');
  });

  it('does not restore an externally replaced recovery copy after old removal', async () => {
    const { commit, destination, plan } = await planned('overwrite');
    const run = encoder.runTool;
    vi.spyOn(encoder, 'runTool').mockImplementationOnce(async (...args) => {
      await run(...args);
      await rename(plan.backup!, `${plan.backup}.saved`);
      await writeFile(plan.backup!, 'external replacement');
      throw new Error('Simulated interruption.');
    });
    await expect(commit()).rejects.toThrow(/recovery copy was retained/);
    expect(existsSync(destination)).toBe(false);
    expect(await readFile(plan.backup!, 'utf8')).toBe('external replacement');
    expect(await readFile(`${plan.backup}.saved`, 'utf8')).toBe('old output');
  });

  it('does not remove a recovery copy replaced immediately before successful overwrite cleanup', async () => {
    const { commit, destination, plan } = await planned('overwrite');
    const run = encoder.runTool;
    let calls = 0;
    vi.spyOn(encoder, 'runTool').mockImplementation(async (...args) => {
      if (++calls === 2) {
        await rename(plan.backup!, `${plan.backup}.saved`);
        await writeFile(plan.backup!, 'external replacement');
      }
      return run(...args);
    });
    expect(await commit()).toBe(plan.backup);
    expect(await readFile(destination, 'utf8')).toBe('new verified output');
    expect(await readFile(plan.backup!, 'utf8')).toBe('external replacement');
  });
});
