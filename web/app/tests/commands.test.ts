// Command builders: their output must stay accepted by the gateway's allow-list. Every
// builder's output is pinned in tests/fixtures/commands.json, which a Rust test
// (gateway/src/rpc_policy.rs) runs through the real policy. Regenerate the fixture with
// UPDATE_FIXTURES=1 npx vitest run tests/commands.test.ts
import { readFileSync, writeFileSync } from 'node:fs';
import * as c from '#lib/lms/commands';

const FIXTURE = `${__dirname}/fixtures/commands.json`;

// One example of every command the app can send. `player: true` means it targets a player.
const examples = [
	{ player: false, cmd: c.players() },
	{ player: false, cmd: c.albums(0, 100) },
	{ player: false, cmd: c.albums(100, 100, 'new') },
	{ player: false, cmd: c.albums(0, 50, 'random', 'abba') },
	{ player: false, cmd: c.artistAlbums(12) },
	{ player: false, cmd: c.albumById(7) },
	{ player: false, cmd: c.artists(0, 100) },
	{ player: false, cmd: c.artists(0, 100, 'beatles') },
	{ player: false, cmd: c.albumTracks(7) },
	{ player: false, cmd: c.search('abba gold') },
	{ player: true, cmd: c.status() },
	{ player: true, cmd: c.queue(0, 100) },
	{ player: true, cmd: c.play() },
	{ player: true, cmd: c.pause() },
	{ player: true, cmd: c.pause(true) },
	{ player: true, cmd: c.pause(false) },
	{ player: true, cmd: c.stop() },
	{ player: true, cmd: c.skip(1) },
	{ player: true, cmd: c.skip(-1) },
	{ player: true, cmd: c.jump(4) },
	{ player: true, cmd: c.seek(83.27) },
	{ player: true, cmd: c.volume(55) },
	{ player: true, cmd: c.mute() },
	// LMS's Volume Control for this device's own player (allowed for no other player).
	{ player: true, cmd: c.volumeControl('0') },
	{ player: true, cmd: c.volumeControl('1') },
	{ player: true, cmd: c.volumeControl('?') },
	{ player: true, cmd: c.power(true) },
	{ player: true, cmd: c.power(false) },
	{ player: true, cmd: c.sleep(1800) },
	{ player: true, cmd: c.sleep(0) },
	{ player: true, cmd: c.queueTimes(4) },
	{ player: true, cmd: c.removeFromQueue(3) },
	{ player: true, cmd: c.moveInQueue(3, 0) },
	{ player: true, cmd: c.clearQueue() },
	{ player: true, cmd: c.shuffle(1) },
	{ player: true, cmd: c.repeat(2) },
	{ player: false, cmd: c.syncGroups() },
	{ player: true, cmd: c.syncWith('AA:BB:CC:DD:EE:01') },
	{ player: true, cmd: c.unsync() },
	{ player: true, cmd: c.nowPlaying() },
	// Transfer (copy-the-list recipe): track lists at the gateway's length limit.
	{ player: true, cmd: c.loadTracks([2112062, 2112063, 2112064], 'load', 1) },
	{ player: true, cmd: c.loadTracks([2112065, 2112066], 'add') },
	{ player: true, cmd: c.loadTracks(c.chunkIds(Array.from({ length: 60 }, (_, i) => 9_000_000 + i))[0]!, 'load', 0) },
	{ player: true, cmd: c.queue(0, 500) },
	{ player: true, cmd: c.enqueue({ album: 7 }, 'play') },
	{ player: true, cmd: c.enqueue({ album: 7 }, 'play', 3) },
	{ player: true, cmd: c.enqueue({ album: 7 }, 'next') },
	{ player: true, cmd: c.enqueue({ album: 7 }, 'add') },
	{ player: true, cmd: c.enqueue({ track: 99 }, 'play') },
	{ player: true, cmd: c.enqueue({ track: 99 }, 'next') },
	{ player: true, cmd: c.enqueue({ artist: 12 }, 'add') },
	{ player: true, cmd: c.enqueue({ playlist: 5 }, 'play', 2) },
	{ player: true, cmd: c.enqueue({ playlist: 5 }, 'next') },
	{ player: false, cmd: c.favourites(0, 500) },
	{ player: false, cmd: c.favourites(0, 500, 'f047f379.0') },
	{ player: true, cmd: c.playFavourite('f047f379.3', 'play') },
	{ player: true, cmd: c.playFavourite('f047f379.3', 'next') },
	{ player: true, cmd: c.playFavourite('f047f379.3', 'add') },
	{ player: false, cmd: c.playlists(0, 500) },
	{ player: false, cmd: c.playlistTracks(5) },
	{ player: false, admin: true, cmd: c.newPlaylist('Road trip') },
	{ player: false, admin: true, cmd: c.renamePlaylist(5, 'Road trip 2') },
	{ player: false, admin: true, cmd: c.deletePlaylist(5) },
	{ player: false, admin: true, cmd: c.addToPlaylist(5, 99) },
	{ player: false, admin: true, cmd: c.removeFromPlaylist(5, 3) },
	{ player: false, admin: true, cmd: c.moveInPlaylist(5, 3, 0) },
	{ player: false, cmd: c.appsList() },
	{ player: false, cmd: c.radiosList() },
	{ player: true, cmd: c.homeMenu() },
	{ player: true, cmd: c.appMenu('spotty')(0, 100) },
	{ player: true, cmd: c.infoMenu('track', 9)(0, 100) },
	{ player: true, cmd: c.infoMenu('album', 7)(0, 100) },
	{ player: true, cmd: c.infoMenu('artist', 12)(100, 50) },
	// My Music: new, random, genres, years, compilations, roles, folders, virtual libraries.
	{ player: false, cmd: c.albums(0, 120, 'new', undefined, { library: '1a2b3c4d' }) },
	{ player: false, cmd: c.albums(0, 60, 'random') },
	{ player: false, cmd: c.albums(120, 120, 'artistalbum', undefined, { genre: 12, library: '1a2b3c4d' }) },
	{ player: false, cmd: c.albums(0, 120, 'yearalbum', undefined, { year: 1999 }) },
	{ player: false, cmd: c.albums(0, 120, 'album', undefined, { year: 0 }) },
	{ player: false, cmd: c.albums(0, 120, 'album', undefined, { compilation: true }) },
	{ player: false, cmd: c.artists(0, 200, undefined, { role: 'ALBUMARTIST' }) },
	{ player: false, cmd: c.artists(200, 200, undefined, { role: 'COMPOSER', library: 'ABCDEF12' }) },
	{ player: false, cmd: c.artists(0, 200, undefined, { genre: 12 }) },
	{ player: false, cmd: c.hasRole('CONDUCTOR') },
	{ player: false, cmd: c.hasRole('BAND', '1a2b3c4d') },
	{ player: false, cmd: c.genres(0, 200) },
	{ player: false, cmd: c.genres(0, 200, '1a2b3c4d', 'jazz') },
	{ player: false, cmd: c.genreById(12) },
	{ player: false, cmd: c.years(0, 500) },
	{ player: false, cmd: c.years(500, 500, '1a2b3c4d') },
	{ player: false, cmd: c.musicFolder(0, 200) },
	{ player: false, cmd: c.musicFolder(200, 200, 4321) },
	{ player: false, cmd: c.libraries() },
	{ player: true, cmd: c.enqueue({ genre: 12 }, 'play') },
	{ player: true, cmd: c.enqueue({ genre: 12 }, 'add') },
	{ player: true, cmd: c.enqueue({ year: 1999 }, 'play') },
	{ player: true, cmd: c.enqueue({ year: 0 }, 'add') },
	{ player: true, cmd: c.enqueue({ folder: 4321 }, 'play') },
	{ player: true, cmd: c.enqueue({ folder: 4321 }, 'next') },
	{ player: true, cmd: c.infoMenu('genre', 12)(0, 100) },
	{ player: true, cmd: c.infoMenu('year', 1999)(0, 100) },
	{ player: true, cmd: c.infoMenu('folder', 4321)(0, 100) },
	{ player: false, cmd: c.albumsByIds([7, 12, 3]) },
	{ player: false, cmd: c.tracksByIds([101, 102]) },
	// Wave 2 part 2: credits and contributor roles, A–Z indexes, grouped search.
	{ player: false, cmd: c.trackCredits(9) },
	{ player: false, cmd: c.roleTrack(12, 'COMPOSER') },
	{ player: false, cmd: c.roleTrack(12, 'TRACKARTIST') },
	{ player: false, cmd: c.roleAlbumCount(12, 'CONDUCTOR') },
	{ player: false, cmd: c.artistAlbums(12, 'BAND') },
	{ player: false, cmd: c.albums(0, 120, 'album', undefined, { library: '1a2b3c4d' }, true) },
	{ player: false, cmd: c.albums(0, 120, 'album', undefined, { artist: 12, role: 'COMPOSER' }) },
	{ player: false, cmd: c.artists(0, 200, undefined, { role: 'ALBUMARTIST' }, true) },
	{ player: false, cmd: c.searchAll('blue train') },
	{ player: false, cmd: c.searchTracks('blue train', 20, 40) },
	{ player: false, cmd: c.searchPlaylists('blue train', 0, 40) },
	{ player: false, cmd: c.albums(40, 40, 'album', 'blue train') },
	{ player: false, cmd: c.artists(40, 40, 'blue train') },
	{ player: true, cmd: c.shuffle(2) },
	{ player: true, cmd: c.shuffle(0) },
	// Classical works (issue #56): ids and a search term only; a work plays by its track ids.
	{ player: false, cmd: c.worksCount() },
	{ player: false, cmd: c.worksCount('1a2b3c4d') },
	{ player: false, cmd: c.works(0, 200) },
	{ player: false, cmd: c.works(200, 200, 'symphony', { genre: 12, library: '1a2b3c4d' }) },
	{ player: false, cmd: c.composerWorks(12) },
	{ player: false, cmd: c.composerWorks(12, '1a2b3c4d') },
	{ player: false, cmd: c.workById(4) },
	{ player: false, cmd: c.workRecordings(4) },
	{ player: false, cmd: c.workRecordings(4, '1a2b3c4d') },
	...c.placeTracks([101, 102, 103], 'play').map((cmd) => ({ player: true, cmd })),
	...c.placeTracks([101, 102, 103], 'next').map((cmd) => ({ player: true, cmd })),
	...c.placeTracks([101, 102, 103], 'add').map((cmd) => ({ player: true, cmd })),
];

