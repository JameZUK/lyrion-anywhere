// The guard that stops timers a test file leaves running (tests/helpers/timer-guard.ts):
// a regression test for the CI run that failed with "document is not defined" from the app
// state's poll, fired after its test file's environment had been taken down.
import { pendingTimers, stopLeftoverTimers } from './helpers/timer-guard';

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));

test('an interval left running is stopped, and never fires again', async () => {
	let fired = 0;
	setInterval(() => fired++, 5);
	await wait(30);
	expect(fired).toBeGreaterThan(0);
	expect(stopLeftoverTimers()).toBeGreaterThan(0);
	const at = fired;
	await wait(40);
	expect(fired).toBe(at);
	expect(pendingTimers()).toBeLessThanOrEqual(1); // at most this test's own wait
});

test('a timeout that has not fired yet is stopped too', async () => {
	let fired = false;
	setTimeout(() => {
		fired = true;
	}, 20);
	stopLeftoverTimers();
	await wait(50);
	expect(fired).toBe(false);
});

test('timers that finished or were cleared are forgotten, so the list does not grow', async () => {
	stopLeftoverTimers();
	const before = pendingTimers();
	for (let i = 0; i < 50; i++) setTimeout(() => {}, 0);
	const kept = setInterval(() => {}, 1000);
	await wait(20);
	expect(pendingTimers()).toBe(before + 1); // only the interval
	clearInterval(kept);
	expect(pendingTimers()).toBe(before);
});

test('arguments and return values pass through unchanged', async () => {
	const got = await new Promise<unknown[]>((resolve) => setTimeout((...a: unknown[]) => resolve(a), 1, 'a', 2));
	expect(got).toEqual(['a', 2]);
	const id = setTimeout(() => {}, 1000);
	expect(id).toBeTruthy();
	clearTimeout(id);
});
