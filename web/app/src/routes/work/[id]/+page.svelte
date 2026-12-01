<script lang="ts">
	// A work (classical works, issue #56): its title, its composer (to their page as composer)
	// and its recordings, a row per album and, where an album holds several, per performance.
	// A row opens the album with this work's group in view; Play, Play next and Add to queue act
	// on the recording's tracks, played by their ids (picked from the album's tracks: LMS gives a
	// work's tracks by work only for tracks that name no performance).
	import BackButton from '#lib/components/BackButton.svelte';
	import { useDetailTitle } from '#lib/title.svelte';
	import { page } from '$app/state';
	import { api, app } from '#lib/state/app.svelte';
	import { library } from '#lib/state/library.svelte';
	import { openRecording } from '#lib/state/works.svelte';
	import * as cmd from '#lib/lms/commands';
	import { roleLink } from '#lib/lms/credits';
	import { parseRecordings, parseWorks, recordingTracks, recordingsLabel, trackIds, type Recording, type Work } from '#lib/lms/works';
	import type { TitlesResult } from '#lib/lms/types';
	import { controls } from '#lib/player/controls.svelte';
	import Art from '#lib/components/Art.svelte';
	import Icon from '#lib/components/Icon.svelte';
	import RowMenu from '#lib/components/RowMenu.svelte';

	let work = $state<Work | null>(null);
	let recordings = $state<Recording[] | null>(null);
	let error = $state('');
	let message = $state('');

	const workId = $derived.by(() => {
		try {
			return cmd.id(page.params.id);
		} catch {
			return null;
		}
	});

	$effect(() => {
		const id = workId;
		const lib = library.id;
		void app.libraryVersion;
		work = null;
		recordings = null;
		error = '';
		message = '';
		if (id === null) {
			error = 'Not a work.';
			return;
		}
		let live = true;
		Promise.all([api.rpc<unknown>('', cmd.workById(id)), api.rpc<unknown>('', cmd.workRecordings(id, lib))]).then(
			([w, r]) => {
				if (!live) return;
				work = parseWorks(w).items.find((x) => x.id === id) ?? null;
				recordings = parseRecordings(r);
				if (!work) error = 'Work not found.';
			},
			(e) => live && (error = (e as Error).message),
		);
		return () => (live = false);
	});

	const composerHref = $derived(work?.composerId ? roleLink(work.composerId, 'COMPOSER') : null);
	const cover = $derived(work?.artwork ?? recordings?.find((r) => r.artwork)?.artwork ?? null);
	const off = $derived(!app.canQueue);
	const why = $derived(controls.why(off));

	/** What a recording row is called: its performers, or the album's title when LMS names none. */
	const performersOf = (r: Recording) => r.performers.map((p) => p.name).join(', ');
	const nameOf = (r: Recording) => performersOf(r) || r.album || 'Recording';

	/** Play, play next or add a recording: its tracks, picked from its album's. */
	async function place(r: Recording, how: cmd.Placement) {
		const id = workId;
		if (id === null || off) return;
		message = '';
		try {
			const t = await api.rpc<TitlesResult>('', cmd.albumTracks(r.albumId));
			const ids = trackIds(recordingTracks(t?.titles_loop ?? [], id, r.albumId, r.performance));
			if (!ids.length) {
				message = 'This recording’s tracks couldn’t be found.';
				return;
			}
			await app.queueTracks(ids, how);
		} catch (e) {
			message = `Couldn’t play the recording: ${(e as Error).message}`;
		}
	}
	useDetailTitle(() => work?.title ?? '');
</script>

