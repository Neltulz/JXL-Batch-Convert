import { beforeEach, expect, it, vi } from 'vitest';
import { clipboard, dialog, shell, type BrowserWindow } from 'electron';
import { channels } from '../src/shared/channels';
import { defaultSettings } from '../src/shared/settings';
import { SettingsStore } from '../src/main/settings/store';
import { BatchService } from '../src/main/conversion/batch';
import { registerIpc } from '../src/main/ipc/register';
import { QueueCheckpoint } from '../src/main/conversion/queue-checkpoint';
import { EncoderCapabilities } from '../src/main/conversion/encoder-capabilities';
import { identifyFile } from '../src/main/conversion/source-identity';
import { mkdtemp, readFile, unlink, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { randomUUID } from 'node:crypto';
import { removeTestDirectory } from './helpers/temp';

const handlers = vi.hoisted(
  () =>
    new Map<
      string,
      (event: { sender: unknown; senderFrame: unknown }, payload?: unknown) => Promise<unknown>
    >()
);
vi.mock('electron', () => ({
  app: { getVersion: () => '9.8.7', getPath: () => 'user-data' },
  ipcMain: {
    handle: (
      channel: string,
      action: (
        event: { sender: unknown; senderFrame: unknown },
        payload?: unknown
      ) => Promise<unknown>
    ) => handlers.set(channel, action)
  },
  clipboard: { writeText: vi.fn() },
  dialog: { showSaveDialog: vi.fn(), showOpenDialog: vi.fn() },
  shell: { showItemInFolder: vi.fn() }
}));
const frame = {};
const contents = { mainFrame: frame, setZoomFactor: vi.fn() };
const window = {
  webContents: contents,
  isMaximized: () => false,
  once: vi.fn()
} as unknown as BrowserWindow;
beforeEach(() => {
  handlers.clear();
  registerIpc({
    window,
    settings: new SettingsStore('unused-settings.json', 'encoder.exe'),
    batch: new BatchService(() => {}),
    setBatchPromise: () => {}
  });
});
it('rejects requests from unrelated contents and subframes', async () => {
  for (const event of [
    { sender: {}, senderFrame: frame },
    { sender: contents, senderFrame: {} }
  ]) {
    expect(await handlers.get(channels.bootstrap)!(event)).toEqual({
      ok: false,
      error: 'Untrusted IPC sender.'
    });
  }
});
it('gets the titlebar version from Electron package metadata', async () => {
  expect(
    await handlers.get(channels.bootstrap)!({ sender: contents, senderFrame: frame })
  ).toMatchObject({ ok: true, value: { info: { version: '9.8.7' } } });
});
it('limits color preview and cancellation to trusted catalog IDs and the saved encoder', async () => {
  const event = { sender: contents, senderFrame: frame };
  const fileId = randomUUID();
  for (const channel of [channels.colorPreviews, channels.cancelColorPreviews]) {
    expect(await handlers.get(channel)!({ sender: {}, senderFrame: frame }, fileId)).toMatchObject({
      ok: false,
      error: 'Untrusted IPC sender.'
    });
    expect(await handlers.get(channel)!(event, 'C:\\arbitrary.exr')).toMatchObject({ ok: false });
  }
  expect(
    await handlers.get(channels.colorPreviews)!(event, {
      fileId,
      settings: defaultSettings('C:\\arbitrary.exe')
    })
  ).toMatchObject({ ok: false, error: expect.stringContaining('saved encoder') });
  expect(
    await handlers.get(channels.colorPreviews)!(event, {
      fileId,
      settings: defaultSettings('encoder.exe')
    })
  ).toMatchObject({ ok: false });
  expect(await handlers.get(channels.cancelColorPreviews)!(event, fileId)).toMatchObject({
    ok: false
  });
});
it('exposes capability discovery only for the saved encoder and trusted sender', async () => {
  const describe = vi.spyOn(EncoderCapabilities.prototype, 'describe').mockResolvedValue({
    encoderPath: 'encoder.exe',
    supportedOptions: ['--effort', '--distance']
  });
  try {
    expect(
      await handlers.get(channels.encoderCapabilities)!({ sender: {}, senderFrame: frame })
    ).toMatchObject({ ok: false, error: 'Untrusted IPC sender.' });
    expect(
      await handlers.get(channels.encoderCapabilities)!(
        { sender: contents, senderFrame: frame },
        'C:\\arbitrary.exe'
      )
    ).toMatchObject({ ok: false });
    expect(describe).not.toHaveBeenCalled();
    expect(
      await handlers.get(channels.encoderCapabilities)!({ sender: contents, senderFrame: frame })
    ).toMatchObject({
      ok: true,
      value: { encoderPath: 'encoder.exe', supportedOptions: ['--effort', '--distance'] }
    });
    expect(describe).toHaveBeenCalledOnce();
  } finally {
    describe.mockRestore();
  }
});
it('validates IPC settings before writing or starting an encoder', async () => {
  expect(
    await handlers.get(channels.saveSettings)!(
      { sender: contents, senderFrame: frame },
      { ...defaultSettings(), maxJobs: -1 }
    )
  ).toMatchObject({ ok: false });
  expect(
    await handlers.get(channels.startBatch)!(
      { sender: contents, senderFrame: frame },
      { fileIds: ['arbitrary-path'], settings: defaultSettings() }
    )
  ).toMatchObject({ ok: false });
});
it('validates catalog-bound color choices and restores saved choices into conversion requests', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'jxl-ipc-color-'));
  const run = vi.spyOn(BatchService.prototype, 'run').mockResolvedValue();
  try {
    const path = join(directory, 'source.iff');
    const exr = join(directory, 'source.exr');
    const queuePath = join(directory, 'queue.json');
    await writeFile(path, 'input');
    await writeFile(exr, 'input');
    const event = { sender: contents, senderFrame: frame };
    const added = (await handlers.get(channels.addDroppedFiles)!(event, [path, exr])) as {
      value: { files: { id: string; path: string }[] };
    };
    const iffId = added.value.files.find((file) => file.path === path)!.id;
    const exrId = added.value.files.find((file) => file.path === exr)!.id;
    const settings = { ...defaultSettings(path), iffColor: 'srgb' };
    const sourceIdentity = await identifyFile(path, AbortSignal.timeout(12000));
    for (const colorInterpretations of [
      { [randomUUID()]: 'linear-srgb' },
      { [exrId]: 'srgb' },
      { [iffId]: 'unsupported' }
    ]) {
      expect(
        await handlers.get(channels.startBatch)!(event, {
          fileIds: [iffId, exrId],
          settings,
          colorInterpretations
        })
      ).toMatchObject({ ok: false });
    }
    expect(run).not.toHaveBeenCalled();
    for (const patch of [
      { encodingOverrides: { [randomUUID()]: { effort: 1 } } },
      { encodingOverrides: { [iffId]: { effort: 12 } } },
      { encodingOverrides: { [iffId]: { cjxlPath: 'arbitrary.exe' } } },
      { exrSelections: { [iffId]: { layer: 'beauty' } } },
      { exrSelections: { [randomUUID()]: { layer: 'beauty' } } },
      { exrSelections: { [iffId]: { layer: 'unsafe,R' } } },
      { reviewedSourceIdentities: { [randomUUID()]: sourceIdentity } },
      { reviewedSourceIdentities: { [iffId]: { ...sourceIdentity, sha256: 'invalid' } } }
    ]) {
      expect(
        await handlers.get(channels.startBatch)!(event, {
          fileIds: [iffId],
          settings,
          ...patch
        })
      ).toMatchObject({ ok: false });
    }
    expect(run).not.toHaveBeenCalled();
    vi.mocked(dialog.showSaveDialog).mockResolvedValue({ canceled: false, filePath: queuePath });
    expect(
      await handlers.get(channels.saveQueue)!(event, {
        fileIds: [iffId],
        settings,
        colorInterpretations: { [iffId]: 'linear-srgb' },
        encodingOverrides: { [iffId]: { distance: 0, effort: 1 } },
        reviewedSourceIdentities: { [iffId]: sourceIdentity }
      })
    ).toEqual({ ok: true, value: true });
    expect(JSON.parse(await readFile(queuePath, 'utf8')).files[0].colorInterpretation).toBe(
      'linear-srgb'
    );
    vi.mocked(dialog.showOpenDialog).mockResolvedValue({ canceled: false, filePaths: [queuePath] });
    const loaded = (await handlers.get(channels.loadQueue)!(event)) as {
      value: { intake: { files: { id: string; colorInterpretation: string }[] } };
    };
    expect(loaded.value.intake.files[0].colorInterpretation).toBe('linear-srgb');
    expect(loaded.value.intake.files[0]).toMatchObject({
      encodingOverrides: { distance: 0, effort: 1 },
      reviewedSourceIdentity: sourceIdentity
    });
    expect(
      await handlers.get(channels.startBatch)!(event, {
        fileIds: [loaded.value.intake.files[0].id],
        settings
      })
    ).toMatchObject({ ok: true });
    expect(run).toHaveBeenCalledWith(
      [
        expect.objectContaining({
          path,
          colorInterpretation: 'linear-srgb',
          encodingOverrides: { distance: 0, effort: 1 },
          reviewedSourceIdentity: sourceIdentity
        })
      ],
      settings
    );
    run.mockClear();
    expect(
      await handlers.get(channels.startBatch)!(event, {
        fileIds: [loaded.value.intake.files[0].id],
        settings,
        colorInterpretations: { [iffId]: null },
        encodingOverrides: { [iffId]: null },
        reviewedSourceIdentities: { [iffId]: null }
      })
    ).toMatchObject({ ok: true });
    expect(run.mock.calls[0][0][0]).toMatchObject({ path });
    expect(run.mock.calls[0][0][0].colorInterpretation).toBeUndefined();
    expect(run.mock.calls[0][0][0].encodingOverrides).toBeUndefined();
    expect(run.mock.calls[0][0][0].reviewedSourceIdentity).toBeUndefined();
    run.mockClear();
    await handlers.get(channels.startBatch)!(event, { fileIds: [iffId], settings });
    expect(run.mock.calls[0][0][0].colorInterpretation).toBeUndefined();
    expect(run.mock.calls[0][0][0].encodingOverrides).toBeUndefined();
  } finally {
    run.mockRestore();
    await removeTestDirectory(directory);
  }
});
it('exports conversion results with independent original-action details', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'jxl-export-results-test-'));
  try {
    const filePath = join(directory, 'results.json');
    vi.mocked(dialog.showSaveDialog).mockResolvedValue({ canceled: false, filePath });
    const rows = [
      {
        name: 'photo.png',
        status: 'success',
        outputPath: 'C:\\out\\photo.jxl',
        inputBytes: 100,
        outputBytes: 50,
        original: {
          id: randomUUID(),
          fileId: randomUUID(),
          sourcePath: 'C:\\in\\photo.png',
          outputPath: 'C:\\out\\photo.jxl',
          destinationPath: 'C:\\in\\Originals\\photo.png',
          status: 'blocked',
          reasons: ['Source changed.'],
          message: 'Original retained for review.'
        }
      }
    ];
    expect(
      await handlers.get(channels.exportResults)!({ sender: contents, senderFrame: frame }, rows)
    ).toEqual({ ok: true, value: true });
    expect(JSON.parse(await readFile(filePath, 'utf8'))).toEqual(rows);
    expect(
      await handlers.get(channels.exportResults)!({ sender: contents, senderFrame: frame }, [
        { ...rows[0], original: { ...rows[0].original, status: 'arbitrary-operation' } }
      ])
    ).toMatchObject({ ok: false });
  } finally {
    await removeTestDirectory(directory);
  }
});
it('rejects thumbnail paths, unknown IDs and untrusted senders', async () => {
  const event = { sender: contents, senderFrame: frame };
  expect(await handlers.get(channels.thumbnail)!(event, 'E:\\private.png')).toMatchObject({
    ok: false
  });
  expect(
    await handlers.get(channels.thumbnail)!(event, 'e93db88f-16b4-42a0-b4d7-3adfe30ec6e7')
  ).toMatchObject({ ok: false });
  expect(
    await handlers.get(channels.thumbnail)!(
      { sender: {}, senderFrame: frame },
      'e93db88f-16b4-42a0-b4d7-3adfe30ec6e7'
    )
  ).toMatchObject({ ok: false, error: 'Untrusted IPC sender.' });
});
it('restricts file metadata and preview details to trusted main-frame requests for catalog UUIDs', async () => {
  const event = { sender: contents, senderFrame: frame };
  for (const channel of [channels.fileDetails, channels.previewDetails]) {
    for (const request of [
      'E:\\private.png',
      'e93db88f-16b4-42a0-b4d7-3adfe30ec6e7',
      { path: 'E:\\private.png' },
      null
    ])
      expect(await handlers.get(channel)!(event, request)).toMatchObject({ ok: false });
    expect(
      await handlers.get(channel)!(
        { sender: contents, senderFrame: {} },
        'e93db88f-16b4-42a0-b4d7-3adfe30ec6e7'
      )
    ).toMatchObject({ ok: false, error: 'Untrusted IPC sender.' });
  }
});
it('returns source metadata and a controlled decoder-unavailable reason for an authorized hover', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'jxl-ipc-details-'));
  try {
    const path = join(directory, 'photo.png');
    const { hdrPng } = await import('./helpers/png');
    await writeFile(path, hdrPng(16, true));
    const event = { sender: contents, senderFrame: frame };
    const added = (await handlers.get(channels.addDroppedFiles)!(event, [path])) as {
      value: { files: { id: string }[] };
    };
    expect(await handlers.get(channels.fileDetails)!(event, added.value.files[0].id)).toMatchObject(
      {
        ok: true,
        value: {
          metadata: { width: 32, height: 32, bitDepth: 16, alphaChannel: 'present', hdr: 'PQ' }
        }
      }
    );
    expect(
      await handlers.get(channels.previewDetails)!(event, added.value.files[0].id)
    ).toMatchObject({
      ok: true,
      value: {
        preview: null,
        previewError: 'Preview unavailable: the required decoder is missing.'
      }
    });
  } finally {
    await removeTestDirectory(directory);
  }
});

