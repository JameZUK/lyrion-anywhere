// Classical works (issue #56).
//
// LMS 9 keeps *works*: a composer and a title, read from the files' WORK tags (by default only
// for tracks in its "classical genres"). A track may also carry a GROUPING (tracks that belong
// together without being a work) and a PERFORMANCE (to tell two performances of one work on
// the same album apart). Everything here is LMS's own model: nothing is guessed from titles or
// genres.
//
// This module parses LMS's answers (never trusting their shape: wrong types, odd ids, control
// characters and floods give fewer or shorter entries, never an exception), says how an
// album's tracks fall into groups, and says what Now playing shows for a track of a work. The
// Rust code has the same rules (mobile/src/works.rs); both are tested against
// core/tests/fixtures/work-groups-vectors.json.

/** A work, as LMS has it (`works_loop`). */
export interface Work {
	id: number;
	title: string;
	composer: string | null;
	composerId: number | null;
	/** How many albums hold it. (Its recordings may be more: an album can hold two performances.) */
	albumCount: number;
	/** A cover id (as for a track's cover; see `coverPath`): one of its recordings'. */
	artwork: string | null;
}

export interface WorkPage {
	total: number;
	items: Work[];
}

/** Someone performing on a recording. Without an id (LMS's names and ids didn't line up) the name is shown but can't be followed. */
export interface Performer {
	name: string;
	artistId: number | null;
}

/** One recording of a work: an album, and one performance on it when the album holds several. */
export interface Recording {
	albumId: number;
	album: string;
	year: number | null;
	/** The tracks' PERFORMANCE tag; null when they carry none. */
	performance: string | null;
	/** The work's artists, orchestra and conductor on this album, as LMS lists them. */
	performers: Performer[];
	artwork: string | null;
}

/** A run of an album's tracks: under a heading (a work, or a grouping), or plain. */
export interface TrackGroup {
	/** The work's title, when the run is a work (or part of one). */
	work: string | null;
	workId: number | null;
	/** The tracks' grouping. With no work it is the heading; with one it goes beneath it. */
	grouping: string | null;
	/** The first track's composer, for the heading. */
	composer: string | null;
	performance: string | null;
	/** Where the run starts in the list that was given, and how many tracks it has. */
	start: number;
	count: number;
}

/** What Now playing shows for a track of a work. */
export interface WorkCredits {
	work: string;
	workId: number | null;
	composer: string | null;
	/** Soloist or artist, orchestra, conductor: each name once, never the composer. */
	performers: string[];
}

/** Longest text kept (as the Rust side's). */
export const MAX_TEXT = 1024;
/** Most albums a work is counted on (the answer is LMS's; this only bounds the work done). */
export const MAX_ALBUMS_COUNTED = 10_000;
/** Most performers kept for one recording. */
export const MAX_PERFORMERS = 20;
/** Most characters of LMS's performer list that are looked at. */
export const MAX_LIST_CHARS = 8192;
/** Most rows read from one answer (the gateway pages at 500; this only bounds a confused one). */
export const MAX_ROWS = 10_000;
/** The largest id taken (as the Rust side's, within what JavaScript holds exactly). */
const MAX_ID = Number.MAX_SAFE_INTEGER;

type Row = Record<string, unknown>;

const isRow = (v: unknown): v is Row => !!v && typeof v === 'object' && !Array.isArray(v);
/** A row's own field (never one inherited from Object.prototype, such as `constructor`). */
const field = (v: unknown, key: string): unknown => (isRow(v) && Object.hasOwn(v, key) ? v[key] : undefined);

/** Display text: control characters removed, at most MAX_TEXT characters. */
export function cleanText(s: string): string {
	let out = '';
	let n = 0;
	for (const c of s) {
		const code = c.codePointAt(0)!;
		if (code <= 0x1f || (code >= 0x7f && code <= 0x9f)) continue;
		out += c;
		if (++n >= MAX_TEXT) break;
	}
	return out;
}

