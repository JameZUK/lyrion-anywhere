// Timers a test file leaves running. The app state polls every two seconds once started,
// and several tests start it without ever signing out; when such a timer fired after the
// file's jsdom environment had been taken down, the callback met no `document` and Vitest
// failed the whole run on the unhandled error, though every test had passed (CI,
// 2026-12-01; never seen here, since it needs the tear-down to lose the race).
//
// The guard notes every interval and timeout made through the globals and clears those
// still pending once the file's tests are done (see tests/setup.ts).

type Timer = ReturnType<typeof setTimeout>;

const pending = new Set<Timer>();
let installed = false;

/** Wrap the global timer functions so that what they start is known. Once per file. */
export function installTimerGuard(): void {
	if (installed) return;
	installed = true;
	const g = globalThis as typeof globalThis & Record<string, unknown>;
	const { setInterval: interval, setTimeout: timeout, clearInterval: stopInterval, clearTimeout: stopTimeout } = globalThis;
	g.setInterval = ((...a: Parameters<typeof setInterval>) => {
		const id = interval(...a);
		pending.add(id);
		return id;
	}) as typeof setInterval;
	g.setTimeout = ((fn: (...args: unknown[]) => void, ms?: number, ...rest: unknown[]) => {
		const id: Timer = timeout(
			(...args: unknown[]) => {
				pending.delete(id);
				fn(...args);
			},
			ms,
			...rest,
		);
		pending.add(id);
		return id;
	}) as typeof setTimeout;
	g.clearInterval = ((id?: Timer) => {
		if (id !== undefined) pending.delete(id);
		stopInterval(id);
	}) as typeof clearInterval;
	g.clearTimeout = ((id?: Timer) => {
		if (id !== undefined) pending.delete(id);
		stopTimeout(id);
	}) as typeof clearTimeout;
}

/** How many timers made through the globals are still pending. */
export const pendingTimers = (): number => pending.size;

/** Clear every timer still pending; returns how many there were. */
export function stopLeftoverTimers(): number {
	const n = pending.size;
	for (const id of pending) {
		clearInterval(id);
		clearTimeout(id);
	}
	pending.clear();
	return n;
}
