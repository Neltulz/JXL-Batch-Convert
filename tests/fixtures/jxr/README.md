Tiny synthetic WIC JPEG XR fixtures generated headlessly with WPF WmpBitmapEncoder (Lossless=true).
Each is 4x2 pixels; no user images are included.

- sdr8: Rgb24, byte samples `(index * 17) % 256`.
- sdr16: Rgb48, same byte sequence.
- alpha: Bgra32, same byte sequence, including nonopaque alpha.
- profile8: the SDR fixture re-encoded through WPF with the bundled ImageMagick sRGB ICC profile.
- hdr32: Rgb128Float, RGB triples (padding=1):
  (0.25,0.5,2), (1,4,0.5), (0.125,0.25,8), (16,0,1),
  (0.1,0.2,0.3), (4,2,1), (1,1,1), (0,0,0).

These fixtures intentionally have no embedded profile. Tests verify source precision,
alpha, floating-point highlights, decoded lossless equality, and display previews.

`preview-hdr32.jxr`: a synthetic 3440x1440 Rgb128Float WPF/WIC lossless fixture.
R=-0.0625 for x<1024 and R=16 elsewhere; G=4, B=0.5 (padding=1).
It exercises reduced-resolution decoding without clipping extended-range values.
`profile8.jxr` is the exception to the unprofiled fixtures above.