/** LMS text: a string that says something (cleaned, not trimmed), or a number as text; else null. */
export function textOf(v: unknown): string | null {
	if (typeof v === 'string') {
		const s = cleanText(v);
		return s.trim() ? s : null;
	}
	if (typeof v === 'number' && Number.isFinite(v)) return String(v);
	return null;
}

/** Text that says something, trimmed; or null. */
const said = (v: unknown): string | null => textOf(v)?.trim() || null;

/** An integer sent as a number or a string ("12,34", an LMS list, reads as 12). */
export function intOf(v: unknown): number | null {
	if (typeof v === 'number') return Number.isFinite(v) ? Math.trunc(v) : null;
	if (typeof v !== 'string') return null;
	const comma = v.indexOf(',');
	const t = (comma < 0 ? v : v.slice(0, comma)).trim();
	if (!/^[+-]?\d{1,20}$/.test(t)) return null;
	const n = Number(t);
	return Number.isFinite(n) ? n : null;
}

/** A positive id, or null. */
export function positiveId(v: unknown): number | null {
	const n = intOf(v);
	return n !== null && Number.isSafeInteger(n) && n > 0 && n <= MAX_ID ? n : null;
}

/** A cover id as LMS names one (digits, or 8–40 hex digits), or null. */
export function coverId(v: unknown): string | null {
	const s = typeof v === 'number' ? (Number.isSafeInteger(v) && v > 0 ? String(v) : null) : typeof v === 'string' ? v : null;
	if (!s) return null;
	return /^\d{1,15}$/.test(s) || /^[0-9a-f]{8,40}$/i.test(s) ? s : null;
}

/** The rows of an answer's loop (objects only), bounded. */
function loopOf(v: unknown, key: string): Row[] {
	const loop = field(v, key);
	if (!Array.isArray(loop)) return [];
	const out: Row[] = [];
	for (const r of loop.length > MAX_ROWS ? loop.slice(0, MAX_ROWS) : loop) if (isRow(r)) out.push(r);
	return out;
}

/** LMS's `count`, when it is a usable whole number. */
function countOf(v: unknown): number | null {
	const n = intOf(field(v, 'count'));
	return n !== null && n >= 0 && n <= 0xffff_ffff ? n : null;
}

/** How many albums LMS's `album_id` names: a comma list ("2,3"), or one number. */
export function albumCount(v: unknown): number {
	if (typeof v === 'number') return positiveId(v) === null ? 0 : 1;
	if (typeof v !== 'string') return 0;
	const seen = new Set<number>();
	let taken = 0;
	for (const part of v.split(',')) {
		if (++taken > MAX_ALBUMS_COUNTED) break;
		const t = part.trim();
		if (!/^[+-]?\d{1,20}$/.test(t)) continue;
		const n = Number(t);
		if (Number.isSafeInteger(n) && n > 0) seen.add(n);
	}
	return seen.size;
}

function workFrom(w: Row): Work | null {
	const id = positiveId(field(w, 'work_id'));
	const title = textOf(field(w, 'work'));
	if (id === null || title === null) return null;
	return {
		id,
		title,
		composer: textOf(field(w, 'composer')),
		composerId: positiveId(field(w, 'composer_id')),
		albumCount: albumCount(field(w, 'album_id')),
		artwork: coverId(field(w, 'artwork_track_id')),
	};
}

/** A page of works (`works_loop`); rows without an id or a title are left out. */
export function parseWorks(v: unknown): WorkPage {
	const items: Work[] = [];
	for (const r of loopOf(v, 'works_loop')) {
		const w = workFrom(r);
		if (w) items.push(w);
	}
	return { total: countOf(v) ?? items.length, items };
}

/** How many works LMS says there are (`count` of `works 0 1`); nothing usable counts as none. */
export function worksCount(v: unknown): number {
	return countOf(v) ?? 0;
}

