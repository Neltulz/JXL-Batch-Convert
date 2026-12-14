/** Only controlled messages cross IPC; tool diagnostics can contain paths or image data. */
export function inspectionFailure(error: unknown, kind: 'Preview' | 'Metadata'): string {
  const code = (error as NodeJS.ErrnoException | null)?.code;
  const message = error instanceof Error ? error.message : '';
  if (code === 'ENOENT') return `${kind} unavailable: the file or required decoder is missing.`;
  if (code === 'EACCES' || code === 'EPERM') return `${kind} unavailable: access was denied.`;
  if (code === 'EBUSY' || /sharing violation|used by another process/i.test(message))
    return `${kind} unavailable: the file is busy.`;
  if (/timed out|time limit/i.test(message)) return `${kind} timed out.`;
  if (
    code === 'ENOSPC' ||
    /no space left on device|not enough (?:space|disk space)|disk (?:is )?full/i.test(message)
  )
    return `${kind} unavailable: the temporary drive is out of space.`;
  if (/cache resources exhausted/i.test(message))
    return `${kind} unavailable: the decoder exhausted its temporary pixel-cache allowance. It did not identify a specific cache limit.`;
  if (/memory allocation|unable to allocate memory|out of memory/i.test(message))
    return `${kind} unavailable: the decoder could not allocate memory.`;
  if (/thumbnail exceeds size limit/i.test(message))
    return 'Preview unavailable: the generated thumbnail exceeds the 256 KiB output limit.';
  if (/disk limit/i.test(message))
    return `${kind} unavailable: the decoder exceeded its temporary disk-cache limit.`;
  if (/resource limit|size limit/i.test(message))
    return `${kind} unavailable: the decoder exceeded a resource limit; it did not identify which one.`;
  if (/gain.map preview/i.test(message))
    return 'Preview unavailable: HDR gain maps are not supported.';
  if (/unsupported|not supported|no decode delegate/i.test(message))
    return `${kind} unavailable: this image format or feature is not supported.`;
  if (/decoder unavailable|inspector.*available/i.test(message))
    return `${kind} unavailable: the required decoder is missing.`;
  return `${kind} unavailable: the image could not be read by the decoder.`;
}