test('builders match the fixture the gateway policy is tested against', () => {
	const json = JSON.stringify(examples, null, 1) + '\n';
	if (process.env.UPDATE_FIXTURES) writeFileSync(FIXTURE, json);
	expect(JSON.parse(readFileSync(FIXTURE, 'utf8'))).toEqual(examples);
});

test('ids must be positive integers', () => {
	expect(c.id(7)).toBe(7);
	expect(c.id('42')).toBe(42);
	for (const bad of [0, -1, 1.5, NaN, '7 ', '7;rescan', 'abc', '', null, undefined, {}, '1'.repeat(20)]) {
		expect(() => c.id(bad)).toThrow(RangeError);
	}
	expect(() => c.albumTracks('1 OR 1=1' as unknown as number)).toThrow(RangeError);
});

test('player ids must look like MAC addresses', () => {
	expect(c.playerId('AA:BB:cc:00:11:22')).toBe('aa:bb:cc:00:11:22');
	for (const bad of ['', 'aa:bb:cc:00:11', 'aa:bb:cc:00:11:22:33', '../x', 'aa-bb-cc-00-11-22']) {
		expect(() => c.playerId(bad)).toThrow(RangeError);
	}
});

test('search text is printable and bounded', () => {
	expect(c.search('a\nb\u0000c')).toEqual(['search', 0, 20, 'term:a b c']);
	const long = c.search('x'.repeat(1000))[3] as string;
	expect(long.length).toBeLessThanOrEqual(205);
});

