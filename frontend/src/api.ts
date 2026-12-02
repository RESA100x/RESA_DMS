const BASE = import.meta.env.VITE_RESA_DMS_API_URL ?? 'http://127.0.0.1:8080';
const USER = import.meta.env.VITE_RESA_DMS_USER ?? 'owner';

/**
 * A URL for a small server-rendered preview of a file on disk. The grid uses
 * this instead of the original file so a page of photos does not make the
 * webview decode hundreds of full-resolution bitmaps.
 */
export function thumbApiUrl(path: string, size = 256): string {
	return `${BASE}/index/thumb?path=${encodeURIComponent(path)}&size=${size}`;
}

export interface FsEntry {
	id: string;
	path: string;
	name: string;
	ext: string;
	size: number;
	modified_at: number;
	hash: string | null;
	state: string;
}

export interface ScanJob {
	id: string;
	state: 'running' | 'done' | 'error';
	phase: 'walk' | 'hash' | 'map' | 'search' | 'done';
	scanned: number;
	indexed: number;
	hashed: number;
	pending: number;
	errors: number;
	current: string;
	message: string;
}

export interface DocumentRecord {
	id: string;
	title: string;
	owner: string;
	doc_type: string | null;
	folder: string | null;
	status: string;
	classification: string;
	keywords: string[];
	metadata: Record<string, string>;
	created_at: string;
	updated_at: string;
}

export interface FileGroup {
	id: string;
	kind: 'duplicate' | 'versions';
	label: string;
	wasted: number;
	total_entries: number;
	total_bytes: number;
	entries: FsEntry[];
}

export interface DeleteReport {
	deleted: string[];
	failed: { path: string; error: string }[];
	freed: number;
}

export interface BackupFile {
	name: string;
	path: string;
	size: number;
	modified_at: number;
}

export interface BackupReport {
	folder: string;
	files: BackupFile[];
	due: boolean;
}

export interface IndexStats {
	entries: number;
	roots: string[];
}

export interface MapBucket {
	name: string;
	files: number;
	bytes: number;
}

export interface FileMap {
	total_files: number;
	total_bytes: number;
	hashed_files: number;
	drives: MapBucket[];
	types: MapBucket[];
	months: MapBucket[];
	from_rollup: boolean;
	rollup: RollupStatus;
}

/** One folder in the file map: subtree totals plus what sits right there. */
export interface FolderNode {
	path: string;
	parent: string;
	name: string;
	files: number;
	bytes: number;
	dirs: number;
	direct_files: number;
	direct_bytes: number;
}

export interface Children {
	prefix: string;
	from_rollup: boolean;
	folders: FolderNode[];
}

/** Whether the folder rollup the map is served from matches the index. */
export interface RollupStatus {
	built: boolean;
	stale: boolean;
	folders: number;
	indexed_entries: number;
	rolled_entries: number;
	built_at: string | null;
}

export interface RollupReport {
	folders: number;
	entries: number;
	elapsed_ms: number;
}

export interface EverythingStatus {
	available: boolean;
	dll: string | null;
	/** The engine executable found on this machine, bundled or installed. */
	engine: string | null;
	detail: string;
	live: boolean;
	admin: boolean | null;
	db_loaded: boolean | null;
	total_items: number | null;
	version: string | null;
}

export interface IndexSources {
	everything: EverythingStatus;
	default: string;
	/** How far the file-name search index has got. */
	search_index: SearchIndex | null;
	/** The scan currently running, if one is. */
	scan: ScanJob | null;
	/** Whether the first full scan ever finished (false means partial index). */
	initial_scan_done: boolean;
}

/** One drive on the machine, as the scan settings page sees it. */
export interface ScanScopeDrive {
	root: string;
	/** Whether the drive is inside the scan scope. */
	included: boolean;
	files: number;
	bytes: number;
}

/** Which drives and folders a scan is allowed to touch. */
export interface ScanScope {
	/** Empty means "every local drive except C:". */
	include_drives: string[];
	exclude_paths: string[];
	default_all: boolean;
	drives: ScanScopeDrive[];
}

/** The scope after saving, plus what the change removed from the index. */
export interface ScanScopeResult extends ScanScope {
	removed: number;
	roots: string[];
}

/** Whether the trigram search index covers the current `fs_entries`. */
export interface SearchIndex {
	indexed_rows: number;
	entries: number;
	stale: boolean;
	built_at: string | null;
}

