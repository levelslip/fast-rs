<script>
import { onMount } from "svelte";
import { asset } from "$app/paths";
import {
	INSTALLERS,
	JSON_LD_SCRIPT,
	JSON_SAMPLE,
	QUIET_SAMPLE,
	TERMINAL_STEPS,
} from "#lib/site.js";

let installId = $state("unix");
let copied = $state(false);
let mode = $state("upload");
let animStep = $state(TERMINAL_STEPS.length - 1);
let reducedMotion = $state(false);

let animTimer;
let copyTimer;

const activeInstaller = $derived(
	INSTALLERS.find((t) => t.id === installId) ?? INSTALLERS[0],
);
const currentFrame = $derived(
	TERMINAL_STEPS[animStep] ?? TERMINAL_STEPS[TERMINAL_STEPS.length - 1],
);

function stopAnimation() {
	if (animTimer !== undefined) {
		window.clearInterval(animTimer);
		animTimer = undefined;
	}
}

function startAnimation() {
	stopAnimation();
	if (mode !== "upload" || reducedMotion) {
		animStep = TERMINAL_STEPS.length - 1;
		return;
	}

	animStep = 0;
	animTimer = window.setInterval(() => {
		if (animStep >= TERMINAL_STEPS.length - 1) {
			stopAnimation();
			return;
		}
		animStep += 1;
	}, 65);
}

onMount(() => {
	if (/Win/i.test(navigator.platform || navigator.userAgent || "")) {
		installId = "windows";
	}
	reducedMotion = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
	startAnimation();

	return () => {
		stopAnimation();
		if (copyTimer !== undefined) {
			window.clearTimeout(copyTimer);
		}
	};
});

async function copyCommand() {
	try {
		await navigator.clipboard.writeText(activeInstaller.cmd);
	} catch {
		// Clipboard API unavailable in restricted contexts
	}
	copied = true;
	if (copyTimer !== undefined) {
		window.clearTimeout(copyTimer);
	}
	copyTimer = window.setTimeout(() => {
		copied = false;
	}, 1600);
}

function switchMode(next) {
	mode = next;
	startAnimation();
}
</script>

<svelte:head>
	<title>fast-rs — Fast.com CLI Speed Test in Rust</title>
	<meta
		name="description"
		content="Compact Rust CLI for Fast.com download, upload, and idle/loaded latency benchmarks. Prebuilt binaries for macOS, Linux, and Windows."
	/>
	<meta name="robots" content="index, follow" />
	<link rel="canonical" href="https://levelslip.github.io/fast-rs/" />

	<meta property="og:type" content="website" />
	<meta property="og:title" content="fast-rs — Fast.com Terminal Speed Test in Rust" />
	<meta
		property="og:description"
		content="Compact standalone Rust executable for Fast.com speed and latency measurements with live ANSI sparklines and JSON output."
	/>
	<meta property="og:url" content="https://levelslip.github.io/fast-rs/" />
	<meta property="og:image" content="https://levelslip.github.io/fast-rs/og-card.png" />
	<meta property="og:image:width" content="1200" />
	<meta property="og:image:height" content="630" />

	<meta name="twitter:card" content="summary_large_image" />
	<meta name="twitter:title" content="fast-rs — Fast.com CLI Speed Test in Rust" />
	<meta
		name="twitter:description"
		content="Compact standalone Rust executable for Fast.com speed and latency tests."
	/>
	<meta name="twitter:image" content="https://levelslip.github.io/fast-rs/og-card.png" />

	{@html JSON_LD_SCRIPT}
</svelte:head>

