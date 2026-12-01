<script lang="ts">
	// Now playing on phones and narrow windows (up to 840 px wide). One column the height of
	// the screen above the tab bar, which never scrolls: a slim top row (close and ⋮), the hero
	// (a pager of Cover, Lyrics and Track info, which takes whatever height is left, the cover
	// shrinking to fit), the title with its one rating toggle, artist · album and the quality
	// badge, the seek bar, the transport, a one-line Up next, and a row of three actions (Play
	// on, which also holds the volume; Lyrics; Queue). ⋮ holds This track (with the full
	// rating), Sleep timer, Visualiser and Car mode (Wave 3.5; a player's Alarms are its row in
	// Play on…). Lyrics and track info scroll inside their own page.
	import { app } from '#lib/state/app.svelte';
	import * as cmd from '#lib/lms/commands';
	import { duration, isRemote, textOf } from '#lib/lms/format';
	import { formatLeft, sleepLeft } from '#lib/lms/sleep';
	import { device } from '#lib/player/device.svelte';
	import { amber, qualityNow } from '#lib/player/quality-now.svelte';
	import { controls } from '#lib/player/controls.svelte';
	import { now } from '#lib/player/now.svelte';
	import { offlinePlayer } from '#lib/offline/index.svelte';
	import { isThisDevice } from '#lib/player/outputs';
	import { nowPlaying } from '#lib/nowplaying/store.svelte';
	import { STYLES, STYLE_LABELS, type VisualStyle } from '#lib/visual/draw';
	import { GLOW_REST, type GlowStyle } from '#lib/visual/glow';
	import { lyrics } from '#lib/state/lyrics';
	import { reducedMotion } from '#lib/theme/motion';
	import { back } from '#lib/nav';
	import { fade } from 'svelte/transition';
	import Ambient from './Ambient.svelte';
	import Art from './Art.svelte';
	import ContextMenu from './ContextMenu.svelte';
	import DeviceWait from './DeviceWait.svelte';
	import GlowHalo from './GlowHalo.svelte';
	import Icon from './Icon.svelte';
	import LyricsLines from './LyricsLines.svelte';
	import NowPlayingInfo from './NowPlayingInfo.svelte';
	import NowPlayingPager from './NowPlayingPager.svelte';
	import PlayerSwitcher from './PlayerSwitcher.svelte';
	import QueuePeek from './QueuePeek.svelte';
	import RatingControl from './RatingControl.svelte';
	import SeekBar from './SeekBar.svelte';
	import Sheet from './Sheet.svelte';
	import Snackbar from './Snackbar.svelte';
	import ShuffleButton from './ShuffleButton.svelte';
	import SignalPath from './SignalPath.svelte';
	import SleepSheet from './SleepSheet.svelte';
	import UpNext from './UpNext.svelte';
	import Visualiser from './Visualiser.svelte';
	import { workCredits, workLink } from '#lib/lms/works';
	import { works } from '#lib/state/works.svelte';

	let { reduce = false }: { reduce?: boolean } = $props();

	// --- what is playing: the selected player, or this device's downloads (Wave 3.5: one Now
	// playing; LMS-only controls are left out for downloads) ---------------------------------------
	const downloads = $derived(now.downloads);
	const track = $derived(now.track);
	const total = $derived(now.duration);
	let seeking = $state<number | null>(null);
	const shown = $derived(seeking ?? now.elapsed);
	const title = $derived(textOf(track?.title ?? (downloads ? '' : app.now?.current_title)));
	const artist = $derived(textOf(track?.artist));
	const album = $derived(textOf(track?.album));
	const artistHref = $derived(cmd.link('artist', track?.artist_id));
	const albumHref = $derived(cmd.link('album', track?.album_id));
	// A track of a work (classical works, issue #56): the work on a line above the title (the
	// movement), and the composer and performers in place of LMS's artist (which can be the
	// composer), then the album.
	const credits = $derived(workCredits(track));
	$effect(() => works.check());
	const workHref = $derived(credits && works.available ? workLink(credits.workId) : null);
	const who = $derived(credits ? [credits.composer, credits.performers.join(', ')].filter(Boolean).join(' · ') : artist);
	const repeat = $derived(Number(app.now?.['playlist repeat'] ?? 0));
	/** Which controls work now (all of them while the server is in reach). */
	const g = $derived(controls.gates);
	// The badge states the weakest link, then what is heard ("Transcoded · Opus 160"): the
	// shared model's, from the file, the gateway's stream message and the decoder.
	const diagram = $derived(qualityNow.diagram);
	const badge = $derived(diagram.badge);
	const sleepIn = $derived(downloads ? null : sleepLeft(app.now));
	const coverOf = (size: number) => cmd.trackCover(track, size);
	/** Art and title cross-fade between tracks (not under "reduce motion"). */
	const trackKey = $derived(`${track?.id ?? ''}|${title}`);
	const swap = { duration: reducedMotion() ? 0 : 350 };
	/** A library track (not a stream): it has lyrics, a rating and a track menu. */
	const libraryId = $derived(typeof track?.id === 'number' && track.id > 0 && !isRemote(track.remote) ? track.id : null);
	$effect(() => {
		void lyrics.load(libraryId);
	});
	/** The rating and the track's LMS menu: the selected player's library tracks only. */
	const rateable = $derived(!downloads && libraryId !== null);

	// --- the player -------------------------------------------------------------------------------
	/** This browser is the player (the visualiser needs its audio). */
	const local = $derived(!downloads && !!app.current && isThisDevice(app.playerId) && (device.state === 'connected' || device.state === 'reconnecting'));
	/** The player in use, named on the Play on button (the state; "Play on" is the action). */
	const playerName = $derived(!app.current ? 'Play on' : isThisDevice(app.playerId) ? 'This device' : app.nameOf(app.playerId) || 'Another player');
	let playOn = $state(false);

	// --- the pager ----------------------------------------------------------------------------------
	const page = $derived(nowPlaying.layout);

	// --- the visualiser ---------------------------------------------------------------------------
	const visualising = $derived(local && nowPlaying.visualiser && !reduce && page === 'art');
	/** Glow: a halo in the cover's colours behind it (still, at rest, under reduced motion). */
	const glowing = $derived(local && nowPlaying.visualiser && nowPlaying.style === 'glow' && page === 'art');
	let section = $state<HTMLElement>();
	function onglow(g: GlowStyle) {
		const s = section?.style;
		if (!s) return;
		s.setProperty('--glow-radius', g.radius.toFixed(3));
		s.setProperty('--glow-opacity', g.opacity.toFixed(3));
		s.setProperty('--glow-cover', g.cover.toFixed(4));
	}
	$effect(() => {
		if (!visualising || nowPlaying.style !== 'glow') onglow(GLOW_REST);
	});

	/** A word that shows for a moment (the style's name), and is read out: the one snackbar. */
	let toast = $state('');
	function say(text: string) {
		toast = text;
	}

	function chooseStyle(s: VisualStyle) {
		closeSheet();
		nowPlaying.setStyle(s);
		nowPlaying.setVisualiser(true);
		if (page !== 'art') nowPlaying.setLayout('art');
		say(STYLE_LABELS[s]);
	}
	/** A swipe across the visualiser. */
	function swipeStyle(s: VisualStyle) {
		nowPlaying.setStyle(s);
		say(STYLE_LABELS[s]);
	}
	function switchOff() {
		closeSheet();
		nowPlaying.setVisualiser(false);
		say('Visualiser off');
	}

	// --- sheets -------------------------------------------------------------------------------------
	type SheetKind = 'more' | 'sleep' | 'path' | 'queue' | 'styles' | 'track';
	let sheet = $state<SheetKind | null>(null);
	/** Where focus goes back to when the sheet closes. */
	let returnTo: HTMLElement | null = null;
	function openSheet(kind: SheetKind, from?: Element | null) {
		const el = from ?? document.activeElement;
		// From inside another sheet (⋮ › Signal path): back to what opened that one.
		if (!sheet || !returnTo) returnTo = el instanceof HTMLElement && el !== document.body ? el : null;
		sheet = kind;
	}
	function closeSheet() {
		sheet = null;
		const el = returnTo;
		returnTo = null;
		queueMicrotask(() => {
			const a = document.activeElement;
			if ((!a || a === document.body || !a.isConnected) && el?.isConnected) el.focus();
		});
	}
	const moreButton = () => section?.querySelector('[data-np-more]') ?? null;
	/** Lyrics: the pager's lyrics page, or back to the cover. */
	function toggleLyrics() {
		nowPlaying.setLayout(page === 'lyrics' ? 'art' : 'lyrics');
	}