it('recovers pending inputs and archives interrupted work before starting another batch', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'jxl-ipc-recovery-'));
  try {
    const checkpointPath = join(directory, 'queue.json');
    const inputs = ['active.png', 'pending.png'].map((name) => ({
      id: randomUUID(),
      path: join(directory, name),
      name,
      directory,
      extension: '.png',
      size: 5
    }));
    for (const file of inputs) await writeFile(file.path, 'input');
    const checkpoint = new QueueCheckpoint(checkpointPath);
    checkpoint.begin(inputs, defaultSettings());
    checkpoint.set(inputs[0].id, 'active');
    const batch = new BatchService(() => {});
    registerIpc({
      window,
      settings: new SettingsStore(join(directory, 'settings.json'), 'encoder.exe'),
      batch,
      setBatchPromise: () => {}
    });
    batch.configureCheckpoint(checkpointPath);
    const event = { sender: contents, senderFrame: frame };
    const recovered = await handlers.get(channels.recoverQueue)!(event);
    expect(recovered).toMatchObject({
      ok: true,
      value: { intake: { files: [{ name: 'pending.png' }], errors: [] } }
    });
    const explicit = (await handlers.get(channels.recoverQueue)!(event, true)) as {
      ok: boolean;
      value: import('../src/shared/types').QueueRecovery;
    };
    expect(explicit.ok).toBe(true);
    expect(explicit.value.intake.files.map((file) => file.name).sort()).toEqual([
      'active.png',
      'pending.png'
    ]);
    expect(explicit.value.settings).toMatchObject({
      existingAction: 'rename-new',
      originalAction: 'keep',
      protectOriginals: true,
      protectedOriginalAction: 'keep'
    });
    await writeFile(inputs[0].path, 'changed active input');
    const changed = (await handlers.get(channels.recoverQueue)!(event, true)) as {
      ok: boolean;
      value: import('../src/shared/types').QueueRecovery;
    };
    expect(changed.value.intake.files.map((file) => file.name)).toEqual(['pending.png']);
    expect(changed.value.intake.errors).toEqual(
      expect.arrayContaining([
        expect.objectContaining({ path: inputs[0].path, message: expect.stringMatching(/changed/) })
      ])
    );
    const result = (await handlers.get(channels.archiveQueue)!(event)) as {
      ok: boolean;
      value: string;
    };
    expect(result.ok).toBe(true);
    const archived = JSON.parse(await readFile(result.value, 'utf8'));
    expect(archived.states[inputs[0].id]).toBe('active');
    expect(archived.states[inputs[1].id]).toBe('pending');
    const restartedBatch = new BatchService(() => {});
    registerIpc({
      window,
      settings: new SettingsStore(join(directory, 'settings.json'), 'encoder.exe'),
      batch: restartedBatch,
      setBatchPromise: () => {}
    });
    restartedBatch.configureCheckpoint(checkpointPath);
    expect(await handlers.get(channels.bootstrap)!(event)).toMatchObject({
      ok: true,
      value: {
        archivedQueues: [
          {
            path: result.value,
            files: [
              { path: inputs[0].path, state: 'active' },
              { path: inputs[1].path, state: 'pending' }
            ]
          }
        ]
      }
    });
    expect(() =>
      new QueueCheckpoint(checkpointPath).begin([inputs[1]], defaultSettings())
    ).not.toThrow();
  } finally {
    await removeTestDirectory(directory);
  }
});
it('explicitly recovers needs-review files after restart without running active, completed or failed jobs', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'jxl-ipc-review-recovery-'));
  const run = vi.spyOn(BatchService.prototype, 'run').mockResolvedValue();
  try {
    const inputs = [
      'review.exr',
      'changed.iff',
      'pending.png',
      'changed-pending.png',
      'active.png',
      'failed.png',
      'done.png'
    ].map((name) => ({
      id: randomUUID(),
      path: join(directory, name),
      name,
      directory,
      extension: name.slice(name.lastIndexOf('.')),
      size: 5
    }));
    for (const file of inputs) await writeFile(file.path, 'input');
    const approved = await identifyFile(inputs[0].path, AbortSignal.timeout(12000));
    const changedApproved = await identifyFile(inputs[1].path, AbortSignal.timeout(12000));
    const checkpointPath = join(directory, 'queue.json');
    const checkpoint = new QueueCheckpoint(checkpointPath);
    checkpoint.begin(
      inputs.map((file, index) =>
        index < 2
          ? {
              ...file,
              colorInterpretation: 'linear-srgb',
              encodingOverrides: { effort: 1 },
              reviewedSourceIdentity: index === 0 ? approved : changedApproved
            }
          : file
      ),
      defaultSettings()
    );
    checkpoint.record(
      inputs[0].id,
      {
        name: inputs[0].name,
        status: 'needs-review',
        reviewIssue: 'floating-point-bit-depth',
        message: 'Choose Auto.'
      },
      'failed'
    );
    checkpoint.record(
      inputs[1].id,
      {
        name: inputs[1].name,
        status: 'needs-review',
        reviewIssue: 'iff-unknown-color',
        message: 'Choose color.'
      },
      'failed'
    );
    checkpoint.set(inputs[4].id, 'active');
    checkpoint.record(
      inputs[5].id,
      { name: inputs[5].name, status: 'error', message: 'Encoder failed.' },
      'failed'
    );
    checkpoint.record(inputs[6].id, { name: inputs[6].name, status: 'success' }, 'succeeded');
    await writeFile(inputs[1].path, 'changed source');
    await writeFile(inputs[3].path, 'changed pending source');
    const batch = new BatchService(() => {});
    registerIpc({
      window,
      settings: new SettingsStore(join(directory, 'settings.json'), 'encoder.exe'),
      batch,
      setBatchPromise: () => {}
    });
    batch.configureCheckpoint(checkpointPath);
    const event = { sender: contents, senderFrame: frame };
    expect(await handlers.get(channels.bootstrap)!(event)).toMatchObject({
      ok: true,
      value: { recoverableQueue: { pending: 2, uncertain: 1, finished: 2, needsReview: 2 } }
    });
    const beforeRecovery = await readFile(checkpointPath, 'utf8');
    const recovered = (await handlers.get(channels.recoverQueue)!(event)) as {
      ok: boolean;
      value: import('../src/shared/types').QueueRecovery;
    };
    expect(recovered.ok).toBe(true);
    expect(recovered.value.intake.files.map((file) => file.name).sort()).toEqual([
      'changed.iff',
      'pending.png',
      'review.exr'
    ]);
    expect(recovered.value.intake.errors).toEqual([
      expect.objectContaining({ path: inputs[3].path })
    ]);
    const first = recovered.value.intake.files.find((file) => file.path === inputs[0].path)!;
    const changed = recovered.value.intake.files.find((file) => file.path === inputs[1].path)!;
    expect(first.id).not.toBe(inputs[0].id);
    expect(first).toMatchObject({
      colorInterpretation: 'linear-srgb',
      encodingOverrides: { effort: 1 },
      reviewedSourceIdentity: approved
    });
    expect(changed).toMatchObject({
      colorInterpretation: 'linear-srgb',
      encodingOverrides: { effort: 1 }
    });
    expect(changed.reviewedSourceIdentity).toBeUndefined();
    expect(recovered.value.needsReview).toEqual([
      { fileId: first.id, reviewIssue: 'floating-point-bit-depth', message: 'Choose Auto.' },
      {
        fileId: changed.id,
        reviewIssue: 'source-changed',
        message: expect.stringContaining('Review the current file again')
      }
    ]);
    expect(run).not.toHaveBeenCalled();
    expect(await readFile(checkpointPath, 'utf8')).toBe(beforeRecovery);
    // A second restart must still show review-only queues, even without pending work.
    checkpoint.set(inputs[2].id, 'finished');
    checkpoint.set(inputs[3].id, 'finished');
    checkpoint.set(inputs[4].id, 'finished');
    expect(await handlers.get(channels.bootstrap)!(event)).toMatchObject({
      ok: true,
      value: { recoverableQueue: { pending: 0, uncertain: 0, finished: 5, needsReview: 2 } }
    });
  } finally {
    run.mockRestore();
    await removeTestDirectory(directory);
  }
});

