# Local patches (MTT-File-Manager)

Based on `betteroffice-docx-raster` 0.3.0 (crates.io).

## Clip via alpha mask instead of offscreen surface (`ClipSurface`)

Upstream rendered every clipped primitive into an offscreen pixmap sized to
the clip rect, then cleared the whole surface and blitted it back. Each
clipped primitive therefore paid O(clip surface) pixel work even when it
touched a few hundred pixels. Form-style documents (a clip rect per table
cell) were pathological: a one-page 申请表 with 694 clipped glyph runs spent
~54 ms PER GLYPH RUN clearing + blitting, ~110 s per page.

Patch: the clip is just an alpha restriction, so `ClipSurface` now keeps a
page-sized `Mask`, rebuilds its rect alpha only when the clip rect changes,
and `paint` draws the primitive straight into the target through that mask
(`painter(target, …, Transform::identity(), mask)`). Cost per primitive drops
to O(path bbox); output is identical (coverage outside the clip is zeroed by
the mask, same as the offscreen composite).

Measured (`docx_viewer::renderer` stage probe): page-0 rasterize 107 s →
1.36 s; glyph-run-only page → equals the no-clip baseline (0.37 s vs 0.33 s).
The offscreen pixmap/`resize` slack machinery and the per-primitive clear +
`draw_pixmap` blit are gone.

Also adds `pub fn clip_profile()` (atomic stage counters, read-and-reset) used
by host-side diagnostics; returns zeros unless clips were painted since the
last read.
