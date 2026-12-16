# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.9](https://github.com/levelslip/fast-rs/compare/v0.1.8...v0.1.9) - 2026-12-16

### Other

- update Cargo.lock dependencies

## [0.1.8](https://github.com/levelslip/fast-rs/compare/v0.1.7...v0.1.8) - 2026-12-11

### Other

- *(deps)* bump ureq from 3.5.2 to 3.6.0 ([#26](https://github.com/levelslip/fast-rs/pull/26))
- *(deps-dev)* bump @sveltejs/kit from 2.70.4 to 3.5.2 in /docs ([#23](https://github.com/levelslip/fast-rs/pull/23))
- *(deps-dev)* bump @sveltejs/vite-plugin-svelte in /docs ([#29](https://github.com/levelslip/fast-rs/pull/29))
- *(deps)* bump actions/configure-pages from 5 to 6 ([#24](https://github.com/levelslip/fast-rs/pull/24))
- *(deps)* bump serde_json from 1.0.154 to 1.0.157 ([#25](https://github.com/levelslip/fast-rs/pull/25))
- *(deps-dev)* bump vite from 6.4.6 to 8.4.2 in /docs ([#28](https://github.com/levelslip/fast-rs/pull/28))
- *(deps-dev)* bump @sveltejs/adapter-static in /docs ([#27](https://github.com/levelslip/fast-rs/pull/27))
- *(deps)* bump actions/deploy-pages from 4 to 5 ([#21](https://github.com/levelslip/fast-rs/pull/21))
- *(deps)* bump actions/upload-pages-artifact from 3 to 5 ([#20](https://github.com/levelslip/fast-rs/pull/20))
- *(deps)* bump actions/checkout from 4 to 7 ([#22](https://github.com/levelslip/fast-rs/pull/22))
- reduce macOS and Windows binary size ([#31](https://github.com/levelslip/fast-rs/pull/31))
- *(deps-dev)* bump svelte from 5.60.0 to 5.60.2 in /docs ([#30](https://github.com/levelslip/fast-rs/pull/30))

## [0.1.7](https://github.com/levelslip/fast-rs/compare/v0.1.6...v0.1.7) - 2026-12-11

### Added

- improve reports and updater safety ([#18](https://github.com/levelslip/fast-rs/pull/18))

## [0.1.6](https://github.com/levelslip/fast-rs/compare/v0.1.5...v0.1.6) - 2026-12-03

### Added

- enhance terminal animation and update display for upload/download stages
- initialize SvelteKit documentation site with basic structure and components

### Other

- *(docs)* bump displayed version to v0.1.5

## [0.1.5](https://github.com/levelslip/fast-rs/compare/v0.1.4...v0.1.5) - 2026-12-02

### Added

- *(updater)* replace bundled updater with on-demand installer

### Other

- add lib crate, typed Error, submodules, and integration tests
- *(workflows)* skip heavy CI build on release-plz metadata PRs
- *(workflows)* cache Rust builds and skip build steps on docs-only PRs

## [0.1.4](https://github.com/levelslip/fast-rs/compare/v0.1.3...v0.1.4) - 2026-12-02

### Fixed

- *(engine)* bound post-phase worker join when Winsock stalls
- eliminate live progress flicker and upload teardown pause

## [0.1.3](https://github.com/levelslip/fast-rs/compare/v0.1.2...v0.1.3) - 2026-12-02

### Other

- *(http)* fill upload buffers directly instead of embedding static block

## [0.1.2](https://github.com/levelslip/fast-rs/compare/v0.1.1...v0.1.2) - 2026-12-02

### Added

- *(updater)* add interactive update prompt and tune upload phase

### Other

- *(release)* enable git_only mode in release-plz

## [0.1.1] - 2026-12-03

### Fixed
- Add native Windows ARM64 (`aarch64-pc-windows-msvc`) build and installer verification support.
- Omit redundant source tarballs from release assets and format release titles as `fast-rs vX.Y.Z`.

## [0.1.0] - 2026-12-02

### Added
- Native terminal speed test CLI (`fast-rs`) targeting Fast.com servers using `ureq` and `rustls`.
- Download speed, optional upload speed (`-u`/`--upload`), idle latency, and loaded latency measurements.
- Configurable transfer duration (`-d`/`--duration`), parallel connections (`-c`/`--connections`), target URL count (`--url-count`), and plain HTTP transfer mode (`--no-https`).
- Interactive live terminal progress indicator with spinner, progress bar, speed sparkline, and human-readable byte formatting, plus `--quiet` one-line summary and `--json` structured output.
- Cross-platform release packaging and installers via `cargo-dist` (`shell` and `powershell`) with GitHub Actions CI and release verification workflows.