it('does not invalidate an existing input when its saved identity no longer matches', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'jxl-ipc-changed-'));
  try {
    const path = join(directory, 'image.png');
    await writeFile(path, 'old');
    const checkpointPath = join(directory, 'queue.json');
    const checkpoint = new QueueCheckpoint(checkpointPath);
    checkpoint.begin(
      [{ id: randomUUID(), path, name: 'image.png', directory, extension: '.png', size: 3 }],
      defaultSettings()
    );
    const batch = new BatchService(() => {});
    registerIpc({
      window,
      settings: new SettingsStore(join(directory, 'settings.json'), 'encoder.exe'),
      batch,
      setBatchPromise: () => {}
    });
    batch.configureCheckpoint(checkpointPath);
    const event = { sender: contents, senderFrame: frame };
    const added = (await handlers.get(channels.addDroppedFiles)!(event, [path])) as {
      value: { files: { id: string }[] };
    };
    const existingId = added.value.files[0].id;
    await writeFile(path, 'changed data');
    const recovered = await handlers.get(channels.recoverQueue)!(event);
    expect(recovered).toMatchObject({
      ok: true,
      value: {
        intake: { files: [], errors: [{ path, message: expect.stringContaining('changed') }] }
      }
    });
    expect(await handlers.get(channels.thumbnail)!(event, existingId)).toEqual({
      ok: true,
      value: null
    });
  } finally {
    await removeTestDirectory(directory);
  }
});

