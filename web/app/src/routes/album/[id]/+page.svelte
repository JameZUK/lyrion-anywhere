<script lang="ts">
	import BackButton from '#lib/components/BackButton.svelte';
	import { useDetailTitle } from '#lib/title.svelte';
	import { page } from '$app/state';
	import { api, app } from '#lib/state/app.svelte';
	import * as cmd from '#lib/lms/commands';
	import { duration, isRemote, textOf } from '#lib/lms/format';
	import type { Album, AlbumsResult, TitlesResult, Track } from '#lib/lms/types';
	import Art from '#lib/components/Art.svelte';
	import TrackList from '#lib/components/TrackList.svelte';
	import ContextMenu from '#lib/components/ContextMenu.svelte';
	import InfoText from '#lib/components/InfoText.svelte';
	import { sanitiseAlbumInfo } from '#lib/info/info';
	import type { TrackBadge } from '#lib/components/track-badge';
	import DownloadBar from '#lib/components/DownloadBar.svelte';
	import PageActions from '#lib/components/PageActions.svelte';
	import WorkGroupHead from '#lib/components/WorkGroupHead.svelte';
	import { downloads, offlinePlayer } from '#lib/offline/index.svelte';
	import { groupHolds, trackIds, workGroups, type TrackGroup } from '#lib/lms/works';
	import { recordingToShow, works } from '#lib/state/works.svelte';
	import { tick } from 'svelte';

	let ctx = $state<{ kind: cmd.InfoKind; id: number; title: string } | null>(null);
	let dl = $state<ReturnType<typeof DownloadBar>>();

	let album = $state<Album | null>(null);
	let tracks = $state<Track[]>([]);
	let error = $state('');

	const albumId = $derived.by(() => {
		try {
			return cmd.id(page.params.id);
		} catch {
			return null;
		}
	});

	$effect(() => {
		const id = albumId;
		album = null;
		tracks = [];
		error = '';
		if (id === null) {
			error = 'Not an album.';
			return;
		}
		let live = true;
		Promise.all([api.rpc<AlbumsResult>('', cmd.albumById(id)), api.rpc<TitlesResult>('', cmd.albumTracks(id))]).then(
			([a, t]) => {
				if (!live) return;
				album = a.albums_loop?.[0] ?? null;
				tracks = t.titles_loop ?? [];
				if (!album) error = 'Album not found.';
			},
			(e) => live && (error = (e as Error).message),
		);
		return () => (live = false);
	});

	// The album's review (Music & Artist Information plugin, through the gateway): loaded
	// lazily; none, or a failure, is simply not shown.
	let review = $state<string | null>(null);
	$effect(() => {
		const id = albumId;
		review = null;
		if (id === null) return;
		let live = true;
		api.info?.('album', id).then(
			(v) => live && (review = sanitiseAlbumInfo(v).review),
			() => {},
		);
		return () => (live = false);
	});

	const artistHref = $derived(cmd.link('artist', album?.artist_id));
	const totalTime = $derived(tracks.reduce((s, t) => s + (Number(t.duration) || 0), 0));
	const many = $derived(new Set(tracks.map((t) => t.artist)).size > 1);

	// Classical works (issue #56): the tracks in groups under their work (or grouping), in
	// LMS's order; an album with neither has no groups and shows as it always did. Work titles
	// lead to the work's page only where works can be browsed.
	const groups = $derived(workGroups(tracks));
	$effect(() => works.check());
	const groupTracks = (g: TrackGroup) => tracks.slice(g.start, g.start + g.count);
	const playGroup = (g: TrackGroup, how: cmd.Placement) => void app.queueTracks(trackIds(groupTracks(g)), how);
	let groupsEl = $state<HTMLElement>();
	// Opened from a work's recordings: bring that work's group (in that performance) into view.
	$effect(() => {
		const id = albumId;
		const list = groups;
		if (id === null || !list.length) return;
		const want = recordingToShow(id);
		if (!want) return;
		const at = list.findIndex((g) => groupHolds(g, want.work, want.performance));
		if (at < 0) return;
		void tick().then(() => {
			const head = groupsEl?.querySelector<HTMLElement>(`[data-work-group="${at}"] h2`);
			head?.scrollIntoView?.({ block: 'start' });
			head?.focus({ preventScroll: true });
		});
	});

	// Downloads (SPEC §8): library tracks only (never radio or streamed ones).
	const downloadable = $derived(tracks.filter((t) => typeof t.id === 'number' && !isRemote(t.remote)));
	const requests = $derived(
		albumId === null ? [] : downloadable.map((t) => ({ id: t.id, albumId, duration: t.duration, filesize: t.filesize })),
	);
	let trackMsg = $state('');

	/** A single track: download it on its own, or remove it (unless a playlist needs it). */
	function trackDownload(t: Track): string | undefined {
		if (typeof t.id !== 'number' || isRemote(t.remote)) return undefined;
		if (downloads.savedById(t.id)) return 'Remove download';
		const it = downloads.item(t.id);
		if (it && it.status !== 'done' && it.status !== 'failed') return undefined;
		return downloads.online ? 'Download' : undefined;
	}
	async function toggleTrack(t: Track) {
		trackMsg = '';
		const s = downloads.savedById(t.id);
		if (s) {
			const r = await downloads.removeTracks([s.key]);
			offlinePlayer.forget(r.removed);
			if (r.kept) trackMsg = 'This track stays: a downloaded playlist still needs it.';
			return;
		}
		const r = await downloads.request([{ id: t.id, albumId, duration: t.duration, filesize: t.filesize }], { ref: 'track' });
		trackMsg = r.refused ?? '';
	}
	/** One mark per meaning (Wave 3.5): downloaded, downloading, or failed. Waiting, held for
	 *  Wi-Fi and paused have no mark on the row: the header's line and the Downloads page say so. */
	function badge(t: Track): TrackBadge | undefined {
		if (downloads.savedById(t.id)) return { kind: 'done', label: 'Downloaded' };
		const it = typeof t.id === 'number' ? downloads.item(t.id) : undefined;
		if (!it) return undefined;
		if (it.status === 'failed') return { kind: 'failed', label: it.message || 'Download failed' };
		if (it.status === 'active' && !downloads.isHeld(it)) return { kind: 'busy', label: it.total ? `Downloading ${Math.round((100 * it.received) / it.total)}%` : 'Downloading' };
		return undefined;
	}
	useDetailTitle(() => textOf(album?.album));
