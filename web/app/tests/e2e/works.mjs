#!/usr/bin/env node
// End-to-end check of classical works (issue #56) in the web app, in a real browser through
// Playwright, against the demo LMS's invented classical albums. It needs a built gateway (one
// that says `"works": true` in GET /v1/me, plugin 0.9.0 or later), a built web app, python3
// with Pillow (for tools/demo/fake_lms.py) and Playwright with a browser installed. It starts
// the demo LMS and the gateway itself, on loopback, with a throwaway data directory and user.
//
//   GATEWAY=target/debug/anywhere-gateway WEB=web/app/build \
//     PLAYWRIGHT_DIR=web/e2e/node_modules/playwright node web/app/tests/e2e/works.mjs
//
// It signs in, opens Library › Works (composers as headings), a work, its recordings (one album
// holds the work in two performances), opens an album from a recording and checks its groups
// (a work, a piece of no work, a grouping), plays a recording of one performance and checks the
// player's queue holds exactly that performance, plays the work's group from the album page,
// and checks that Now playing shows the work, the movement, the composer and the performer.
// Exit status 1 if a check fails.
//
// PORT (default 19821) is the gateway's; its admin port is PORT+2 and the demo LMS PORT+4.
// BROWSER (default chromium). HEADED=1 shows the browser.
import { spawn, spawnSync } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const env = process.env;
const GATEWAY = env.GATEWAY ?? '';
const WEB = resolve(env.WEB ?? 'web/app/build');
const PORT = Number(env.PORT ?? 19821);
const LMS_PORT = PORT + 4;
const BASE = `http://127.0.0.1:${PORT}/`;
const HEADED = env.HEADED === '1';
if (!GATEWAY || !env.PLAYWRIGHT_DIR) {
	console.error('Set GATEWAY, WEB and PLAYWRIGHT_DIR (see the comment at the top of this file).');
	process.exit(2);
}
const pw = (await import(join(resolve(env.PLAYWRIGHT_DIR), 'index.mjs'))).default;
const engine = pw[env.BROWSER ?? 'chromium'];
const FAKE_LMS = fileURLToPath(new URL('../../../../tools/demo/fake_lms.py', import.meta.url));
const USER = 'works-check';
const PASSWORD = randomBytes(12).toString('base64url');
// The demo's "Bedroom" player (stopped, with an album queued): the one this check plays on.
const PLAYER = 'aa:bb:cc:00:00:05';
const GOLDBERG = 'Goldberg Variations, BWV 988';
const BACH = 'Johann Sebastian Bach';
const wait = (ms) => new Promise((r) => setTimeout(r, ms));

let failures = 0;
const check = (ok, what) => {
	console.log(`  ${ok ? 'ok  ' : 'FAIL'} ${what}`);
	if (!ok) failures++;
};

// --- The demo LMS and the gateway ---------------------------------------------------------
const data = mkdtempSync(join(tmpdir(), 'works-check-'));
const children = [];
/** Wait for `child` to answer at `url` (any answer, or a 2xx when `ok`). */
async function up(child, url, what, ok = true) {
	for (let i = 0; i < 100; i++) {
		if (child.exitCode !== null) throw new Error(`${what} exited with ${child.exitCode}`);
		try {
			const r = await fetch(url);
			if (r.ok || !ok) return;
		} catch {
			/* not yet */
		}
		await wait(200);
	}
	throw new Error(`${what} did not start`);
}
async function start() {
	const lms = spawn('python3', [FAKE_LMS, '--port', String(LMS_PORT)], { stdio: ['ignore', 'ignore', 'inherit'] });
	children.push(lms);
	await up(lms, `http://127.0.0.1:${LMS_PORT}/`, 'the demo LMS (python3 with Pillow)', false);
	// An admin may play on any player (a listener only on those granted).
	const made = spawnSync(GATEWAY, ['admin', '--data-dir', data, 'create-user', USER, '--role', 'admin'], { input: `${PASSWORD}\n`, stdio: ['pipe', 'ignore', 'inherit'] });
	if (made.status !== 0) throw new Error('could not create the user');
	const gw = spawn(
		GATEWAY,
		['serve', '--data-dir', data, '--listen', `127.0.0.1:${PORT}`, '--admin-listen', `127.0.0.1:${PORT + 2}`, '--lms', '127.0.0.1', '--lms-http-port', String(LMS_PORT), '--lms-cli-port', String(LMS_PORT + 1), '--lms-slimproto-port', String(LMS_PORT + 2), '--no-tunnel', '--no-transcode', '--no-analysis', '--static-dir', WEB],
		{ stdio: ['ignore', 'ignore', 'inherit'] },
	);
	children.push(gw);
	await up(gw, `${BASE}healthz`, 'the gateway');
}
async function stop() {
	for (const p of children.splice(0)) {
		p.kill();
		await new Promise((r) => (p.exitCode !== null ? r() : p.once('exit', r)));
	}
	rmSync(data, { recursive: true, force: true });
}
/** The player's queue as the demo LMS has it (read directly, not through the app). */
async function queueOf(player) {
	const r = await fetch(`http://127.0.0.1:${LMS_PORT}/jsonrpc.js`, {
		method: 'POST',
		body: JSON.stringify({ id: 1, method: 'slim.request', params: [player, ['status', 0, 100, 'tags:b1']] }),
	});
	return (await r.json()).result?.playlist_loop ?? [];
}

