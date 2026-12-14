import type { Snippet } from 'svelte';
import type { HTMLButtonAttributes } from 'svelte/elements';
import type { TooltipContent } from '../overlays/no-lag-tooltip';

export type ControlSize = 'sm' | 'md';
export type ButtonProps = Omit<HTMLButtonAttributes, 'children'> & {
  children?: Snippet;
  variant?: 'default' | 'primary' | 'danger' | 'ghost';
  size?: ControlSize;
  busy?: boolean;
  iconOnly?: boolean;
  element?: HTMLButtonElement;
  tooltip?: TooltipContent;
};
export interface SelectOption {
  value: string;
  label: string;
  disabled?: boolean;
}
