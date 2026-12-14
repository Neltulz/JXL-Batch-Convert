import { availableParallelism } from 'node:os';

// Leave CPU headroom for conversion and the UI, and bound decoder memory use.
const cpus = availableParallelism();
export const thumbnailThreads = cpus >= 4 ? 2 : 1;
export const thumbnailConcurrency = Math.max(
  1,
  Math.min(4, Math.floor(cpus / (2 * thumbnailThreads)))
);
