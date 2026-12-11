# fast-rs

[![CI](https://github.com/levelslip/fast-rs/actions/workflows/ci.yml/badge.svg?branch=master)](https://github.com/levelslip/fast-rs/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/levelslip/fast-rs)](https://github.com/levelslip/fast-rs/releases)
[![Docs](https://img.shields.io/badge/docs-GitHub%20Pages-2dd4bf)](https://levelslip.github.io/fast-rs/)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

A lightweight Rust CLI that measures download speed, upload speed, and latency against Fast.com servers. It ships as a compact standalone executable: TLS uses the operating system on macOS and Windows, and Rustls with bundled roots on Linux. The macOS ARM64 release-profile build measures 858 KB. See the [project site](https://levelslip.github.io/fast-rs/) for an interactive CLI overview and quick installer.

## Installation

### macOS & Linux (`curl`)

```sh
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/levelslip/fast-rs/releases/latest/download/fast-rs-installer.sh | sh
```

### Windows (PowerShell)

Works on both Windows `x86_64` and Windows `ARM64` (`aarch64`):

```powershell
powershell -ExecutionPolicy Bypass -c "irm https://github.com/levelslip/fast-rs/releases/latest/download/fast-rs-installer.ps1 | iex"
```

### Prebuilt archives & checksums

Prebuilt binaries for macOS (`aarch64`, `x86_64`), Linux (`x86_64` glibc/musl, `aarch64` glibc), and Windows (`x86_64`, `aarch64`), along with `sha256.sum` verification files, are available on the [Releases](https://github.com/levelslip/fast-rs/releases) page.

### From source

```sh
cargo install --git https://github.com/levelslip/fast-rs --locked
```

### Updating

On interactive terminal runs, `fast-rs` checks GitHub Releases in the background during the test (at most once every 24 hours per installed version) and prompts after the summary if a newer release is available (`Update now? [y/N]`). Disable automatic checks with `--no-update-check` or `FAST_RS_NO_UPDATE_CHECK=1`.

Update immediately to the latest release without running a speed test:

```sh
fast-rs --update
```

When you confirm the prompt or run `--update`, `fast-rs` reads the selected release's installer digest from GitHub's release API and checks the downloaded bytes before running the script. This detects transfer or asset mismatches, but is not a signed provenance statement. The temporary script is created exclusively with user-only permissions on Unix and removed when the update finishes. The installer does not change your `PATH`. You can also update anytime by re-running the installation command above.

## Usage

Run a download speed test with a 15-second phase cap:

```sh
fast-rs
```

While running in an interactive terminal, each phase displays a live spinner, real-time speed sparkline, latency, transferred volume, elapsed time, and active worker count before settling into the final line:

```text
ISP       Example ISP
Servers   Singapore, SG · Jakarta, ID
Idle      13.6 ms
⠹ Download  ▁▂▃▄▆▇██   75.23 Mbps  21.2 ms · 57.3 MB · 4.2s · 8w
```

Once finished (for example with `-u` to include upload), completed phases stay visible as a clean summary:

```text
ISP       Example ISP
Servers   Singapore, SG · Jakarta, ID
Idle      13.6 ms
Download  75.23 Mbps   loaded 21.2 ms   57.3 MB
Upload    42.10 Mbps   loaded 28.4 ms   31.8 MB
```

Measure both download and upload with a 7-second phase limit as JSON:

```sh
fast-rs --upload --duration 7 --runs 3 --json --redact-ip
```

Print a single-line summary without live animation:

```sh
fast-rs --upload --quiet
```

## Options

| Option | Description |
| --- | --- |
| `-u, --upload` | Measure upload speed and loaded latency after the download test. |
| `-d, --duration N` | Maximum seconds per transfer phase. Accepts 5–30 and defaults to 15. |
| `-c, --connections N` | Maximum parallel transfer workers. Accepts 1–32 and defaults to 8. Latency probes use an additional connection. |
| `-r, --runs N` | Complete measurements to aggregate. Accepts 1–5 and defaults to 1. Repeated runs report the median and range. |
| `--url-count N` | Number of targets to request from the API. Accepts 1–32 and defaults to 5. |
| `--no-https` | Request HTTP transfer targets. Server discovery uses HTTPS. |
| `-j, --json` | Write one JSON object to standard output. |
| `-q, --quiet` | Print a one-line summary. Combining this option with `--json` produces JSON. |
| `--redact-ip` | Set `client.ip` to `null` in JSON output. |
| `--update` | Check for updates and install the latest release. |
| `--no-update-check` | Skip the automatic update check after an interactive test. |
| `-h, --help`, `-V, --version` | Show help or print the version. |

Live progress appears on standard error when both standard output and standard error are connected to a terminal. Diagnostics go to standard error. Exit codes are `0` for success, `1` for a failed measurement, and `2` for invalid arguments.

## Reading the results

- **Speed.** `download_mbps` and `upload_mbps` report decimal megabits per second during the steady phase, after a three-second ramp. The live display averages roughly two seconds of samples. A phase can finish after five seconds if the coefficient of variation across recent window averages falls below 4% (8% for upload).
- **Latency.** `unloaded_latency_ms` is the 10th percentile of the time to receive probe response headers while idle. `loaded_latency_ms` and `upload_loaded_latency_ms` are the 75th percentiles during download and upload. All three use the same probe target. Network variation can produce a lower loaded reading than the idle reading.
- **Data transferred.** `download_bytes` counts payload bytes read throughout the phase, including the ramp. `upload_bytes` counts payloads acknowledged by the server during the phase. An upload still in flight at the end can consume additional bandwidth.
- **Client and servers.** `client` contains metadata reported by Fast.com, including the public IP address. `servers` lists the locations of the targets returned by the API. Upload fields are `null` when the upload test is skipped.
- **JSON metadata.** Reports include a schema version, application version, Unix-millisecond timestamp, and per-run details for the selected probe server, elapsed phase time, workers started, and stop reason. With multiple runs, the existing result fields contain medians, with rate ranges and failed run numbers alongside them. Use `--redact-ip` before sharing JSON publicly.

The test uses your internet connection. Total runtime includes server discovery, idle probes, and connection cleanup. Results can differ from a browser test because of timing, server selection, and how transfers are scheduled.

## Development

From a local clone, use [mise](https://mise.jdx.dev/) to install Rust `1.100.1` and run project checks:

```sh
mise trust
mise install rust
mise run build-release
./target/release/fast-rs
```

Index this repository for local XERJ code search with `mise run xerj-index`. Search
the project index with `xerj search --prefix fast-rs "your query"`.

| Task | What it does |
| --- | --- |
| `mise run dev -- --help` | Build the debug executable and display CLI help. |
| `mise run fmt` | Check formatting. |
| `mise run lint` | Run Clippy with warnings treated as errors. |
| `mise run test` | Run the offline tests. |
| `mise run size` | Build the release executable and print its size in bytes. |
| `mise run smoke` | Run a live download and upload test with JSON output and a seven-second limit per phase. |
| `mise run xerj-index` | Index repository files in the local XERJ node under the `fast-rs` prefix. |

### Architecture

- `src/lib.rs` & `src/error.rs`: Crate root exports and structured `Error` / `Result` types.
- `src/main.rs` & `src/cli.rs`: Binary entry point and `lexopt` CLI option parsing.
- `src/discovery.rs`: Fast.com script/token extraction and target discovery.
- `src/http_client.rs`: `ureq` TLS configuration by target, bounded streaming download, and on-the-fly upload payload reader.
- `src/engine/`: Adaptive worker ramping, rolling throughput/CV stability (`stats.rs`), and latency/transfer orchestration (`mod.rs`).
- `src/output.rs`: Live ANSI terminal progress display, JSON report, and summary formatting.
- `src/updater/`: Versioned 24h background update check (`mod.rs`) and on-demand official installer execution (`install.rs`).
- `tests/`: Offline CLI binary tests (`cli.rs`), HTTP loopback tests (`loopback.rs`), and updater/install tests (`updater.rs`).

See [CHANGELOG.md](CHANGELOG.md) for release history.

## License

Licensed under the [MIT License](LICENSE).
