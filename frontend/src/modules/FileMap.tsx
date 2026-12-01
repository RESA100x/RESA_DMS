import { useCallback, useEffect, useMemo, useState } from 'react';

import {
	api,
	type Children,
	type FileMap as FileMapData,
	type FolderNode,
	type FsEntry,
	type MapBucket
} from '../api';
import { openPath, revealPath } from '../desktop';
import { StatTile } from '../ui/bits';
import { formatBytes, formatNumber } from '../ui/format';
import { Icon } from '../ui/icons';
import { colorAt } from '../ui/palette';
import { foldSmall, squarify } from './treemap';

type SortKey = 'bytes' | 'files' | 'name';
type Colored = FolderNode & { color: string };

function Bars({
	title,
	buckets,
	onPick
}: {
	title: string;
	buckets: MapBucket[];
	onPick?: (bucket: MapBucket) => void;
}) {
	const max = buckets.reduce((peak, bucket) => Math.max(peak, bucket.bytes), 0) || 1;
	return (
		<div className="map__panel">
			<h3 className="section__title">{title}</h3>
			<ul className="bars">
				{buckets.length === 0 && <li className="empty">داده‌ای نیست.</li>}
				{buckets.map((bucket, index) => (
					<li className="bars__row" key={bucket.name}>
						<button
							className="bars__label"
							onClick={() => onPick?.(bucket)}
							disabled={!onPick}
							title={bucket.name}
						>
							{bucket.name}
						</button>
						<span className="bars__track">
							<span
								className="bars__fill"
								style={{
									width: `${Math.max(1, (bucket.bytes / max) * 100)}%`,
									background: colorAt(index)
								}}
							/>
						</span>
						<span className="list__meta">{formatNumber(bucket.files)}</span>
						<span className="list__meta">{formatBytes(bucket.bytes)}</span>
					</li>
				))}
			</ul>
		</div>
	);
}

/** Split a folder prefix into breadcrumb levels, outermost first. */
function crumbs(prefix: string): Array<{ label: string; path: string }> {
	const trail = [{ label: 'نمای کلی', path: '' }];
	if (!prefix) return trail;

	const parts = prefix.split('\\');
	let current = parts[0];
	trail.push({ label: current, path: current });
	for (let index = 1; index < parts.length; index += 1) {
		current = `${current}\\${parts[index]}`;
		trail.push({ label: parts[index], path: current });
	}
	return trail;
}

function parentPrefix(prefix: string): string {
	const cut = prefix.lastIndexOf('\\');
	if (cut < 0) return '';
	return cut <= 2 ? prefix.slice(0, 2) : prefix.slice(0, cut);
}

