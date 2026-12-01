// Classical works (issue #56), the pages: an album's tracks in groups under their work (or
// grouping), each group's Play, Play next and Add to queue acting on exactly its tracks; the
// Works section of Library, shown only where the gateway lets works through and the library
// has some; a work's page and its recordings (a recording of two performances on one album
// plays only its own); a composer's Works on their artist page.
import { fireEvent, render, waitFor, within } from '@testing-library/svelte';
import { tick } from 'svelte';
import { LIBRARY_KEY } from '#lib/library/prefs';

const feats = vi.hoisted(() => ({ on: {} as Record<string, boolean>, asked: 0 }));
vi.mock('#lib/state/app.svelte', async () => await import('./helpers/fake-app.svelte'));
const params: Record<string, string | undefined> = {};
vi.mock('$app/state', () => ({ page: { params, url: new URL('http://app.example/#/') } }));
vi.mock('#lib/state/me', () => ({
	routine: {},
	me: {
		info: async () => {
			feats.asked++;
			return { protocol: 2, features: feats.on };
		},
		filters: async () => [],
		shelf: async () => [],
		stations: async () => [],
	},
}));
vi.mock('#lib/offline/index.svelte', () => ({
	downloads: {
		savedById: () => undefined,
		album: () => null,
		group: () => ({ count: 0, done: 0, failed: 0, paused: 0, busy: false, fraction: 0 }),
		progress: () => ({ count: 0, done: 0, failed: 0, paused: 0, busy: false, fraction: 0 }),
		savedFor: () => [],
		isHeld: () => false,
		items: [],
		item: () => undefined,
		online: true,
		savedAlbum: () => [],
	},
	offlinePlayer: { forget: () => {} },
}));
const fake = await import('./helpers/fake-app.svelte');
const { serverFeatures } = await import('#lib/state/features.svelte');
const { works, openRecording } = await import('#lib/state/works.svelte');
const AlbumPage = (await import('../src/routes/album/[id]/+page.svelte')).default;
const WorkPage = (await import('../src/routes/work/[id]/+page.svelte')).default;
const ArtistPage = (await import('../src/routes/artist/[id]/[[role]]/+page.svelte')).default;
const LibraryPage = (await import('../src/routes/library/+page.svelte')).default;

const P = '02:00:00:00:00:01';
const HOSTILE = '<img src=x onerror=alert(1)>';
type Cmd = (string | number)[];
const sent = (word: string): Cmd[] => fake.calls.filter((c) => c.cmd[0] === word).map((c) => c.cmd);
const settle = async () => {
	for (let i = 0; i < 8; i++) {
		await tick();
		await new Promise((r) => setTimeout(r, 0));
	}
};

// An invented album: a work, a piece of no work, a grouping, then the work again.
const GV = 'Goldberg Variations, BWV 988';
const ALBUM_TRACKS = [
	{ id: 201, title: 'Aria', tracknum: 1, work: GV, work_id: 1, composer: 'J. S. Example', artist: 'J. S. Example', albumartist: 'A Pianist' },
	{ id: 202, title: 'Variation 1', tracknum: 2, work: GV, work_id: '1', composer: 'J. S. Example', artist: 'J. S. Example' },
	{ id: 203, title: 'Nocturne', tracknum: 3, composer: 'F. Example', artist: 'A Pianist' },
	{ id: 204, title: 'Prelude No. 4', tracknum: 4, grouping: 'Preludes, Op. 28', composer: 'F. Example' },
	{ id: 205, title: 'Prelude No. 15', tracknum: 5, grouping: 'Preludes, Op. 28', composer: 'F. Example' },
	{ id: 206, title: 'Variation 2', tracknum: 6, work: GV, work_id: 1, composer: 'J. S. Example', performance: '1981' },
];