const sameName = (a: string, b: string) => a.trim().toLowerCase() === b.trim().toLowerCase();

/** Where a string's first `max` characters (code points, as Rust counts them) end. */
function cutAt(s: string, max: number): number {
	if (s.length <= max) return s.length;
	let n = 0;
	for (let i = 0; i < s.length; n++) {
		if (n === max) return i;
		i += s.codePointAt(i)! > 0xffff ? 2 : 1;
	}
	return s.length;
}

/**
 * LMS's comma lists of names and ids, paired. A name with a comma in it breaks the list apart;
 * when the two lists then differ in length the names are kept whole, without ids. The list is
 * bounded before it is split (LMS's own is a handful of names): one cut short is shown as one
 * bounded line.
 */
export function performersOf(names: unknown, ids: unknown): Performer[] {
	if (typeof names !== 'string') return [];
	const cut = cutAt(names, MAX_LIST_CHARS);
	const split = names
		.slice(0, cut)
		.split(',')
		.map((n) => cleanText(n).trim())
		.filter(Boolean);
	let idList: (number | null)[] = [];
	if (typeof ids === 'string') {
		idList = ids.split(',', MAX_LIST_CHARS).map((p) => {
			const t = p.trim();
			if (!/^[+-]?\d{1,20}$/.test(t)) return null;
			const n = Number(t);
			return Number.isSafeInteger(n) && n > 0 ? n : null;
		});
	} else if (typeof ids === 'number') {
		idList = [positiveId(ids)];
	}
	if (!split.length) return [];
	if (cut === names.length && split.length === idList.length) {
		const out: Performer[] = [];
		for (let i = 0; i < split.length && out.length < MAX_PERFORMERS; i++) {
			const name = split[i]!;
			if (!out.some((p) => sameName(p.name, name))) out.push({ name, artistId: idList[i]! });
		}
		return out;
	}
	return [{ name: cleanText(split.join(', ')), artistId: null }];
}

/** Text that says something (not trimmed), or null. */
const present = (s: string | null): string | null => (s !== null && s.trim() ? s : null);

/** The recordings of a work (`albums … work_id:`): a row per album and performance. */
export function parseRecordings(v: unknown): Recording[] {
	const out: Recording[] = [];
	for (const a of loopOf(v, 'albums_loop')) {
		const albumId = positiveId(field(a, 'id')) ?? positiveId(field(a, 'album_id'));
		if (albumId === null) continue;
		const year = intOf(field(a, 'year'));
		out.push({
			albumId,
			album: textOf(field(a, 'album')) ?? '',
			year: year !== null && year > 0 && year < 10_000 ? year : null,
			performance: present(textOf(field(a, 'performance'))),
			performers: performersOf(field(a, 'artists'), field(a, 'artist_ids')),
			artwork: coverId(field(a, 'artwork_track_id')),
		});
	}
	return out;
}

/** Do two performances match? No tag and an empty one are the same. */
export function samePerformance(a: unknown, b: unknown): boolean {
	return said(a) === said(b);
}

/** What a run of tracks has in common: its work (id and title), grouping and performance. */
function groupKey(t: unknown): [number | null, string | null, string | null, string | null] {
	const work = said(field(t, 'work'));
	// An id without a title is no work to show.
	return [work === null ? null : positiveId(field(t, 'work_id')), work, said(field(t, 'grouping')), said(field(t, 'performance'))];
}

const sameKey = (a: ReturnType<typeof groupKey>, b: ReturnType<typeof groupKey>) => a[0] === b[0] && a[1] === b[1] && a[2] === b[2] && a[3] === b[3];

/**
 * How an album's tracks (in LMS's order) fall into groups: each maximal run of consecutive
 * tracks with the same work, grouping and performance. A run with a work or a grouping gets a
 * heading; other runs are plain. An album where no track has either has no groups at all (and
 * is shown as it always was). The order is never changed, so the same work coming back later
 * is another group.
 */