test('paging is clamped to what the gateway allows', () => {
	expect(c.albums(-5, 10_000)).toEqual(['albums', 0, 500, c.ALBUM_TAGS, 'sort:album']);
	expect(c.queue(0, 0)[2]).toBe(1);
	expect(c.volume(150)).toEqual(['mixer', 'volume', 100]);
	expect(c.volume(-3)).toEqual(['mixer', 'volume', 0]);
	expect(c.seek(-10)).toEqual(['time', 0]);
});

// Sent only for this device's own player. The three commands are in the shared fixture
// (tests/fixtures/commands.json, via `examples`) as player commands, which the gateway's
// `web_app_commands_are_allowed` admits for the caller's own player only.
test('this player’s Volume Control: exactly the three values the gateway allows', () => {
	expect(c.volumeControl('0')).toEqual(['playerpref', 'digitalVolumeControl', '0']);
	expect(c.volumeControl('1')).toEqual(['playerpref', 'digitalVolumeControl', '1']);
	expect(c.volumeControl('?')).toEqual(['playerpref', 'digitalVolumeControl', '?']);
	for (const bad of ['2', '', '0; rescan', 0, 1, null]) expect(c.volumeControl(bad as '0')).toEqual(['playerpref', 'digitalVolumeControl', '?']);
});

