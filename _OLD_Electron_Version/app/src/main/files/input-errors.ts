/** Preserve provider errors as intake failures; they are not ordinary sharing locks. */
export function inputErrorMessage(error: unknown): string {
  const code = (error as NodeJS.ErrnoException | null)?.code;
  if (
    code === 'ERROR_CLOUD_FILE_PROVIDER_NOT_RUNNING' ||
    code === 'ERROR_CLOUD_FILE_NETWORK_UNAVAILABLE' ||
    code === 'ERROR_FILE_OFFLINE'
  )
    return 'This cloud file is offline or its provider is unavailable. Make it available locally and try again.';
  return error instanceof Error ? error.message : 'Could not read input.';
}
