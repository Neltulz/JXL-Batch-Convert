import { access, link, mkdir, open, realpath, unlink } from 'node:fs/promises';
import { basename, dirname, extname, isAbsolute, join, parse, resolve } from 'node:path';
import type { InputFile, Settings } from '../../shared/types';
import { imagePropertyTag, type ImageProperties } from './image-properties';
import { rasterCoders } from '../../shared/formats';
import { identifyFile, type FileIdentity } from './source-identity';
import { replaceVerifiedOutput } from './output-replacement';
import { retryLocked } from './retry';
import { iffColorLabel } from '../../shared/iff-color-label';
import { effectiveFileSettings } from '../../shared/file-encoding-settings';

class OutputFilenameError extends Error {}

export async function exists(file: string): Promise<boolean> {
  try {
    await access(file);
    return true;
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === 'ENOENT') return false;
    throw error;
  }
}
export function outputPath(
  file: InputFile,
  settings: Settings,
  properties?: ImageProperties
): string {
  settings = effectiveFileSettings(file, settings);
  if (settings.outputMode === 'specific' && !isAbsolute(settings.outputDir))
    throw new Error('Choose an absolute output directory.');
  const directory =
    settings.outputMode === 'specific'
      ? join(settings.outputDir, file.relativeDirectory ?? '')
      : settings.outputMode === 'subfolder'
        ? join(file.directory, settings.subfolder)
        : file.directory;
  const extension = extname(file.path).slice(1).toLowerCase();
  const iffColor = iffColorLabel(file.path, settings.iffColor);
  const outputDepth =
    settings.outputBitDepth !== 'auto'
      ? settings.outputBitDepth
      : extension === 'exr'
        ? 32
        : extension === 'avif' || rasterCoders[extension]
          ? 16
          : undefined;
  const tag = settings.appendNames
    ? /\.(?:jpe?g|jpe|jfif)$/i.test(file.path) &&
      !settings.forceVardct &&
      settings.outputBitDepth === 'auto'
      ? ` [JPEG transcode e${settings.effort}]`
      : ` [d${String(settings.distance).replace('.', '-')} e${settings.effort}${outputDepth ? ` out-${outputDepth}bit` : ''}${settings.progressive ? ' prog' : ''}${settings.noise && settings.distance > 0 && settings.mathMode === 'vardct' ? ` noise${settings.noiseIso}` : ''}${iffColor ? ` ${iffColor}` : ''}]`
    : iffColor
      ? ` [${iffColor}]`
      : '';
  const name = `${settings.outputPrefix}${parse(file.name).name}${imagePropertyTag(properties)}${settings.outputSuffix}${tag}.jxl`;
  if (
    name.length > 255 ||
    /[<>:"/\\|?*\x00-\x1f]/.test(name) ||
    /[. ]$/.test(name) ||
    /^(con|prn|aux|nul|com[1-9]|lpt[1-9])(?:\.|$)/i.test(name)
  )
    throw new OutputFilenameError('The output filename is not a valid Windows filename.');
  return join(directory, name);
}
export async function uniquePath(file: string, reserved = new Set<string>()): Promise<string> {
  let candidate = file;
  const extension = extname(file);
  const stem = basename(file, extension);
  let suffix = 1;
  while (reserved.has(await pathKey(candidate)) || (await exists(candidate))) {
    candidate = join(dirname(file), `${stem} (${suffix++})${extension}`);
  }
  return candidate;
}
export async function pathKey(file: string): Promise<string> {
  try {
    return (await realpath(file)).toLowerCase();
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error;
    const absolute = resolve(file);
    const parent = dirname(absolute);
    return parent === absolute
      ? absolute.toLowerCase()
      : join(await pathKey(parent), basename(absolute)).toLowerCase();
  }
}
function objectIdentityKey(identity: Pick<FileIdentity, 'device' | 'inode'>): string {
  return `${identity.device}:${identity.inode}`;
}
/** realpath resolves directory aliases, but only the file ID resolves hard links. */
async function existingObjectKey(file: string): Promise<string | undefined> {
  try {
    const handle = await open(file, 'r');
    try {
      // Windows path stat and handle stat can report different device values.
      // Match the handle-based representation used by SourceSnapshot/identifyFile.
      const info = await handle.stat({ bigint: true });
      return info.isFile() && info.ino !== 0n
        ? objectIdentityKey({ device: String(info.dev), inode: String(info.ino) })
        : undefined;
    } finally {
      await handle.close();
    }
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === 'ENOENT') return undefined;
    throw error;
  }
}
export interface OutputPlan {
  file: InputFile;
  destination: string;
  skip: boolean;
  backup?: string;
  existingIdentity?: FileIdentity;
  fallbackDestination?: string;
  /** A failed filename plan is reported without creating or converting an output. */
  preparationError?: string;
}
export async function planOutputs(
  files: InputFile[],
  settings: Settings,
  properties: ReadonlyMap<string, ImageProperties> = new Map(),
  signal: AbortSignal = AbortSignal.timeout(60000)
): Promise<OutputPlan[]> {
  // Protect every input, including JXLs that share a destination with another job.
  // Canonical paths also cover output directories reached through junctions/symlinks.
  const reserved = new Set(await Promise.all(files.map((file) => pathKey(file.path))));
  const reservedObjects = new Set(
    (await Promise.all(files.map((file) => existingObjectKey(file.path)))).filter(
      (key): key is string => key !== undefined
    )
  );
  const plans: OutputPlan[] = [];
  for (const file of files) {
    try {
      const fileSettings = effectiveFileSettings(file, settings);
      let destination = outputPath(file, fileSettings, properties.get(file.id));
      // Distinct inputs can have the same stem. Never let concurrent jobs share an output.
      if (reserved.has(await pathKey(destination)) || settings.existingAction === 'rename-new') {
        destination = await uniquePath(destination, reserved);
      }
      let destinationObject = await existingObjectKey(destination);
      if (destinationObject && reservedObjects.has(destinationObject)) {
        destination = await uniquePath(destination, reserved);
        destinationObject = undefined;
      }
      let existingIdentity: FileIdentity | undefined;
      if (
        (settings.existingAction === 'overwrite' || settings.existingAction === 'rename-old') &&
        (await exists(destination))
      ) {
        existingIdentity = await identifyFile(destination, signal);
        // Recheck the identity captured for replacement: an alias can have appeared
        // since the inexpensive identity query above.
        destinationObject = objectIdentityKey(existingIdentity);
        if (reservedObjects.has(destinationObject)) {
          destination = await uniquePath(destination, reserved);
          destinationObject = undefined;
          existingIdentity = undefined;
        }
      }
      if (destinationObject) reservedObjects.add(destinationObject);
      reserved.add(await pathKey(destination));
      let fallbackDestination: string | undefined;
      if (
        settings.appendNames &&
        settings.jpegFallback &&
        settings.forceVardct &&
        fileSettings.outputBitDepth === 'auto' &&
        fileSettings.distance > 0 &&
        /\.(?:jpe?g|jpe|jfif)$/i.test(file.path)
      ) {
        const fallback = outputPath(
          file,
          { ...fileSettings, forceVardct: false },
          properties.get(file.id)
        );
        fallbackDestination = await uniquePath(fallback, reserved);
        reserved.add(await pathKey(fallbackDestination));
      }
      plans.push({
        file,
        destination,
        fallbackDestination,
        existingIdentity,
        skip: settings.existingAction === 'skip' && (await exists(destination))
      });
    } catch (error) {
      if (!(error instanceof OutputFilenameError)) throw error;
      // All inputs were reserved before planning. Reserve the source again as a
      // harmless placeholder; the scheduler must never convert a failed plan.
      plans.push({ file, destination: file.path, skip: false, preparationError: error.message });
    }
  }
  if (settings.existingAction === 'rename-old' || settings.existingAction === 'overwrite') {
    for (const plan of plans) {
      if (plan.existingIdentity) {
        plan.backup = await uniquePath(
          join(dirname(plan.destination), `${basename(plan.destination, '.jxl')}.old.jxl`),
          reserved
        );
        reserved.add(await pathKey(plan.backup));
      }
    }
  }
  return plans;
}
export async function commitOutput(
  temporary: string,
  destination: string,
  settings: Settings,
  plannedBackup?: string,
  safety?: {
    expected: FileIdentity;
    verifiedOutput: FileIdentity;
    helper: string;
    signal: AbortSignal;
  },
  signal?: AbortSignal
): Promise<string | undefined> {
  if (!safety || settings.existingAction === 'skip' || settings.existingAction === 'rename-new') {
    await commitUniqueOutput(temporary, destination, signal);
    return;
  }
  if (!plannedBackup) throw new Error('Output replacement requires a reserved recovery copy path.');
  return replaceVerifiedOutput(
    temporary,
    destination,
    safety.expected,
    safety.verifiedOutput,
    plannedBackup,
    safety.helper,
    settings.existingAction === 'rename-old',
    settings.minFreeDiskMiB,
    safety.signal,
    (source, target) => commitUniqueOutput(source, target, safety.signal)
  );
}
export async function prepareDirectory(destination: string): Promise<void> {
  await mkdir(dirname(destination), { recursive: true });
}

/** Publish an alternate output without replacing a file created after planning. */
export async function commitUniqueOutput(
  temporary: string,
  destination: string,
  signal = new AbortController().signal
): Promise<void> {
  await retryLocked(() => link(temporary, destination), signal);
  // Once linked, the committed output must not be re-published on retry.
  await retryLocked(() => unlink(temporary), signal);
}
