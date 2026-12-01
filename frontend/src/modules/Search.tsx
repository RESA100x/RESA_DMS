import { useCallback, useEffect, useRef, useState } from 'react';
import { open } from '@tauri-apps/plugin-dialog';

import { api, type FileSearch, type FileSearchParams, type SearchIndex } from '../api';
import { openPath, revealPath, thumbUrl } from '../desktop';
import { Badge, ExtBadge, StatTile } from '../ui/bits';
import { formatBytes, formatDate, formatNumber } from '../ui/format';
import { Icon } from '../ui/icons';

const PAGE_SIZE = 100;

/** Extensions the webview can decode itself, so a grid can show the picture. */
const IMAGE_EXTS = new Set(['jpg', 'jpeg', 'png', 'gif', 'webp', 'bmp', 'ico', 'avif', 'svg']);

type ViewMode = 'list' | 'grid';

const VIEW_KEY = 'resa.search.view';

function readView(): ViewMode {
	try {
		return localStorage.getItem(VIEW_KEY) === 'grid' ? 'grid' : 'list';
	} catch {
		return 'list';
	}
}

const UNITS: Record<string, number> = { B: 1, KB: 1024, MB: 1024 ** 2, GB: 1024 ** 3 };

function toBytes(value: string, unit: string): number | undefined {
	const parsed = Number(value.replace(/[^\d.]/g, ''));
	if (!Number.isFinite(parsed) || parsed <= 0) return undefined;
	return Math.round(parsed * (UNITS[unit] ?? 1));
}

/** Quick type filters — the formats this archive actually holds. */
const TYPE_PRESETS: Array<{ label: string; ext: string }> = [
	{ label: 'PDF', ext: 'pdf' },
	{ label: 'Word', ext: 'docx' },
	{ label: 'Excel', ext: 'xlsx' },
	{ label: 'PowerPoint', ext: 'pptx' },
	{ label: 'AutoCAD', ext: 'dwg' },
	{ label: 'تصویر', ext: 'jpg' },
	{ label: 'فشرده', ext: 'zip' }
];

/** Date presets in days back; `custom` opens the two date fields. */
const DATE_PRESETS = [
	{ value: 'all', label: 'همه زمان‌ها' },
	{ value: '7', label: '۷ روز اخیر' },
	{ value: '30', label: '۳۰ روز اخیر' },
	{ value: '365', label: 'یک سال اخیر' },
	{ value: 'custom', label: 'بازهٔ دلخواه' }
];

const SORTS = [
	{ value: 'date', label: 'تاریخ تغییر' },
	{ value: 'name', label: 'نام' },
	{ value: 'size', label: 'حجم' },
	{ value: 'ext', label: 'نوع' },
	{ value: 'path', label: 'مسیر' }
];

const ONLY = [
	{ value: '', label: 'همه فایل‌ها' },
	{ value: 'hashed', label: 'اثر انگشت‌دار' },
	{ value: 'unhashed', label: 'بدون اثر انگشت' },
	{ value: 'error', label: 'خطای خواندن' },
	{ value: 'oversize', label: 'بزرگ‌تر از ۶۴MB' }
];

type OnlyValue = NonNullable<FileSearchParams['only']> | '';
type SortValue = NonNullable<FileSearchParams['sort']>;

/** The filter set as actually applied to the last query. */
interface Applied {
	q: string;
	ext: string;
	prefix: string;
	minBytes?: number;
	maxBytes?: number;
	after?: number;
	before?: number;
	only?: OnlyValue;
	sort: SortValue;
	order: 'asc' | 'desc';
}