/** The fake LMS for these pages: `works` says how many there are. */
function lms(opts: { count?: number; tracks?: unknown[] } = {}) {
	fake.handler.rpc = async (_p, c) => {
		if (c[0] === 'works' && c.includes('work_id:1')) return { count: 1, works_loop: [{ work_id: 1, work: GV, composer: 'J. S. Example', composer_id: '31', album_id: '15,16' }] };
		if (c[0] === 'works' && c.some((x) => String(x).startsWith('artist_id:'))) return { count: 1, works_loop: [{ work_id: 1, work: GV, composer: 'J. S. Example', composer_id: '31', album_id: '15,16', single_composer: 1 }] };
		if (c[0] === 'works' && c[2] === 1) return { count: opts.count ?? 3, works_loop: [] };
		if (c[0] === 'works')
			return {
				count: 3,
				works_loop: [
					{ work_id: 1, work: GV, composer: 'J. S. Example', composer_id: 31, album_id: '15,16' },
					{ work_id: 2, work: 'Symphony No. 5', composer: 'L. van Example', composer_id: 32, album_id: '13,14' },
					{ work_id: 3, work: HOSTILE, composer: 'L. van Example', composer_id: 32, album_id: '13' },
				],
			};
		if (c[0] === 'albums' && c.some((x) => String(x).startsWith('work_id:')))
			return {
				count: 3,
				albums_loop: [
					{ id: 16, album: 'A Piano Evening', year: 2021, performance: '' },
					{ id: 15, album: 'Two Recordings', year: 2019, performance: '2004', artists: 'A Pianist', artist_ids: '40' },
					{ id: 15, album: 'Two Recordings', year: 2019, performance: '2019', artists: 'A Pianist', artist_ids: '40' },
				],
			};
		if (c[0] === 'albums') return { count: 1, albums_loop: [{ id: 16, album: 'A Piano Evening', artist: 'A Pianist', artist_id: 40, year: 2021 }] };
		if (c[0] === 'titles' && c.includes('album_id:15'))
			return {
				titles_loop: [
					{ id: 301, title: 'Aria', work: GV, work_id: 1, performance: '2004', album_id: 15 },
					{ id: 302, title: 'Variation 1', work: GV, work_id: 1, performance: '2004', album_id: 15 },
					{ id: 303, title: 'Aria', work: GV, work_id: 1, performance: '2019', album_id: 15 },
					{ id: 304, title: 'Variation 1', work: GV, work_id: 1, performance: '2019', album_id: 15 },
				],
			};
		if (c[0] === 'titles') return { count: (opts.tracks ?? ALBUM_TRACKS).length, titles_loop: opts.tracks ?? ALBUM_TRACKS };
		return {};
	};
}

beforeAll(() => {
	globalThis.IntersectionObserver = class {
		observe() {}
		disconnect() {}
		unobserve() {}
		takeRecords() {
			return [];
		}
		root = null;
		rootMargin = '';
		thresholds = [];
	} as unknown as typeof IntersectionObserver;
});

beforeEach(() => {
	fake.calls.length = 0;
	fake.app.playerId = P;
	fake.app.players = [{ playerid: P, name: 'Test player' }];
	fake.app.reach = 'online';
	for (const k of Object.keys(params)) delete params[k];
	localStorage.clear();
	serverFeatures.reset();
	works.reset();
	feats.on = { works: true };
	feats.asked = 0;
	lms();
});

// --- the album page --------------------------------------------------------------------------

async function album(id = '16') {
	params.id = id;
	const r = render(AlbumPage);
	await waitFor(() => expect(r.container.querySelector('h1')?.textContent).toBe('A Piano Evening'));
	await settle();
	return r;
}
const rowTitles = (el: Element) => [...el.querySelectorAll('ol.tracks .title')].map((t) => t.textContent);