test('enqueue never produces a URL or path form', () => {
	for (const e of examples) {
		for (const arg of e.cmd) expect(String(arg)).not.toMatch(/url:|:\/\/|^\/|file:/);
	}
});

test('cover paths only for real cover ids', () => {
	expect(c.coverPath('1a2b3c4d')).toBe('music/1a2b3c4d/cover_300x300');
	expect(c.coverPath(123, 120)).toBe('music/123/cover_120x120');
	expect(c.coverPath('123', 5000)).toBe('music/123/cover_1000x1000');
	for (const bad of ['', '../../etc', 'http://x/y', '-1', 'zz', '1a2b/../../x', null, 0, -4]) {
		expect(c.coverPath(bad)).toBeNull();
	}
});

// Regression (issue #37): a stream's artwork comes as `/imageproxy/<url>/image.<ext>` with no
// size, which LMS answers with a redirect the gateway never follows, and a stream's coverid is
// its negative id. Streams showed no artwork at all.
test("a track's artwork is its cover by id, or a stream's artwork through the image proxy, sized", () => {
	expect(c.trackCover({ coverid: 'deadbeef' }, 96)).toBe('music/deadbeef/cover_96x96');
	expect(c.trackCover({ artwork_track_id: 42 }, 96)).toBe('music/42/cover_96x96');
	expect(
		c.trackCover(
			{ coverid: -123, artwork_url: '/imageproxy/https%3A%2F%2Fimages.example.com%2Fic%2F320x320%2Fp0abcd.jpg/image.jpg' },
			800,
		),
	).toBe('imageproxy/https%3A%2F%2Fimages.example.com%2Fic%2F320x320%2Fp0abcd.jpg/image_800x800');
	expect(c.trackCover({ coverid: '-123', artwork_url: 'https://images.example.com/a.png' })).toBe(
		'imageproxy/https%3A%2F%2Fimages.example.com%2Fa.png/image_300x300',
	);
	// A library cover wins over a stream image; nothing to show is null, never a bogus path.
	expect(c.trackCover({ coverid: 'deadbeef', artwork_url: 'https://images.example.com/a.png' })).toBe('music/deadbeef/cover_300x300');
	expect(c.trackCover({ coverid: -9 })).toBeNull();
	expect(c.trackCover({ coverid: -9, artwork_url: 'javascript:alert(1)' })).toBeNull();
	expect(c.trackCover(undefined)).toBeNull();
	expect(c.trackCover(null)).toBeNull();
});

test('in-app links only for real ids', () => {
	expect(c.link('album', 7)).toBe('#/album/7');
	expect(c.link('artist', '12,34')).toBe('#/artist/12');
	for (const bad of ['javascript:alert(1)', '"><img src=x>', '', null, -1, '1e3', '../x']) {
		expect(c.link('artist', bad)).toBeNull();
	}
});

test('favourite ids are validated like the gateway does', () => {
	expect(c.itemId('f047f379.3')).toBe('f047f379.3');
	for (const bad of ['', 'a b', 'x;rescan', '../x', 'a/b', 'x'.repeat(129), 7, null]) {
		expect(() => c.itemId(bad)).toThrow(RangeError);
	}
	expect(() => c.playFavourite('url:http://x', 'play')).toThrow(RangeError);
});

