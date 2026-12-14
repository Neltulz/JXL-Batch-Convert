/** Conservative starting point, not a throughput guarantee or a CPU utilization target. */
export function recommendedJobCount(logicalThreads: number): number {
  const count = Number.isFinite(logicalThreads) ? Math.max(1, Math.floor(logicalThreads)) : 1;
  return Math.min(8, Math.max(1, Math.floor(count / 2)));
}

/** Balance encoder worker threads across the jobs actually admitted by the scheduler. */
export function balancedEncoderThreads(logicalThreads: number, activeJobs: number): number {
  return Math.min(
    64,
    Math.max(1, Math.floor(Math.max(1, logicalThreads) / Math.max(1, activeJobs)))
  );
}