<div class="page">
	<header class="topbar">
		<div class="brand">
			<svg width="20" height="20" viewBox="0 0 64 64" fill="none" aria-hidden="true">
				<rect width="64" height="64" rx="14" fill="#18181b" />
				<rect x="14" y="38" width="7" height="12" rx="2" fill="#2dd4bf" opacity="0.45" />
				<rect x="24" y="30" width="7" height="20" rx="2" fill="#2dd4bf" opacity="0.72" />
				<rect x="34" y="22" width="7" height="28" rx="2" fill="#2dd4bf" />
				<rect x="44" y="14" width="7" height="36" rx="2" fill="#f97316" />
			</svg>
			<span class="wordmark">fast-rs</span>
			<span class="version">v0.1.5</span>
		</div>

		<nav class="nav" aria-label="Links">
			<a href="https://github.com/levelslip/fast-rs/releases" target="_blank" rel="noopener noreferrer">
				Releases ↗
			</a>
			<a href="https://github.com/levelslip/fast-rs" target="_blank" rel="noopener noreferrer">
				GitHub ↗
			</a>
		</nav>
	</header>

	<main>
		<section class="hero">
			<h1>Fast.com speed tests from your terminal.</h1>
			<p class="lead">
				A compact standalone Rust executable using OS TLS on macOS and Windows and Rustls on Linux—measuring
				download, upload, and idle or loaded latency without additional runtime dependencies.
			</p>

			<div class="install">
				<div class="install-bar">
					<div class="tabs" role="tablist" aria-label="Install method">
						{#each INSTALLERS as item}
							<button
								type="button"
								role="tab"
								class="tab"
								aria-selected={installId === item.id}
								onclick={() => (installId = item.id)}
							>
								{item.label}
							</button>
						{/each}
					</div>

					<button type="button" class="copy" class:copied onclick={copyCommand}>
						{copied ? 'Copied' : 'Copy'}
					</button>
				</div>

				<div class="cmd-wrap">
					<span class="prompt" aria-hidden="true">$</span>
					<code class="cmd">{activeInstaller.cmd}</code>
				</div>
			</div>
		</section>

		<section class="terminal-wrap" aria-label="CLI output preview">
			<div class="terminal">
				<div class="terminal-head">
					<fieldset class="modes" aria-label="Output mode">
						<button
							type="button"
							class="mode"
							aria-pressed={mode === 'upload'}
							onclick={() => switchMode('upload')}
						>
							--upload
						</button>
						<button
							type="button"
							class="mode"
							aria-pressed={mode === 'json'}
							onclick={() => switchMode('json')}
						>
							--json
						</button>
						<button
							type="button"
							class="mode"
							aria-pressed={mode === 'quiet'}
							onclick={() => switchMode('quiet')}
						>
							--quiet
						</button>
					</fieldset>

					{#if mode === 'upload'}
						<button
							type="button"
							class="replay"
							aria-label="Replay simulation"
							onclick={startAnimation}
						>
							Replay ↻
						</button>
					{/if}
				</div>

				<pre class="screen">{#if mode === 'json'}<span class="rust">$</span> fast-rs --upload --duration 7 --json
{JSON_SAMPLE}{:else if mode === 'quiet'}<span class="rust">$</span> fast-rs --upload --quiet
{QUIET_SAMPLE}{:else}<span class="rust">$</span> {currentFrame.typed}{#if currentFrame.stage === 'typing'}<span class="cursor" aria-hidden="true"></span>{:else if currentFrame.stage === 'discover'}
<span class="cyan">{currentFrame.spin}</span> <span class="dim">Discovering Fast.com targets...</span>{:else}
<span class="dim">ISP       Example ISP
Servers   Singapore, SG · Jakarta, ID</span>
{#if currentFrame.stage === 'idle'}<span class="cyan">{currentFrame.spin}</span> <span class="dim">Measuring idle latency...</span>{:else}<span class="dim">Idle      13.6 ms</span>
{#if currentFrame.stage === 'download'}<span class="cyan">{currentFrame.spin} Download</span>  <span class="cyan">{currentFrame.spark}</span>   <span class="strong">{currentFrame.mbps}</span> Mbps  <span class="faint">{currentFrame.meta}</span>{:else}Download  <span class="strong">75.23 Mbps</span>   <span class="faint">loaded 21.2 ms   57.3 MB</span>
{#if currentFrame.stage === 'upload'}<span class="green">{currentFrame.spin} Upload</span>    <span class="green">{currentFrame.spark}</span>   <span class="strong">{currentFrame.mbps}</span> Mbps  <span class="faint">{currentFrame.meta}</span>{:else if currentFrame.stage === 'done'}Upload    <span class="strong">42.10 Mbps</span>   <span class="faint">loaded 28.4 ms   31.8 MB</span>
<span class="rust">$</span> <span class="cursor idle-cursor" aria-hidden="true"></span>{/if}{/if}{/if}{/if}{/if}</pre>
			</div>
		</section>

		<section class="highlights" aria-label="Highlights">
			<div>
				<h2>858 KB on macOS ARM64</h2>
				<p>Measured release-profile executable: 858,416 bytes. Linux keeps the standalone Rustls build.</p>
			</div>
			<div>
				<h2>Idle &amp; loaded latency</h2>
				<p>P10 idle latency alongside P75 transfer-loaded latency and CV auto-stop.</p>
			</div>
			<div>
				<h2>Built for pipelines</h2>
				<p>Live ANSI sparklines interactively; <code>--json</code> and <code>--quiet</code> for automation.</p>
			</div>
		</section>
	</main>

	<footer class="footer">
		<span>MIT License</span>
		<div class="footer-links">
			<a href="https://github.com/levelslip/fast-rs#options" target="_blank" rel="noopener noreferrer">
				CLI Options ↗
			</a>
			<a href="https://github.com/levelslip/fast-rs/releases" target="_blank" rel="noopener noreferrer">
				Checksums ↗
			</a>
			<a href={asset('/sitemap.xml')}>Sitemap</a>
		</div>
	</footer>
</div>

<style>
	:global(*),
	:global(*::before),
	:global(*::after) {
		box-sizing: border-box;
	}

	:global(html) {
		color-scheme: dark;
	}

	:global(body) {
		margin: 0;
		background: #09090b;
		color: #f4f4f5;
		font-family: 'Inter', -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, sans-serif;
		line-height: 1.6;
		-webkit-font-smoothing: antialiased;
	}

	code,
	pre {
		font-family: 'JetBrains Mono', ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
	}

	a {
		color: inherit;
		text-decoration: none;
	}

	a:focus-visible,
	button:focus-visible {
		outline: 2px solid #2dd4bf;
		outline-offset: 2px;
	}

	.page {
		width: 100%;
		max-width: 780px;
		margin: 0 auto;
		padding: 0 24px;
	}

	/* Topbar */
	.topbar {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 16px;
		padding: 24px 0;
	}

	.brand {
		display: inline-flex;
		align-items: center;
		gap: 10px;
	}

	.wordmark {
		font-weight: 600;
		font-size: 0.98rem;
		letter-spacing: -0.02em;
	}

	.version {
		font-family: 'JetBrains Mono', ui-monospace, monospace;
		font-size: 0.72rem;
		color: #71717a;
	}

	.nav {
		display: inline-flex;
		align-items: center;
		gap: 20px;
		font-size: 0.875rem;
		color: #a1a1aa;
	}

	.nav a:hover {
		color: #f4f4f5;
	}

	/* Hero */
	.hero {
		padding: 40px 0 32px;
	}

	h1 {
		margin: 0 0 14px;
		font-size: clamp(2rem, 4.5vw, 2.75rem);
		font-weight: 700;
		letter-spacing: -0.035em;
		line-height: 1.12;
		color: #fafafa;
	}

	.lead {
		margin: 0 0 28px;
		font-size: 1.03rem;
		color: #a1a1aa;
		max-width: 60ch;
	}

	.lead code {
		font-size: 0.9em;
		color: #e4e4e7;
	}

	/* Install */
	.install {
		background: #111113;
		border: 1px solid #27272a;
		border-radius: 10px;
		overflow: hidden;
	}

	.install-bar {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		justify-content: space-between;
		gap: 8px;
		padding: 8px 10px;
		border-bottom: 1px solid #1f1f23;
	}

	.tabs {
		display: inline-flex;
		gap: 4px;
	}

	.tab {
		appearance: none;
		border: 0;
		background: transparent;
		color: #71717a;
		font-size: 0.78rem;
		font-weight: 500;
		padding: 5px 10px;
		border-radius: 6px;
		cursor: pointer;
		transition: color 0.12s ease, background-color 0.12s ease;
	}

	.tab:hover {
		color: #e4e4e7;
	}

	.tab[aria-selected='true'] {
		background: #1e1e22;
		color: #fafafa;
	}

	.copy {
		appearance: none;
		border: 1px solid #27272a;
		background: #18181b;
		color: #e4e4e7;
		font-family: 'JetBrains Mono', ui-monospace, monospace;
		font-size: 0.74rem;
		padding: 4px 10px;
		border-radius: 6px;
		cursor: pointer;
	}

	.copy:hover {
		border-color: #3f3f46;
	}

	.copy.copied {
		border-color: #34d399;
		color: #34d399;
	}

	.cmd-wrap {
		display: flex;
		align-items: center;
		gap: 10px;
		padding: 13px 16px;
		overflow-x: auto;
	}

	.prompt {
		color: #f97316;
		font-family: 'JetBrains Mono', ui-monospace, monospace;
		font-size: 0.84rem;
		user-select: none;
	}

	.cmd {
		font-size: 0.82rem;
		color: #f4f4f5;
		white-space: nowrap;
	}

	/* Terminal */
	.terminal-wrap {
		padding-bottom: 44px;
	}

	.terminal {
		background: #0c0c0e;
		border: 1px solid #27272a;
		border-radius: 10px;
		overflow: hidden;
		box-shadow: 0 20px 50px rgba(0, 0, 0, 0.45);
	}

	.terminal-head {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 12px;
		padding: 10px 14px;
		border-bottom: 1px solid #1c1c20;
		background: #111113;
	}

	.modes {
		display: inline-flex;
		gap: 4px;
		border: 0;
		margin: 0;
		padding: 0;
	}

	.mode,
	.replay {
		appearance: none;
		border: 1px solid transparent;
		background: transparent;
		color: #71717a;
		font-family: 'JetBrains Mono', ui-monospace, monospace;
		font-size: 0.74rem;
		padding: 4px 8px;
		border-radius: 6px;
		cursor: pointer;
	}

	.mode:hover,
	.replay:hover {
		color: #e4e4e7;
	}

	.mode[aria-pressed='true'] {
		background: #18181b;
		border-color: #27272a;
		color: #f4f4f5;
	}

	.cursor {
		display: inline-block;
		width: 0.52em;
		height: 1.05em;
		vertical-align: text-bottom;
		background: #f97316;
		margin-left: 2px;
		animation: blink 0.9s steps(2, start) infinite;
	}

	.idle-cursor {
		background: #71717a;
	}

	@keyframes blink {
		0%,
		49% {
			opacity: 1;
		}
		50%,
		100% {
			opacity: 0;
		}
	}

	.screen {
		margin: 0;
		padding: 18px;
		font-size: 0.8rem;
		line-height: 1.7;
		min-height: 214px;
		overflow-x: auto;
		color: #e4e4e7;
	}

	@media (prefers-reduced-motion: reduce) {
		.cursor {
			animation: none;
		}
	}

	.rust {
		color: #f97316;
	}

	.dim {
		color: #a1a1aa;
	}

	.faint {
		color: #71717a;
	}

	.cyan {
		color: #2dd4bf;
	}

	.green {
		color: #34d399;
	}

	.strong {
		font-weight: 600;
		color: #fafafa;
	}

	/* Highlights */
	.highlights {
		display: grid;
		grid-template-columns: repeat(3, minmax(0, 1fr));
		gap: 28px;
		padding: 32px 0 40px;
		border-top: 1px solid #18181b;
	}

	.highlights h2 {
		margin: 0 0 6px;
		font-size: 0.92rem;
		font-weight: 600;
		letter-spacing: -0.01em;
		color: #fafafa;
	}

	.highlights p {
		margin: 0;
		font-size: 0.84rem;
		color: #71717a;
		line-height: 1.55;
	}

	.highlights code {
		font-size: 0.8rem;
		color: #a1a1aa;
	}

	/* Footer */
	.footer {
		display: flex;
		align-items: center;
		justify-content: space-between;
		flex-wrap: wrap;
		gap: 12px;
		padding: 22px 0 36px;
		border-top: 1px solid #18181b;
		font-size: 0.82rem;
		color: #71717a;
	}

	.footer-links {
		display: inline-flex;
		gap: 18px;
	}

	.footer-links a:hover {
		color: #e4e4e7;
	}

	@media (max-width: 640px) {
		.page {
			padding: 0 16px;
		}

		.hero {
			padding: 24px 0;
		}

		.highlights {
			grid-template-columns: minmax(0, 1fr);
			gap: 20px;
		}
	}
</style>