test('menu images map only to paths the gateway relays', () => {
	expect(c.imagePath('html/images/favorites.png')).toBe('html/images/favorites.png');
	expect(c.imagePath('/plugins/cache/icons/radiolocal.png')).toBe('plugins/cache/icons/radiolocal.png');
	expect(c.imagePath('plugins/Spotty/html/images/icon.png')).toBe('plugins/Spotty/html/images/icon.png');
	expect(c.imagePath('https://img.example.com/a.jpg', 100)).toBe(
		'imageproxy/https%3A%2F%2Fimg.example.com%2Fa.jpg/image_100x100',
	);
	// LMS's own proxied form (what status and menus carry) is asked for at a size: LMS answers
	// the unsized `image.png` with a redirect, not an image (issue #37).
	expect(c.imagePath('/imageproxy/https%3A%2F%2Fcdn.example.com%2Fb.png/image.png')).toBe(
		'imageproxy/https%3A%2F%2Fcdn.example.com%2Fb.png/image_300x300',
	);
	expect(c.imagePath('imageproxy/https%3a%2f%2fcdn.example.com%2Fb.png/image_300x300_o', 96)).toBe(
		'imageproxy/https%3a%2f%2fcdn.example.com%2Fb.png/image_96x96',
	);
	for (const bad of [
		'html/images/../../etc/passwd.png', 'html//images/x.png', 'html/images/x.php', 'javascript:alert(1)',
		'file:///etc/x.png', 'C:\\x.png', 'plugins/../x.png', 'html/images/%2e%2e/x.png', 42, null, 'x'.repeat(3000),
		// The gateway relays only an encoded http(s) URL here.
		'/imageproxy/abc/image.png', 'imageproxy/file%3A%2F%2F%2Fetc%2Fpasswd/image', 'imageproxy/%ZZ/image',
		'imageproxy/https%3A%2F%2Fx%0A/image', 'imageproxy/https%3A%2F%2Fx/not-image',
	]) {
		expect(c.imagePath(bad), String(bad)).toBeNull();
	}
});

// Regression: an upper-case "%2E" slipped past a lower-case-only check, so
// "imageproxy/x/image/.%2E/.%2E/.%2E/.%2E/me" resolved to /v1/me and carried the bearer token.
test('art paths cannot climb out of /v1/art with dots in any encoding', () => {
	const climbs = [
		'imageproxy/x/image/.%2E/.%2E/.%2E/.%2E/me',
		'imageproxy/x/image/%2E%2E/%2E%2E/%2E%2E/me',
		'imageproxy/x/image/%2e%2E/%2E%2e/me',
		'imageproxy/x/image/.%2e/.%2e/me',
		'imageproxy/%2E%2E/image',
		'imageproxy/https%3A%2F%2Fx/image/../../me',
		'imageproxy/https%3A%2F%2Fx/image/%2E%2E%2F%2E%2E%2Fme',
		'imageproxy/x%2F..%2F..%2Fme/image',
		'html/images/%2E%2E/%2E%2E/me.png',
		'html/images/.%2E/x.png',
		'html/images/%252E%252E/x.png', // double encoding
		'html/images/%2F%2E%2E%2Fx.png',
		'html/images\\..\\..\\me.png',
		'html/images/..\\x.png',
		'imageproxy\\https%3A%2F%2Fx\\image',
		'html/images/./x.png',
		'html/images/x.png?/../../me',
		'html/images/x.png#/../../me',
	];
	for (const p of climbs) expect(c.imagePath(p), p).toBeNull();
});

test('sync builders take only well-formed player ids', () => {
	expect(c.syncWith('AA:BB:CC:DD:EE:01')).toEqual(['sync', 'aa:bb:cc:dd:ee:01']);
	expect(c.unsync()).toEqual(['sync', '-']);
	expect(c.syncGroups()).toEqual(['syncgroups', '?']);
	for (const bad of ['', '-', '?', 'aa:bb:cc:dd:ee', 'aa:bb:cc:dd:ee:01 x', 'aa:bb:cc:dd:ee:zz', '../x']) {
		expect(() => c.syncWith(bad), bad).toThrow(RangeError);
	}
});