// --- The check ----------------------------------------------------------------------------
async function run() {
	const browser = await engine.launch({ headless: !HEADED });
	const ctx = await browser.newContext({ serviceWorkers: 'block', locale: 'en-GB', viewport: { width: 1280, height: 800 } });
	const page = await ctx.newPage();
	page.setDefaultTimeout(15_000);
	const errors = [];
	page.on('pageerror', (e) => errors.push(`pageerror: ${e}`));
	const sentToLms = [];
	page.on('request', (r) => {
		if (new URL(r.url()).pathname === '/v1/rpc') sentToLms.push(r.postData() ?? '');
	});
	const text = async (sel) => ((await page.locator(sel).first().textContent().catch(() => '')) ?? '').trim();
	const texts = (sel) => page.locator(sel).evaluateAll((els) => els.map((e) => (e.textContent ?? '').trim()));
	/** Follow an in-app link: the router's own navigation. */
	async function follow(h) {
		await page.evaluate((h) => {
			const a = document.createElement('a');
			a.href = h;
			a.textContent = 'e2e';
			document.body.append(a);
			a.click();
			a.remove();
		}, h);
		await page.waitForFunction((h) => location.hash === h, h, { timeout: 10_000 });
	}

	// Play on the demo's Bedroom (as Settings › This device would choose it).
	await page.goto(BASE);
	await page.evaluate(
		([p, user]) => {
			localStorage.setItem('anywhere.player', p);
			localStorage.setItem(`anywhere.defaultPlayer.${user}`, JSON.stringify({ kind: 'player', id: p }));
			localStorage.setItem('anywhere.playback.mode', 'worklet');
		},
		[PLAYER, USER],
	);
	await page.reload();
	await page.fill('input[autocomplete=username]', USER);
	await page.fill('input[autocomplete=current-password]', PASSWORD);
	await page.click('button[type=submit]');
	await page.waitForSelector('main.content', { timeout: 20_000 });
	console.log('signed in');

	// 1. Library › Works: the composers as headings, their works under them.
	console.log('Library › Works');
	await follow('#/library');
	const worksTab = page.getByRole('tab', { name: 'Works', exact: true });
	check(await worksTab.waitFor().then(() => true, () => false), 'Library has a Works section (the gateway lets works through and the library has some)');
	await worksTab.click();
	await page.waitForSelector('[data-work-row]');
	const composers = await texts('[data-composer-section] h3');
	check(JSON.stringify(composers) === JSON.stringify([BACH, 'Ludwig van Beethoven']), `composers are headings, in LMS's order (${composers.join(', ')})`);
	const beethoven = await page.locator('[data-composer-section]').nth(1).locator('[data-work-row] .name').allTextContents();
	check(beethoven.length === 2 && beethoven[0]?.startsWith('Symphony No. 5'), `Beethoven's works under his name (${beethoven.join(' | ')})`);
	check((await text('[data-work-row="2"] .sub')) === '2 recordings', 'a work on two albums says "2 recordings"');
	await page.fill('[data-works-filter]', 'symph');
	await page.waitForFunction(() => document.querySelectorAll('[data-work-row]').length === 2);
	check((await texts('[data-work-row] .name')).every((t) => t.startsWith('Symphony')), 'searching within works finds the symphonies');
	await page.fill('[data-works-filter]', '');
	await page.waitForFunction(() => document.querySelectorAll('[data-work-row]').length === 3);

	// 2. A work and its recordings.
	console.log('a work and its recordings');
	await page.click('[data-work-row="1"]');
	await page.waitForFunction(() => location.hash === '#/work/1');
	await page.waitForSelector('[data-recording]');
	check((await text('h1')) === GOLDBERG, `the work's page is titled with the work (${await text('h1')})`);
	check((await page.getAttribute('[data-composer-link]', 'href')) === '#/artist/20/composer', 'the composer leads to their page as composer');
	const recordings = await texts('[data-recording] .name');
	const performances = await page.locator('[data-recording]').evaluateAll((els) => els.map((e) => e.querySelector('[data-performance]')?.textContent?.trim() ?? ''));
	check(recordings.length === 3, `three recordings: two albums, one of them in two performances (${recordings.join(' | ')})`);
	check(JSON.stringify(performances) === JSON.stringify(['', '2004', '2019']), `each performance labelled (${performances.join(', ')})`);

	// 3. Play one performance: exactly its tracks, in order.
	await page.locator('[data-recording="2"] [data-recording-play]').click();
	let q = [];
	for (let i = 0; i < 50 && !(q.length === 3 && q.every((t) => t.performance === '2019')); i++) {
		await wait(200);
		q = await queueOf(PLAYER);
	}
	check(q.length === 3 && q.every((t) => t.performance === '2019' && t.work_id === 1), `the 2019 recording's three tracks, and only those, are queued (${q.map((t) => `${t.title}/${t.performance}`).join(', ')})`);
	check(!sentToLms.some((b) => /"work_id:|"performance:/.test(b) && /"titles"|"playlistcontrol"/.test(b)), 'no `titles` or `playlistcontrol` was sent with work_id: or performance:');

	// 4. Open an album from a recording: its tracks in groups.
	console.log('the album, in groups');
	await page.click('[data-recording="0"] [data-recording-link]');
	await page.waitForFunction(() => location.hash === '#/album/16');
	await page.waitForSelector('[data-work-groups]');
	const parts = await page.locator('[data-work-groups] > *').evaluateAll((els) =>
		els.map((e) => ({
			head: e.matches('[data-work-group]') ? (e.querySelector('h2')?.textContent ?? '').trim() : null,
			tracks: [...e.querySelectorAll('ol.tracks .title')].map((t) => (t.textContent ?? '').trim()),
		})),
	);
	check(
		JSON.stringify(parts) ===
			JSON.stringify([
				{ head: GOLDBERG, tracks: ['Aria', 'Variation 1'] },
				{ head: null, tracks: ['Nocturne in E-flat major, Op. 9 No. 2'] },
				{ head: 'Preludes, Op. 28', tracks: ['Prelude No. 4 in E minor', 'Prelude No. 15 in D-flat major'] },
			]),
		`the work, a piece of no work and a grouping, each with its tracks (${parts.map((p) => `${p.head ?? '(plain)'}: ${p.tracks.length}`).join('; ')})`,
	);
	check((await page.getAttribute('[data-work-group="0"] h2 a', 'href')) === '#/work/1', "the work's heading leads to the work");
	await page.waitForFunction(() => !!document.activeElement?.closest('[data-work-group]'), null, { timeout: 5_000 }).catch(() => {});
	check((await page.evaluate(() => document.activeElement?.closest('[data-work-group]')?.getAttribute('data-work-group'))) === '0', 'opened from the recording, its group is in view (its heading has focus)');

	// 5. Play the work from the album: Now playing shows the work and its composer.
	console.log('play the work, and Now playing');
	await page.click('[data-work-group="0"] [data-group-play]');
	for (let i = 0; i < 50; i++) {
		q = await queueOf(PLAYER);
		if (q.length === 2 && q[0]?.title === 'Aria') break;
		await wait(200);
	}
	check(q.length === 2 && q.map((t) => t.title).join() === 'Aria,Variation 1', `the group's two tracks replace the queue (${q.map((t) => t.title).join(', ')})`);
	await follow('#/');
	await page.waitForFunction(() => document.querySelector('[data-np-work]')?.textContent?.trim() === 'Goldberg Variations, BWV 988', null, { timeout: 15_000 }).catch(() => {});
	check((await text('[data-np-work]')) === GOLDBERG, `Now playing shows the work (${await text('[data-np-work]')})`);
	check((await text('.np h1.title')) === 'Aria', `the movement is the title (${await text('.np h1.title')})`);
	check((await text('[data-np-composer]')) === BACH, `and the composer (${await text('[data-np-composer]')})`);
	check((await text('[data-np-performers]')) === 'Theo Brightwater', `and the performer, not LMS's artist (the composer here) (${await text('[data-np-performers]')})`);
	check((await page.getAttribute('[data-np-work] a', 'href')) === '#/work/1', 'the work is a link to its page');

	check(errors.length === 0, `no page errors${errors.length ? `: ${errors.join(' | ')}` : ''}`);
	await browser.close();
}

try {
	await start();
	await run();
} catch (e) {
	console.error(e);
	failures++;
} finally {
	await stop();
}
console.log(failures ? `${failures} FAILED` : 'all passed');
process.exit(failures ? 1 : 0);
