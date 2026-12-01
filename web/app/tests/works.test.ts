// Classical works (issue #56): the TypeScript side of the shared rules. Grouping an album's
// tracks and the Now playing credits must give exactly what the Rust side gives for every shared
// vector (core/tests/fixtures/work-groups-vectors.json); LMS's answers are parsed without ever
// trusting their shape, and nothing hostile throws.
import { readFileSync } from 'node:fs';
import {
	MAX_LIST_CHARS,
	MAX_PERFORMERS,
	MAX_TEXT,
	albumCount,
	cleanText,
	groupHolds,
	parseRecordings,
	parseWorks,
	performersOf,
	positiveId,
	recordingTracks,
	recordingsLabel,
	samePerformance,
	trackIds,
	workCredits,
	workGroups,
	workLink,
	workOf,
	worksCount,
	type TrackGroup,
} from '#lib/lms/works';

interface Vectors {
	groups: { name: string; tracks: unknown[]; want: unknown[] }[];
	credits: { name: string; track: unknown; want: unknown }[];
}
const vectors: Vectors = JSON.parse(readFileSync(`${__dirname}/../../../core/tests/fixtures/work-groups-vectors.json`, 'utf8'));

/** A group as the vectors spell it (LMS's and the Rust side's field names). */
const asVector = (g: TrackGroup) => ({ work: g.work, work_id: g.workId, grouping: g.grouping, composer: g.composer, performance: g.performance, start: g.start, count: g.count });

test('the shared vectors are all there', () => {
	expect(vectors.groups.length).toBeGreaterThanOrEqual(7);
	expect(vectors.credits.length).toBeGreaterThanOrEqual(5);
});

test.each(vectors.groups.map((v) => [v.name, v] as const))('groups: %s', (_name, v) => {
	expect(workGroups(v.tracks).map(asVector)).toStrictEqual(v.want);
});

test.each(vectors.credits.map((v) => [v.name, v] as const))('credits: %s', (_name, v) => {
	const c = workCredits(v.track);
	expect(c === null ? null : { work: c.work, work_id: c.workId, composer: c.composer, performers: c.performers }).toStrictEqual(v.want);
});

test('groups cover every track once and in order, whatever the tags', () => {
	// A seeded generator, as the Rust test's: the same shapes every run.
	let seed = 0x5eed;
	const next = (n: number) => {
		seed = (Math.imul(seed, 1103515245) + 12345) >>> 0;
		return (seed >>> 8) % n;
	};
	for (let round = 0; round < 500; round++) {
		const n = next(40);
		const list = Array.from({ length: n }, (_, i) => {
			const t: Record<string, unknown> = { id: i + 1, title: 'T' };
			if (next(3) > 0) {
				t.work = `Work ${next(3)}`;
				t.work_id = next(3) + 1;
			}
			if (next(4) === 0) t.grouping = `G${next(2)}`;
			if (next(5) === 0) t.performance = `P${next(2)}`;
			return t;
		});
		const any = list.some((t) => t.work !== undefined || t.grouping !== undefined);
		const groups = workGroups(list);
		expect(groups.length === 0).toBe(!any);
		let at = 0;
		for (const g of groups) {
			expect(g.start).toBe(at);
			expect(g.count).toBeGreaterThan(0);
			at += g.count;
		}
		if (any) expect(at).toBe(n);
		// Neighbouring groups differ (each run is maximal).
		for (let i = 1; i < groups.length; i++) {
			const a = groups[i - 1]!;
			const b = groups[i]!;
			const key = (g: TrackGroup) => [g.workId, g.work, g.grouping, list[g.start]!.performance ?? null].join('|');
			expect(key(a)).not.toBe(key(b));
		}
	}
});

test('works are parsed whatever shape the ids come in', () => {
	// As LMS 9.1.1 answered: `composer_id` a number in one query and a string in another.
	const page = parseWorks({
		count: 3,
		works_loop: [
			{ work_id: 2, work: 'Symphony No. 5', composer: 'A Composer', composer_id: '7', album_id: '2,3', textkey: 'A', artwork_track_id: 'ab12cd34', favorites_url: 'db:work.title=x' },
			{ work_id: '3', work: 'Symphony No. 7', composer_id: 7, album_id: 3 },
			{ work_id: 4, work: 'Solo piece' },
		],
	});
	expect(page.total).toBe(3);
	expect(page.items[0]).toStrictEqual({ id: 2, title: 'Symphony No. 5', composer: 'A Composer', composerId: 7, albumCount: 2, artwork: 'ab12cd34' });
	expect([page.items[1]!.id, page.items[1]!.albumCount, page.items[1]!.composer]).toEqual([3, 1, null]);
	expect(page.items[2]!.albumCount).toBe(0);
	expect(worksCount({ count: 3 })).toBe(3);
	expect(worksCount({ count: '12' })).toBe(12);
});

