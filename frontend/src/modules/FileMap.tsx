import { useCallback, useEffect, useMemo, useState } from 'react';

import {
	api,
	type Children,
	type FileMap as FileMapData,
	type FolderNode,
	type MapBucket
} from '../api';
import { openPath, revealPath } from '../desktop';
import { StatTile } from '../ui/bits';
import { Icon } from '../ui/icons';
import { foldSmall, squarify } from './treemap';

export function formatBytes(bytes: number): string {
	if (!bytes || bytes <= 0) return '۰';
	if (bytes < 1024) return `${bytes} B`;
	if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(0)} KB`;
	if (bytes < 1024 * 1024 * 1024) return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
	return `${(bytes / 1024 / 1024 / 1024).toFixed(2)} GB`;
}

const numberFormat = new Intl.NumberFormat('fa-IR');

/** Tile colours: the RESA teal first, then neighbours that stay low-saturation. */
const PALETTE = [
	'#4fc9da',
	'#69d1c0',
	'#8ed6a8',
	'#b8d98f',
	'#e2d489',
	'#f0bd8c',
	'#eda19a',
	'#d99ac2',
	'#a89ee0',
	'#8fb8e6'
];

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
				{buckets.map((bucket) => (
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
								style={{ width: `${Math.max(1, (bucket.bytes / max) * 100)}%` }}
							/>
						</span>
						<span className="list__meta">{numberFormat.format(bucket.files)}</span>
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

export default function FileMap() {
	const [map, setMap] = useState<FileMapData | null>(null);
	const [prefix, setPrefix] = useState('');
	const [children, setChildren] = useState<Children | null>(null);
	const [selected, setSelected] = useState<FolderNode | null>(null);
	const [loading, setLoading] = useState(false);
	const [rebuilding, setRebuilding] = useState(false);
	const [message, setMessage] = useState<string | null>(null);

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

	const folders = children?.folders ?? [];
	const levelBytes = folders.reduce((total, folder) => total + folder.bytes, 0);

	// Many folders are tiny; folding the tail keeps both the treemap and the
	// table readable without hiding the fact that they exist.
	const tiles = useMemo(() => {
		const folded = foldSmall(folders, (folder) => folder.bytes, 0.004, (small) => ({
			path: '',
			parent: prefix,
			name: `سایر (${numberFormat.format(small.length)} پوشه)`,
			files: small.reduce((total, folder) => total + folder.files, 0),
			bytes: small.reduce((total, folder) => total + folder.bytes, 0),
			dirs: small.length,
			direct_files: 0,
			direct_bytes: 0
		}));
		return squarify(folded, (folder) => folder.bytes);
	}, [folders, prefix]);

	const rebuild = async () => {
		setRebuilding(true);
		setMessage(null);
		try {
			const report = await api.mapRebuild();
			setMessage(
				`نقشه از ${numberFormat.format(report.entries)} فایل در ${numberFormat.format(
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
						value={numberFormat.format(map?.total_files ?? 0)}
						label="کل فایل‌ها"
					/>
					<StatTile
						icon="database"
						value={formatBytes(map?.total_bytes ?? 0)}
						label="حجم کل"
						tone="info"
					/>
					<StatTile
						icon="shield"
						value={numberFormat.format(map?.hashed_files ?? 0)}
						label="اثر انگشت محاسبه‌شده"
						tone="success"
					/>
					<StatTile
						icon="folder"
						value={numberFormat.format(rollup?.folders ?? 0)}
						label="پوشه‌های نقشه"
						tone="warning"
					/>
				</div>

				{message && <div className="notice">{message}</div>}
				{rollup?.stale && (
					<div className="notice notice--warning">
						نقشه با ایندکس فعلی هم‌خوان نیست؛ دکمه «ساخت نقشه» را بزنید (برای ایندکس فعلی{' '}
						{numberFormat.format(rollup.indexed_entries)} فایل).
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
								setPrefix(parentPrefix(prefix));
							}}
						>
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
						{tiles.map(({ value, rect }, index) => (
							<button
								key={`${value.path}-${value.name}`}
								className="treemap__tile"
								style={{
									left: `${rect.x}%`,
									top: `${rect.y}%`,
									width: `${rect.w}%`,
									height: `${rect.h}%`,
									background: PALETTE[index % PALETTE.length]
								}}
								onClick={() => (value.path ? drill(value) : setSelected(value))}
								title={`${value.name} — ${formatBytes(value.bytes)} در ${numberFormat.format(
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
						))}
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
									<dd>{numberFormat.format(selected.files)}</dd>
								</div>
								<div className="facts__row">
									<dt>زیرپوشه‌ها</dt>
									<dd>{numberFormat.format(selected.dirs)}</dd>
								</div>
								<div className="facts__row">
									<dt>مستقیم در این پوشه</dt>
									<dd>
										{numberFormat.format(selected.direct_files)} فایل ·{' '}
										{formatBytes(selected.direct_bytes)}
									</dd>
								</div>
							</dl>
						) : (
							<dl className="facts">
								<div className="facts__row">
									<dt>زیرپوشه‌ها</dt>
									<dd>{numberFormat.format(folders.length)}</dd>
								</div>
								<div className="facts__row">
									<dt>فایل‌های این سطح و پایین‌تر</dt>
									<dd>{numberFormat.format(folders.reduce((t, f) => t + f.files, 0))}</dd>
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

				<div className="map__panel">
					<h3 className="section__title">پوشه‌های این سطح</h3>
					<ul className="list list--table">
						<li className="list__item list__item--head">
							<span className="list__name">نام</span>
							<span className="list__meta">فایل</span>
							<span className="list__meta">زیرپوشه</span>
							<span className="list__meta">حجم</span>
							<span className="list__meta">سهم</span>
							<span className="list__meta" />
						</li>
						{folders.length === 0 && (
							<li className="empty">
								{loading ? 'در حال خواندن…' : 'زیرپوشه‌ای در این سطح نیست.'}
							</li>
						)}
						{folders.map((folder) => (
							<li
								className={
									selected?.path === folder.path ? 'list__item list__item--active' : 'list__item'
								}
								key={folder.path}
							>
								<button className="list__name link" onClick={() => setSelected(folder)}>
									{folder.name}
								</button>
								<span className="list__meta">{numberFormat.format(folder.files)}</span>
								<span className="list__meta">{numberFormat.format(folder.dirs)}</span>
								<span className="list__meta">{formatBytes(folder.bytes)}</span>
								<span className="list__meta">
									{levelBytes > 0 ? `${((folder.bytes / levelBytes) * 100).toFixed(1)}%` : '—'}
								</span>
								<span className="list__meta">
									<button
										className="icon-button"
										title="نمایش در ویندوز"
										onClick={() => void revealPath(folder.path)}
									>
										⌖
									</button>
									<button
										className="icon-button"
										title="ورود به پوشه"
										onClick={() => drill(folder)}
									>
										↘
									</button>
								</span>
							</li>
						))}
					</ul>
				</div>

				<div className="map__grid">
					<Bars
						title="بر اساس درایو"
						buckets={map?.drives ?? []}
						onPick={(bucket) => {
							setSelected(null);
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