test('browse filters take only well-formed values', () => {
	const bad: c.Filter[] = [
		{ genre: -1 },
		{ genre: '12;rescan' as unknown as number },
		{ genre: 1.5 },
		{ year: -1 },
		{ year: 10000 },
		{ year: '1999-2000' as unknown as number },
		{ year: 'x' as unknown as number },
		{ artist: 0 },
		{ role: 'FOO' as c.Role },
		{ role: 'albumartist' as c.Role },
		{ role: 'ALBUMARTIST,COMPOSER' as c.Role },
		{ library: '../x' },
		{ library: '/srv/music' },
		{ library: 'file:///srv/music' },
		{ library: 'zz' },
		{ library: 'a'.repeat(33) },
	];
	for (const f of bad) {
		// Albums are not listed by role here, so a role is not looked at (see below).
		if (f.role === undefined) expect(() => c.albums(0, 10, 'album', undefined, f), JSON.stringify(f)).toThrow(RangeError);
		if (f.role !== undefined || f.library !== undefined || f.genre !== undefined) {
			expect(() => c.artists(0, 10, undefined, f), JSON.stringify(f)).toThrow(RangeError);
		}
	}
	// A sort from outside the gateway's list.
	expect(() => c.albums(0, 10, 'newest' as c.AlbumSort)).toThrow(RangeError);
	// No library chosen: no parameter at all.
	expect(c.albums(0, 10, 'new', undefined, { library: null })).toEqual(['albums', 0, 10, c.ALBUM_TAGS, 'sort:new']);
	expect(c.genres(0, 10, null)).toEqual(['genres', 0, 10]);
	// Filters an album list doesn't take are not sent with artists, and vice versa.
	expect(c.artists(0, 10, undefined, { compilation: true, year: 1999 })).toEqual(['artists', 0, 10]);
	// A role narrows albums too (a contributor's albums in that role).
	expect(c.albums(0, 10, 'album', undefined, { role: 'COMPOSER' })).toEqual(['albums', 0, 10, c.ALBUM_TAGS, 'sort:album', 'role_id:COMPOSER']);
	for (const r of c.ROLES) expect(c.role(r)).toBe(r);
});

test('the music folder is browsed by id, never by path or URL', () => {
	expect(c.musicFolder(0, 50)).toEqual(['musicfolder', 0, 50, 'tags:cdt']);
	for (const bad of ['/srv/music', 'file:///srv/music', '../1', '1,2', -1, 0, 1.5, 'url:file:///x', '7 ']) {
		expect(() => c.musicFolder(0, 50, bad as unknown as number), String(bad)).toThrow(RangeError);
		expect(() => c.enqueue({ folder: bad as unknown as number }, 'play'), String(bad)).toThrow(RangeError);
		expect(() => c.infoMenu('folder', bad as unknown as number), String(bad)).toThrow(RangeError);
	}
	expect(() => c.infoMenu('year', -1)).toThrow(RangeError);
	expect(c.infoMenu('year', 0)(0, 10)).toEqual(['yearinfo', 'items', 0, 10, 'year:0', 'menu:1']);
});

test('year links only for real years', () => {
	expect(c.yearLink(1999)).toBe('#/year/1999');
	expect(c.yearLink('0')).toBe('#/year/0');
	for (const bad of ['javascript:alert(1)', '', null, -1, 12345, '19 99', '../x']) expect(c.yearLink(bad)).toBeNull();
	expect(c.link('genre', 12)).toBe('#/genre/12');
	expect(c.link('folder', '"><x')).toBeNull();
});

test('app and info menus validate their names and ids', () => {
	expect(() => c.appMenu('Spotty')).toThrow(RangeError);
	expect(() => c.appMenu('spotty items')).toThrow(RangeError);
	expect(() => c.appMenu('../x')).toThrow(RangeError);
	expect(() => c.infoMenu('track', -1)).toThrow(RangeError);
});

test('album and track lists by id are checked, bounded and put back in order', () => {
	expect(c.albumsByIds([7, 3])).toEqual(['albums', 0, 2, c.ALBUM_TAGS, 'album_id:7,3']);
	expect(c.tracksByIds([5])).toEqual(['titles', 0, 1, c.TRACK_TAGS, 'track_id:5']);
	for (const bad of [[], [0], [-1], [1.5], ['1;rescan' as unknown as number], Array(60).fill(1234567)]) {
		expect(() => c.albumsByIds(bad)).toThrow(RangeError);
		expect(() => c.tracksByIds(bad)).toThrow(RangeError);
	}
	const items = [{ id: 3, t: 'c' }, { id: '7', t: 'a' }, { id: 9, t: 'x' }, { id: 3, t: 'dup' }];
	expect(c.inOrder(items, [7, 3, 4]).map((x) => x.t)).toEqual(['a', 'c']);
});

