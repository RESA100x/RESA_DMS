import { convertFileSrc, invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { open } from '@tauri-apps/plugin-dialog';

export const isDesktop =
	typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;

async function call(command: string, path: string): Promise<void> {
	if (!isDesktop) return;
	await invoke(command, { path });
}

export const openPath = (path: string) => call('open_path', path);
export const revealPath = (path: string) => call('reveal_path', path);

/**
 * A URL the webview can put in `<img src>` for a file on disk, or `null`
 * outside the desktop shell (a browser cannot read `D:\…`).
 *
 * The asset protocol is enabled in `tauri.conf.json`; the scope is the whole
 * machine because the index covers every drive.
 */
export function thumbUrl(path: string): string | null {
	if (!isDesktop) return null;
	try {
		return convertFileSrc(path);
	} catch {
		return null;
	}
}

/** Open an http(s) link in the user's default browser. */
export async function openUrl(url: string): Promise<void> {
	if (!isDesktop) {
		window.open(url, '_blank', 'noopener');
		return;
	}
	await invoke('open_url', { url });
}

/** The native Windows "select a folder" dialog, or `null` outside the shell. */
export async function pickFolder(title = 'انتخاب پوشه'): Promise<string | null> {
	if (!isDesktop) return null;
	const picked = await open({ directory: true, multiple: false, title });
	if (typeof picked === 'string') return picked;
	return Array.isArray(picked) ? (picked[0] ?? null) : null;
}

/** What the «به‌روزرسانی» page needs to know about this machine's setup. */
export interface UpdateConfigView {
	currentVersion: string;
	endpoint: string | null;
	hasToken: boolean;
	defaultEndpoint: string;
}

export interface UpdateCheckReport {
	currentVersion: string;
	available: boolean;
	version: string | null;
	notes: string | null;
	date: string | null;
	status: string;
}

export interface UpdateProgress {
	downloaded: number;
	total: number | null;
}

interface RawConfigView {
	current_version: string;
	endpoint: string | null;
	has_token: boolean;
	default_endpoint: string;
}

interface RawCheckReport {
	current_version: string;
	available: boolean;
	version: string | null;
	notes: string | null;
	date: string | null;
	status: string;
}

function toConfigView(raw: RawConfigView): UpdateConfigView {
	return {
		currentVersion: raw.current_version,
		endpoint: raw.endpoint,
		hasToken: raw.has_token,
		defaultEndpoint: raw.default_endpoint
	};
}

function toCheckReport(raw: RawCheckReport): UpdateCheckReport {
	return {
		currentVersion: raw.current_version,
		available: raw.available,
		version: raw.version,
		notes: raw.notes,
		date: raw.date,
		status: raw.status
	};
}

export async function updateConfigGet(): Promise<UpdateConfigView | null> {
	if (!isDesktop) return null;
	const raw = await invoke<RawConfigView>('update_config_get');
	return toConfigView(raw);
}

export async function updateConfigSet(input: {
	endpoint?: string | null;
	token?: string | null;
	clearToken?: boolean;
}): Promise<UpdateConfigView | null> {
	if (!isDesktop) return null;
	const raw = await invoke<RawConfigView>('update_config_set', {
		endpoint: input.endpoint ?? null,
		token: input.token ?? null,
		clearToken: input.clearToken ?? false
	});
	return toConfigView(raw);
}

export async function updateCheck(): Promise<UpdateCheckReport | null> {
	if (!isDesktop) return null;
	const raw = await invoke<RawCheckReport>('update_check');
	return toCheckReport(raw);
}

export async function updateInstall(): Promise<void> {
	if (!isDesktop) return;
	await invoke('update_install');
}

export async function updateLast(): Promise<UpdateCheckReport | null> {
	if (!isDesktop) return null;
	const raw = await invoke<RawCheckReport | null>('update_last');
	return raw ? toCheckReport(raw) : null;
}

export async function onUpdateProgress(
	cb: (progress: UpdateProgress) => void
): Promise<UnlistenFn> {
	if (!isDesktop) return () => {};
	return listen<UpdateProgress>('update://progress', (event) => cb(event.payload));
}

export async function onUpdateInstalled(cb: () => void): Promise<UnlistenFn> {
	if (!isDesktop) return () => {};
	return listen('update://installed', () => cb());
}
