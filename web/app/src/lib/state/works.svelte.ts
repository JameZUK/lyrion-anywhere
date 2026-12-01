// Classical works (issue #56): may Works be shown here? Only when the gateway lets the works
// queries through (`features.works` in GET /v1/me, plugin 0.9.0) AND the library, or the
// virtual library chosen, has at least one work (`works 0 1` answers a count above 0). An LMS
// before 9.0 has no `works` query: whatever it answers counts as no works. Until both are known,
// Works stays hidden and work titles are plain text. Grouping an album's tracks and the Now
// playing lines need neither, and don't ask.
import { api, app, session } from './app.svelte';
import { loadServerInfo } from './features.svelte';
import { library } from './library.svelte';
import * as cmd from '#lib/lms/commands';
import { worksCount } from '#lib/lms/works';
import type { ServerInfo } from '#lib/api/me';

type Known = 'unknown' | 'yes' | 'no';

class WorksAvailability {
	#state = $state<Known>('unknown');
	#key: string | null = null;

	/** Works can be browsed: the Works entry is shown and work titles are links. */
	get available(): boolean {
		return this.#state === 'yes';
	}

	/** Still finding out. */
	get pending(): boolean {
		return this.#state === 'unknown';
	}

	/**
	 * Find out, once per user, virtual library and library version (a rescan asks again). Call
	 * it from an effect: it reads what it depends on, so the effect runs again when they change.
	 */
	check(): void {
		const lib = library.id;
		const key = `${session.current?.user?.username ?? ''}|${lib ?? ''}|${app.libraryVersion}`;
		if (key === this.#key) return;
		this.#key = key;
		this.#state = 'unknown';
		void this.#ask(key, lib);
	}

	async #ask(key: string, lib: string | null) {
		let info: ServerInfo | null;
		try {
			info = await loadServerInfo();
		} catch {
			info = null;
		}
		if (key !== this.#key) return;
		if (!info) {
			// The gateway couldn't be asked: hidden for now, and asked again next time.
			this.#key = null;
			this.#state = 'no';
			return;
		}
		if (!info.features.works) {
			this.#state = 'no';
			return;
		}
		try {
			const r = await api.rpc<unknown>('', cmd.worksCount(lib));
			if (key === this.#key) this.#state = worksCount(r) > 0 ? 'yes' : 'no';
		} catch {
			// Refused or failed (an LMS before 9.0 has no works): none, until something changes.
			if (key === this.#key) this.#state = 'no';
		}
	}

	/** For tests: forget what was learnt. */
	reset(): void {
		this.#state = 'unknown';
		this.#key = null;
		wanted = null;
	}
}

export const works = new WorksAvailability();

/** A recording chosen on a work's page, for its album page to bring into view. */
let wanted: { album: number; work: number; performance: string | null } | null = null;

/** Remember the recording about to be opened (a work on an album, in one performance). */
export function openRecording(album: number, work: number, performance: string | null): void {
	wanted = { album, work, performance };
}

/**
 * The work and performance to bring into view on this album's page, if its page was opened
 * from a work's recordings; asked once (it is forgotten either way).
 */
export function recordingToShow(album: number): { work: number; performance: string | null } | null {
	const w = wanted;
	wanted = null;
	return w && w.album === album ? { work: w.work, performance: w.performance } : null;
}