/** One filtered page of the index, plus the folders whose names match. */
export interface FileSearch {
	total: number;
	total_bytes: number;
	items: FsEntry[];
	folders: FolderNode[];
	took_ms: number;
	index: SearchIndex;
}

export interface FileSearchParams {
	/** Free text matched against the file name (trigram index). */
	q?: string;
	/** Comma-separated extensions. */
	ext?: string;
	/** Search under this folder. */
	prefix?: string;
	min_bytes?: number;
	max_bytes?: number;
	/** Unix seconds. */
	after?: number;
	before?: number;
	only?: 'hashed' | 'unhashed' | 'error' | 'oversize';
	sort?: 'name' | 'size' | 'date' | 'ext' | 'path';
	order?: 'asc' | 'desc';
	limit?: number;
	offset?: number;
}

/** How a folder name is written relative to the name the user typed. */
export type ProjectRelation = 'exact' | 'spelling' | 'transliteration' | 'related';

/** One spelling of a project name among the indexed folders. */
export interface ProjectVariant {
	label: string;
	norm: string;
	skeleton: string;
	script: string;
	relation: ProjectRelation;
	confidence: string;
	/** Pre-ticked in the UI: only exact spellings and one-letter typos. */
	preselected: boolean;
	generic: boolean;
	folders: number;
	files: number;
	bytes: number;
	samples: string[];
}

/** One folder that looks like the project, with what it holds. */
export interface ProjectFolderHit {
	path: string;
	name: string;
	phrase: string;
	phrase_in: 'name' | 'ancestor';
	files: number;
	bytes: number;
	dirs: number;
	relation: ProjectRelation;
	confidence: string;
	/** Inside another hit, so already counted by its parent. */
	nested: boolean;
}

export interface ProjectCandidates {
	query: string;
	query_norm: string;
	query_skeleton: string;
	suggested_name: string;
	variants: ProjectVariant[];
	folders: ProjectFolderHit[];
	variants_total: number;
	folders_total: number;
	files_total: number;
	bytes_total: number;
	generic_skipped: number;
	scanned: number;
	took_ms: number;
}

export interface ProjectFolderRef {
	path: string;
	files: number;
	bytes: number;
	/** What the user recorded about this folder (`قراردادها`, `نقشه‌ها`, …). */
	note?: string | null;
}

export interface GatherReport {
	dry_run: boolean;
	folders: number;
	files: number;
	bytes: number;
	copied: number;
	skipped: number;
	failed: number;
	target: string;
	ran_at: string;
	errors: string[];
}

export interface ProjectRecord {
	id: string;
	name: string;
	/** PARA bucket: `Projects`, `Areas`, `Resources` or `Archive`. */
	bucket: string;
	variants: string[];
	folders: ProjectFolderRef[];
	note: string | null;
	/** The project's own document: what it is, what belongs in it. */
	spec: string | null;
	/** Extensions the project accepts. Empty means every type. */
	accepted_exts: string[];
	created_at: string;
	updated_at: string;
	gathered: GatherReport | null;
}

/** One file a project tracks, with its version and where it was copied. */
export interface ProjectFileRow {
	entry_id: string | null;
	source_path: string;
	library_path: string;
	name: string;
	ext: string;
	hash: string | null;
	size: number;
	modified_at: number;
	version: number | null;
	state: string | null;
	added_at: string;
}

/** A tracked file plus the identity versions are grouped by. */
export interface ProjectFileView extends ProjectFileRow {
	/** Document name with every version marker stripped. */
	base: string;
	marker: string | null;
	verdict: string;
	/** The source file is no longer in the index. */
	missing: boolean;
}

export type VerdictKind =
	| 'new'
	| 'unchanged'
	| 'duplicate'
	| 'modified'
	| 'near-duplicate';

/** How a candidate file relates to what a project already holds. */
export interface FileVerdict {
	path: string;
	name: string;
	ext: string;
	size: number;
	modified_at: number;
	hash: string | null;
	verdict: VerdictKind;
	label: string;
	base: string;
	version: number | null;
	marker: string | null;
	/** The project accepts this file type (an empty accept-list says yes). */
	allowed: boolean;
	matches: string[];
}

export interface ProjectFilesReport {
	action: string;
	checked: number;
	accepted: number;
	forgotten: number;
	/** Files left alone: wrong type, already held, or a dry run. */
	skipped: number;
	target: string;
	verdicts: FileVerdict[];
	errors: string[];
}