// --- classical works (issue #56) ---------------------------------------------------------------

test('works commands have exactly the shapes the Rust side sends', () => {
	expect(c.worksCount()).toEqual(['works', 0, 1]);
	expect(c.worksCount(null)).toEqual(['works', 0, 1]);
	expect(c.worksCount('1a2b3c4d')).toEqual(['works', 0, 1, 'library_id:1a2b3c4d']);
	expect(c.works(50, 9999, ' symphony\n ', { genre: 3, library: '1a2b3c4d', year: 1975, artist: 9, role: 'COMPOSER', compilation: true })).toEqual([
		'works', 50, 500, 'search:symphony', 'genre_id:3', 'library_id:1a2b3c4d',
	]);
	expect(c.works(-4, 10, '   ')).toEqual(['works', 0, 10]);
	expect(c.works(0, 10, '\u0000\u001f')).toEqual(['works', 0, 10]);
	expect(c.composerWorks(7)).toEqual(['works', 0, 500, 'artist_id:7', 'role_id:COMPOSER']);
	expect(c.composerWorks(7, '1a2b3c4d')).toEqual(['works', 0, 500, 'artist_id:7', 'role_id:COMPOSER', 'library_id:1a2b3c4d']);
	expect(c.workById(12)).toEqual(['works', 0, 1, 'work_id:12']);
	expect(c.workRecordings(12)).toEqual(['albums', 0, 500, 'tags:lyaaSSj', 'work_id:12']);
	expect(c.workRecordings(12, 'abc')).toEqual(['albums', 0, 500, 'tags:lyaaSSj', 'work_id:12', 'library_id:abc']);
	// No command for a work's tracks on an album: they are picked from the album's tracks.
	expect('recordingTracks' in c).toBe(false);
	// The album's tracks carry roles, work, grouping and performance; status and queue the work.
	expect(c.albumTracks(3)).toEqual(['titles', 0, 500, 'tags:adtlcJKjfxAbh1', 'sort:tracknum', 'album_id:3']);
	for (const t of ['A', 'b', 'h', '1']) expect(c.ALBUM_TRACK_TAGS).toContain(t);
	for (const t of ['A', 'b', 'h', '1']) expect(c.STATUS_TAGS).toContain(t);
	expect(c.QUEUE_TAGS).toContain('b');
	for (const tags of [c.STATUS_TAGS, c.QUEUE_TAGS, c.ALBUM_TRACK_TAGS, c.RECORDING_TAGS]) expect(tags).toMatch(/^tags:[A-Za-z0-9]+$/);
});

test('works commands refuse anything that is not an id', () => {
	const bad: unknown[] = [0, -1, NaN, 1.5, Infinity, '', '7;rescan', '-1', '1,2', 'abc', '1'.repeat(20), null, undefined, {}, [3]];
	for (const v of bad) {
		const n = v as number;
		expect(() => c.composerWorks(n), String(v)).toThrow(RangeError);
		expect(() => c.workById(n), String(v)).toThrow(RangeError);
		expect(() => c.workRecordings(n), String(v)).toThrow(RangeError);
		expect(() => c.albumTracks(n), String(v)).toThrow(RangeError);
		expect(() => c.placeTracks([101, n], 'play'), String(v)).toThrow(RangeError);
	}
	// Ids given as digit strings are numbers once checked (as everywhere else).
	expect(c.workById('12' as unknown as number)).toEqual(['works', 0, 1, 'work_id:12']);
	for (const lib of ['../x', '', 'zz', '1a2b library_id:3c', 7]) {
		const l = lib as string;
		expect(() => c.worksCount(l), String(lib)).toThrow(RangeError);
		expect(() => c.composerWorks(7, l), String(lib)).toThrow(RangeError);
		expect(() => c.workRecordings(12, l), String(lib)).toThrow(RangeError);
		expect(() => c.works(0, 10, '', { library: l }), String(lib)).toThrow(RangeError);
	}
	expect(() => c.works(0, 10, '', { genre: -3 })).toThrow(RangeError);
});

