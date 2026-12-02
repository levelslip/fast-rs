# fast-rs

A lightweight Rust CLI that measures download speed, upload speed, and latency against Fast.com servers. It runs as a single native executable and uses `ureq` and Rustls for HTTPS.

## Build and run

From the project directory, use mise to install Rust 1.100.1 and build the release binary. The last command runs a download test with a 15-second limit on the transfer phase.

```sh
mise trust
mise install rust
mise run build-release
./target/release/fast-rs
```

To measure both directions and write the results as JSON, run

```sh
./target/release/fast-rs --upload --duration 7 --json
```

## Options

| Option | Description |
| --- | --- |
| `-u, --upload` | Measure upload speed and loaded latency after the download test. |
| `-d, --duration N` | Maximum seconds per transfer phase. Accepts 5–30 and defaults to 15. |
| `-c, --connections N` | Maximum parallel transfer workers. Accepts 1–32 and defaults to 8. Latency probes use an additional connection. |
| `--url-count N` | Number of targets to request from the API. Accepts 1–32 and defaults to 5. |
| `--no-https` | Request HTTP transfer targets. Server discovery uses HTTPS. |
| `-j, --json` | Write one JSON object to standard output. |
| `-q, --quiet` | Print a one-line summary. Combining this option with `--json` produces JSON. |
| `-h, --help`, `-V, --version` | Show help or print the version. |

Live progress appears when both standard output and standard error are connected to a terminal. Diagnostics go to standard error. Exit codes are `0` for success, `1` for a failed measurement, and `2` for invalid arguments.

## Reading the results

- **Speed.** `download_mbps` and `upload_mbps` report decimal megabits per second during the steady phase, after a three-second ramp. The live display averages roughly two seconds of samples. A phase can finish after five seconds if the coefficient of variation across recent window averages falls below 4%.
- **Latency.** `unloaded_latency_ms` is the 10th percentile of the time to receive probe response headers while idle. `loaded_latency_ms` and `upload_loaded_latency_ms` are the 75th percentiles during download and upload. All three use the same probe target. Network variation can produce a lower loaded reading than the idle reading.
- **Data transferred.** `download_bytes` counts payload bytes read throughout the phase, including the ramp. `upload_bytes` counts payloads acknowledged by the server during the phase. An upload still in flight at the end can consume additional bandwidth.
- **Client and servers.** `client` contains metadata reported by Fast.com, including the public IP address. `servers` lists the locations of the targets returned by the API. Upload fields are `null` when the upload test is skipped.

The test uses your internet connection. Total runtime includes server discovery, idle probes, and connection cleanup. Results can differ from a browser test because of timing, server selection, and how transfers are scheduled.

## Development

| Task | What it does |
| --- | --- |
| `mise run dev -- --help` | Build the debug executable and display CLI help. |
| `mise run fmt` | Check formatting. |
| `mise run lint` | Run Clippy with warnings treated as errors. |
| `mise run test` | Run the offline tests. |
| `mise run size` | Build the release executable and print its size in bytes. |
| `mise run smoke` | Run a live download and upload test with JSON output and a seven-second limit per phase. |
