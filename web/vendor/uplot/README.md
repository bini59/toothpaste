# Vendored uPlot

- Upstream: https://github.com/leeoniya/uPlot
- Pinned commit: `8eafc9531b26596a2389cff331ad9cbfc5223f44`
- License: MIT (see `LICENSE`)

## Why vendored

The latest published npm release (`uplot@1.6.32`) predates upstream commits
`58a67b2` (`u.pxRatio`) and `8eafc95` (implicit locale `Intl.NumberFormat()` fix #1054),
both of which `MetricChart.tsx` relies on. Vendoring the prebuilt ESM bundle,
stylesheet, and type declarations removes the `codeload.github.com` tarball
URL from `web/package.json` and `web/package-lock.json` so builds are hermetic.
