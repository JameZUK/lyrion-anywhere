// Classical works (issue #56), what plays: Now playing shows a track of a work as the work,
// the movement as the title, the composer and the performers (never LMS's plain artist, which
// can be the composer), the work tappable only where works can be browsed; other tracks are as
// they were. The queue names a track's work before its artist.
import { render, waitFor } from '@testing-library/svelte';
import { tick } from 'svelte';
import type { PlayerStatus, Track } from '#lib/lms/types';

const feats = vi.hoisted(() => ({ on: {} as Record<string, boolean> }));
vi.mock('#lib/state/app.svelte', async () => await import('./helpers/fake-app.svelte'));
vi.mock('#lib/state/me', () => ({
	routine: {},
	me: { info: async () => ({ protocol: 2, features: feats.on }) },
}));
const fake = await import('./helpers/fake-app.svelte');
const { serverFeatures } = await import('#lib/state/features.svelte');
const { works } = await import('#lib/state/works.svelte');
const { default: NowPlaying } = await import('../src/routes/+page.svelte');
const { default: QueueList } = await import('#lib/components/QueueList.svelte');
const { default: QueuePage } = await import('../src/routes/queue/+page.svelte');

const P = '02:00:00:00:00:0b';
const HOSTILE = '<img src=x onerror=alert(1)>';
const MOVEMENT: Track = {
	id: 194,
	title: 'I. Allegro con brio',
	// LMS's plain artist: the composer, for this track.
	artist: 'A Composer',
	artist_id: 19,
	album: 'Symphonies',
	album_id: 13,
	work: 'Symphony No. 5',
	work_id: 2,
	composer: 'A Composer',
	conductor: 'A Conductor',
	band: 'An Orchestra',
	trackartist: 'An Orchestra',
	albumartist: 'A Conductor',
	duration: 300,
};
const SONG: Track = { id: 11, title: 'Harbour Lights', artist: 'The Example Quartet', artist_id: 3, album: 'Coastal Hours', album_id: 5, duration: 200 };

class NoObserver {
	observe() {}
	unobserve() {}
	disconnect() {}
	takeRecords() {
		return [];
	}
}
let width = 1280;
beforeAll(() => {
	vi.stubGlobal('IntersectionObserver', NoObserver);
	vi.stubGlobal('ResizeObserver', NoObserver);
	vi.stubGlobal('matchMedia', (q: string) => {
		const min = q.match(/min-width:\s*(\d+)px/);
		return { matches: min ? width >= Number(min[1]) : false, addEventListener() {}, removeEventListener() {} };
	});
	HTMLCanvasElement.prototype.getContext = (() => null) as typeof HTMLCanvasElement.prototype.getContext;
});
afterAll(() => vi.unstubAllGlobals());

const status = (t: Track): PlayerStatus => ({ mode: 'play', time: 30, duration: 300, playlist_cur_index: 0, playlist_tracks: 2, 'mixer volume': 40, playlist_loop: [t, SONG] });
const settle = async () => {
	for (let i = 0; i < 8; i++) {
		await tick();
		await new Promise((r) => setTimeout(r, 0));
	}
};

beforeEach(() => {
	width = 1280;
	fake.calls.length = 0;
	fake.app.players = [{ playerid: P, name: 'Kitchen' }];
	fake.app.playerId = P;
	fake.app.deviceMac = '02:00:00:00:00:0a';
	fake.app.reach = 'online';
	fake.app.now = status(MOVEMENT);
	serverFeatures.reset();
	works.reset();
	feats.on = { works: true };
	fake.handler.rpc = async (_p, c) => (c[0] === 'works' ? { count: 3, works_loop: [] } : {});
});

