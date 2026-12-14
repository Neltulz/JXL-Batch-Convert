import { runTool } from './encoder';
import type { EncoderCapabilityInfo } from '../../shared/types';

type Runner = typeof runTool;

/** Detect option availability once per batch; custom encoder paths may use older cjxl builds. */
export class EncoderCapabilities {
  private pending?: Promise<Set<string>>;
  private supportsEffort11 = false;
  constructor(
    private readonly executable: string,
    private readonly run: Runner = runTool
  ) {}

  private flags(signal: AbortSignal): Promise<Set<string>> {
    if (!this.pending) {
      this.pending = this.run(this.executable, ['--help', '-v', '-v', '-v'], signal).then((result) => {
        const text = result.stdout + result.stderr;
        this.supportsEffort11 = /--allow_expert_options\b[\s\S]{0,200}\beffort to 11\b/i.test(text);
        const flags = new Set(text.match(/--[a-z][a-z0-9_-]*\b/g) ?? []);
        if (!flags.has('--effort') || !flags.has('--distance'))
          throw new Error('Could not determine the selected JPEG XL encoder capabilities.');
        if (/(?:^|\s)-x(?:\s|,)/m.test(text)) flags.add('-x');
        return flags;
      });
    }
    return this.pending;
  }

  async describe(signal: AbortSignal): Promise<EncoderCapabilityInfo> {
    return {
      encoderPath: this.executable,
      supportedOptions: [...(await this.flags(signal))].sort()
    };
  }

  async assertSupported(args: string[], signal: AbortSignal): Promise<void> {
    const flags = await this.flags(signal);
    const requested = args
      .slice(2)
      .filter((arg) => arg.startsWith('-'))
      .map((arg) => arg.split('=')[0]);
    const missing = [...new Set(requested.filter((arg) => !flags.has(arg)))];
    if (missing.length)
      throw new Error(
        `Selected JPEG XL encoder does not support ${missing.join(', ')}. Choose a compatible encoder or change the affected options.`
      );
    if (args.includes('--effort=11') && !this.supportsEffort11)
      throw new Error('The selected JPEG XL encoder does not advertise support for effort 11. Choose a compatible encoder or use a lower effort.');
  }
}
