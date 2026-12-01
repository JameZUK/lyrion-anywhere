<script lang="ts">
	// Works as a list (classical works, issue #56): each a link to the work's page, with "N
	// recordings" when it is on more than one album. In Library's Works the composer is a
	// heading over their works (LMS lists them by composer, then title); on a composer's own
	// page there are no headings.
	import { coverPath } from '#lib/lms/commands';
	import { recordingsLabel, workLink, type Work } from '#lib/lms/works';
	import { roleLink } from '#lib/lms/credits';
	import Art from './Art.svelte';

	let { works, byComposer = false, level = 3 }: { works: Work[]; byComposer?: boolean; level?: 2 | 3 } = $props();

	/** Runs of works by the same composer, in LMS's order. */
	const sections = $derived.by(() => {
		const out: { key: string; composer: string | null; composerId: number | null; items: Work[] }[] = [];
		for (const w of works) {
			const last = out.at(-1);
			if (byComposer && last && last.composer === w.composer && last.composerId === w.composerId) last.items.push(w);
			else if (!byComposer && last) last.items.push(w);
			else out.push({ key: `${out.length}:${w.id}`, composer: w.composer, composerId: w.composerId, items: [w] });
		}
		return out;
	});
	const uid = `wl-${Math.random().toString(36).slice(2, 9)}`;
</script>

{#each sections as s, si (s.key)}
	{@const headed = byComposer}
	{@const composerHref = s.composerId === null ? null : roleLink(s.composerId, 'COMPOSER')}
	<section class="composer" aria-labelledby={headed ? `${uid}-${si}` : undefined} data-composer-section={headed ? si : undefined}>
		{#if headed}
			<svelte:element this={`h${level}`} id={`${uid}-${si}`} class="heading">
				{#if composerHref}<a href={composerHref}>{s.composer ?? 'Unknown composer'}</a>{:else}{s.composer ?? 'Unknown composer'}{/if}
			</svelte:element>
		{/if}
		<ul class="list">
			{#each s.items as w (w.id)}
				<li>
					<a class="main" href={workLink(w.id) ?? '#/library'} data-work-row={w.id}>
						<span class="thumb"><Art path={coverPath(w.artwork, 96)} alt="" label={w.title} /></span>
						<span class="text">
							<span class="name ellipsis">{w.title}</span>
							{#if w.albumCount > 1}<span class="sub ellipsis muted">{recordingsLabel(w.albumCount)}</span>{/if}
						</span>
					</a>
				</li>
			{/each}
		</ul>
	</section>
{/each}

<style>
	.composer + .composer {
		margin-top: 1rem;
	}
	.heading {
		margin: 0.25rem 0 0.3rem;
		font-size: 0.95rem;
		color: var(--fg-muted);
	}
	.heading a {
		display: inline-flex;
		align-items: center;
		min-height: 44px;
	}
	.heading a:hover {
		text-decoration: underline;
	}
	.list {
		list-style: none;
		margin: 0;
		padding: 0;
		display: grid;
		grid-template-columns: repeat(auto-fill, minmax(min(100%, 320px), 1fr));
		gap: 0.15rem 1rem;
	}
	li {
		border-radius: var(--radius-sm);
	}
	li:hover {
		background: var(--bg-sunken);
	}
	.main {
		display: flex;
		align-items: center;
		gap: 0.8rem;
		padding: 0.4rem 0.5rem;
		min-height: 44px;
		min-width: 0;
	}
	.thumb {
		width: 44px;
		flex: none;
	}
	.text {
		display: grid;
		min-width: 0;
	}
	.name {
		font-weight: 600;
	}
	.sub {
		font-size: 0.85rem;
	}
</style>
