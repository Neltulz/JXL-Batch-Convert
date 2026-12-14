import type { ColorReviewIssue } from '../../shared/types';

/** Only absent source color information is recoverable by choosing an interpretation. */
export class ColorInterpretationRequired extends Error {
  constructor(
    readonly reviewIssue: ColorReviewIssue,
    message: string
  ) {
    super(message);
    this.name = 'ColorInterpretationRequired';
  }
}