test('no works command carries a parameter the gateway refuses', () => {
	const all = [
		c.worksCount('1a2b'),
		c.works(0, 10, 'performance:1955 sort:sql=x', { genre: 3, library: '1a2b' }),
		c.composerWorks(7, '1a2b'),
		c.workById(12),
		c.workRecordings(12, '1a2b'),
		c.albumTracks(3),
		...c.placeTracks([1, 2, 3], 'play'),
		...c.placeTracks([1, 2, 3], 'next'),
		...c.placeTracks([1, 2, 3], 'add'),
	];
	for (const cmd of all) {
		for (const arg of cmd.slice(1)) {
			const s = String(arg);
			// A search term is free text: only its own key may start it.
			if (s.startsWith('search:')) continue;
			expect(s).not.toMatch(/^(performance|ignore_work_tracks|url|playlist_name):/);
			expect(s).not.toMatch(/^sort:sql/);
		}
		if (cmd[0] === 'playlistcontrol') expect(cmd.some((a) => String(a).startsWith('work_id:'))).toBe(false);
	}
	// The search text is one argument: nothing in it becomes a parameter of its own.
	expect(c.works(0, 10, 'performance:1955 sort:sql=x')).toEqual(['works', 0, 10, 'search:performance:1955 sort:sql=x']);
});

// LMS answers `titles … work_id:` with only the tracks that name no performance (a recording
// of two performances on one album came back empty), so the gateway refuses `work_id` there:
// a recording's tracks are picked from its album's. No command the app builds may carry it.
test('no command the app builds asks for tracks or plays by work', () => {
	const built = [...examples.map((e) => e.cmd), c.albumTracks(15), c.workRecordings(1), c.workById(1)];
	expect(built.some((cmd) => cmd[0] === 'works')).toBe(true);
	for (const cmd of built) {
		if (cmd[0] === 'titles' || cmd[0] === 'tracks' || cmd[0] === 'playlistcontrol') {
			expect(cmd.filter((a) => /^(work_id|performance|ignore_work_tracks):/.test(String(a))), JSON.stringify(cmd)).toEqual([]);
		}
	}
});

test('a work plays by its track ids: Play, Play next and Add to queue, in lists the gateway takes', () => {
	expect(c.placeTracks([101, 102, 103], 'play')).toEqual([['playlistcontrol', 'cmd:load', 'track_id:101,102,103']]);
	expect(c.placeTracks([101, 102, 103], 'next')).toEqual([['playlistcontrol', 'cmd:insert', 'track_id:101,102,103']]);
	expect(c.placeTracks([101, 102, 103], 'add')).toEqual([['playlistcontrol', 'cmd:add', 'track_id:101,102,103']]);
	expect(c.placeTracks([], 'play')).toEqual([]);
	// A long work: the first part replaces the queue, the rest follow it in order.
	const many = Array.from({ length: 80 }, (_, i) => 9_000_000 + i);
	const parts = c.chunkIds(many);
	expect(parts.length).toBeGreaterThan(1);
	const play = c.placeTracks(many, 'play');
	expect(play.map((x) => x[1])).toEqual(['cmd:load', ...parts.slice(1).map(() => 'cmd:add')]);
	expect(play.map((x) => x[2])).toEqual(parts.map((p) => `track_id:${p.join(',')}`));
	// Play next: LMS puts each insert straight after the current track, so the last part goes
	// first and the work ends up in order.
	const next = c.placeTracks(many, 'next');
	expect(next.map((x) => x[2])).toEqual([...parts].reverse().map((p) => `track_id:${p.join(',')}`));
	expect(next.every((x) => x[1] === 'cmd:insert')).toBe(true);
	for (const cmd of [...play, ...next]) expect(String(cmd[2]).length - 'track_id:'.length).toBeLessThanOrEqual(c.ID_LIST_MAX);
	// As LMS inserts them: the queue then holds the work, in order, after the current track.
	let queue = [1, 2];
	for (const cmd of next) queue = [queue[0]!, ...String(cmd[2]).slice('track_id:'.length).split(',').map(Number), ...queue.slice(1)];
	expect(queue).toEqual([1, ...many, 2]);
});
