import { expect, it, vi } from 'vitest';
import { EncoderCapabilities } from '../src/main/conversion/encoder-capabilities';

it('rejects unavailable options and caches encoder help across files', async () => {
  const run = vi.fn().mockResolvedValue({
    stdout: '--effort --distance --container --num_threads --lossless_jpeg',
    stderr: ''
  });
  const capabilities = new EncoderCapabilities('cjxl', run);
  const signal = new AbortController().signal;
  await capabilities.assertSupported(['in.png', 'out.jxl', '--effort=7', '--distance=1'], signal);
  await expect(
    capabilities.assertSupported(['in.png', 'out.jxl', '--effort=7', '--faster_decoding=2'], signal)
  ).rejects.toThrow('--faster_decoding');
  expect(run).toHaveBeenCalledTimes(1);
});

it('requires explicit expert effort support for level 11', async () => {
  const signal = new AbortController().signal;
  const supported = new EncoderCapabilities(
    'cjxl',
    vi.fn().mockResolvedValue({
      stdout: '--effort --distance --allow_expert_options  Allow setting effort to 11',
      stderr: ''
    })
  );
  await expect(
    supported.assertSupported(['in', 'out', '--effort=11', '--allow_expert_options'], signal)
  ).resolves.toBeUndefined();
  const unsupported = new EncoderCapabilities(
    'cjxl',
    vi.fn().mockResolvedValue({
      stdout: '--effort --distance --allow_expert_options',
      stderr: ''
    })
  );
  await expect(
    unsupported.assertSupported(['in', 'out', '--effort=11', '--allow_expert_options'], signal)
  ).rejects.toThrow(/11/);
});

it('rejects an unrecognized encoder help response', async () => {
  const capabilities = new EncoderCapabilities(
    'wrong.exe',
    vi.fn().mockResolvedValue({ stdout: 'nothing', stderr: '' })
  );
  await expect(
    capabilities.assertSupported(['in', 'out'], new AbortController().signal)
  ).rejects.toThrow(/capabilities/);
});

it('describes the selected custom encoder options without exposing executable control to the UI', async () => {
  const run = vi.fn().mockResolvedValue({ stdout: '--effort --distance --buffering', stderr: '' });
  const capabilities = new EncoderCapabilities('custom-cjxl.exe', run);
  expect(await capabilities.describe(new AbortController().signal)).toEqual({
    encoderPath: 'custom-cjxl.exe',
    supportedOptions: ['--buffering', '--distance', '--effort']
  });
  expect(run).toHaveBeenCalledWith(
    'custom-cjxl.exe',
    ['--help', '-v', '-v', '-v'],
    expect.any(AbortSignal)
  );
});
