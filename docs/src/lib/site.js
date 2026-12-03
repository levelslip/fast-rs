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

const SPINNER = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
const SPARKS = ["▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];
const COMMAND = "fast-rs --upload";

function formatSparkline(history) {
	const slice = history.slice(-8);
	const max = Math.max(...slice, 0);
	const pad = " ".repeat(Math.max(0, 8 - slice.length));
	const bars = slice
		.map((v) => {
			const idx = max <= 0 ? 0 : Math.round((v / max) * (SPARKS.length - 1));
			return SPARKS[Math.min(SPARKS.length - 1, idx)];
		})
		.join("");
	return pad + bars;
}

function buildPhaseFrames(
	direction,
	{ count, samples, finalMbps, totalMb, totalSecs, baseMs, finalMs },
) {
	const frames = [];
	const history = [];

	for (let i = 0; i < count; i += 1) {
		const t = (i + 1) / count;
		const sampleIdx = Math.min(
			samples.length - 1,
			Math.floor(t * samples.length),
		);
		if (i % 2 === 0 || history.length === 0) {
			history.push(samples[sampleIdx]);
		}
		const mbps = i === count - 1 ? finalMbps : samples[sampleIdx];
		const ms = (baseMs + (finalMs - baseMs) * t).toFixed(1);
		const mb = (totalMb * t * t).toFixed(1);
		const secs = (totalSecs * t).toFixed(1);
		const workers = t < 0.2 ? 2 : t < 0.45 ? 4 : t < 0.7 ? 6 : 8;

		frames.push({
			typed: COMMAND,
			stage: direction,
			spin: SPINNER[i % SPINNER.length],
			spark: formatSparkline(history),
			mbps: mbps.toFixed(2).padStart(6, " "),
			meta: `${ms} ms · ${mb} MB · ${secs}s · ${workers}w`,
		});
	}

	return frames;
}

function buildUploadTimeline() {
	const frames = [];
	const typeStops = [2, 5, 8, 11, 14, COMMAND.length];

	for (const len of typeStops) {
		frames.push({
			typed: COMMAND.slice(0, len),
			stage: "typing",
			spin: "",
			spark: "",
			mbps: "",
			meta: "",
		});
	}

	for (let i = 0; i < 7; i += 1) {
		frames.push({
			typed: COMMAND,
			stage: "discover",
			spin: SPINNER[i % SPINNER.length],
			spark: "",
			mbps: "",
			meta: "",
		});
	}

	for (let i = 0; i < 6; i += 1) {
		frames.push({
			typed: COMMAND,
			stage: "idle",
			spin: SPINNER[(i + 7) % SPINNER.length],
			spark: "",
			mbps: "",
			meta: "",
		});
	}

	frames.push(
		...buildPhaseFrames("download", {
			count: 22,
			samples: [
				14.2, 26.8, 38.5, 49.1, 58.6, 66.4, 71.9, 73.8, 76.1, 74.9, 75.23,
			],
			finalMbps: 75.23,
			totalMb: 57.3,
			totalSecs: 4.2,
			baseMs: 16.4,
			finalMs: 21.2,
		}),
	);

	frames.push(
		...buildPhaseFrames("upload", {
			count: 18,
			samples: [8.4, 15.9, 24.1, 31.6, 37.2, 40.4, 41.8, 42.6, 41.9, 42.1],
			finalMbps: 42.1,
			totalMb: 31.8,
			totalSecs: 5.1,
			baseMs: 22.8,
			finalMs: 28.4,
		}),
	);

	frames.push({
		typed: COMMAND,
		stage: "done",
		spin: "",
		spark: "",
		mbps: "",
		meta: "",
	});

	return frames;
}

export const TERMINAL_STEPS = buildUploadTimeline();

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
