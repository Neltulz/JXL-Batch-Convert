import { createHash } from 'node:crypto';
import { execFile } from 'node:child_process';
import { promisify } from 'node:util';
import { cp, mkdir, mkdtemp, readFile, readdir, rm, writeFile, access } from 'node:fs/promises';
import { dirname, join, resolve, basename } from 'node:path';
import { tmpdir } from 'node:os';
import { fileURLToPath } from 'node:url';

if (process.platform !== 'win32' || process.arch !== 'x64')
  throw new Error('These pinned tools target Windows x64.');
const exec = promisify(execFile);
const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const releases = JSON.parse(await readFile(join(root, 'scripts/tool-releases.json'), 'utf8'));
const bin = join(root, 'bin');
const work = await mkdtemp(join(tmpdir(), 'jxl-tools-'));
const headers = { 'User-Agent': 'JXL-Batch-Convert-tool-setup' };
const requested = process.argv[2];
if (requested && !Object.hasOwn(releases, requested)) throw new Error('Unknown tool selection.');
async function fetchBytes(url) {
  const response = await fetch(url, { headers });
  if (!response.ok) throw new Error(`Download failed (${response.status}): ${url}`);
  return Buffer.from(await response.arrayBuffer());
}
async function findFile(directory, name) {
  for (const entry of await readdir(directory, { withFileTypes: true })) {
    const path = join(directory, entry.name);
    if (entry.isFile() && entry.name === name) return path;
    if (entry.isDirectory()) {
      const found = await findFile(path, name);
      if (found) return found;
    }
  }
}
try {
  await mkdir(bin, { recursive: true });
  for (const [project, release] of Object.entries(releases)) {
    if (requested && project !== requested) continue;
    console.log(`Downloading ${project} ${release.version} from the official release…`);
    const archive = await fetchBytes(release.url);
    if (createHash('sha256').update(archive).digest('hex') !== release.sha256)
      throw new Error(`${project} checksum mismatch; no tools replaced.`);
    const zip = join(work, `${project}${release.url.endsWith('.7z') ? '.7z' : '.zip'}`);
    await writeFile(zip, archive);
    const extracted = join(work, project);
    await mkdir(extracted);
    const listing = await exec('tar.exe', ['-tf', zip], { windowsHide: true });
    if (
      listing.stdout
        .split(/\r?\n/)
        .some((entry) => /(^[/\\]|^[a-z]:|(^|[/\\])\.\.([/\\]|$))/i.test(entry))
    )
      throw new Error('Unsafe archive path.');
    // Windows tar supports this 7z archive; Deflate64 ZIPs require PowerShell.
    if (release.url.endsWith('.7z'))
      await exec('tar.exe', ['-xf', zip, '-C', extracted], { windowsHide: true });
    else
      await exec(
        'pwsh.exe',
        [
          '-NoProfile',
          '-NonInteractive',
          '-Command',
          'Expand-Archive -LiteralPath $env:JXL_TOOL_ARCHIVE -DestinationPath $env:JXL_TOOL_EXTRACTED -Force'
        ],
        {
          windowsHide: true,
          env: { ...process.env, JXL_TOOL_ARCHIVE: zip, JXL_TOOL_EXTRACTED: extracted }
        }
      );
    if (release.directory) {
      if (basename(release.directory) !== release.directory)
        throw new Error('Invalid portable tool directory.');
      const destination = join(bin, release.directory);
      try {
        await access(destination);
        await cp(destination, join(bin, 'backups', `${release.directory}.${Date.now()}`), {
          recursive: true
        });
      } catch (error) {
        if (error.code !== 'ENOENT') throw error;
      }
      await cp(extracted, destination, { recursive: true });
    }
    for (const name of release.executables) {
      const source = await findFile(extracted, name);
      if (!source) throw new Error(`${name} missing from official archive.`);
      const destination = join(bin, name);
      try {
        await access(destination);
        const backup = join(bin, 'backups', `${name}.${Date.now()}`);
        await mkdir(dirname(backup), { recursive: true });
        await cp(destination, backup);
      } catch (error) {
        if (error.code !== 'ENOENT') throw error;
      }
      await cp(source, destination);
    }
    if (project === 'libjxl') {
      const licenseFile = await findFile(extracted, 'libjxl-LICENSE');
      const tool = await findFile(extracted, 'cjxl.exe');
      const licenses = join(dirname(dirname(tool)), 'licenses');
      await cp(licenses, join(bin, 'libjxl-licenses'), { recursive: true });
      if (licenseFile) console.log('Copied libjxl dependency notices.');
    } else if (project === 'sevenzip') {
      await cp(join(extracted, 'x64', '7za.exe'), join(bin, '7za.exe'));
      await cp(join(extracted, 'License.txt'), join(bin, '7zip-LICENSE.txt'));
    } else if (project === 'libavif') {
      await writeFile(
        join(bin, 'libavif-LICENSE'),
        await fetchBytes(
          `https://raw.githubusercontent.com/AOMediaCodec/libavif/v${release.version}/LICENSE`
        )
      );
    }
    console.log(`Installed ${project} ${release.version}; archive SHA-256 verified.`);
  }
} finally {
  if (dirname(resolve(work)) !== resolve(tmpdir()) || !basename(work).startsWith('jxl-tools-'))
    throw new Error('Invalid tool temporary directory.');
  await rm(work, { recursive: true, force: true });
}
