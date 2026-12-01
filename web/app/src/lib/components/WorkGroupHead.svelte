<script lang="ts">
	// The heading of a group of an album's tracks (classical works, issue #56): the work's title
	// (a link to the work's page where works can be browsed), or the grouping when there is no
	// work, with the grouping beneath a work's title, the composer and the performance; then
	// Play work (or Play) and ⋯ with Play next and Add to queue, for exactly the group's tracks.
	import type { Placement } from '#lib/lms/commands';
	import { workLink, type TrackGroup } from '#lib/lms/works';
	import { controls } from '#lib/player/controls.svelte';
	import Icon from './Icon.svelte';
	import RowMenu from './RowMenu.svelte';

	let {
		group,
		headingId,
		linked = false,
		disabled = false,
		onplay,
	}: {
		group: TrackGroup;
		headingId: string;
		/** Works can be browsed here: the work's title leads to its page. */
		linked?: boolean;
		/** The server can't be used now (the actions say why). */
		disabled?: boolean;
		onplay: (how: Placement) => void;
	} = $props();

	const title = $derived(group.work ?? group.grouping ?? '');
	const href = $derived(linked && group.work !== null ? workLink(group.workId) : null);
	const sub = $derived(group.work !== null ? group.grouping : null);
	const about = $derived([group.composer, group.performance].filter((x): x is string => !!x));
	const play = $derived(group.work !== null ? 'Play work' : 'Play');
	const why = $derived(controls.why(disabled));
</script>

<header class="head" data-work-group-head>
	<div class="text">
		<h2 id={headingId} tabindex="-1">
			{#if href}<a {href} data-work-link>{title}</a>{:else}{title}{/if}
		</h2>
		{#if sub}<p class="grouping" data-grouping>{sub}</p>{/if}
		{#if about.length}<p class="about muted">{about.join(' · ')}</p>{/if}
	</div>
	<div class="actions">
		<button class="btn" onclick={() => onplay('play')} {disabled} {...why} aria-label={`${play}: ${title}`} data-group-play><Icon name="play" size={18} />{play}</button>
		<RowMenu
			label={`More options for ${title}`}
			actions={[
				{ label: 'Play next', icon: 'playnext', run: () => onplay('next'), disabled, why, id: 'group-next' },
				{ label: 'Add to queue', icon: 'plus', run: () => onplay('add'), disabled, why, id: 'group-add' },
			]}
			trigger={{ 'data-group-more': true }}
		/>
	</div>
</header>

<style>
	.head {
		display: flex;
		flex-wrap: wrap;
		align-items: flex-end;
		justify-content: space-between;
		gap: 0.5rem 1rem;
		padding: 0.5rem 0.6rem 0.4rem;
		border-bottom: 1px solid var(--line);
	}
	.text {
		min-width: 0;
		flex: 1 1 16rem;
	}
	h2 {
		margin: 0;
		font-size: 1.1rem;
		line-height: 1.3;
	}
	h2:focus {
		outline: none;
	}
	h2:focus-visible {
		outline: 2px solid var(--accent);
		outline-offset: 2px;
	}
	h2 a {
		display: inline-flex;
		align-items: center;
		min-height: 44px;
	}
	h2 a:hover {
		text-decoration: underline;
	}
	.grouping {
		margin: 0.1rem 0 0;
		font-weight: 600;
	}
	.about {
		margin: 0.15rem 0 0;
		font-size: 0.9rem;
	}
	.actions {
		display: flex;
		align-items: center;
		gap: 0.25rem;
	}
</style>