test('an album falls into groups under their work or grouping, in order, each with its own tracks', async () => {
	const r = await album();
	expect(sent('titles')[0]).toEqual(['titles', 0, 500, 'tags:adtlcJKjfxAbh1', 'sort:tracknum', 'album_id:16']);
	const parts = [...r.container.querySelectorAll('[data-work-groups] > *')];
	expect(parts.map((p) => (p.matches('[data-work-group]') ? `group: ${p.querySelector('h2')?.textContent?.trim()}` : 'plain'))).toEqual([
		`group: ${GV}`,
		'plain',
		'group: Preludes, Op. 28',
		`group: ${GV}`,
	]);
	expect(parts.map(rowTitles)).toEqual([['Aria', 'Variation 1'], ['Nocturne'], ['Prelude No. 4', 'Prelude No. 15'], ['Variation 2']]);
	// The heading names the composer, and the performance when there is one.
	expect(parts[0]!.querySelector('.about')?.textContent).toBe('J. S. Example');
	expect(parts[3]!.querySelector('.about')?.textContent).toBe('J. S. Example · 1981');
	// Each group is a region named by its heading.
	expect(within(r.container).getAllByRole('region', { name: GV })).toHaveLength(2);
	// LMS's artist for a work's track can be its composer: not repeated under a heading.
	expect(parts[0]!.querySelector('.artist')).toBeNull();
	// Works can be browsed: the work's title leads to its page (a grouping's never does).
	expect(parts[0]!.querySelector('h2 a')?.getAttribute('href')).toBe('#/work/1');
	expect(parts[2]!.querySelector('h2 a')).toBeNull();
});

test("a group's Play, Play next and Add to queue act on exactly its tracks", async () => {
	const r = await album();
	const groups = [...r.container.querySelectorAll<HTMLElement>('[data-work-group]')];
	await fireEvent.click(within(groups[0]!).getByRole('button', { name: `Play work: ${GV}` }));
	await settle();
	expect(fake.calls.at(-1)).toEqual({ player: P, cmd: ['playlistcontrol', 'cmd:load', 'track_id:201,202'] });
	await fireEvent.click(groups[1]!.querySelector('[data-group-more]')!);
	await fireEvent.click(await within(groups[1]!).findByRole('menuitem', { name: /Play next/ }));
	await settle();
	expect(fake.calls.at(-1)?.cmd).toEqual(['playlistcontrol', 'cmd:insert', 'track_id:204,205']);
	await fireEvent.click(groups[2]!.querySelector('[data-group-more]')!);
	await fireEvent.click(await within(groups[2]!).findByRole('menuitem', { name: /Add to queue/ }));
	await settle();
	expect(fake.calls.at(-1)?.cmd).toEqual(['playlistcontrol', 'cmd:add', 'track_id:206']);
	// A grouping's Play is "Play", a work's "Play work".
	expect(within(groups[1]!).getByRole('button', { name: 'Play: Preludes, Op. 28' })).toBeTruthy();
	// A track still plays from its place in the album.
	const plain = r.container.querySelector<HTMLElement>('[data-plain-run]')!;
	await fireEvent.click(within(plain).getByRole('button', { name: 'Play Nocturne' }));
	expect(fake.calls.at(-1)?.cmd).toEqual(['playlistcontrol', 'cmd:load', 'album_id:16', 'play_index:2']);
	await fireEvent.click(within(groups[2]!).getByRole('button', { name: 'Play Variation 2' }));
	expect(fake.calls.at(-1)?.cmd).toEqual(['playlistcontrol', 'cmd:load', 'album_id:16', 'play_index:5']);
	expect(sent('playlistcontrol').some((c) => c.some((a) => String(a).startsWith('work_id:')))).toBe(false);
});

test('out of reach, the group actions are unavailable and send nothing', async () => {
	const r = await album();
	fake.app.reach = 'unreachable';
	await tick();
	const play = r.container.querySelector<HTMLButtonElement>('[data-group-play]')!;
	expect(play.disabled).toBe(true);
	await fireEvent.click(play);
	expect(sent('playlistcontrol')).toEqual([]);
});