it('revalidates saved queue files and refuses automatic loading of legacy entries', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'jxl-ipc-saved-'));
  try {
    const path = join(directory, 'image.png');
    const queuePath = join(directory, 'queue.json');
    await writeFile(path, 'image');
    const event = { sender: contents, senderFrame: frame };
    const added = (await handlers.get(channels.addDroppedFiles)!(event, [path])) as {
      value: { files: { id: string }[] };
    };
    vi.mocked(dialog.showSaveDialog).mockResolvedValue({ canceled: false, filePath: queuePath });
    expect(
      await handlers.get(channels.saveQueue)!(event, {
        fileIds: [added.value.files[0].id],
        settings: defaultSettings()
      })
    ).toEqual({ ok: true, value: true });
    vi.mocked(dialog.showOpenDialog).mockResolvedValue({ canceled: false, filePaths: [queuePath] });
    expect(await handlers.get(channels.loadQueue)!(event)).toMatchObject({
      ok: true,
      value: { intake: { files: [{ path }], errors: [] } }
    });
    await writeFile(path, 'replacement');
    expect(await handlers.get(channels.loadQueue)!(event)).toMatchObject({
      ok: true,
      value: {
        intake: { files: [], errors: [{ path, message: expect.stringContaining('changed') }] }
      }
    });
    await writeFile(
      queuePath,
      JSON.stringify({
        version: 2,
        files: [{ path, relativeDirectory: '' }],
        settings: defaultSettings()
      })
    );
    expect(await handlers.get(channels.loadQueue)!(event)).toMatchObject({
      ok: true,
      value: {
        intake: { files: [], errors: [{ path, message: expect.stringContaining('manually') }] }
      }
    });
  } finally {
    await removeTestDirectory(directory);
  }
});

