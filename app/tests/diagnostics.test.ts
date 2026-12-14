import { expect, it } from 'vitest';
import { mkdtemp, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { randomUUID } from 'node:crypto';
import { DiagnosticLog } from '../src/main/conversion/diagnostics';
import { QueueCheckpoint } from '../src/main/conversion/queue-checkpoint';
import { defaultSettings } from '../src/shared/settings';
import { removeTestDirectory } from './helpers/temp';

it('includes saved failures after restart and adds detailed context only to verbose reports', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'jxl-diagnostics-'));
  try {
    const path = join(directory, 'source.iff');
    await writeFile(path, 'input');
    const queue = join(directory, 'queue.json');
    const checkpoint = new QueueCheckpoint(queue);
    const file = {
      id: randomUUID(),
      path,
      name: 'source.iff',
      directory,
      extension: '.iff',
      size: 5
    };
    checkpoint.begin([file], defaultSettings());
    checkpoint.record(
      file.id,
      { name: file.name, status: 'error', message: 'Choose a source color space.' },
      'failed'
    );
    const log = new DiagnosticLog();
    log.record('Batch', new Error('example detail'));
    const info = { version: '1.2.3', checkpointPath: queue, settings: defaultSettings() };
    const short = log.report({ kind: 'short', entries: [] }, info);
    expect(short).toContain('Choose a source color space.');
    expect(short).not.toContain('Checkpoint path:');
    expect(short).not.toContain('example detail');
    const verbose = log.report({ kind: 'verbose', entries: [] }, info);
    expect(verbose).toContain('Checkpoint path:');
    expect(verbose).toContain('example detail');
    expect(verbose).toContain('Settings:');
    const filtered = log.report(
      {
        kind: 'verbose',
        issuesOnly: true,
        entries: [
          { level: 'success', message: 'ordinary success' },
          { level: 'warning', message: 'attention needed' },
          { level: 'error', message: 'conversion failed' }
        ]
      },
      info
    );
    expect(filtered).not.toContain('ordinary success');
    expect(filtered).toContain('attention needed');
    expect(filtered).toContain('conversion failed');
    expect(filtered).toContain('Choose a source color space.');
  } finally {
    await removeTestDirectory(directory);
  }
});