export default function FileMap({
	focus,
	onFocus
}: {
	focus: string | null;
	onFocus: (path: string | null) => void;
}) {
	const [map, setMap] = useState<FileMapData | null>(null);
	const [prefix, setPrefix] = useState('');
	const [children, setChildren] = useState<Children | null>(null);
	const [selected, setSelected] = useState<FolderNode | null>(null);
	const [loading, setLoading] = useState(false);
	const [rebuilding, setRebuilding] = useState(false);
	const [message, setMessage] = useState<string | null>(null);
	const [sortKey, setSortKey] = useState<SortKey>('bytes');
	const [sortDir, setSortDir] = useState<'asc' | 'desc'>('desc');
	const [filter, setFilter] = useState('');
	const [topFiles, setTopFiles] = useState<FsEntry[]>([]);
	const [topLoading, setTopLoading] = useState(false);

	const loadSummary = useCallback(async () => {
		try {
			setMap(await api.mapSummary());
		} catch {
			setMap(null);
		}
	}, []);

	const loadChildren = useCallback(async (next: string) => {
		setLoading(true);
		try {
			setChildren(await api.mapChildren(next));
		} catch {
			setChildren(null);
		} finally {
			setLoading(false);
		}
	}, []);

	useEffect(() => {
		void loadSummary();
	}, [loadSummary]);

	useEffect(() => {
		void loadChildren(prefix);
	}, [loadChildren, prefix]);

	// Deep link from the dashboard: jump straight into a drive or folder.
	useEffect(() => {
		if (focus === null) return;
		setSelected(null);
		setFilter('');
		setPrefix(focus);
		onFocus(null);
	}, [focus, onFocus]);

	// The biggest files *inside* the current folder, so the map answers the
	// question people actually ask: "what is eating this folder?"
	useEffect(() => {
		let cancelled = false;
		setTopLoading(true);
		void api
			.searchFiles({
				prefix: prefix || undefined,
				sort: 'size',
				order: 'desc',
				limit: 8
			})
			.then((result) => {
				if (!cancelled) setTopFiles(result.items);
			})
			.catch(() => {
				if (!cancelled) setTopFiles([]);
			})
			.finally(() => {
				if (!cancelled) setTopLoading(false);
			});
		return () => {
			cancelled = true;
		};
	}, [prefix]);

	const folders = children?.folders ?? [];
	const levelBytes = folders.reduce((total, folder) => total + folder.bytes, 0);

	// Fold the long tail once, then colour it once, so the treemap and the
	// share bar agree on both order and colour.
	const colored = useMemo<Colored[]>(() => {
		const folded = foldSmall(folders, (folder) => folder.bytes, 0.004, (small) => ({
			path: '',
			parent: prefix,
			name: `سایر (${formatNumber(small.length)} پوشه)`,
			files: small.reduce((total, folder) => total + folder.files, 0),
			bytes: small.reduce((total, folder) => total + folder.bytes, 0),
			dirs: small.length,
			direct_files: 0,
			direct_bytes: 0
		}));
		return [...folded]
			.sort((a, b) => b.bytes - a.bytes)
			.map((folder, index) => ({ ...folder, color: colorAt(index) }));
	}, [folders, prefix]);

	const tiles = useMemo(() => squarify(colored, (folder) => folder.bytes), [colored]);

	const sortedFolders = useMemo(() => {
		const needle = filter.trim().toLowerCase();
		const list = needle
			? folders.filter((folder) => folder.name.toLowerCase().includes(needle))
			: folders;
		const direction = sortDir === 'asc' ? 1 : -1;
		return [...list].sort((a, b) => {
			if (sortKey === 'name') return a.name.localeCompare(b.name, 'fa') * direction;
			return (a[sortKey] - b[sortKey]) * direction;
		});
	}, [folders, filter, sortKey, sortDir]);

	const toggleSort = (key: SortKey) => {
		if (sortKey === key) {
			setSortDir((value) => (value === 'asc' ? 'desc' : 'asc'));
		} else {
			setSortKey(key);
			setSortDir(key === 'name' ? 'asc' : 'desc');
		}
	};

	const rebuild = async () => {
		setRebuilding(true);
		setMessage(null);
		try {
			const report = await api.mapRebuild();
			setMessage(
				`نقشه از ${formatNumber(report.entries)} فایل در ${formatNumber(
					report.folders
				)} پوشه ساخته شد (${(report.elapsed_ms / 1000).toFixed(0)} ثانیه)`
			);
			await Promise.all([loadSummary(), loadChildren(prefix)]);
		} catch (error) {
			setMessage(error instanceof Error ? error.message : String(error));
		} finally {
			setRebuilding(false);
		}
	};

	const drill = (folder: FolderNode) => {
		if (!folder.path) return;
		setSelected(null);
		setFilter('');
		setPrefix(folder.path);
	};

	const rollup = map?.rollup;

	return (
		<section className="module module--flush">
			<div className="toolbar">
				<span className="module__hint">
					اندازهٔ هر پوشه به‌نسبت حجم واقعی — برای ورود به پوشه روی آن بزنید
				</span>
				<div className="toolbar__group">
					{rollup?.stale && (
						<button className="button button--primary" onClick={rebuild} disabled={rebuilding}>
							{rebuilding ? 'در حال ساخت…' : 'ساخت نقشه'}
						</button>
					)}
					<button
						className="button button--ghost"
						onClick={() => void Promise.all([loadSummary(), loadChildren(prefix)])}
						disabled={loading}
					>
						<Icon name="refresh" size={15} />
						{loading ? 'در حال خواندن…' : 'به‌روزرسانی'}
					</button>
				</div>
			</div>

			<div className="stack">
				<div className="tiles tiles--sm">
					<StatTile
						icon="file"
						value={formatNumber(map?.total_files ?? 0)}
						label="کل فایل‌ها"
					/>
					<StatTile
						icon="database"
						value={formatBytes(map?.total_bytes ?? 0)}
						label="حجم کل"
						tone="info"
					/>
					<StatTile
						icon="folder"
						value={formatNumber(rollup?.folders ?? 0)}
						label="پوشه‌های نقشه"
						tone="warning"
					/>
					<StatTile
						icon="layers"
						value={formatNumber(folders.length)}
						label="زیرپوشهٔ این سطح"
						tone="success"
					/>
				</div>

				{message && <div className="notice">{message}</div>}
				{rollup?.stale && (
					<div className="notice notice--warning">
						نقشه با ایندکس فعلی هم‌خوان نیست؛ دکمه «ساخت نقشه» را بزنید (برای ایندکس فعلی{' '}
						{formatNumber(rollup.indexed_entries)} فایل).
					</div>
				)}

				<nav className="crumbs">
					{crumbs(prefix).map((crumb, index, all) => (
						<span key={crumb.path || 'root'} className="crumbs__item">
							<button
								className="link"
								disabled={index === all.length - 1}
								onClick={() => {
									setSelected(null);
									setFilter('');
									setPrefix(crumb.path);
								}}
							>
								{crumb.label}
							</button>
							{index < all.length - 1 && <span className="crumbs__sep">›</span>}
						</span>
					))}
					{prefix && (
						<button
							className="button button--ghost"
							onClick={() => {
								setSelected(null);
								setFilter('');
								setPrefix(parentPrefix(prefix));
							}}
						>
							<Icon name="back" size={14} />
							بازگشت
						</button>
					)}
				</nav>

				<div className="map__split">
					<div className="treemap" dir="ltr">
						{tiles.length === 0 && (
							<div className="treemap__empty">
								{loading ? 'در حال خواندن…' : 'برای این سطح پوشه‌ای ثبت نشده است.'}
							</div>
						)}
						{tiles.map(({ value, rect }) => {
							const active = selected?.path === value.path && value.path !== '';
							return (
								<button
									key={`${value.path}-${value.name}`}
									className={active ? 'treemap__tile treemap__tile--active' : 'treemap__tile'}
									style={{
										left: `${rect.x}%`,
										top: `${rect.y}%`,
										width: `${rect.w}%`,
										height: `${rect.h}%`,
										background: value.color
									}}
									onClick={() => (value.path ? drill(value) : setSelected(value))}
									title={`${value.name} — ${formatBytes(value.bytes)} در ${formatNumber(
										value.files
									)} فایل`}
								>
									{rect.w > 13 && rect.h > 15 && (
										<>
											<span className="treemap__name" dir="rtl">
												{value.name}
											</span>
											<span className="treemap__size">{formatBytes(value.bytes)}</span>
											<span className="treemap__share">
												{levelBytes > 0
													? `${((value.bytes / levelBytes) * 100).toFixed(1)}%`
													: ''}
											</span>
										</>
									)}
								</button>
							);
						})}
					</div>

					<div className="map__detail">
						<h3 className="section__title">
							{selected ? selected.name : prefix ? prefix : 'نمای کلی'}
						</h3>
						{selected && selected.path ? (
							<dl className="facts">
								<div className="facts__row">
									<dt>مسیر</dt>
									<dd dir="ltr" className="facts__path">
										{selected.path}
									</dd>
								</div>
								<div className="facts__row">
									<dt>حجم زیرمجموعه</dt>
									<dd>{formatBytes(selected.bytes)}</dd>
								</div>
								<div className="facts__row">
									<dt>فایل‌ها</dt>
									<dd>{formatNumber(selected.files)}</dd>
								</div>
								<div className="facts__row">
									<dt>زیرپوشه‌ها</dt>
									<dd>{formatNumber(selected.dirs)}</dd>
								</div>
								<div className="facts__row">
									<dt>مستقیم در این پوشه</dt>
									<dd>
										{formatNumber(selected.direct_files)} فایل ·{' '}
										{formatBytes(selected.direct_bytes)}
									</dd>
								</div>
								<div className="facts__row">
									<dt>سهم از این سطح</dt>
									<dd>
										{levelBytes > 0
											? `${((selected.bytes / levelBytes) * 100).toFixed(1)}٪`
											: '—'}
									</dd>
								</div>
							</dl>
						) : (
							<dl className="facts">
								<div className="facts__row">
									<dt>زیرپوشه‌ها</dt>
									<dd>{formatNumber(folders.length)}</dd>
								</div>
								<div className="facts__row">
									<dt>فایل‌های این سطح و پایین‌تر</dt>
									<dd>{formatNumber(folders.reduce((t, f) => t + f.files, 0))}</dd>
								</div>
								<div className="facts__row">
									<dt>حجم</dt>
									<dd>{formatBytes(levelBytes)}</dd>
								</div>
							</dl>
						)}
						{selected?.path && (
							<div className="row" style={{ marginTop: 'var(--space-3)' }}>
								<button className="button button--primary" onClick={() => drill(selected)}>
									ورود به پوشه
								</button>
								<button className="button" onClick={() => void openPath(selected.path)}>
									باز کردن
								</button>
								<button
									className="button button--ghost"
									onClick={() => void revealPath(selected.path)}
								>
									نمایش در ویندوز
								</button>
							</div>
						)}
					</div>
				</div>

				{colored.length > 0 && (
					<div className="map__share" dir="ltr">
						{colored.map((folder) => (
							<button
								key={`${folder.path}-${folder.name}`}
								className="map__share-seg"
								style={{
									flexGrow: Math.max(1, folder.bytes),
									background: folder.color
								}}
								title={`${folder.name} — ${formatBytes(folder.bytes)}`}
								onClick={() => (folder.path ? drill(folder) : setSelected(folder))}
							/>
						))}
					</div>
				)}

				<div className="map__panel">
					<div className="map__panel-head">
						<h3 className="section__title">پوشه‌های این سطح</h3>
						<input
							className="field field--tight"
							placeholder="فیلتر نام پوشه…"
							value={filter}
							onChange={(event) => setFilter(event.target.value)}
						/>
					</div>
					<ul className="list list--table">
						<li className="list__item list__item--head">
							<button className="list__name link" onClick={() => toggleSort('name')}>
								نام {sortKey === 'name' ? (sortDir === 'asc' ? '↑' : '↓') : ''}
							</button>
							<button className="list__meta link" onClick={() => toggleSort('files')}>
								فایل {sortKey === 'files' ? (sortDir === 'asc' ? '↑' : '↓') : ''}
							</button>
							<span className="list__meta">زیرپوشه</span>
							<button className="list__meta link" onClick={() => toggleSort('bytes')}>
								حجم {sortKey === 'bytes' ? (sortDir === 'asc' ? '↑' : '↓') : ''}
							</button>
							<span className="list__meta">سهم</span>
							<span className="list__meta" />
						</li>
						{sortedFolders.length === 0 && (
							<li className="empty">
								{loading ? 'در حال خواندن…' : filter ? 'پوشه‌ای با این نام نیست.' : 'زیرپوشه‌ای در این سطح نیست.'}
							</li>
						)}
						{sortedFolders.map((folder) => {
							const share = levelBytes > 0 ? (folder.bytes / levelBytes) * 100 : 0;
							return (
								<li
									className={
										selected?.path === folder.path
											? 'list__item list__item--active'
											: 'list__item'
									}
									key={folder.path}
								>
									<button className="list__name link" onClick={() => setSelected(folder)}>
										{folder.name}
									</button>
									<span className="list__meta">{formatNumber(folder.files)}</span>
									<span className="list__meta">{formatNumber(folder.dirs)}</span>
									<span className="list__meta">{formatBytes(folder.bytes)}</span>
									<span className="list__meta map__share-cell">
										<span className="map__share-track">
											<span
												className="map__share-fill"
												style={{ width: `${Math.max(1, share)}%` }}
											/>
										</span>
										<span className="map__share-num">{share.toFixed(1)}%</span>
									</span>
									<span className="list__meta">
										<button
											className="icon-button"
											title="نمایش در ویندوز"
											onClick={() => void revealPath(folder.path)}
										>
											<Icon name="reveal" size={14} />
										</button>
										<button
											className="icon-button"
											title="ورود به پوشه"
											onClick={() => drill(folder)}
										>
											<Icon name="chevron" size={14} />
										</button>
									</span>
								</li>
							);
						})}
					</ul>
				</div>

				<div className="map__panel">
					<h3 className="section__title">
						<Icon name="file" size={15} />
						بزرگ‌ترین فایل‌های این سطح
					</h3>
					{topLoading && topFiles.length === 0 ? (
						<p className="empty">در حال خواندن…</p>
					) : topFiles.length === 0 ? (
						<p className="empty">فایلی در این سطح نیست.</p>
					) : (
						<ul className="dash__files">
							{topFiles.map((file) => (
								<li key={file.id} className="dash__file">
									<button
										className="dash__file-main"
										onClick={() => void openPath(file.path)}
										title={file.path}
									>
										<span className="dash__file-name">{file.name}</span>
										<span className="dash__file-path" dir="ltr">
											{file.path}
										</span>
									</button>
									<span className="dash__file-size">{formatBytes(file.size)}</span>
									<button
										className="icon-button"
										title="نمایش در ویندوز"
										onClick={() => void revealPath(file.path)}
									>
										<Icon name="reveal" size={14} />
									</button>
								</li>
							))}
						</ul>
					)}
				</div>

				<div className="map__grid">
					<Bars
						title="بر اساس درایو"
						buckets={map?.drives ?? []}
						onPick={(bucket) => {
							setSelected(null);
							setFilter('');
							setPrefix(bucket.name);
						}}
					/>
					<Bars title="بر اساس نوع فایل" buckets={map?.types ?? []} />
					<Bars title="بر اساس زمان تغییر (ماه)" buckets={map?.months ?? []} />
				</div>
			</div>
		</section>
	);
}