describe('Now playing', () => {
	test('a movement: the work above the title, then the composer and the performers', async () => {
		const r = render(NowPlaying);
		await settle();
		const info = r.container.querySelector('.np .info')!;
		expect(info.querySelector('[data-np-work]')?.textContent).toBe('Symphony No. 5');
		await waitFor(() => expect(info.querySelector('[data-np-work] a')?.getAttribute('href')).toBe('#/work/2'));
		expect(info.querySelector('h1.title')?.textContent).toBe('I. Allegro con brio');
		expect(info.querySelector('[data-np-composer]')?.textContent).toBe('A Composer');
		// The orchestra and the conductor, each once; never the composer.
		expect(info.querySelector('[data-np-performers]')?.textContent).toBe('An Orchestra, A Conductor');
		// The work comes first, then the title, the composer and the performers.
		const order = ['[data-np-work]', 'h1.title', '[data-np-composer]', '[data-np-performers]', '.album'].map((q) => info.querySelector(q)!);
		for (let i = 1; i < order.length; i++) expect(order[i - 1]!.compareDocumentPosition(order[i]!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
		// LMS's plain artist (the composer here) is not shown as the performer, nor linked.
		expect(info.querySelector('a[href="#/artist/19"]')).toBeNull();
		// The album stays.
		expect(info.querySelector('.album a')?.getAttribute('href')).toBe('#/album/13');
	});

	test('the lines need no feature; the work is only a link where works can be browsed', async () => {
		feats.on = {};
		const r = render(NowPlaying);
		await settle();
		expect(r.container.querySelector('[data-np-work]')?.textContent).toBe('Symphony No. 5');
		expect(r.container.querySelector('[data-np-work] a')).toBeNull();
		expect(r.container.querySelector('[data-np-composer]')?.textContent).toBe('A Composer');
		expect(fake.calls.filter((c) => c.cmd[0] === 'works')).toEqual([]);
	});

	test('a track of no work is as it always was', async () => {
		fake.app.now = status(SONG);
		const r = render(NowPlaying);
		await settle();
		expect(r.container.querySelector('[data-np-work], [data-np-composer], [data-np-performers]')).toBeNull();
		expect(r.container.querySelector('.np .info .artist a')?.getAttribute('href')).toBe('#/artist/3');
		expect(r.container.querySelector('.np .info .artist a')?.textContent).toBe('The Example Quartet');
	});

	test('on a phone: the work above the title, composer and performers beside the album', async () => {
		width = 360;
		const r = render(NowPlaying);
		await settle();
		const phone = r.container.querySelector('[data-np-phone]')!;
		expect(phone.querySelector('[data-np-work]')?.textContent).toBe('Symphony No. 5');
		await waitFor(() => expect(phone.querySelector('[data-np-work] a')?.getAttribute('href')).toBe('#/work/2'));
		expect(phone.querySelector('h1.title')?.textContent).toBe('I. Allegro con brio');
		expect(phone.querySelector('[data-np-credits]')?.textContent).toBe('A Composer · An Orchestra, A Conductor');
		expect(phone.querySelector('.who')?.textContent?.trim()).toBe('A Composer · An Orchestra, A Conductor · Symphonies');
		expect(phone.querySelector('[data-np-work]')!.compareDocumentPosition(phone.querySelector('h1.title')!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
	});

	test('hostile names are text', async () => {
		fake.app.now = status({ ...MOVEMENT, work: HOSTILE, composer: HOSTILE, band: HOSTILE, work_id: '2;x' });
		const r = render(NowPlaying);
		await settle();
		expect(r.container.querySelector('[data-np-work]')?.textContent).toBe(HOSTILE);
		expect(r.container.querySelector('[data-np-work] a')).toBeNull(); // no usable id
		expect(r.container.querySelectorAll('img[onerror], script').length).toBe(0);
	});
});

describe('the queue', () => {
	const queueRows = (c: Element) => [...c.querySelectorAll('.sub')].map((s) => s.textContent);

	test("the peek names a track's work before its artist", async () => {
		fake.handler.rpc = async (_p, c) => (c[0] === 'status' ? { playlist_loop: [MOVEMENT, SONG], playlist_tracks: 2 } : {});
		const r = render(QueueList);
		await waitFor(() => expect(queueRows(r.container)).toEqual(['Symphony No. 5 · A Composer', 'The Example Quartet']));
		expect(fake.calls.find((c) => c.cmd[0] === 'status')?.cmd).toEqual(['status', 0, 30, 'tags:alcdeJKjtb']);
	});

	test("the queue page names a track's work before its artist and album", async () => {
		fake.app.now = null;
		fake.handler.rpc = async (_p, c) => {
			if (c[0] === 'status' && c[1] === '-') return { playlist_tracks: 2 };
			if (c[0] === 'status') return { playlist_loop: [MOVEMENT, SONG].map((t, i) => ({ ...t, 'playlist index': i })), playlist_tracks: 2 };
			return {};
		};
		const r = render(QueuePage);
		await waitFor(() => expect(queueRows(r.container)).toContain('Symphony No. 5 · A Composer · Symphonies'));
		expect(queueRows(r.container)).toContain('The Example Quartet · Coastal Hours');
	});
});
