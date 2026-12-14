import { createHash, randomUUID } from 'node:crypto';
import { constants, copyFileSync, existsSync, mkdirSync, readFileSync, readdirSync, renameSync, unlinkSync, writeFileSync } from 'node:fs';
import path from 'node:path';

const checksumPath = (installer) => `${installer}.sha256.txt`;
const digest = (file) => createHash('sha256').update(readFileSync(file)).digest('hex');
const checksumText = (hash, installer) => `${hash}  ${path.basename(installer)}\n`;

// Preserve existing installers and give each archived copy a matching checksum.
export function archiveInstaller(source, archiveDir) {
  mkdirSync(archiveDir, { recursive: true });
  const extension = path.extname(source);
  const stem = path.basename(source, extension);
  let destination;
  for (let number = 1; number <= 10000; number++) {
    const suffix = number === 1 ? '' : ` (${number})`;
    const candidate = path.join(archiveDir, `${stem}${suffix}${extension}`);
    if (!existsSync(candidate) && !existsSync(checksumPath(candidate))) {
      destination = candidate;
      break;
    }
  }
  if (!destination) throw new Error('Too many archived installers with the same name.');
  const hash = digest(source);
  const oldChecksum = checksumPath(source);
  if (existsSync(oldChecksum) && !readFileSync(oldChecksum, 'utf8').toLowerCase().startsWith(hash)) {
    throw new Error(`Checksum does not match ${source}; installer was not archived.`);
  }
  // COPYFILE_EXCL avoids replacing an earlier archive. Remove the source only
  // after both the copied installer and its checksum are safely written.
  copyFileSync(source, destination, constants.COPYFILE_EXCL);
  if (digest(destination) !== hash) throw new Error(`Archived copy did not match ${source}.`);
  writeFileSync(checksumPath(destination), checksumText(hash, destination), { flag: 'wx' });
  unlinkSync(source);
  if (existsSync(oldChecksum)) unlinkSync(oldChecksum);
  return destination;
}

export function publishInstaller(source, destinationDir) {
  mkdirSync(destinationDir, { recursive: true });
  const destination = path.join(destinationDir, path.basename(source));
  const stage = path.join(destinationDir, `.installer-${randomUUID()}.tmp`);
  try {
    copyFileSync(source, stage, constants.COPYFILE_EXCL);
    const hash = digest(stage);
    const archiveDir = path.join(destinationDir, '_OLD');
    for (const name of readdirSync(destinationDir)) {
      if (/\.(exe|msi)$/i.test(name)) archiveInstaller(path.join(destinationDir, name), archiveDir);
    }
    renameSync(stage, destination);
    writeFileSync(checksumPath(destination), checksumText(hash, destination), { flag: 'wx' });
    return destination;
  } finally {
    if (existsSync(stage)) unlinkSync(stage);
  }
}