test('groups work without the feature: the headings are there, the titles are not links', async () => {
	feats.on = {};
	const r = await album();
	expect(r.container.querySelectorAll('[data-work-group]')).toHaveLength(3);
	expect(r.container.querySelector('[data-work-link]')).toBeNull();
	// Nobody asked LMS for works.
	expect(sent('works')).toEqual([]);
});

test('an album with no works or groupings shows as it always did', async () => {
	lms({ tracks: [{ id: 1, title: 'One', artist: 'A' }, { id: 2, title: 'Two', artist: 'B' }] });
	const r = await album();
	expect(r.container.querySelector('[data-work-groups]')).toBeNull();
	expect(rowTitles(r.container)).toEqual(['One', 'Two']);
	// Different artists: named on the rows, as before.
	expect([...r.container.querySelectorAll('.artist')].map((a) => a.textContent)).toEqual(['A', 'B']);
});

test("opened from a work's recording, the album brings that group into view", async () => {
	const seen: string[] = [];
	// jsdom has no scrolling: record which element was brought into view.
	Object.defineProperty(Element.prototype, 'scrollIntoView', {
		configurable: true,
		value(this: Element) {
			seen.push(this.closest('[data-work-group]')?.getAttribute('data-work-group') ?? '');
		},
	});
	try {
		openRecording(16, 1, '1981');
		const r = await album();
		await settle();
		expect(seen).toEqual(['3']);
		expect(document.activeElement).toBe(r.container.querySelector('[data-work-group="3"] h2'));
		// Asked once: opening the album again doesn't scroll.
		seen.length = 0;
		r.unmount();
		await album();
		expect(seen).toEqual([]);
	} finally {
		delete (Element.prototype as { scrollIntoView?: unknown }).scrollIntoView;
	}
});

test('hostile track fields are shown as text, never as markup', async () => {
	lms({ tracks: [{ id: 1, title: HOSTILE, work: HOSTILE, work_id: 'x', composer: HOSTILE, grouping: '\u0000', performance: HOSTILE }] });
	const r = await album();
	expect(r.container.querySelector('[data-work-group] h2')?.textContent?.trim()).toBe(HOSTILE);
	// No id: the work can't be followed.
	expect(r.container.querySelector('[data-work-link]')).toBeNull();
	expect(r.container.querySelectorAll('img[onerror], script').length).toBe(0);
});

// --- Library › Works ---------------------------------------------------------------------------

const tabs = (c: Element) => [...c.querySelectorAll<HTMLButtonElement>('[role="tab"][data-chip]')].map((t) => t.textContent?.trim());

test('Library shows Works only when the gateway lets works through and the library has some', async () => {
	feats.on = {};
	let r = render(LibraryPage);
	await settle();
	expect(tabs(r.container)).not.toContain('Works');
	expect(sent('works')).toEqual([]);
	r.unmount();

	// The gateway would, but the library has none.
	serverFeatures.reset();
	works.reset();
	feats.on = { works: true };
	lms({ count: 0 });
	r = render(LibraryPage);
	await settle();
	expect(sent('works')).toEqual([['works', 0, 1]]);
	expect(tabs(r.container)).not.toContain('Works');
	r.unmount();

	// An LMS without works (before 9.0) refuses the query: no Works either.
	serverFeatures.reset();
	works.reset();
	fake.handler.rpc = async () => {
		throw new Error('refused');
	};
	r = render(LibraryPage);
	await settle();
	expect(tabs(r.container)).not.toContain('Works');
	r.unmount();

	// Both: Works, after Artists.
	serverFeatures.reset();
	works.reset();
	lms();
	r = render(LibraryPage);
	await waitFor(() => expect(tabs(r.container)).toContain('Works'));
	expect(tabs(r.container).slice(0, 3)).toEqual(['Albums', 'Artists', 'Works']);
	r.unmount();
});

