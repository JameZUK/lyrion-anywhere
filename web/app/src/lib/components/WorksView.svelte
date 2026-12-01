<script lang="ts">
	// Works (classical works, issue #56; a section of Library, shown only where works can be
	// browsed): every work, in LMS's order (by composer, then title) with the composer as a
	// heading, found by a search within works and paged as it scrolls, like the other lists.
	import { untrack } from 'svelte';
	import { api, app } from '#lib/state/app.svelte';
	import { library } from '#lib/state/library.svelte';
	import * as cmd from '#lib/lms/commands';
	import { Pager, whenNear } from '#lib/lms/pager.svelte';
	import { parseWorks, type Work } from '#lib/lms/works';
	import Icon from './Icon.svelte';
	import LibraryNote from './LibraryNote.svelte';
	import WorkList from './WorkList.svelte';

	const PAGE = 200;
	let filter = $state('');
	let sentinel = $state<HTMLDivElement>();

	const query = (lib: string | null, term: string) => async (from: number) => {
		const page = parseWorks(await api.rpc<unknown>('', cmd.works(from, PAGE, term, { library: lib })));
		return { rows: page.items, count: page.total };
	};
	const list = new Pager<Work>(query(null, ''), (w) => w.id);

	$effect(() => {
		const lib = library.id;
		const term = filter.trim();
		void app.libraryVersion;
		// Searching as you type: wait for a pause.
		const t = setTimeout(() => untrack(() => void list.reset(query(lib, term))), term ? 250 : 0);
		return () => clearTimeout(t);
	});
	$effect(() => whenNear(sentinel, () => list.more()));
</script>

<div class="view" data-view="WorksView">
	<h2 class="sr-only">Works</h2>
	<LibraryNote />
	<label class="filter"><Icon name="search" size={18} /><span class="sr-only">Find a work</span><input type="search" bind:value={filter} placeholder="Find a work" maxlength="200" data-works-filter /></label>
	{#if list.total !== null}<p class="muted" data-works-count>{list.total.toLocaleString('en-GB')} {list.total === 1 ? 'work' : 'works'}</p>{/if}
	{#if list.error}<p class="error">{list.error}</p>{/if}
	<WorkList works={list.items} byComposer />
	{#if list.total === 0}<p class="muted empty">{filter.trim() ? 'No works match.' : 'No works in the library.'}</p>{/if}
	{#if !list.done}<div bind:this={sentinel} aria-hidden="true"></div>{/if}
</div>

<style>
	.filter {
		display: flex;
		align-items: center;
		gap: 0.5rem;
		max-width: 420px;
		margin: 0.5rem 0 0.75rem;
		padding: 0.45rem 0.8rem;
		border: 1px solid var(--line);
		border-radius: 999px;
		background: var(--bg-raised);
		color: var(--fg-muted);
	}
	/* The input draws no ring of its own: the pill around it does. */
	.filter:focus-within {
		border-color: var(--accent);
		outline: 2px solid var(--accent);
		outline-offset: 2px;
	}
	.filter input {
		flex: 1;
		min-width: 0;
		border: 0;
		background: transparent;
		outline: none;
		color: var(--fg);
	}
	.empty {
		padding: 1.5rem 0;
	}
</style>