/** One folder inside a suggested project: a tickable chip. */
export interface ProposalFolder {
	path: string;
	files: number;
	bytes: number;
	/** Folder names directly under this one (`قراردادها`, `نقشه‌ها`, …). */
	roles: string[];
	include: boolean;
}

/** One project the draft proposes, with its name, bucket and folders. */
export interface ProposalSuggestion {
	id: string;
	name: string;
	bucket: string;
	variants: string[];
	folders: ProposalFolder[];
	files: number;
	bytes: number;
	/** `high | medium | low`. */
	confidence: string;
	reason: string;
	include: boolean;
	/** A registered project that already owns one of these folders. */
	existing_id: string | null;
	existing_name: string | null;
}

/** How many projects the draft would put in each PARA bucket. */
export interface ProposalBucketPlan {
	bucket: string;
	label: string;
	projects: number;
	folders: number;
	files: number;
	bytes: number;
}

/** The saved «وضعیت پیشنهادی»: the whole reviewable draft. */
export interface ProjectProposal {
	built_at: string | null;
	revision: string | null;
	scanned: number;
	min_files: number;
	owned: number;
	took_ms: number;
	suggestions: ProposalSuggestion[];
	buckets: ProposalBucketPlan[];
}

export interface CommitReport {
	created: number;
	folders: number;
	files: number;
	projects: Array<{
		id: string;
		name: string;
		bucket: string;
		folders: number;
		files: number;
	}>;
}

async function request<T>(path: string, init: RequestInit = {}): Promise<T> {
	const response = await fetch(`${BASE}${path}`, {
		...init,
		headers: {
			'x-resa-dms-user': USER,
			...(init.body ? { 'content-type': 'application/json' } : {}),
			...init.headers
		}
	});

	if (!response.ok) {
		const detail = await response.text();
		throw new Error(detail.slice(0, 300) || `HTTP ${response.status}`);
	}

	return (await response.json()) as T;
}