test('Works lists every work under its composer, searches within works and pages like the other lists', async () => {
	localStorage.setItem(LIBRARY_KEY, JSON.stringify({ chip: 'works', sort: 'album', view: 'grid' }));
	const r = render(LibraryPage);
	await waitFor(() => expect(r.container.querySelector('[data-view="WorksView"]')).not.toBeNull());
	await waitFor(() => expect(r.container.querySelectorAll('[data-work-row]')).toHaveLength(3));
	expect(sent('works').find((c) => c[2] === 200)).toEqual(['works', 0, 200]);
	const sections = [...r.container.querySelectorAll('[data-composer-section]')];
	expect(sections.map((s) => s.querySelector('h3')?.textContent?.trim())).toEqual(['J. S. Example', 'L. van Example']);
	expect(sections.map((s) => [...s.querySelectorAll('[data-work-row] .name')].map((n) => n.textContent))).toEqual([[GV], ['Symphony No. 5', HOSTILE]]);
	// The composer heading leads to their page as composer; each work to its own page.
	expect(sections[0]!.querySelector('h3 a')?.getAttribute('href')).toBe('#/artist/31/composer');
	expect(r.container.querySelector('[data-work-row="2"]')?.getAttribute('href')).toBe('#/work/2');
	// "N recordings" only when the work is on more than one album.
	expect([...r.container.querySelectorAll('[data-work-row] .sub')].map((s) => s.textContent)).toEqual(['2 recordings', '2 recordings']);
	expect(r.container.querySelector('[data-works-count]')?.textContent).toBe('3 works');
	expect(r.container.querySelectorAll('img[onerror], script').length).toBe(0);
	// Search within works.
	await fireEvent.input(r.container.querySelector('[data-works-filter]')!, { target: { value: ' symphony\n' } });
	await waitFor(() => expect(sent('works').some((c) => c.includes('search:symphony'))).toBe(true), { timeout: 2000 });
	expect(sent('works').find((c) => c.includes('search:symphony'))).toEqual(['works', 0, 200, 'search:symphony']);
});

test('Works remembered from before gives way to Albums where there are none', async () => {
	feats.on = {};
	localStorage.setItem(LIBRARY_KEY, JSON.stringify({ chip: 'works', sort: 'album', view: 'grid' }));
	const r = render(LibraryPage);
	await waitFor(() => expect(r.container.querySelector('[data-library-panel]')?.getAttribute('data-library-panel')).toBe('albums'));
	expect(tabs(r.container)).not.toContain('Works');
});

// --- a work's page ---------------------------------------------------------------------------

async function work(id = '1') {
	params.id = id;
	const r = render(WorkPage);
	await waitFor(() => expect(r.container.querySelector('h1')?.textContent).toBe(GV));
	await settle();
	return r;
}

test("a work's page: title, composer (to their page as composer) and its recordings", async () => {
	const r = await work();
	expect(sent('works')[0]).toEqual(['works', 0, 1, 'work_id:1']);
	expect(sent('albums')[0]).toEqual(['albums', 0, 500, 'tags:lyaaSSj', 'work_id:1']);
	expect(r.container.querySelector('[data-composer-link]')?.getAttribute('href')).toBe('#/artist/31/composer');
	const rows = [...r.container.querySelectorAll('[data-recording]')];
	expect(rows.map((x) => x.querySelector('.name')?.textContent)).toEqual(['A Piano Evening', 'A Pianist', 'A Pianist']);
	expect(rows.map((x) => x.querySelector('.sub')?.textContent)).toEqual(['2021', 'Two Recordings · 2019', 'Two Recordings · 2019']);
	expect(rows.map((x) => x.querySelector('[data-performance]')?.textContent ?? null)).toEqual([null, '2004', '2019']);
	expect(rows.map((x) => x.querySelector('a')?.getAttribute('href'))).toEqual(['#/album/16', '#/album/15', '#/album/15']);
	expect(r.container.textContent).toContain('3 recordings');
});

