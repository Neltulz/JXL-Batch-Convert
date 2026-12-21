/** Display categories are based on binary file sizes, not image quality. */
export function fileSizeCategory(bytes: number): 'small' | 'medium' | 'large' {
  if (bytes < 1024 * 1024) return 'small';
  if (bytes < 20 * 1024 * 1024) return 'medium';
  return 'large';
}

const formatHues: Record<string, number> = {
  JXL: 275, JPG: 32, JPEG: 32, JPE: 32, JFIF: 32, PNG: 200, WEBP: 145,
  AVIF: 320, TIFF: 55, TIF: 55, BMP: 5, GIF: 175, HEIC: 240, HEIF: 240,
  EXR: 105, IFF: 345, JXR: 20, TGA: 220
};

export function fileFormatColor(format: string): string {
  const hue = formatHues[format.toUpperCase()];
  return hue === undefined ? 'var(--muted)' : `hsl(${hue} 70% 50%)`;
}