</script>

<section class="page">
	<BackButton parent="/library" />
	{#if error}
		<p class="error">{error}</p>
	{:else if album && albumId !== null}
		{@const id = albumId}
		<header>
			<div class="cover"><Art path={cmd.coverPath(album.artwork_track_id, 600)} alt="" label={textOf(album.album)} rounded="var(--radius)" eager /></div>
			<div class="meta">
				<p class="kind muted">Album</p>
				<h1>{textOf(album.album)}</h1>
				<p class="by">
					{#if artistHref}<a href={artistHref}>{textOf(album.artist)}</a>{:else}{textOf(album.artist)}{/if}
				</p>
				<p class="muted">{[textOf(album.year), `${tracks.length} tracks`, duration(totalTime)].filter(Boolean).join(' · ')}</p>
				<!-- Play, Shuffle, Download and ⋯ (Play next, Add to queue, Download as…, More…, Remove download). -->
				<PageActions sel={{ album: id }} title={textOf(album.album)} onmore={() => (ctx = { kind: 'album', id, title: textOf(album?.album) })} extra={dl?.actions() ?? []}>
					{#snippet download()}<DownloadBar bind:this={dl} tracks={requests} ref={`album:${id}`} name={textOf(album?.album)} onremoved={(keys) => offlinePlayer.forget(keys)} />{/snippet}
				</PageActions>
				{#if trackMsg}<p class="small muted" role="alert">{trackMsg}</p>{/if}
			</div>
		</header>
		{#if review}
			<div class="review"><InfoText heading="Review" text={review} /></div>
		{/if}
		{#snippet list(part: Track[], from: number, artists: boolean)}
			<TrackList
				tracks={part}
				showArtist={artists}
				disabled={!app.canQueue}
				onplay={(_t, i) => app.queueUp({ album: id }, 'play', from + i)}
				onnext={(t) => t.id && app.queueUp({ track: t.id }, 'next')}
				onadd={(t) => t.id && app.queueUp({ track: t.id }, 'add')}
				onmore={(t) => t.id && (ctx = { kind: 'track', id: t.id, title: textOf(t.title) })}
				{badge}
				download={trackDownload}
				ondownload={toggleTrack}
			/>
		{/snippet}
		{#if groups.length}
			<!-- In groups under their work or grouping (each with its own Play, Play next and Add to
			     queue); tracks of neither stay as they were. A track still plays from its place in
			     the album. Under a heading the composer is named there: LMS's per-track artist can
			     be the composer, so it isn't repeated on the rows. -->
			<div class="groups" bind:this={groupsEl} data-work-groups>
				{#each groups as g, gi (gi)}
					{#if g.work !== null || g.grouping !== null}
						<section class="group" aria-labelledby={`work-group-${gi}`} data-work-group={gi}>
							<WorkGroupHead group={g} headingId={`work-group-${gi}`} linked={works.available} disabled={!app.canQueue} onplay={(how) => playGroup(g, how)} />
							{@render list(groupTracks(g), g.start, false)}
						</section>
					{:else}
						<div class="plain" data-plain-run={gi}>{@render list(groupTracks(g), g.start, many)}</div>
					{/if}
				{/each}
			</div>
		{:else}
			{@render list(tracks, 0, many)}
		{/if}
	{:else}
		<p class="muted">Loading…</p>
	{/if}
</section>

{#if ctx}<ContextMenu kind={ctx.kind} id={ctx.id} title={ctx.title} onclose={() => (ctx = null)} />{/if}

<style>
	header {
		display: grid;
		grid-template-columns: minmax(140px, 260px) minmax(0, 1fr);
		gap: 1.75rem;
		align-items: end;
		margin-bottom: 1.75rem;
	}
	.cover {
		box-shadow: var(--shadow);
		border-radius: var(--radius);
	}
	.meta p {
		margin: 0.2rem 0;
	}
	.kind {
		text-transform: uppercase;
		letter-spacing: 0.08em;
		font-size: 0.75rem;
		font-weight: 650;
	}
	h1 {
		font-size: clamp(1.6rem, 3vw, 2.6rem);
		margin: 0.2rem 0;
	}
	.by {
		font-weight: 600;
		font-size: 1.05rem;
	}
	.by a:hover {
		text-decoration: underline;
	}
	.review {
		margin-top: -0.5rem;
	}
	.groups {
		display: grid;
		gap: 1.25rem;
	}
	.small {
		font-size: 0.85rem;
		flex-basis: 100%;
		margin: 0;
	}
	@media (max-width: 600px) {
		header {
			grid-template-columns: minmax(0, 1fr);
		}
		.cover {
			width: min(70vw, 280px);
			justify-self: center;
		}
	}
</style>