</script>

<section class="np np-phone" bind:this={section} data-np-phone data-layout={page}>
	<Ambient path={coverOf(120)} />

	<header class="top">
		<button class="icon-btn" aria-label="Close Now playing" title="Close Now playing" onclick={() => void back('/home')} data-np-close><Icon name="chevron" size={24} /></button>
		<span></span>
		<button class="icon-btn" aria-label="More options" aria-haspopup="dialog" onclick={() => openSheet('more')} data-np-more><Icon name="more" size={24} /></button>
	</header>

	<div class="hero">
		<NowPlayingPager page={page} onpage={(p) => nowPlaying.setLayout(p)} onpeek={() => (app.current || downloads) && openSheet('queue')} still={reduce}>
			{#snippet cover()}
				<div class="stage">
					<div class="art-box" class:glowing>
						{#if glowing}<GlowHalo path={coverOf(120)} playing={app.playing} still={reduce} />{/if}
						{#key trackKey}
							<div class="cover" in:fade={swap}>
								<Art path={coverOf(800)} local={now.localCover} alt={title ? `Cover of ${album}` : ''} label={title} rounded="var(--radius)" eager />
							</div>
						{/key}
						{#if visualising}
							{#if nowPlaying.style === 'glow'}
								<Visualiser style="glow" {onglow} />
							{:else}
								<div class="vis-over"><Visualiser style={nowPlaying.style} onstyle={swipeStyle} /></div>
							{/if}
						{/if}
					</div>
				</div>
			{/snippet}
			{#snippet lyrics()}
				<div class="scroll" data-lyrics-pane><LyricsLines compact /></div>
			{/snippet}
			{#snippet info()}
				<div class="scroll"><NowPlayingInfo compact /></div>
			{/snippet}
		</NowPlayingPager>
		<div class="np-toast" data-np-toast><Snackbar message={toast} ondismiss={() => (toast = '')} timeout={1400} /></div>
	</div>

	<div class="meta">
		{#if !downloads && !app.current && app.playerId && app.playerId === app.deviceMac}
			<DeviceWait />
		{:else if !downloads && !app.current}
			<h1 class="title">No player chosen</h1>
			<p class="sub"><button class="btn primary choose" onclick={() => (playOn = true)} data-choose-player>Choose a player</button></p>
		{:else if !track && !app.now?.current_title}
			<h1 class="title">Nothing playing</h1>
			<p class="sub muted">Pick an album to start. <a class="link" href="#/library">Go to Library</a></p>
		{:else}
			{#if credits}
				<p class="work" data-np-work>{#if workHref}<a href={workHref}>{credits.work}</a>{:else}{credits.work}{/if}</p>
			{/if}
			<div class="title-row">
				{#key trackKey}<h1 class="title" in:fade={swap} title={title}>{title}</h1>{/key}
				{#if rateable && libraryId !== null}<div class="rating"><RatingControl track={libraryId} size={22} toggle /></div>{/if}
			</div>
			<div class="sub">
				<span class="who muted">
					{#if credits}<span data-np-credits>{who}</span>{:else if artistHref}<a href={artistHref}>{artist}</a>{:else}{artist}{/if}{#if who && album}{' · '}{/if}{#if albumHref}<a href={albumHref}>{album}</a>{:else}{album}{/if}
				</span>
				{#if badge}
					<button class="badge" class:hires={badge.verdict === 'hi_res'} class:amber={amber(diagram)} onclick={() => openSheet('path')} aria-haspopup="dialog" aria-label={`${badge.text}. Show the signal path`} data-quality-badge data-verdict={badge.verdict}>{badge.text}</button>
				{/if}
				{#if sleepIn !== null}
					<!-- The timer's state (set it, or turn it off, in ⋮ › Sleep timer). -->
					<span class="sleep-left" role="img" aria-label={`Sleep timer: stops in ${formatLeft(sleepIn)}`} data-sleep-left><Icon name="moon" size={14} /><span aria-hidden="true">{formatLeft(sleepIn)}</span></span>
				{/if}
			</div>
		{/if}
	</div>

	<div class="seek">
		<SeekBar
			trackId={downloads ? null : libraryId}
			value={shown}
			{total}
			disabled={!total || (!downloads && app.now?.can_seek === 0) || !g.seek}
			oninput={(v) => (seeking = v)}
			onchange={async (v) => {
				await controls.seek(v);
				seeking = null;
			}}
		/>
		<div class="times muted"><span>{duration(shown)}</span><span>-{duration(Math.max(0, total - shown))}</span></div>
	</div>

	<div class="transport">
		<ShuffleButton value={app.now?.['playlist shuffle']} onchange={(m) => app.send(cmd.shuffle(m))} disabled={!g.other} />
		<button class="icon-btn big" aria-label="Previous" onclick={() => controls.previous()} disabled={!g.previous} {...controls.why(!g.previous)}><Icon name="prev" size={30} /></button>
		<button class="icon-btn play" aria-label={controls.playing ? 'Pause' : 'Play'} onclick={() => controls.toggle()} disabled={!g.playPause} {...controls.why(!g.playPause)}>
			<Icon name={controls.playing ? 'pause' : 'play'} size={34} />
		</button>
		<button class="icon-btn big" aria-label="Next" onclick={() => controls.next()} disabled={!g.next} {...controls.why(!g.next)}><Icon name="next" size={30} /></button>
		<button
			class="icon-btn"
			class:on={repeat > 0}
			aria-pressed={repeat > 0}
			aria-label={repeat === 1 ? 'Repeat: this track' : repeat === 2 ? 'Repeat: all' : 'Repeat: off'}
			onclick={() => app.send(cmd.repeat(((repeat + 1) % 3) as 0 | 1 | 2))}
			disabled={!g.other}
		>
			<Icon name="repeat" />{#if repeat === 1}<span class="one">1</span>{/if}
		</button>
	</div>

	<div class="next"><UpNext onopen={() => (app.current || downloads) && openSheet('queue')} /></div>

	<nav class="actions" aria-label="Now playing actions">
		<button
			class="np-act"
			class:remote={app.remote}
			aria-haspopup="dialog"
			aria-expanded={playOn}
			aria-label={app.remote ? `Play on… (now ${app.nameOf(app.playerId) || 'another player'})` : 'Play on…'}
			onclick={() => (playOn = !playOn)}
			data-play-on
		><Icon name="output" size={24} /><span class="np-act-label">{playerName}</span></button>
		<button
			class="np-act"
			class:set={page === 'lyrics'}
			aria-pressed={page === 'lyrics'}
			aria-label="Lyrics"
			onclick={toggleLyrics}
			data-lyrics-button
		><Icon name="lyrics" size={24} /><span class="np-act-label">Lyrics</span></button>
		<button class="np-act" onclick={() => openSheet('queue')} aria-haspopup="dialog" aria-label="Queue" disabled={!app.current && !downloads} data-queue-peek><Icon name="queue" size={24} /><span class="np-act-label">Queue</span></button>
		{#if playOn}<div class="pop"><PlayerSwitcher onclose={() => (playOn = false)} volume /></div>{/if}
	</nav>

	{#if sheet === 'more'}
		<Sheet title="More" onclose={closeSheet}>
			<div class="rows" data-more-sheet>
				{#if downloads}
					<!-- The downloads engine's own: end its queue (the selected player is untouched). -->
					<button class="row" onclick={() => (closeSheet(), offlinePlayer.stop())} data-stop-downloads><Icon name="stop" /><span>Stop playing downloads<small>Back to {app.current ? app.nameOf(app.playerId) || 'the player' : 'your players'}</small></span></button>
				{/if}
				{#if rateable}
					<!-- LMS's own menu for the track: it needs the server (the rest here works without). -->
					<button class="row" onclick={() => openSheet('track', moreButton())} {...controls.needsServer()} data-track-menu><Icon name="note" /><span>This track<small>Your rating, credits, add to a playlist and more</small></span></button>
				{/if}
				{#if !downloads}
					<button class="row" onclick={() => openSheet('sleep', moreButton())} disabled={!app.current || !g.other} data-sleep-button>
						<Icon name="moon" /><span>Sleep timer<small>{sleepIn !== null ? `Stops in ${formatLeft(sleepIn)}` : 'Off'}</small></span>
					</button>
				{/if}
				{#if local}
					<button class="row" onclick={() => openSheet('styles', moreButton())} disabled={reduce} data-visualiser-style-row>
						<Icon name="visualiser" /><span>Visualiser<small>{reduce ? 'Off while your device asks for reduced motion' : nowPlaying.visualiser ? STYLE_LABELS[nowPlaying.style] : 'Off'}</small></span>
					</button>
				{/if}
				{#if app.current && !downloads}
					<a class="row" href="#/car" data-car-link><Icon name="car" /><span>Car mode<small>Big buttons for driving</small></span></a>
				{/if}
			</div>
		</Sheet>
	{:else if sheet === 'styles'}
		<Sheet title="Visualiser" onclose={closeSheet}>
			<div class="rows" role="group" aria-label="Visualiser style" data-style-sheet>
				{#each STYLES as s (s)}
					<button class="row" aria-pressed={nowPlaying.visualiser && nowPlaying.style === s} onclick={() => chooseStyle(s)} data-style-choice={s}>
						<span class="tick" aria-hidden="true">{nowPlaying.visualiser && nowPlaying.style === s ? '✓' : ''}</span><span>{STYLE_LABELS[s]}</span>
					</button>
				{/each}
				{#if nowPlaying.visualiser}
					<button class="row" onclick={switchOff} data-style-off><span class="tick" aria-hidden="true"></span><span>Switch off</span></button>
				{/if}
			</div>
		</Sheet>
	{:else if sheet === 'sleep'}
		<SleepSheet onclose={closeSheet} />
	{:else if sheet === 'path'}
		<SignalPath onclose={closeSheet} />
	{:else if sheet === 'queue'}
		<QueuePeek onclose={closeSheet} />
	{:else if sheet === 'track' && rateable && libraryId !== null}
		<ContextMenu kind="track" id={libraryId} {title} onclose={closeSheet} />
	{/if}
</section>

<style>
	/* The column fills the content area above the tab bar (the layout makes that area exactly
	   the visible height, 100dvh) and never scrolls: only the hero can shrink. */
	.np-phone {
		flex: 1 1 0;
		min-height: 0;
		width: 100%;
		max-width: 560px;
		margin-inline: auto;
		display: flex;
		flex-direction: column;
		gap: 4px;
		overflow: hidden;
		padding: max(4px, env(safe-area-inset-top)) 16px 6px;
		box-sizing: border-box;
	}
	.top {
		flex: none;
		height: 48px;
		display: grid;
		grid-template-columns: 48px minmax(0, 1fr) 48px;
		align-items: center;
	}
	.top .icon-btn {
		width: 48px;
		height: 48px;
	}
	/* "Play on…": a sheet across the bottom of the screen, above the tab bar. */
	.pop {
		position: fixed;
		left: 0.5rem;
		right: 0.5rem;
		bottom: calc(var(--tabs-h) + 0.5rem);
		z-index: 30;
		display: grid;
		justify-items: stretch;
	}
	.pop :global(.sheet) {
		width: auto;
		max-height: min(75vh, 640px);
	}

	/* The hero takes the height that is left; the cover is square, as big as fits. */
	.hero {
		position: relative;
		flex: 1 1 0;
		min-height: 0;
		display: flex;
		flex-direction: column;
	}
	.stage {
		flex: 1 1 0;
		min-height: 0;
		width: 100%;
		display: grid;
		place-items: center;
		container-type: size;
	}
	.art-box {
		position: relative;
		width: min(100cqw, 100cqh);
		aspect-ratio: 1;
		border-radius: var(--radius);
		box-shadow: 0 24px 48px -24px rgb(0 0 0 / 50%);
	}
	.cover {
		position: relative;
		z-index: 1;
		border-radius: var(--radius);
	}
	.glowing {
		box-shadow: none;
	}
	.glowing .cover {
		transform: scale(var(--glow-cover, 1));
		box-shadow: 0 24px 48px -24px rgb(0 0 0 / 50%);
	}
	@media (prefers-reduced-motion: reduce) {
		.glowing .cover {
			transform: none;
		}
	}
	/* The visualiser draws over the cover. */
	.vis-over {
		position: absolute;
		inset: 0;
		z-index: 2;
	}
	.scroll {
		flex: 1 1 0;
		min-height: 0;
		overflow-y: auto;
		overscroll-behavior: contain;
		touch-action: pan-y pinch-zoom;
	}
	.meta {
		flex: none;
		min-height: 68px;
		display: grid;
		align-content: center;
		min-width: 0;
	}
	/* A work's title, above the movement playing (classical works). */
	.work {
		margin: 0;
		height: 20px;
		font-size: 0.85rem;
		font-weight: 600;
		line-height: 20px;
		color: var(--accent);
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	.title-row {
		display: flex;
		align-items: center;
		gap: 8px;
		min-width: 0;
		height: 44px;
	}
	.title {
		flex: 1 1 auto;
		min-width: 0;
		margin: 0;
		font-size: 1.35rem;
		line-height: 1.2;
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	.rating {
		flex: none;
		margin-right: -6px;
	}
	.sub {
		display: flex;
		align-items: center;
		gap: 8px;
		min-width: 0;
		height: 24px;
		margin: 0;
		font-size: 0.92rem;
	}
	p.sub {
		display: block;
		height: auto;
	}
	.who {
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.who a:hover,
	.link {
		text-decoration: underline;
	}
	.badge {
		position: relative;
		flex: none;
		display: inline-flex;
		align-items: center;
		height: 24px;
		padding: 0 0.5rem;
		border: 1px solid var(--line);
		border-radius: 6px;
		background: color-mix(in srgb, var(--bg-raised) 50%, transparent);
		color: var(--fg);
		font-family: var(--mono);
		font-size: 0.7rem;
		cursor: pointer;
	}
	/* A 44 px tall target, beyond the line's height. */
	.badge::after {
		content: '';
		position: absolute;
		inset: -10px -4px;
	}
	.badge.hires {
		border-color: var(--accent);
	}
	.badge.amber {
		border-color: var(--amber);
		background: var(--amber-soft);
		color: var(--amber-fg);
	}
	.sleep-left {
		flex: none;
		display: inline-flex;
		align-items: center;
		gap: 3px;
		color: var(--accent);
		font-size: 0.8rem;
		font-variant-numeric: tabular-nums;
	}

	.seek {
		flex: none;
		min-height: 56px;
	}
	.times {
		display: flex;
		justify-content: space-between;
		height: 16px;
		font-size: 0.75rem;
		line-height: 16px;
		font-family: var(--mono);
		font-variant-numeric: tabular-nums;
	}

	.transport {
		flex: none;
		height: 76px;
		display: grid;
		grid-template-columns: repeat(5, minmax(0, 1fr));
		align-items: center;
		justify-items: center;
	}
	.transport .icon-btn {
		width: 48px;
		height: 48px;
	}
	.transport .big {
		width: 52px;
		height: 52px;
	}
	.transport .play {
		width: 68px;
		height: 68px;
		background: var(--accent);
		color: var(--accent-fg);
		box-shadow: var(--shadow);
	}
	.transport .play:hover {
		background: var(--accent);
		filter: brightness(1.07);
	}
	.on {
		position: relative;
		color: var(--accent);
	}
	.one {
		position: absolute;
		right: 8px;
		bottom: 8px;
		font-size: 0.6rem;
		font-weight: 800;
	}

	.next {
		flex: none;
		max-height: 56px;
	}
	.next :global(.upnext) {
		max-width: none;
		margin-top: 0;
	}

	.np-act.remote {
		color: var(--accent);
	}
	.choose {
		margin-top: 0.25rem;
	}
	.actions {
		flex: none;
		min-height: 56px;
		display: grid;
		grid-auto-flow: column;
		grid-auto-columns: minmax(0, 1fr);
		align-items: center;
	}

	.rows {
		display: grid;
		gap: 2px;
	}
	.row {
		display: flex;
		align-items: center;
		gap: 14px;
		width: 100%;
		min-height: 52px;
		padding: 8px 6px;
		border: 0;
		border-radius: var(--radius-sm);
		background: transparent;
		color: var(--fg);
		font: inherit;
		text-align: left;
		cursor: pointer;
	}
	.row:hover {
		background: var(--bg-sunken);
	}
	.row:disabled {
		opacity: 0.45;
		cursor: default;
		background: transparent;
	}
	.row :global(svg) {
		flex: none;
		color: var(--fg-muted);
	}
	.row small {
		display: block;
		color: var(--fg-muted);
		font-size: 0.82rem;
	}
	.tick {
		width: 1.2em;
		color: var(--accent);
		font-weight: 700;
	}

	/* Shorter screens: Up next gives its room to the cover. */
	@media (max-height: 600px) {
		.next {
			display: none;
		}
	}
	/* Very short (a phone on its side): the column scrolls inside itself rather than squash
	   the controls, with the cover kept a usable size. */
	@media (max-height: 460px) {
		.np-phone {
			overflow-y: auto;
		}
		.hero {
			flex: none;
			height: 220px;
		}
	}
</style>
