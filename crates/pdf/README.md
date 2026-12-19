# Lantern Deck PDF export

Lantern Deck uses `lantern-pdfkit` for writer construction, metadata, fallible font preparation and
final serialization. The exporter writes shaped text, solid fills and basic outlines as PDF vectors.
Unsupported artwork, including complex fills, pictures, effects and groups, uses raster layers in
slide stacking order. A raster fallback carries a selectable text overlay where applicable. With
`textLayer: false`, supported slide text draws as glyph outlines and raster artwork has no overlay.

Only the shared `write` feature is enabled, with default features disabled. Krilla retains
its raster-image and simple-text features, including notes/footer shaping. PDF embedding is
disabled: Lantern Deck does not use it. The production exporter has no Hayro parser, interpreter,
image-decoder, fallback-font or CMap dependencies. Tests use `hayro-syntax` 0.7.2 directly,
with only `std` enabled, to inspect the generated PDFs.

The exporter runs inside a native unwind guard. Writer failures return `PdfError::Write`.
A font that cannot be prepared for embedding now produces an error instead of silently
omitting its selectable text or notes. The shared Krilla 0.8.2 patch avoids a second panic
in page/surface cleanup while unwinding and permanently poisons a document after cleanup
failure, so a retained writer cannot serialize it. Successful serialization paths are
unchanged. Native unwind guards cannot catch WASM aborts or process-wide allocation failures.

## Building and validation

Rust 1.95 or newer is required. The workspace pins `lantern-pdfkit` 0.1.0 and its Krilla 0.8.2
patch to `https://github.com/Bluetwinklez/lantern-libs` revision
`39adbdf756569c8e03adb747d5e063f468ca98c1`. Both packages resolve from that immutable Git source;
a sibling checkout is unnecessary. Publish and review this shared-library prerequisite
before publishing the app migration, so fresh CI and release builds can fetch it.

Run `cargo test -p lantern-deck-pdf` for export contracts and `cargo xtask ci` for all workspace
gates. PDF contract tests also run with `wasm-bindgen-test-runner` on
`wasm32-unknown-unknown`. The `pdf-deps` gate verifies the two writer source pins,
retained Krilla image/text features and the development-only parser boundary.
