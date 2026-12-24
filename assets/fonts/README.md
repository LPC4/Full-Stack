# Bundled fonts

Embedded into the binary (`include_bytes!`) so the IDE renders identically on native
and wasm. The Guide and the IDE's startup page load the same files through
`theme/header.css`. Both are licensed under the SIL Open Font License 1.1.

- `Inter.ttf`, `Inter-Italic.ttf` - Inter (Rasmus Andersson). Interface text and Guide prose.
  Subset to Latin, punctuation and arrows, optical size 14, weights 400-700 (italic 400 only).
- `IBMPlexMono-Regular.ttf`, `IBMPlexMono-Medium.ttf` - IBM Plex Mono (IBM). Code / data.

Sourced from the Google Fonts repository (`github.com/google/fonts`, `ofl/`).
See the OFL: https://openfontlicense.org
