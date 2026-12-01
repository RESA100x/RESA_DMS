import { useEffect, useState } from 'react';

import {
	api,
	type DocumentRecord,
	type FileMap,
	type IndexSources,
	type IndexStats,
	type ProjectRecord
} from '../api';
import { PAGES, type PageId } from '../pages';
import { Badge, StatTile } from '../ui/bits';
import { formatBytes, formatNumber } from '../ui/format';
import { Icon } from '../ui/icons';

/**
 * The landing page: the four numbers that matter, the state of the index
 * engine, and one big card per module so the whole app is reachable from a
 * single visual screen.
 */
export default function Dashboard({
	stats,
	documents,
	onOpen
}: {
	stats: IndexStats | null;
	documents: DocumentRecord[];
	onOpen: (page: PageId) => void;
}) {
	const [summary, setSummary] = useState<FileMap | null>(null);
	const [sources, setSources] = useState<IndexSources | null>(null);
	const [projects, setProjects] = useState<ProjectRecord[]>([]);

	useEffect(() => {
		let cancelled = false;
		void (async () => {
			const [map, indexSources, records] = await Promise.all([
				api.mapSummary().catch(() => null),
				api.sources().catch(() => null),
				api.projects().catch(() => [] as ProjectRecord[])
			]);
			if (cancelled) return;
			setSummary(map);
			setSources(indexSources);
			setProjects(records);
		})();
		return () => {
			cancelled = true;
		};
	}, []);

	const totalFiles = summary?.total_files ?? stats?.entries ?? 0;
	const totalBytes = summary?.total_bytes ?? 0;
	const folders = summary?.rollup.folders ?? 0;
	const engine = sources?.everything;
	const searchIndex = sources?.search_index;

	const metric = (page: PageId): string | undefined => {
		switch (page) {
			case 'consolidate':
				return projects.length > 0
					? `${formatNumber(projects.length)} پروژه ثبت‌شده`
					: 'شروع کن';
			case 'search':
				return `${formatNumber(totalFiles)} فایل آماده جست‌وجو`;
			case 'map':
				return `${formatNumber(folders)} پوشه · ${formatBytes(totalBytes)}`;
			case 'groups':
				return 'کشف نسخه‌های تکراری';
			case 'projects':
				return projects.length > 0
					? `${formatNumber(projects.length)} پروژه`
					: 'هنوز پروژه‌ای نیست';
			case 'files':
				return `${formatNumber(documents.length)} سند`;
			case 'collect':
				return engine?.live ? 'موتور فعال است' : 'نیازمند بررسی';
			case 'stats':
				return searchIndex ? `${formatNumber(searchIndex.indexed_rows)} ردیف ایندکس` : undefined;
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
								? `${formatNumber(searchIndex.indexed_rows)} فایل ایندکس شده`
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