test('hostile works answers are dropped, not trusted', () => {
	const page = parseWorks({
		count: 'lots',
		works_loop: [
			{ work_id: -1, work: 'No id' },
			{ work_id: 0, work: 'Zero' },
			{ work_id: 5 },
			{ work_id: 6, work: '   ' },
			{ work_id: '6; rescan', work: 'Injected' },
			{ work_id: 1.5e300, work: 'Huge' },
			{ work_id: 7, work: 'Kept\u0000\u001b[2J\u0085', album_id: '1,1,x,-4,2', artwork_track_id: '../../etc', composer: { name: 'x' }, composer_id: [1] },
			'not a row',
			42,
			null,
			[1, 2],
		],
	});
	expect(page.items).toHaveLength(1);
	expect(page.total).toBe(1); // an unusable count falls back to what was read
	const w = page.items[0]!;
	expect(w.title).toBe('Kept[2J'); // control characters never reach the screen
	expect(w.albumCount).toBe(2); // each album once, and only real ids
	expect(w.artwork).toBeNull(); // an artwork id is digits or hex, nothing else
	expect(w.composer).toBeNull();
	expect(w.composerId).toBeNull();
	for (const v of [null, undefined, 'x', 7, { works_loop: 'x' }, { works_loop: { 0: { work_id: 1, work: 'A' } } }, [], Object.create(null)]) {
		expect(parseWorks(v).items).toEqual([]);
		expect(worksCount(v)).toBe(0);
	}
	expect(worksCount({ count: -1 })).toBe(0);
	expect(worksCount({ count: 2 ** 40 })).toBe(0);
	expect(worksCount({ count: NaN })).toBe(0);
	// Inherited names are not fields.
	expect(parseWorks({ works_loop: [JSON.parse('{"__proto__": {"work_id": 9, "work": "X"}}')] }).items).toEqual([]);
});

test('a flood of rows, or of text, is bounded', () => {
	const rows = Array.from({ length: 50_000 }, (_, i) => ({ work_id: i + 1, work: `W${i}` }));
	const page = parseWorks({ count: 50_000, works_loop: rows });
	expect(page.items.length).toBeLessThanOrEqual(10_000);
	const long = parseWorks({ works_loop: [{ work_id: 1, work: 'é'.repeat(100_000) }] }).items[0]!;
	expect([...long.title]).toHaveLength(MAX_TEXT);
	expect(albumCount(Array.from({ length: 100_000 }, (_, i) => i + 1).join(','))).toBe(10_000);
	expect(cleanText('\u0000'.repeat(1_000_000) + 'ok')).toBe('ok');
});

test('ids: positive whole numbers as numbers or numeric strings, nothing else', () => {
	for (const [v, want] of [
		[7, 7],
		['7', 7],
		[' 7 ', 7],
		['7,8', 7],
		[2.9, 2],
		['+3', 3],
		[0, null],
		[-1, null],
		['-1', null],
		['x', null],
		['7x', null],
		['', null],
		[NaN, null],
		[Infinity, null],
		[2 ** 60, null],
		['99999999999999999999', null],
		[null, null],
		[{}, null],
		[[7], null],
		[true, null],
	] as const) {
		expect(positiveId(v), String(v)).toBe(want);
	}
});