export function workGroups(tracks: readonly unknown[]): TrackGroup[] {
	if (!Array.isArray(tracks)) return [];
	const keys = tracks.map(groupKey);
	const out: TrackGroup[] = [];
	let headed = false;
	let i = 0;
	while (i < keys.length) {
		const key = keys[i]!;
		let end = i + 1;
		while (end < keys.length && sameKey(keys[end]!, key)) end++;
		const [workId, work, grouping, performance] = key;
		const hasHeading = work !== null || grouping !== null;
		headed ||= hasHeading;
		out.push({
			work,
			workId,
			grouping,
			composer: hasHeading ? present(textOf(field(tracks[i], 'composer'))) : null,
			performance: hasHeading ? performance : null,
			start: i,
			count: end - i,
		});
		i = end;
	}
	return headed ? out : [];
}

/**
 * What Now playing shows for a track of a work: the work, its composer, and who plays it. The
 * performers are the track artist, the orchestra, the conductor and the album artist, in that
 * order, each once and never the composer. (LMS's plain `artist` is not used: for a work it can
 * be the composer.) Null for a track of no work.
 */
export function workCredits(track: unknown): WorkCredits | null {
	const work = present(textOf(field(track, 'work')));
	if (work === null) return null;
	const composer = present(textOf(field(track, 'composer')));
	const performers: string[] = [];
	for (const key of ['trackartist', 'band', 'conductor', 'albumartist']) {
		const name = textOf(field(track, key))?.trim();
		if (!name || (composer !== null && sameName(composer, name)) || performers.some((p) => sameName(p, name))) continue;
		performers.push(name);
	}
	return { work: work.trim(), workId: positiveId(field(track, 'work_id')), composer: composer === null ? null : composer.trim(), performers };
}

/**
 * The tracks of one recording, in order, from its album's tracks: the work's, of the given
 * performance (null: the tracks that name none). LMS's `titles … work_id:` answers only the
 * tracks with no performance, so a recording is always picked from the album's whole list.
 */
export function recordingTracks<T>(albumTracks: readonly T[], work: number, album: number, performance: string | null): T[] {
	if (!Array.isArray(albumTracks)) return [];
	return albumTracks.filter((t) => {
		if (positiveId(field(t, 'work_id')) !== work) return false;
		const a = positiveId(field(t, 'album_id'));
		return (a === null || a === album) && samePerformance(field(t, 'performance'), performance);
	});
}

/** Does a group (as workGroups gives them) hold this recording: its work, in this performance? */
export function groupHolds(g: Pick<TrackGroup, 'workId' | 'performance'>, work: number, performance: string | null): boolean {
	return g.workId === work && samePerformance(g.performance, performance);
}

/** Library track ids (positive whole numbers) of these tracks, in order, each once. */
export function trackIds(tracks: readonly unknown[]): number[] {
	const out: number[] = [];
	const seen = new Set<number>();
	for (const t of Array.isArray(tracks) ? tracks : []) {
		const id = field(t, 'id');
		if (typeof id === 'number' && Number.isSafeInteger(id) && id > 0 && !seen.has(id)) {
			seen.add(id);
			out.push(id);
		}
	}
	return out;
}

/** A track's work title, for a queue row's secondary line ('' for a track of no work). */
export function workOf(track: unknown): string {
	return said(field(track, 'work')) ?? '';
}

/** "1 recording", "3 recordings". */
export function recordingsLabel(n: number): string {
	return `${n.toLocaleString('en-GB')} ${n === 1 ? 'recording' : 'recordings'}`;
}

/** In-app link to a work's page, or null for a bad id. */
export function workLink(v: unknown): string | null {
	const n = typeof v === 'number' ? v : typeof v === 'string' && /^\d{1,15}$/.test(v) ? Number(v) : NaN;
	return Number.isSafeInteger(n) && n > 0 ? `#/work/${n}` : null;
}
