import type { SelectChoice } from './select-source';

export function nextChoice(
  choices: readonly SelectChoice[],
  current: number,
  direction: number
): number {
  for (let offset = 1; offset <= choices.length; offset++) {
    const index = (current + direction * offset + choices.length) % choices.length;
    if (!choices[index].disabled) return index;
  }
  return -1;
}
export function matchChoice(
  choices: readonly SelectChoice[],
  search: string,
  current: number
): number {
  const normalized = search.normalize().toLocaleLowerCase();
  const repeated = [...normalized].every((char) => char === normalized[0]);
  const prefix = repeated ? normalized[0] : normalized;
  for (let offset = repeated ? 1 : 0; offset < choices.length + (repeated ? 1 : 0); offset++) {
    const index = (Math.max(0, current) + offset) % choices.length;
    if (
      !choices[index].disabled &&
      choices[index].label.trim().toLocaleLowerCase().startsWith(prefix)
    )
      return index;
  }
  return -1;
}
