# Bundled fonts

The TTF files are embedded into the binary (`include_bytes!`) so the IDE renders identically
on native and wasm. The Guide and the IDE's startup page load the WOFF2 files through
`theme/header.css`. All are unmodified IBM releases under the SIL Open Font License 1.1.

- IBM Plex Mono - the whole IDE, and the Guide's header, headings and code.
- IBM Plex Sans - Guide prose and navigation.

Sourced from `github.com/IBM/plex`. See `IBMPlex-OFL.txt`.