<section class="page">
	<BackButton parent="/library" />
	{#if error}
		<p class="error">{error}</p>
	{:else if work && recordings}
		{@const wid = work.id}
		<header>
			<div class="cover"><Art path={cmd.coverPath(cover, 600)} alt="" label={work.title} rounded="var(--radius)" eager /></div>
			<div class="meta">
				<p class="kind muted">Work</p>
				<h1>{work.title}</h1>
				{#if work.composer}
					<p class="by">{#if composerHref}<a href={composerHref} aria-label={`${work.composer}, composer`} data-composer-link>{work.composer}</a>{:else}{work.composer}{/if}</p>
				{/if}
				<p class="muted">{recordingsLabel(recordings.length)}</p>
			</div>
		</header>
		{#if message}<p class="muted" role="alert">{message}</p>{/if}
		<h2>Recordings</h2>
		{#if recordings.length}
			<ul class="list" data-recordings>
				{#each recordings as r, i (`${r.albumId}|${r.performance ?? ''}|${i}`)}
					{@const name = nameOf(r)}
					{@const label = r.performance ? `${name} (${r.performance})` : name}
					<li data-recording={i}>
						<div class="row">
							<a class="main" href={cmd.link('album', r.albumId) ?? '#/library'} onclick={() => openRecording(r.albumId, wid, r.performance)} data-recording-link>
								<span class="thumb"><Art path={cmd.coverPath(r.artwork, 96)} alt="" label={r.album} /></span>
								<span class="text">
									<span class="name ellipsis">{name}</span>
									<span class="sub ellipsis muted">{[performersOf(r) ? r.album : '', r.year ? String(r.year) : ''].filter(Boolean).join(' · ')}</span>
									{#if r.performance}<span class="perf ellipsis" data-performance>{r.performance}</span>{/if}
								</span>
							</a>
							<button class="icon-btn" aria-label={`Play ${label}`} onclick={() => void place(r, 'play')} disabled={off} {...why} data-recording-play><Icon name="play" size={18} /></button>
							<RowMenu
								label={`More options for ${label}`}
								actions={[
									{ label: 'Play next', icon: 'playnext', run: () => void place(r, 'next'), disabled: off, why, id: 'recording-next' },
									{ label: 'Add to queue', icon: 'plus', run: () => void place(r, 'add'), disabled: off, why, id: 'recording-add' },
								]}
							/>
						</div>
					</li>
				{/each}
			</ul>
		{:else}
			<p class="muted">No recordings of this work in the library.</p>
		{/if}
	{:else}
		<p class="muted">Loading…</p>
	{/if}
</section>

<style>
	header {
		display: grid;
		grid-template-columns: minmax(120px, 220px) minmax(0, 1fr);
		gap: 1.75rem;
		align-items: end;
		margin-bottom: 1.5rem;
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
		font-size: clamp(1.5rem, 3vw, 2.4rem);
		margin: 0.2rem 0;
	}
	.by {
		font-weight: 600;
		font-size: 1.05rem;
	}
	.by a {
		display: inline-flex;
		align-items: center;
		min-height: 44px;
	}
	.by a:hover {
		text-decoration: underline;
	}
	h2 {
		font-size: 1rem;
		color: var(--fg-muted);
	}
	.list {
		list-style: none;
		margin: 0;
		padding: 0;
		display: grid;
		gap: 0.15rem;
	}
	li {
		border-radius: var(--radius-sm);
	}
	.row {
		display: flex;
		align-items: center;
		gap: 0.25rem;
		border-radius: var(--radius-sm);
	}
	.row:hover {
		background: var(--bg-sunken);
	}
	.main {
		flex: 1;
		min-width: 0;
		display: flex;
		align-items: center;
		gap: 0.8rem;
		padding: 0.4rem 0.5rem;
		min-height: 44px;
	}
	.thumb {
		width: 56px;
		flex: none;
	}
	.text {
		display: grid;
		min-width: 0;
	}
	.name {
		font-weight: 600;
	}
	.sub,
	.perf {
		font-size: 0.85rem;
	}
	.perf {
		justify-self: start;
		margin-top: 0.15rem;
		padding: 0 0.45rem;
		border: 1px solid var(--line);
		border-radius: 999px;
		font-weight: 600;
	}
	@media (max-width: 600px) {
		header {
			grid-template-columns: minmax(0, 1fr);
		}
		.cover {
			width: min(60vw, 240px);
			justify-self: center;
		}
	}
</style>