export const api = {
	stats: () => request<IndexStats>('/index/stats'),

	entries: (params: { text?: string; ext?: string; limit?: number }) => {
		const query = new URLSearchParams();
		if (params.text) query.set('text', params.text);
		if (params.ext) query.set('ext', params.ext);
		query.set('limit', String(params.limit ?? 200));
		return request<FsEntry[]>(`/index/entries?${query}`);
	},

	scan: (roots: string[], source: 'auto' | 'walk' | 'everything' = 'auto') =>
		request<ScanJob>('/index/scan', {
			method: 'POST',
			body: JSON.stringify({ roots, source })
		}),

	sources: () => request<IndexSources>('/index/sources'),

	scanScope: () => request<ScanScope>('/index/scope'),

	saveScanScope: (body: { include_drives: string[]; exclude_paths: string[] }) =>
		request<ScanScopeResult>('/index/scope', {
			method: 'PUT',
			body: JSON.stringify(body)
		}),

	mapSummary: () => request<FileMap>('/index/map/summary'),

	mapChildren: (prefix: string) =>
		request<Children>(`/index/map/children?prefix=${encodeURIComponent(prefix)}`),

	mapRebuild: () =>
		request<RollupReport>('/index/map/rebuild', { method: 'POST' }),

	searchFiles: (params: FileSearchParams) => {
		const query = new URLSearchParams();
		if (params.q) query.set('q', params.q);
		if (params.ext) query.set('ext', params.ext);
		if (params.prefix) query.set('prefix', params.prefix);
		if (params.min_bytes !== undefined && params.min_bytes !== null)
			query.set('min_bytes', String(params.min_bytes));
		if (params.max_bytes !== undefined && params.max_bytes !== null)
			query.set('max_bytes', String(params.max_bytes));
		if (params.after) query.set('after', String(params.after));
		if (params.before) query.set('before', String(params.before));
		if (params.only) query.set('only', params.only);
		if (params.sort) query.set('sort', params.sort);
		if (params.order) query.set('order', params.order);
		query.set('limit', String(params.limit ?? 100));
		query.set('offset', String(params.offset ?? 0));
		return request<FileSearch>(`/index/files?${query}`);
	},

	reindex: () => request<SearchIndex>('/index/files/reindex', { method: 'POST' }),

	scanCurrent: () => request<ScanJob | null>('/index/scan/current'),

	job: (id: string) => request<ScanJob>(`/index/jobs/${id}`),

	groups: (kind?: 'duplicate' | 'versions', limit = 200) => {
		const query = new URLSearchParams({ limit: String(limit) });
		if (kind) query.set('kind', kind);
		return request<FileGroup[]>(`/index/groups?${query}`);
	},

	/** Move files to the Windows Recycle Bin and drop them from the index. */
	deleteFiles: (paths: string[]) =>
		request<DeleteReport>('/index/files/delete', {
			method: 'POST',
			body: JSON.stringify({ paths })
		}),

	backups: () => request<BackupReport>('/backup'),

	createBackup: () => request<BackupReport>('/backup', { method: 'POST' }),

	importFiles: (entryIds: string[], project: string, bucket: string) =>
		request<{ imported: DocumentRecord[]; failed: string[] }>('/library/import', {
			method: 'POST',
			body: JSON.stringify({ entry_ids: entryIds, project, bucket })
		}),

	documents: () => request<DocumentRecord[]>('/documents'),

	/** Everything whose name looks like `q`, in Persian or Latin. */
	projectCandidates: (params: { q: string; min_files?: number; limit?: number }) => {
		const query = new URLSearchParams({ q: params.q });
		if (params.min_files !== undefined) query.set('min_files', String(params.min_files));
		if (params.limit !== undefined) query.set('limit', String(params.limit));
		return request<ProjectCandidates>(`/projects/candidates?${query}`);
	},

	projects: () => request<ProjectRecord[]>('/projects'),

	createProject: (body: {
		name: string;
		bucket: string;
		variants: string[];
		folders: string[];
		note?: string;
		spec?: string;
		accepted_exts?: string[];
		folder_notes?: Record<string, string>;
	}) => request<ProjectRecord>('/projects', { method: 'POST', body: JSON.stringify(body) }),

	project: (id: string) => request<ProjectRecord>(`/projects/${id}`),

	updateProject: (
		id: string,
		body: {
			name?: string;
			bucket?: string;
			variants?: string[];
			note?: string;
			spec?: string;
			accepted_exts?: string[];
		}
	) => request<ProjectRecord>(`/projects/${id}`, { method: 'PATCH', body: JSON.stringify(body) }),

	deleteProject: (id: string) =>
		request<{ removed: number }>(`/projects/${id}`, { method: 'DELETE' }),

	updateProjectFolders: (
		id: string,
		body: { folders?: string[]; notes?: Record<string, string>; remove?: string[] }
	) =>
		request<ProjectRecord>(`/projects/${id}/folders`, {
			method: 'POST',
			body: JSON.stringify(body)
		}),

	/** Everything the project tracks, version-ready. */
	projectFiles: (id: string) => request<ProjectFileView[]>(`/projects/${id}/files`),

	/**
	 * `check` only reports what the version rules say; `accept` copies the
	 * files into the project folder; `forget` stops tracking them. An empty
	 * `paths` uses the project's own folders.
	 */
	projectFilesAction: (
		id: string,
		body: { action: 'check' | 'accept' | 'forget'; paths?: string[]; limit?: number }
	) =>
		request<ProjectFilesReport>(`/projects/${id}/files`, {
			method: 'POST',
			body: JSON.stringify(body)
		}),

	gatherProject: (id: string, dryRun: boolean, limit?: number) =>
		request<GatherReport>(`/projects/${id}/gather`, {
			method: 'POST',
			body: JSON.stringify({ dry_run: dryRun, limit })
		}),

	/** The saved «وضعیت پیشنهادی» draft, or an empty one. */
	proposal: () => request<ProjectProposal>('/projects/proposal'),

	/** Read the index and draft a fresh proposal (a few seconds). */
	buildProposal: (body: { min_files?: number; limit?: number } = {}) =>
		request<ProjectProposal>('/projects/proposal/build', {
			method: 'POST',
			body: JSON.stringify(body)
		}),

	/** Save the corrected draft so it survives a restart. */
	saveProposal: (suggestions: ProposalSuggestion[]) =>
		request<ProjectProposal>('/projects/proposal', {
			method: 'PATCH',
			body: JSON.stringify({ suggestions })
		}),

	discardProposal: () =>
		request<{ cleared: boolean }>('/projects/proposal', { method: 'DELETE' }),

	/** Turn the accepted suggestions into real projects. */
	commitProposal: (ids: string[]) =>
		request<CommitReport>('/projects/proposal/commit', {
			method: 'POST',
			body: JSON.stringify({ ids })
		})
};
