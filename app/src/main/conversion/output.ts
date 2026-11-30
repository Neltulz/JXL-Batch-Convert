import { access, mkdir, realpath, rename } from 'node:fs/promises';
import { basename, dirname, extname, isAbsolute, join, parse, resolve } from 'node:path';
import type { InputFile, Settings } from '../../shared/types';
import { imagePropertyTag, type ImageProperties } from './image-properties';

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
  if (settings.outputMode === 'specific' && !isAbsolute(settings.outputDir))
    throw new Error('Choose an absolute output directory.');
  const directory =
    settings.outputMode === 'specific'
      ? settings.outputDir
      : settings.outputMode === 'subfolder'
        ? join(file.directory, settings.subfolder)
        : file.directory;
  const tag = settings.appendNames
    ? ` (d${String(settings.distance).replace('.', '-')} e${settings.effort}${settings.progressive ? ' prog' : ''}${settings.noise ? ` noise${settings.noiseIso}` : ''})`
    : '';
  return join(directory, `${parse(file.name).name}${imagePropertyTag(properties)}${tag}.jxl`);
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
async function pathKey(file: string): Promise<string> {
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
export interface OutputPlan {
  file: InputFile;
  destination: string;
  skip: boolean;
  backup?: string;
}
export async function planOutputs(
  files: InputFile[],
  settings: Settings,
  properties: ReadonlyMap<string, ImageProperties> = new Map()
): Promise<OutputPlan[]> {
  // Protect every input, including JXLs that share a destination with another job.
  // Canonical paths also cover output directories reached through junctions/symlinks.
  const reserved = new Set(await Promise.all(files.map((file) => pathKey(file.path))));
  const plans: OutputPlan[] = [];
  for (const file of files) {
    let destination = outputPath(file, settings, properties.get(file.id));
    // Distinct inputs can have the same stem. Never let parallel jobs share an output.
    if (reserved.has(await pathKey(destination)) || settings.existingAction === 'rename-new') {
      destination = await uniquePath(destination, reserved);
    }
    reserved.add(await pathKey(destination));
    plans.push({
      file,
      destination,
      skip: settings.existingAction === 'skip' && (await exists(destination))
    });
  }
  if (settings.existingAction === 'rename-old') {
    for (const plan of plans) {
      if (await exists(plan.destination)) {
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
  plannedBackup?: string
): Promise<void> {
  let backup: string | undefined;
  if (settings.existingAction === 'rename-old' && (await exists(destination))) {
    backup =
      plannedBackup ??
      (await uniquePath(join(dirname(destination), `${basename(destination, '.jxl')}.old.jxl`)));
    await rename(destination, backup);
  }
  try {
    // Encoding into a temporary file preserves existing output if the encoder fails.
    await rename(temporary, destination);
  } catch (error) {
    if (backup) await rename(backup, destination);
    throw error;
  }
}
export async function prepareDirectory(destination: string): Promise<void> {
  await mkdir(dirname(destination), { recursive: true });
}