export default function Search() {
	// Form state — only read when the user presses «جست‌وجو».
	const [q, setQ] = useState('');
	const [types, setTypes] = useState<Set<string>>(new Set());
	const [extraTypes, setExtraTypes] = useState('');
	const [prefix, setPrefix] = useState('');
	const [minValue, setMinValue] = useState('');
	const [minUnit, setMinUnit] = useState('MB');
	const [maxValue, setMaxValue] = useState('');
	const [maxUnit, setMaxUnit] = useState('MB');
	const [datePreset, setDatePreset] = useState('all');
	const [afterDate, setAfterDate] = useState('');
	const [beforeDate, setBeforeDate] = useState('');
	const [only, setOnly] = useState<OnlyValue>('');
	const [sort, setSort] = useState<SortValue>('date');
	const [order, setOrder] = useState<'asc' | 'desc'>('desc');
	const [filtersOpen, setFiltersOpen] = useState(false);
	const [view, setView] = useState<ViewMode>(readView);

	const [applied, setApplied] = useState<Applied | null>(null);
	const [result, setResult] = useState<FileSearch | null>(null);
	const [index, setIndex] = useState<SearchIndex | null>(null);
	const [offset, setOffset] = useState(0);
	const [loading, setLoading] = useState(false);
	const [reindexing, setReindexing] = useState(false);
	const [message, setMessage] = useState<string | null>(null);
	const requestId = useRef(0);

	const loadIndexStatus = useCallback(async () => {
		try {
			const sources = await api.sources();
			setIndex(sources.search_index);
		} catch {
			setIndex(null);
		}
	}, []);

	useEffect(() => {
		void loadIndexStatus();
	}, [loadIndexStatus]);

	useEffect(() => {
		try {
			localStorage.setItem(VIEW_KEY, view);
		} catch {
			// A private-mode webview can refuse storage; the toggle still works
			// for this session.
		}
	}, [view]);

	const run = useCallback(async (query: Applied, nextOffset: number) => {
		const id = requestId.current + 1;
		requestId.current = id;
		setLoading(true);
		setMessage(null);
		try {
			const page = await api.searchFiles({
				q: query.q || undefined,
				ext: query.ext || undefined,
				prefix: query.prefix || undefined,
				min_bytes: query.minBytes,
				max_bytes: query.maxBytes,
				after: query.after,
				before: query.before,
				only: query.only || undefined,
				sort: query.sort,
				order: query.order,
				limit: PAGE_SIZE,
				offset: nextOffset
			});
			if (requestId.current !== id) return;
			setResult(page);
			setIndex(page.index);
			setOffset(nextOffset);
		} catch (error) {
			if (requestId.current !== id) return;
			setMessage(error instanceof Error ? error.message : String(error));
			setResult(null);
		} finally {
			if (requestId.current === id) setLoading(false);
		}
	}, []);

	const buildApplied = (): Applied => {
		let after: number | undefined;
		let before: number | undefined;
		if (datePreset === 'custom') {
			after = afterDate ? Math.floor(new Date(`${afterDate}T00:00:00`).getTime() / 1000) : undefined;
			before = beforeDate
				? Math.floor(new Date(`${beforeDate}T23:59:59`).getTime() / 1000)
				: undefined;
		} else if (datePreset !== 'all') {
			const days = Number(datePreset);
			after = Math.floor(Date.now() / 1000) - days * 86_400;
		}

		const ext = [
			...types,
			...extraTypes
				.split(/[,،\s]+/)
				.map((value) => value.trim().replace(/^\./, '').toLowerCase())
				.filter(Boolean)
		].join(',');

		return {
			q: q.trim(),
			ext,
			prefix: prefix.trim(),
			minBytes: toBytes(minValue, minUnit),
			maxBytes: toBytes(maxValue, maxUnit),
			after,
			before,
			only,
			sort,
			order
		};
	};

	const submit = () => {
		const next = buildApplied();
		setApplied(next);
		void run(next, 0);
	};

	const reset = () => {
		setQ('');
		setTypes(new Set());
		setExtraTypes('');
		setPrefix('');
		setMinValue('');
		setMaxValue('');
		setDatePreset('all');
		setAfterDate('');
		setBeforeDate('');
		setOnly('');
		setSort('date');
		setOrder('desc');
		setApplied(null);
		setResult(null);
		setMessage(null);
	};

	const changeSort = (value: string) => {
		setSort(value as SortValue);
		if (applied) {
			const next = { ...applied, sort: value as SortValue };
			setApplied(next);
			void run(next, 0);
		}
	};

	const changeOrder = (value: 'asc' | 'desc') => {
		setOrder(value);
		if (applied) {
			const next = { ...applied, order: value };
			setApplied(next);
			void run(next, 0);
		}
	};

	const reindex = async () => {
		setReindexing(true);
		setMessage(null);
		try {
			const status = await api.reindex();
			setIndex(status);
			setMessage(`ایندکس جست‌وجو برای ${formatNumber(status.indexed_rows)} فایل ساخته شد`);
		} catch (error) {
			setMessage(error instanceof Error ? error.message : String(error));
		} finally {
			setReindexing(false);
		}
	};

	const pickFolder = async () => {
		try {
			const picked = await open({ directory: true, multiple: false, title: 'انتخاب پوشه' });
			if (typeof picked === 'string') setPrefix(picked);
		} catch (error) {
			setMessage(error instanceof Error ? error.message : String(error));
		}
	};

	const toggleType = (ext: string) => {
		setTypes((current) => {
			const next = new Set(current);
			if (next.has(ext)) next.delete(ext);
			else next.add(ext);
			return next;
		});
	};

	const items = result?.items ?? [];
	const total = result?.total ?? 0;
	const pageCount = Math.max(1, Math.ceil(total / PAGE_SIZE));
	const page = Math.floor(offset / PAGE_SIZE) + 1;
	const folders = result?.folders ?? [];

	const activeFilters =
		(types.size > 0 ? 1 : 0) +
		(extraTypes.trim() ? 1 : 0) +
		(prefix.trim() ? 1 : 0) +
		(minValue.trim() ? 1 : 0) +
		(maxValue.trim() ? 1 : 0) +
		(datePreset !== 'all' ? 1 : 0) +
		(only ? 1 : 0);

	return (
		<section className="module module--flush">
			<div className="hero hero--compact">
				<div className="hero__search">
					<Icon name="search" size={19} className="hero__search-icon" />
					<input
						className="hero__input"
						value={q}
						onChange={(event) => setQ(event.target.value)}
						onKeyDown={(event) => event.key === 'Enter' && submit()}
						placeholder="بخشی از نام فایل، مثلاً: صورت‌جلسه، فاکتور، نقشه…"
					/>
					<button
						className={filtersOpen ? 'button button--primary' : 'button'}
						onClick={() => setFiltersOpen((open2) => !open2)}
					>
						<Icon name="filter" size={15} />
						فیلترها
						{activeFilters > 0 && <span className="count">{formatNumber(activeFilters)}</span>}
					</button>
					<div className="viewswitch" role="group" aria-label="حالت نمایش">
						<button
							className="viewswitch__button"
							data-on={view === 'list'}
							onClick={() => setView('list')}
							title="نمای فهرست"
							type="button"
						>
							<Icon name="list" size={16} />
						</button>
						<button
							className="viewswitch__button"
							data-on={view === 'grid'}
							onClick={() => setView('grid')}
							title="نمای تصویری"
							type="button"
						>
							<Icon name="grid" size={16} />
						</button>
					</div>
					<button className="button button--primary button--lg" onClick={submit} disabled={loading}>
						{loading ? 'در حال جست‌وجو…' : 'جست‌وجو'}
					</button>
				</div>

				<p className="module__hint">
					جست‌وجو هم نام فایل را می‌بیند و هم نام پوشه‌ها؛ اگر عبارتی را بنویسید که نام یک پوشه است،
					همهٔ فایل‌های داخل آن پوشه هم در نتیجه می‌آیند.
				</p>

				<div className="hero__examples">
					<span className="hero__examples-label">نوع فایل:</span>
					{TYPE_PRESETS.map((preset) => (
						<button
							key={preset.ext}
							className="example"
							data-on={types.has(preset.ext)}
							onClick={() => toggleType(preset.ext)}
							type="button"
						>
							{preset.label}
						</button>
					))}
					<span className="hero__examples-spacer" />
					{index && (
						<Badge tone={index.stale ? 'warning' : 'success'} icon={index.stale ? 'warning' : 'check'}>
							{index.stale
								? `ایندکس قدیمی: ${formatNumber(index.indexed_rows)} از ${formatNumber(index.entries)}`
								: `${formatNumber(index.indexed_rows)} فایل ایندکس‌شده`}
						</Badge>
					)}
					{index?.stale && (
						<button className="button button--sm button--primary" onClick={reindex} disabled={reindexing}>
							{reindexing ? 'در حال ساخت…' : 'ساخت ایندکس'}
						</button>
					)}
					<button className="button button--sm button--ghost" onClick={reset} disabled={loading}>
						پاک‌سازی
					</button>
				</div>
			</div>

			<div className="stack">
				{filtersOpen && (
					<div className="panel panel--filters">
						<div className="search__filter">
							<span className="search__filter-label">مسیر</span>
							<div className="row">
								<input
									className="field field--grow"
									value={prefix}
									onChange={(event) => setPrefix(event.target.value)}
									placeholder="مثلاً D:\\پروژه‌ها"
									dir="ltr"
								/>
								<button className="button" onClick={pickFolder} title="انتخاب پوشه">
									<Icon name="folder" size={15} />
								</button>
							</div>
						</div>

						<div className="search__filter">
							<span className="search__filter-label">حجم</span>
							<div className="row">
								<input
									className="field field--tight"
									value={minValue}
									onChange={(event) => setMinValue(event.target.value)}
									placeholder="از"
									inputMode="decimal"
								/>
								<select
									className="field field--select field--tight"
									value={minUnit}
									onChange={(event) => setMinUnit(event.target.value)}
								>
									{Object.keys(UNITS).map((unit) => (
										<option key={unit} value={unit}>
											{unit}
										</option>
									))}
								</select>
								<input
									className="field field--tight"
									value={maxValue}
									onChange={(event) => setMaxValue(event.target.value)}
									placeholder="تا"
									inputMode="decimal"
								/>
								<select
									className="field field--select field--tight"
									value={maxUnit}
									onChange={(event) => setMaxUnit(event.target.value)}
								>
									{Object.keys(UNITS).map((unit) => (
										<option key={unit} value={unit}>
											{unit}
										</option>
									))}
								</select>
							</div>
						</div>

						<div className="search__filter">
							<span className="search__filter-label">تاریخ تغییر</span>
							<div className="row">
								<select
									className="field field--select field--grow"
									value={datePreset}
									onChange={(event) => setDatePreset(event.target.value)}
								>
									{DATE_PRESETS.map((preset) => (
										<option key={preset.value} value={preset.value}>
											{preset.label}
										</option>
									))}
								</select>
								{datePreset === 'custom' && (
									<>
										<input
											className="field field--tight"
											type="date"
											value={afterDate}
											onChange={(event) => setAfterDate(event.target.value)}
											dir="ltr"
										/>
										<input
											className="field field--tight"
											type="date"
											value={beforeDate}
											onChange={(event) => setBeforeDate(event.target.value)}
											dir="ltr"
										/>
									</>
								)}
							</div>
						</div>

						<div className="search__filter">
							<span className="search__filter-label">وضعیت فایل</span>
							<select
								className="field field--select"
								value={only}
								onChange={(event) => setOnly(event.target.value as OnlyValue)}
							>
								{ONLY.map((option) => (
									<option key={option.value} value={option.value}>
										{option.label}
									</option>
								))}
							</select>
						</div>

						<div className="search__filter">
							<span className="search__filter-label">ترتیب</span>
							<div className="row">
								<select
									className="field field--select field--grow"
									value={sort}
									onChange={(event) => changeSort(event.target.value)}
								>
									{SORTS.map((option) => (
										<option key={option.value} value={option.value}>
											{option.label}
										</option>
									))}
								</select>
								<select
									className="field field--select field--tight"
									value={order}
									onChange={(event) => changeOrder(event.target.value as 'asc' | 'desc')}
								>
									<option value="desc">نزولی</option>
									<option value="asc">صعودی</option>
								</select>
							</div>
						</div>

						<div className="search__filter">
							<span className="search__filter-label">پسوندهای دیگر</span>
							<input
								className="field"
								value={extraTypes}
								onChange={(event) => setExtraTypes(event.target.value)}
								placeholder="rvt, dwg, ifc — با کاما جدا کن"
								dir="ltr"
							/>
						</div>
					</div>
				)}

				{message && <div className="notice notice--live">{message}</div>}

				{folders.length > 0 && (
					<div className="folderstrip">
						<span className="folderstrip__label">
							<Icon name="folder" size={14} />
							پوشه‌های هم‌نام:
						</span>
						{folders.map((folder) => (
							<button
								key={folder.path}
								className="example example--wide"
								title={folder.path}
								onClick={() => {
									setPrefix(folder.path);
									const next = { ...(applied ?? emptyApplied()), prefix: folder.path };
									setApplied(next);
									void run(next, 0);
								}}
							>
								<Icon name="folder" size={13} />
								{folder.name}
								<span className="count">{formatNumber(folder.files)}</span>
							</button>
						))}
					</div>
				)}

				{result && (
					<div className="tiles tiles--sm">
						<StatTile icon="file" value={formatNumber(total)} label="نتیجه" />
						<StatTile icon="database" value={formatBytes(result.total_bytes)} label="حجم" tone="info" />
						<StatTile
							icon="clock"
							value={`${formatNumber(result.took_ms)} ms`}
							label="زمان پاسخ"
							tone="warning"
						/>
					</div>
				)}

				{items.length === 0 ? (
					<ul className="flist">
						<li className="flist__empty">
							{loading
								? 'در حال جست‌وجو…'
								: applied
									? 'نتیجه‌ای با این فیلترها پیدا نشد.'
									: 'یک عبارت بنویس و «جست‌وجو» را بزن.'}
						</li>
					</ul>
				) : view === 'grid' ? (
					<div className="fgrid">
						{items.map((entry) => {
							const thumb = IMAGE_EXTS.has(entry.ext) ? thumbUrl(entry.path) : null;
							return (
								<article className="fcard" key={entry.id}>
									<button
										className="fcard__thumb"
										onClick={() => void openPath(entry.path)}
										title={entry.name}
										type="button"
									>
										<ExtBadge ext={entry.ext} />
										{thumb && (
											<img
												src={thumb}
												alt=""
												loading="lazy"
												decoding="async"
												onError={(event) => event.currentTarget.remove()}
											/>
										)}
									</button>
									<div className="fcard__body">
										<span className="fcard__name" title={entry.name}>
											{entry.name}
										</span>
										<span className="fcard__meta">
											{formatBytes(entry.size)} · {formatDate(entry.modified_at)}
										</span>
									</div>
									<div className="fcard__actions">
										<button
											className="icon-button"
											title="نمایش در ویندوز"
											onClick={() => void revealPath(entry.path)}
											type="button"
										>
											<Icon name="reveal" size={14} />
										</button>
									</div>
								</article>
							);
						})}
					</div>
				) : (
					<ul className="flist">
						{items.map((entry) => (
							<li className="frow" key={entry.id}>
								<ExtBadge ext={entry.ext} />
								<span className="frow__main">
									<span className="frow__title">{entry.name}</span>
									<span className="frow__path" dir="ltr" title={entry.path}>
										{entry.path}
									</span>
								</span>
								<span className="frow__meta">{formatBytes(entry.size)}</span>
								<span className="frow__meta">{formatDate(entry.modified_at)}</span>
								<span className="frow__actions">
									<button
										className="icon-button"
										title="باز کردن فایل"
										onClick={() => void openPath(entry.path)}
									>
										<Icon name="external" size={15} />
									</button>
									<button
										className="icon-button"
										title="نمایش در ویندوز"
										onClick={() => void revealPath(entry.path)}
									>
										<Icon name="reveal" size={15} />
									</button>
								</span>
							</li>
						))}
					</ul>
				)}

				{total > PAGE_SIZE && (
					<div className="search__pager">
						<button
							className="button"
							disabled={offset === 0 || loading}
							onClick={() => applied && run(applied, Math.max(0, offset - PAGE_SIZE))}
						>
							قبلی
						</button>
						<span className="module__hint">
							صفحه {formatNumber(page)} از {formatNumber(pageCount)}
						</span>
						<button
							className="button"
							disabled={page >= pageCount || loading}
							onClick={() => applied && run(applied, offset + PAGE_SIZE)}
						>
							بعدی
						</button>
					</div>
				)}
			</div>
		</section>
	);
}

/** A blank filter set, for the folder chip when nothing has been searched yet. */
function emptyApplied(): Applied {
	return { q: '', ext: '', prefix: '', sort: 'date', order: 'desc' };
}
