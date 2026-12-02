export const INSTALLERS = [
	{
		id: "unix",
		label: "macOS / Linux",
		cmd: "curl --proto '=https' --tlsv1.2 -LsSf https://github.com/levelslip/fast-rs/releases/latest/download/fast-rs-installer.sh | sh",
	},
	{
		id: "windows",
		label: "Windows",
		cmd: 'powershell -ExecutionPolicy Bypass -c "irm https://github.com/levelslip/fast-rs/releases/latest/download/fast-rs-installer.ps1 | iex"',
	},
	{
		id: "cargo",
		label: "Cargo",
		cmd: "cargo install --git https://github.com/levelslip/fast-rs --locked",
	},
];

export const JSON_SAMPLE = `{
  "client": { "ip": "203.0.113.42", "isp": "Example ISP" },
  "servers": ["Singapore, SG", "Jakarta, ID"],
  "download_mbps": 75.23,
  "upload_mbps": 42.1,
  "unloaded_latency_ms": 13.6,
  "loaded_latency_ms": 21.2,
  "upload_loaded_latency_ms": 28.4,
  "download_bytes": 57300000,
  "upload_bytes": 31800000
}`;

export const QUIET_SAMPLE =
	"Download 75.23 Mbps | Idle 13.6 ms | Loaded 21.2 ms | Upload 42.10 Mbps | Upload loaded 28.4 ms";

export const TERMINAL_STEPS = [
	{ stage: "discover" },
	{ stage: "idle" },
	{
		stage: "dl-1",
		spin: "⠹",
		spark: "  ▁▂▃▄▆",
		mbps: " 54.18",
		meta: "19.4 ms · 18.2 MB · 1.8s · 4w",
	},
	{
		stage: "dl-2",
		spin: "⠼",
		spark: "▁▂▃▄▆▇██",
		mbps: " 75.23",
		meta: "21.2 ms · 57.3 MB · 4.2s · 8w",
	},
	{
		stage: "ul-1",
		spin: "⠸",
		spark: "▁▃▄▆▇▇██",
		mbps: " 42.10",
		meta: "28.4 ms · 31.8 MB · 5.1s · 8w",
	},
	{ stage: "done" },
];

export const JSON_LD_SCRIPT = `<script type="application/ld+json">${JSON.stringify(
	{
		"@context": "https://schema.org",
		"@type": "SoftwareApplication",
		name: "fast-rs",
		applicationCategory: "DeveloperApplication",
		operatingSystem: "macOS, Linux, Windows",
		softwareVersion: "0.1.4",
		license: "https://opensource.org/licenses/MIT",
		url: "https://levelslip.github.io/fast-rs/",
		codeRepository: "https://github.com/levelslip/fast-rs",
		programmingLanguage: "Rust",
		description:
			"Lightweight Rust CLI that measures download speed, upload speed, and idle/loaded latency against Fast.com servers with zero runtime dependencies.",
	},
)}</script>`;