test('a recording of two performances on one album plays only its own tracks', async () => {
	const r = await work();
	const row = r.container.querySelector<HTMLElement>('[data-recording="2"]')!;
	await fireEvent.click(within(row).getByRole('button', { name: 'Play A Pianist (2019)' }));
	await waitFor(() => expect(sent('playlistcontrol')).toHaveLength(1));
	expect(sent('titles').at(-1)).toEqual(['titles', 0, 500, 'tags:adtlcJKjfxAbh1', 'sort:tracknum', 'album_id:15']);
	expect(sent('playlistcontrol')[0]).toEqual(['playlistcontrol', 'cmd:load', 'track_id:303,304']);
	const first = r.container.querySelector<HTMLElement>('[data-recording="1"]')!;
	await fireEvent.click(within(first).getByRole('button', { name: 'More options for A Pianist (2004)' }));
	await fireEvent.click(await within(first).findByRole('menuitem', { name: /Play next/ }));
	await waitFor(() => expect(sent('playlistcontrol')).toHaveLength(2));
	expect(sent('playlistcontrol')[1]).toEqual(['playlistcontrol', 'cmd:insert', 'track_id:301,302']);
	// The tracks came from the album's list: never `titles … work_id:` (LMS would leave out
	// every track that names a performance).
	expect(sent('titles').every((c) => !c.some((a) => /^(work_id|performance):/.test(String(a))))).toBe(true);
});

test("a recording's row opens its album with that group in view", async () => {
	const r = await work();
	const link = r.container.querySelector<HTMLAnchorElement>('[data-recording="2"] a')!;
	link.addEventListener('click', (e) => e.preventDefault()); // no navigation under jsdom
	await fireEvent.click(link);
	const { recordingToShow } = await import('#lib/state/works.svelte');
	// The album page asks once; another album's page doesn't take it.
	expect(recordingToShow(15)).toEqual({ work: 1, performance: '2019' });
	expect(recordingToShow(15)).toBeNull();
	await fireEvent.click(link);
	expect(recordingToShow(16)).toBeNull();
	expect(recordingToShow(15)).toBeNull();
});

test('a recording whose tracks are not found says so and plays nothing', async () => {
	const r = await work();
	const base = fake.handler.rpc;
	fake.handler.rpc = async (p, c) => (c[0] === 'titles' ? { titles_loop: [{ id: 999, title: 'Other', work_id: 7 }] } : base(p, c));
	await fireEvent.click(within(r.container.querySelector<HTMLElement>('[data-recording="0"]')!).getByRole('button', { name: 'Play A Piano Evening' }));
	await waitFor(() => expect(r.container.querySelector('[role="alert"]')?.textContent).toContain('couldn’t be found'));
	expect(sent('playlistcontrol')).toEqual([]);
});

test('a bad work id asks LMS nothing', async () => {
	params.id = '1;rescan';
	const r = render(WorkPage);
	await settle();
	expect(r.container.textContent).toContain('Not a work.');
	expect(fake.calls).toEqual([]);
});

// --- a composer's artist page ------------------------------------------------------------------

test("a composer's page lists their works, where works can be browsed", async () => {
	params.id = '31';
	params.role = 'composer';
	const r = render(ArtistPage);
	await waitFor(() => expect(r.container.querySelector('[data-artist-works]')).not.toBeNull());
	expect(sent('works').find((c) => c[2] === 500)).toEqual(['works', 0, 500, 'artist_id:31', 'role_id:COMPOSER']);
	const section = r.container.querySelector('[data-artist-works]')!;
	expect(section.querySelector('h2')?.textContent).toBe('Works');
	expect(section.querySelector('[data-work-row="1"]')?.getAttribute('href')).toBe('#/work/1');
	r.unmount();

	// Without the feature: no section, and nobody asked.
	serverFeatures.reset();
	works.reset();
	feats.on = {};
	fake.calls.length = 0;
	const again = render(ArtistPage);
	await settle();
	expect(again.container.querySelector('[data-artist-works]')).toBeNull();
	expect(sent('works')).toEqual([]);
});
