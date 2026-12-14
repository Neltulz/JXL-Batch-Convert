import { isControlDisabled } from '../behaviors/disabled';
/** Keep native bindings and consumers on the same input/change event path. */
export function commitInput(node: HTMLInputElement, value: string): void {
  if (isControlDisabled(node) || node.readOnly) return;
  node.value = value;
  node.dispatchEvent(new Event('input', { bubbles: true }));
  node.dispatchEvent(new Event('change', { bubbles: true }));
  node.focus();
}
export function stepInput(node: HTMLInputElement, direction: number, stepAmount = 1): void {
  if (isControlDisabled(node) || node.readOnly) return;
  const before = node.value;
  if (node.step === 'any') {
    const min = node.min === '' ? -Infinity : Number(node.min);
    const max = node.max === '' ? Infinity : Number(node.max);
    node.value = String(
      Number(
        Math.max(
          min,
          Math.min(
            max,
            (Number.isFinite(node.valueAsNumber) ? node.valueAsNumber : 0) + direction * stepAmount
          )
        ).toPrecision(15)
      )
    );
  } else if (direction > 0) node.stepUp();
  else node.stepDown();
  if (node.value !== before) commitInput(node, node.value);
}