test('recordings are a row per album and performance', () => {
	// As LMS 9.1.1 answered `albums 0 50 work_id:1 tags:lyaaSSj` (names invented).
	const got = parseRecordings({
		count: 3,
		albums_loop: [
			{ id: 3, album: 'Symphonies Nos. 5 & 7', year: 1975, work_id: 2, performance: '', artist: 'An Orchestra', artist_id: '9', artist_ids: '9,8', artists: 'An Orchestra,A Conductor', artwork_track_id: '0a1b2c3d' },
			{ id: 1, album: 'Two Performances', year: 2002, performance: '1955' },
			{ id: 1, album: 'Two Performances', year: 2002, performance: '1981' },
			{ album: 'No id' },
			{ id: -2, album: 'Bad id' },
			'junk',
		],
	});
	expect(got).toHaveLength(3);
	expect(got[0]).toStrictEqual({
		albumId: 3,
		album: 'Symphonies Nos. 5 & 7',
		year: 1975,
		performance: null,
		performers: [
			{ name: 'An Orchestra', artistId: 9 },
			{ name: 'A Conductor', artistId: 8 },
		],
		artwork: '0a1b2c3d',
	});
	expect([got[1]!.albumId, got[1]!.performance]).toEqual([1, '1955']);
	expect([got[2]!.albumId, got[2]!.performance]).toEqual([1, '1981']);
	expect(got[1]!.performers).toEqual([]);
	// Hostile values: no year, no performance, no performers, never a throw.
	const odd = parseRecordings({ albums_loop: [{ album_id: '4', album: { x: 1 }, year: 'MCMLV', performance: ['1955'], artists: 12, artist_ids: 'x' }] });
	expect(odd).toStrictEqual([{ albumId: 4, album: '', year: null, performance: null, performers: [], artwork: null }]);
	for (const v of [null, 'x', { albums_loop: 'x' }, { albums_loop: [null, 1, []] }]) expect(parseRecordings(v)).toEqual([]);
	expect(parseRecordings({ albums_loop: [{ id: 1, year: 0 }, { id: 2, year: 10_000 }, { id: 3, year: '1999' }] }).map((r) => r.year)).toEqual([null, null, 1999]);
});

test('a name with a comma is kept whole and cannot be followed', () => {
	// Two lists that no longer line up: one name, no id.
	expect(performersOf('Composer, A,An Orchestra', '9,8')).toEqual([{ name: 'Composer, A, An Orchestra', artistId: null }]);
	// The same person twice is listed once.
	expect(performersOf('A Pianist,a pianist', '4,4')).toHaveLength(1);
	// Ids that are not ids give names that can't be followed.
	expect(performersOf('A,B', 'x,-2')).toEqual([
		{ name: 'A', artistId: null },
		{ name: 'B', artistId: null },
	]);
	expect(performersOf('Solo', 5)).toEqual([{ name: 'Solo', artistId: 5 }]);
	expect(performersOf(null, '1')).toEqual([]);
	expect(performersOf(' , ,', '1,2,3')).toEqual([]);
	expect(performersOf({ a: 1 }, [1])).toEqual([]);
	// A number is no list of names.
	expect(performersOf(7, 7)).toEqual([]);
	// A flood of names is bounded: at most MAX_PERFORMERS of them, each name once…
	const list = (n: number) => [Array.from({ length: n }, (_, i) => `N${i}`).join(','), Array.from({ length: n }, (_, i) => String(i + 1)).join(',')] as const;
	expect(performersOf(...list(500))).toHaveLength(MAX_PERFORMERS);
	expect(performersOf(`${'Same,'.repeat(30)}Other`, Array.from({ length: 31 }, (_, i) => i + 1).join(','))).toEqual([
		{ name: 'Same', artistId: 1 },
		{ name: 'Other', artistId: 31 },
	]);
	// …and a list too long to be LMS's is cut before it is split, and shown as one bounded
	// line that can't be followed.
	const huge = performersOf('Name,'.repeat(100_000), '1,'.repeat(100_000));
	expect(huge).toHaveLength(1);
	expect(huge[0]!.artistId).toBeNull();
	expect([...huge[0]!.name].length).toBeLessThanOrEqual(MAX_TEXT);
	// Cut by characters, not UTF-16 units: a list of exactly MAX_LIST_CHARS astral characters is whole.
	const astral = '𝄞'.repeat(MAX_LIST_CHARS - 2) + ',B';
	expect(performersOf(astral, '1,2').map((p) => p.artistId)).toEqual([1, 2]);
	expect(performersOf(astral + 'C', '1,2').map((p) => p.artistId)).toEqual([null]);
	// Control characters are gone from names.
	expect(performersOf('A\u0007B,C', '1,2')).toEqual([
		{ name: 'AB', artistId: 1 },
		{ name: 'C', artistId: 2 },
	]);
});

