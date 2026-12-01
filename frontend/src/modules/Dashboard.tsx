import { useEffect, useMemo, useState } from 'react';

import {
	api,
	type DocumentRecord,
	type FileMap,
	type FsEntry,
	type IndexSources,
	type IndexStats,
	type ProjectRecord
} from '../api';
import { openPath, revealPath } from '../desktop';
import { PAGES, type PageId } from '../pages';
import { Badge, StatTile } from '../ui/bits';
import { formatBytes, formatNumber } from '../ui/format';
import { Icon } from '../ui/icons';
import { colorAt } from '../ui/palette';

/** `2024-11` → the Persian month name, so the trend reads like a calendar. */
function monthLabel(name: string): string {
	const [year, month] = name.split('-').map(Number);
	if (!year || !month) return name;
	try {
		return new Intl.DateTimeFormat('fa-IR', { month: 'short' }).format(
			new Date(year, month - 1, 1)
		);
	} catch {
		return name;
	}
}

function percent(part: number, whole: number): string {
	if (!whole) return '۰٪';
	return `${((part / whole) * 100).toFixed(1)}٪`;
}

/**
 * The landing page: the numbers that matter, where the storage actually goes,
 * what kinds of files fill it, the biggest files, and the health of the index.
 */
export default function Dashboard({
	stats,
	documents,
	onOpen,
	onOpenFolder
}: {
	stats: IndexStats | null;
	documents: DocumentRecord[];
	onOpen: (page: PageId) => void;
	onOpenFolder: (path: string) => void;
}) {
	const [summary, setSummary] = useState<FileMap | null>(null);
	const [sources, setSources] = useState<IndexSources | null>(null);
	const [projects, setProjects] = useState<ProjectRecord[]>([]);
	const [biggest, setBiggest] = useState<FsEntry[]>([]);

	useEffect(() => {
		let cancelled = false;
		void (async () => {
			const [map, indexSources, records, files] = await Promise.all([
				api.mapSummary().catch(() => null),
				api.sources().catch(() => null),
				api.projects().catch(() => [] as ProjectRecord[]),
				api
					.searchFiles({ sort: 'size', order: 'desc', limit: 6 })
					.then((result) => result.items)
					.catch(() => [] as FsEntry[])
			]);
			if (cancelled) return;
			setSummary(map);
			setSources(indexSources);
			setProjects(records);
			setBiggest(files);
		})();
		return () => {
			cancelled = true;
		};
	}, []);

	// `stats.entries` is the live row count; the rollup can lag behind it, so
	// the headline number follows the index rather than the cached map.
	const totalFiles = stats?.entries ?? summary?.total_files ?? 0;
	const totalBytes = summary?.total_bytes ?? 0;
	const folders = summary?.rollup.folders ?? 0;
	const engine = sources?.everything;
	const searchIndex = sources?.search_index;
	const rollup = summary?.rollup;

	const drives = useMemo(
		() => [...(summary?.drives ?? [])].sort((a, b) => b.bytes - a.bytes),
		[summary]
	);
	const types = useMemo(
		() => [...(summary?.types ?? [])].sort((a, b) => b.bytes - a.bytes).slice(0, 6),
		[summary]
	);
	const months = useMemo(() => (summary?.months ?? []).slice(-12), [summary]);
	const monthPeak = useMemo(
		() => months.reduce((peak, bucket) => Math.max(peak, bucket.files), 0) || 1,
		[months]
	);
	const typePeak = useMemo(
		() => types.reduce((peak, bucket) => Math.max(peak, bucket.bytes), 0) || 1,
		[types]
	);

	const coverage =
		searchIndex && searchIndex.entries > 0
			? Math.min(100, Math.round((searchIndex.indexed_rows / searchIndex.entries) * 100))
			: 0;

	const metric = (page: PageId): string | undefined => {
		switch (page) {
			case 'consolidate':
				return projects.length > 0 ? `${formatNumber(projects.length)} پروژه ثبت‌شده` : 'شروع کن';
			case 'search':
				return `${formatNumber(totalFiles)} فایل آماده جست‌وجو`;
			case 'map':
				return `${formatNumber(folders)} پوشه · ${formatBytes(totalBytes)}`;
			case 'groups':
				return 'کشف نسخه‌های تکراری';
			case 'projects':
				return projects.length > 0 ? `${formatNumber(projects.length)} پروژه` : 'هنوز پروژه‌ای نیست';
			case 'files':
				return `${formatNumber(documents.length)} سند`;
			case 'collect':
				return engine?.live ? 'موتور فعال است' : 'نیازمند بررسی';
			case 'proposal':
				return 'پیشنهاد آمادهٔ بازبینی';
			default:
				return undefined;
		}
	};

	return (
		<section className="module module--flush">
			<div className="hero">
				<div className="hero__intro">
					<span className="hero__eyebrow">
						<Icon name="sparkles" size={14} />
						آرشیو یکپارچه فایل‌های سازمان
					</span>
					<h2 className="hero__title">هر فایل، در جای درست خودش</h2>
					<p className="hero__lead">
						فایل‌های پراکنده را پیدا کن، پروژه‌ها را با همهٔ املاءهایشان یک‌جا جمع کن و
						بعد با فیلترهای دقیق به هر سندی برس.
					</p>
					<div className="hero__actions">
						<button
							className="button button--primary button--lg"
							onClick={() => onOpen('consolidate')}
						>
							<Icon name="merge" size={17} />
							شروع همان‌ندیابی پروژه
						</button>
						<button className="button button--lg" onClick={() => onOpen('search')}>
							<Icon name="search" size={17} />
							جست‌وجوی فایل
						</button>
					</div>
				</div>

				<div className="hero__panels">
					<div className="engine-card">
						<span className="engine-card__head">
							<Icon name="shield" size={16} />
							موتور ایندکس
						</span>
						<span className="engine-card__state">
							<span className={engine?.live ? 'dot' : 'dot dot--idle'} />
							{engine?.live ? 'فعال و آماده' : 'در حال آماده‌سازی'}
						</span>
						<span className="engine-card__detail">
							{engine?.total_items
								? `${formatNumber(engine.total_items)} مورد روی این سیستم دیده شده`
								: 'فهرست‌برداری از دیسک‌های سیستم'}
						</span>
						{engine?.admin === false && (
							<span className="engine-card__warn">
								<Icon name="warning" size={13} />
								دسترسی مدیر لازم است تا ایندکس کامل شود
							</span>
						)}
					</div>
					<div className="engine-card">
						<span className="engine-card__head">
							<Icon name="database" size={16} />
							ایندکس جست‌وجو
						</span>
						<span className="engine-card__state">
							<span className={searchIndex?.stale ? 'dot dot--idle' : 'dot'} />
							{searchIndex?.stale ? 'نیازمند به‌روزرسانی' : 'هم‌خوان با فایل‌ها'}
						</span>
						<span className="engine-card__detail">
							{searchIndex
								? `${formatNumber(searchIndex.indexed_rows)} فایل · پوشش ${percent(
										coverage,
										100
									)}`
								: 'ایندکس ساخته نشده است'}
						</span>
						{searchIndex?.stale && (
							<span className="engine-card__warn">
								<Icon name="warning" size={13} />
								از «جست‌وجوی فایل» ایندکس را بساز
							</span>
						)}
					</div>
				</div>
			</div>

			<div className="tiles">
				<StatTile icon="file" value={formatNumber(totalFiles)} label="فایل ایندکس‌شده" />
				<StatTile icon="database" value={formatBytes(totalBytes)} label="حجم کل داده" tone="info" />
				<StatTile icon="folder" value={formatNumber(folders)} label="پوشه" tone="warning" />
				<StatTile
					icon="merge"
					value={formatNumber(projects.length)}
					label="پروژه ثبت‌شده"
					tone="success"
				/>
			</div>

			<div className="dash__grid">
				<div className="panel">
					<h3 className="section__title">
						<Icon name="database" size={15} />
						فضای ذخیره‌سازی
					</h3>
					{drives.length > 0 ? (
						<>
							<div className="dash__stack" dir="ltr">
								{drives.map((drive, index) => (
									<span
										key={drive.name}
										className="dash__stack-seg"
										style={{
											flexGrow: Math.max(1, drive.bytes),
											background: colorAt(index)
										}}
										title={`${drive.name} — ${formatBytes(drive.bytes)}`}
									/>
								))}
							</div>
							<ul className="dash__legend">
								{drives.map((drive, index) => (
									<li key={drive.name}>
										<button
											className="dash__legend-row"
											onClick={() => onOpenFolder(drive.name)}
										>
											<span
												className="dash__swatch"
												style={{ background: colorAt(index) }}
											/>
											<span className="dash__legend-name" dir="ltr">
												{drive.name}
											</span>
											<span className="dash__legend-meta">
												{formatBytes(drive.bytes)}
											</span>
											<span className="dash__legend-pct">
												{percent(drive.bytes, totalBytes)}
											</span>
										</button>
									</li>
								))}
							</ul>
						</>
					) : (
						<p className="empty">هنوز نقشه‌ای ساخته نشده است.</p>
					)}
				</div>

				<div className="panel">
					<h3 className="section__title">
						<Icon name="layers" size={15} />
						ترکیب فایل‌ها
					</h3>
					{types.length > 0 ? (
						<ul className="dash__types">
							{types.map((type, index) => (
								<li key={type.name} className="dash__type">
									<span className="dash__type-name" dir="ltr">
										.{type.name}
									</span>
									<span className="dash__type-track">
										<span
											className="dash__type-fill"
											style={{
												width: `${Math.max(2, (type.bytes / typePeak) * 100)}%`,
												background: colorAt(index)
											}}
										/>
									</span>
									<span className="dash__type-meta">{formatBytes(type.bytes)}</span>
									<span className="dash__type-pct">
										{percent(type.bytes, totalBytes)}
									</span>
								</li>
							))}
						</ul>
					) : (
						<p className="empty">داده‌ای برای ترکیب فایل‌ها نیست.</p>
					)}
				</div>
			</div>

			<div className="dash__grid">
				<div className="panel">
					<h3 className="section__title">
						<Icon name="chart" size={15} />
						روند ۱۲ ماه اخیر
					</h3>
					{months.length > 0 ? (
						<div className="dash__months">
							{months.map((bucket) => (
								<span className="dash__month" key={bucket.name}>
									<span className="dash__month-track">
										<span
											className="dash__month-bar"
											style={{
												height: `${Math.max(3, (bucket.files / monthPeak) * 100)}%`
											}}
											title={`${bucket.name} — ${formatNumber(bucket.files)} فایل`}
										/>
									</span>
									<span className="dash__month-label">{monthLabel(bucket.name)}</span>
								</span>
							))}
						</div>
					) : (
						<p className="empty">داده‌ای برای روند زمانی نیست.</p>
					)}
				</div>

				<div className="panel">
					<h3 className="section__title">
						<Icon name="file" size={15} />
						بزرگ‌ترین فایل‌ها
					</h3>
					{biggest.length > 0 ? (
						<ul className="dash__files">
							{biggest.map((file) => (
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
					) : (
						<p className="empty">فایلی برای نمایش نیست.</p>
					)}
				</div>
			</div>

			<div className="dash__health">
				<div className="dash__health-card">
					<span className="dash__health-label">موتور ایندکس</span>
					<Badge tone={engine?.live ? 'success' : 'warning'} icon={engine?.live ? 'check' : 'clock'}>
						{engine?.live ? 'فعال' : 'در حال آماده‌سازی'}
					</Badge>
				</div>
				<div className="dash__health-card">
					<span className="dash__health-label">ایندکس جست‌وجو</span>
					<Badge tone={searchIndex?.stale ? 'warning' : 'success'} icon="database">
						{searchIndex ? `پوشش ${percent(coverage, 100)}` : 'ساخته نشده'}
					</Badge>
				</div>
				<div className="dash__health-card">
					<span className="dash__health-label">نقشهٔ فایل‌ها</span>
					<Badge tone={rollup?.stale ? 'warning' : 'success'} icon="map">
						{rollup?.stale ? 'نیازمند ساخت' : `${formatNumber(folders)} پوشه`}
					</Badge>
				</div>
			</div>

			<h3 className="section__title section__title--loose">
				<Icon name="map" size={15} />
				ابزارها
			</h3>
			<div className="cards cards--modules">
				{PAGES.filter((entry) => entry.id !== 'home').map((entry) => (
					<button className="mcard" key={entry.id} onClick={() => onOpen(entry.id)}>
						<span className="mcard__icon">
							<Icon name={entry.icon} size={20} />
						</span>
						<span className="mcard__body">
							<span className="mcard__title">{entry.label}</span>
							<span className="mcard__detail">{entry.detail}</span>
							{metric(entry.id) && <Badge tone="teal">{metric(entry.id)}</Badge>}
						</span>
						<Icon name="chevron" size={16} className="mcard__chevron" />
					</button>
				))}
			</div>

			{sources?.scan?.state === 'running' && (
				<div className="notice notice--live">
					<Icon name="refresh" size={15} />
					اسکن اولیه در جریان است؛ «ایندکس و اسکن» را ببین.
				</div>
			)}

			{sources && !sources.initial_scan_done && sources.scan?.state !== 'running' && (
				<div className="notice notice--warning notice--row">
					<Icon name="warning" size={15} />
					<span>
						ایندکس هنوز کامل نشده است؛ عددها ممکن است کمتر از واقعیت باشند. اسکن را از
						«ایندکس و اسکن» ادامه بده.
					</span>
					<button
						className="button button--sm"
						onClick={() => onOpen('collect')}
					>
						رفتن به اسکن
					</button>
				</div>
			)}

			{stats && stats.roots.length > 0 && (
				<div className="roots">
					<span className="roots__label">مسیرهای اسکن:</span>
					{stats.roots.map((root) => (
						<span className="chip" key={root} dir="ltr">
							{root}
						</span>
					))}
				</div>
			)}
		</section>
	);
}