it('reveals saved and archived outputs only through matching trusted main-process results', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'jxl-saved-reveal-test-'));
  try {
    const source = join(directory, 'source.png');
    const output = join(directory, 'output.jxl');
    const unrelated = join(directory, 'unrelated.txt');
    await writeFile(source, 'source');
    await writeFile(output, 'output');
    await writeFile(unrelated, 'unrelated');
    const file = {
      id: randomUUID(),
      path: source,
      name: 'source.png',
      directory,
      extension: '.png',
      size: 6
    };
    const checkpointPath = join(directory, 'queue.json');
    const checkpoint = new QueueCheckpoint(checkpointPath);
    checkpoint.begin([file], defaultSettings());
    checkpoint.record(
      file.id,
      { name: file.name, status: 'success', outputPath: output },
      'succeeded'
    );
    const batch = new BatchService(() => {});
    registerIpc({
      window,
      settings: new SettingsStore(join(directory, 'settings.json'), ''),
      batch,
      setBatchPromise: () => {}
    });
    batch.configureCheckpoint(checkpointPath);
    const event = { sender: contents, senderFrame: frame };
    const reveal = handlers.get(channels.revealSavedOutput)!;
    vi.mocked(shell.showItemInFolder).mockClear();
    expect(await reveal(event, { resultIndex: 0, expectedOutputPath: output })).toEqual({
      ok: true,
      value: undefined
    });
    expect(shell.showItemInFolder).toHaveBeenLastCalledWith(output);
    const archivePath = batch.archiveQueue()!;
    expect(
      await reveal(event, { archivePath, resultIndex: 0, expectedOutputPath: output })
    ).toEqual({ ok: true, value: undefined });
    expect(shell.showItemInFolder).toHaveBeenCalledTimes(2);
    for (const request of [
      { resultIndex: 0, expectedOutputPath: output }, // The current record was archived.
      { archivePath, resultIndex: 0, expectedOutputPath: unrelated },
      {
        archivePath: join(directory, 'untrusted.json'),
        resultIndex: 0,
        expectedOutputPath: unrelated
      },
      { archivePath, resultIndex: 1, expectedOutputPath: output },
      { archivePath, resultIndex: -1, expectedOutputPath: output },
      { archivePath, resultIndex: 0, expectedOutputPath: output, arbitraryPath: unrelated }
    ])
      expect(await reveal(event, request)).toMatchObject({ ok: false });
    expect(
      await reveal(
        { sender: {}, senderFrame: frame },
        { archivePath, resultIndex: 0, expectedOutputPath: output }
      )
    ).toMatchObject({ ok: false, error: 'Untrusted IPC sender.' });
    expect(shell.showItemInFolder).toHaveBeenCalledTimes(2);
    // A recorded failure or missing output must not turn into a shell action.
    const next = new QueueCheckpoint(checkpointPath);
    next.begin([file], defaultSettings());
    next.record(file.id, { name: file.name, status: 'error', outputPath: unrelated }, 'failed');
    expect(await reveal(event, { resultIndex: 0, expectedOutputPath: unrelated })).toMatchObject({
      ok: false
    });
    await unlink(output);
    expect(
      await reveal(event, { archivePath, resultIndex: 0, expectedOutputPath: output })
    ).toMatchObject({ ok: false });
    expect(shell.showItemInFolder).toHaveBeenCalledTimes(2);
  } finally {
    await removeTestDirectory(directory);
  }
});

it('copies only validated diagnostic reports from the trusted renderer', async () => {
  const copy = handlers.get(channels.copyDiagnostics)!;
  const request = { kind: 'short', entries: [{ level: 'error', message: 'Batch failed' }] };
  expect(await copy({ sender: {}, senderFrame: frame }, request)).toMatchObject({ ok: false });
  expect(
    await copy({ sender: contents, senderFrame: frame }, { ...request, extra: true })
  ).toMatchObject({ ok: false });
  expect(await copy({ sender: contents, senderFrame: frame }, request)).toMatchObject({ ok: true });
  expect(clipboard.writeText).toHaveBeenCalledWith(expect.stringContaining('[error] Batch failed'));
});