test('performances match when both say the same, or nothing', () => {
	expect(samePerformance(null, null)).toBe(true);
	expect(samePerformance(undefined, '')).toBe(true);
	expect(samePerformance(' ', null)).toBe(true);
	expect(samePerformance('1955', '1955')).toBe(true);
	expect(samePerformance(' 1955 ', '1955')).toBe(true);
	expect(samePerformance(1955, '1955')).toBe(true);
	expect(samePerformance('1955', '1981')).toBe(false);
	expect(samePerformance('1955', null)).toBe(false);
	expect(samePerformance({}, '1955')).toBe(false);
});

test("a recording's tracks: its work, on its album, in its performance, in order", () => {
	const album = [
		{ id: 1, work: 'Goldberg Variations', work_id: 1, performance: '1955', album_id: 15 },
		{ id: 2, work: 'Goldberg Variations', work_id: '1', performance: '1955', album_id: '15' },
		{ id: 3, work: 'Goldberg Variations', work_id: 1, performance: '1981', album_id: 15 },
		{ id: 4, work: 'Goldberg Variations', work_id: 1, performance: '1981', album_id: 15 },
		{ id: 5, title: 'Encore', album_id: 15 },
		{ id: 6, work: 'Another', work_id: 2, album_id: 15 },
		{ id: 7, work: 'Goldberg Variations', work_id: 1, album_id: 15 },
		{ id: 8, work: 'Goldberg Variations', work_id: 1, performance: '', album_id: 16 },
	];
	expect(trackIds(recordingTracks(album, 1, 15, '1955'))).toEqual([1, 2]);
	expect(trackIds(recordingTracks(album, 1, 15, '1981'))).toEqual([3, 4]);
	// No performance: the tracks that name none (an empty tag is none), on this album only.
	expect(trackIds(recordingTracks(album, 1, 15, null))).toEqual([7]);
	expect(trackIds(recordingTracks(album, 1, 16, null))).toEqual([8]);
	expect(recordingTracks(album, 9, 15, null)).toEqual([]);
	expect(recordingTracks('x' as unknown as unknown[], 1, 15, null)).toEqual([]);
	// Ids: library tracks only, each once.
	expect(trackIds([{ id: 4 }, { id: 4 }, { id: -1 }, { id: '5' }, { id: 1.5 }, null, { id: 6 }])).toEqual([4, 6]);
});

test('a group holds a recording when its work and performance match', () => {
	const g = { workId: 1, performance: '1955' };
	expect(groupHolds(g, 1, '1955')).toBe(true);
	expect(groupHolds(g, 1, '1981')).toBe(false);
	expect(groupHolds(g, 2, '1955')).toBe(false);
	expect(groupHolds({ workId: 1, performance: null }, 1, null)).toBe(true);
	expect(groupHolds({ workId: null, performance: null }, 1, null)).toBe(false);
});

test('labels and links', () => {
	expect(recordingsLabel(1)).toBe('1 recording');
	expect(recordingsLabel(3)).toBe('3 recordings');
	expect(recordingsLabel(1200)).toBe('1,200 recordings');
	expect(workLink(12)).toBe('#/work/12');
	expect(workLink('12')).toBe('#/work/12');
	for (const bad of [0, -1, 'x', '1/../2', null, 1.5]) expect(workLink(bad)).toBeNull();
	expect(workOf({ work: '  Symphony No. 5 ' })).toBe('Symphony No. 5');
	expect(workOf({ work: '' })).toBe('');
	expect(workOf({ title: 'Song' })).toBe('');
	expect(workOf(null)).toBe('');
});

test('hostile tracks never throw and never make a heading out of nothing', () => {
	const junk: unknown[] = [null, 7, 'x', [], { work: {} }, { work: ['a'] }, { grouping: 12 }, { work: '\u0000\u0001' }, { work_id: 5 }, Object.create(null)];
	expect(() => workGroups(junk)).not.toThrow();
	// `grouping: 12` reads as the text "12" (as the Rust side): the only heading.
	const g = workGroups(junk);
	expect(g.filter((x) => x.work !== null || x.grouping !== null).map((x) => x.grouping)).toEqual(['12']);
	expect(workGroups('x' as unknown as unknown[])).toEqual([]);
	for (const t of junk) expect(() => workCredits(t)).not.toThrow();
	expect(workCredits({ work: '\u0000 ' })).toBeNull();
	// The composer is never a performer, however it is written.
	expect(workCredits({ work: 'W', composer: ' A Composer ', trackartist: 'a composer', band: 'A COMPOSER', albumartist: 'Someone' })?.performers).toEqual(['Someone']);
});
