import { mkdtemp, writeFile, readdir, lstat, readFile, unlink, rmdir } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { basename, join } from 'node:path';
import { randomUUID } from 'node:crypto';

const marker = '.jxl-owned-temp.json';
const allowed: Record<string, string[]> = {
  raster: ['decoded.png'],
  'png-repair': ['repaired.png'],
  avif: ['decoded.png'],
  jxr: ['decoded.png', 'decoded.pfm', 'source.icc'],
  exr: ['decoded.pfm', 'decoded.jxl', 'alpha.raw'],
  iff: ['decoded.png', 'verified.png'],
  jpeg: ['reconstructed.jpg'],
  'color-preview': ['candidate.jxl', 'display.png', 'scaled.png', 'scaled.exr'],
  thumbnail: [
    'preview.png',
    'iff.png',
    'hdr.jxl',
    'sdr.png',
    'hdr-small.png',
    'hdr-small.jxl',
    'sdr-small.png'
  ]
};
export async function createTemporaryDirectory(kind: keyof typeof allowed): Promise<string> {
  if (!Object.hasOwn(allowed, kind)) throw new Error('Invalid temporary directory type.');
  const directory = await mkdtemp(join(tmpdir(), `jxl-${kind}-`));
  await writeFile(
    join(directory, marker),
    JSON.stringify({
      version: 1,
      owner: 'jxl-batch-convert',
      directory: basename(directory),
      pid: process.pid,
      id: randomUUID()
    }),
    { flag: 'wx' }
  );
  return directory;
}
/** Delete only old, marked directories from a dead process, containing known regular files. */
export async function cleanupTemporaryDirectories(root = tmpdir()): Promise<void> {
  let names: string[];
  try {
    names = await readdir(root);
  } catch {
    return;
  }
  for (const name of names) {
    const match =
      /^jxl-(raster|avif|jxr|exr|iff|jpeg|thumbnail|color-preview|png-repair)-[a-zA-Z0-9]{6}$/.exec(name);
    if (!match) continue;
    const directory = join(root, name);
    try {
      const info = await lstat(directory);
      if (!info.isDirectory() || info.isSymbolicLink() || info.mtimeMs > Date.now() - 7 * 86400000)
        continue;
      const mark = join(directory, marker);
      const markerInfo = await lstat(mark);
      if (!markerInfo.isFile() || markerInfo.isSymbolicLink() || markerInfo.size > 4096) continue;
      const data = JSON.parse(await readFile(mark, 'utf8'));
      if (
        data.version !== 1 ||
        data.owner !== 'jxl-batch-convert' ||
        data.directory !== name ||
        !Number.isInteger(data.pid) ||
        data.pid <= 0 ||
        !/^[0-9a-f-]{36}$/i.test(data.id)
      )
        continue;
      try {
        process.kill(data.pid, 0);
        continue;
      } catch (error) {
        if ((error as NodeJS.ErrnoException).code !== 'ESRCH') continue;
      }
      const files = await readdir(directory);
      if (files.some((file) => file !== marker && !allowed[match[1]].includes(file))) continue;
      let safe = true;
      for (const file of files) {
        const entry = await lstat(join(directory, file));
        if (!entry.isFile() || entry.isSymbolicLink()) safe = false;
      }
      if (!safe) continue;
      for (const file of files.filter((file) => file !== marker))
        await unlink(join(directory, file));
      await unlink(mark);
      await rmdir(directory);
    } catch {
      /* Leave uncertain or active files alone. */
    }
  }
}
