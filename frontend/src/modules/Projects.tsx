/**
 * «پروژه‌ها» — the registry of every project the user has defined.
 *
 * The page is a wall of project tiles: each one shows what the project is
 * (its spec), how much it holds, and how many documents have several
 * versions. Opening a tile leads to its پرونده (profile), and «پروژهٔ تازه»
 * opens the three-step definition wizard.
 */

import { useCallback, useEffect, useMemo, useState } from 'react';

import { api, type DocumentRecord, type ProjectRecord } from '../api';
import { openPath, revealPath } from '../desktop';
import ProjectDetail from './ProjectDetail';
import ProjectWizard from './ProjectWizard';
import { Badge, EmptyState, StatTile } from '../ui/bits';
import { formatBytes, formatNumber } from '../ui/format';
import { Icon } from '../ui/icons';

const BUCKET_LABELS: Record<string, string> = {
	projects: 'پروژه',
	areas: 'حوزه',
	resources: 'منبع',
	archive: 'آرشیو'
};

export default function Projects({
	documents,
	focus,
	onFocus
}: {
	documents: DocumentRecord[];
	focus: string | null;
	onFocus: (id: string | null) => void;
}) {
	const [records, setRecords] = useState<ProjectRecord[]>([]);
	const [wizard, setWizard] = useState(false);
	const [busy, setBusy] = useState(false);
	const [message, setMessage] = useState<string | null>(null);
	const [error, setError] = useState<string | null>(null);

	const load = useCallback(async () => {
		try {
			setRecords(await api.projects());
			setError(null);
		} catch (caught) {
			setError(caught instanceof Error ? caught.message : String(caught));
		}
	}, []);

	useEffect(() => {
		void load();
	}, [load]);

	const library = useMemo(() => {
		const grouped = new Map<string, number>();
		for (const document of documents) {
			const folder = document.folder ?? 'بدون پوشه';
			grouped.set(folder, (grouped.get(folder) ?? 0) + 1);
		}
		return [...grouped.entries()].sort((a, b) => b[1] - a[1]).slice(0, 8);
	}, [documents]);

	const totals = useMemo(
		() =>
			records.reduce(
				(acc, record) => {
					acc.folders += record.folders.length;
					acc.files += record.folders.reduce((sum, folder) => sum + folder.files, 0);
					acc.bytes += record.folders.reduce((sum, folder) => sum + folder.bytes, 0);
					return acc;
				},
				{ folders: 0, files: 0, bytes: 0 }
			),
		[records]
	);

	if (focus) {
		return (
			<ProjectDetail
				id={focus}
				onBack={() => onFocus(null)}
				onDeleted={() => {
					onFocus(null);
					void load();
				}}
				onChanged={() => void load()}
			/>
		);
	}

	const openFolder = async (record: ProjectRecord) => {
		const path = record.folders[0]?.path;
		if (!path) return;
		setBusy(true);
		try {
			await openPath(path);
		} catch (caught) {
			setError(caught instanceof Error ? caught.message : String(caught));
		} finally {
			setBusy(false);
		}
	};

	return (
		<section className="module module--flush">
			<div className="stack">
				<div className="toolbar toolbar--bare">
					<button className="button button--primary" onClick={() => setWizard(true)} type="button">
						<Icon name="plus" size={16} />
						پروژهٔ تازه
					</button>
					<span className="muted">
						پروژه را از صفر تعریف کن یا از نتیجهٔ «همان‌ندیابی» بساز؛ هر دو یک شناسنامه دارند.
					</span>
				</div>

				{message && <div className="notice notice--live">{message}</div>}
				{error && <div className="notice notice--warning">{error}</div>}

				<div className="tiles tiles--sm">
					<StatTile icon="folder" value={formatNumber(records.length)} label="پروژه ثبت‌شده" />
					<StatTile icon="map" value={formatNumber(totals.folders)} label="پوشه تخصیص‌یافته" tone="warning" />
					<StatTile icon="file" value={formatNumber(totals.files)} label="فایل زیرمجموعه" tone="info" />
					<StatTile icon="database" value={formatBytes(totals.bytes)} label="حجم کل" tone="success" />
				</div>

				{records.length === 0 ? (
					<EmptyState
						icon="folder"
						title="هنوز پروژه‌ای تعریف نشده"
						hint="با «پروژهٔ تازه» یک شناسنامه بساز، یا از صفحهٔ «همان‌ندیابی» نام پروژه را پیدا کن."
					>
						<button className="button button--primary" onClick={() => setWizard(true)} type="button">
							<Icon name="plus" size={16} />
							تعریف پروژه
						</button>
					</EmptyState>
				) : (
					<div className="projgrid">
						{records.map((record) => {
							const files = record.folders.reduce((sum, folder) => sum + folder.files, 0);
							const bytes = record.folders.reduce((sum, folder) => sum + folder.bytes, 0);
							return (
								<article className={`projcard projcard--${record.bucket.toLowerCase()}`} key={record.id}>
									<header className="projcard__head">
										<span className="projcard__icon">
											<Icon name="folder" size={18} />
										</span>
										<span className="projcard__titles">
											<span className="projcard__name" dir="auto">
												{record.name}
											</span>
											<Badge tone="teal" icon="layers">
												{BUCKET_LABELS[record.bucket.toLowerCase()] ?? record.bucket}
											</Badge>
										</span>
									</header>

									<p className="projcard__spec">
										{record.spec?.trim() ||
											record.note?.trim() ||
											'سند پروژه نوشته نشده — به‌زودی اضافه کن.'}
									</p>

									<div className="projcard__stats">
										<span className="projcard__stat">
											<Icon name="folder" size={13} />
											{formatNumber(record.folders.length)} پوشه
										</span>
										<span className="projcard__stat">
											<Icon name="file" size={13} />
											{formatNumber(files)} فایل
										</span>
										<span className="projcard__stat">
											<Icon name="database" size={13} />
											{formatBytes(bytes)}
										</span>
									</div>

									{record.variants.length > 0 && (
										<div className="projcard__variants">
											{record.variants.slice(0, 5).map((variant) => (
												<span className="tag" key={variant} dir="auto">
													{variant}
												</span>
											))}
											{record.variants.length > 5 && (
												<span className="tag tag--more">
													+{formatNumber(record.variants.length - 5)}
												</span>
											)}
										</div>
									)}

									<footer className="projcard__actions">
										<button
											className="button button--primary button--sm"
											onClick={() => onFocus(record.id)}
											type="button"
										>
											<Icon name="external" size={14} />
											پروندهٔ پروژه
										</button>
										<button
											className="button button--sm"
											onClick={() => void openFolder(record)}
											disabled={busy || record.folders.length === 0}
											type="button"
										>
											<Icon name="folder" size={14} />
											پوشه
										</button>
										<span className="grow" />
										<button
											className="icon-button"
											title="نمایش در ویندوز"
											onClick={() => void revealPath(record.folders[0].path)}
											disabled={record.folders.length === 0}
											type="button"
										>
											<Icon name="reveal" size={14} />
										</button>
									</footer>
								</article>
							);
						})}
					</div>
				)}

				{library.length > 0 && (
					<>
						<h3 className="section__title section__title--loose">
							<Icon name="database" size={15} />
							پوشه‌های کتابخانه
						</h3>
						<div className="cards">
							{library.map(([folder, count]) => (
								<div className="card" key={folder}>
									<h3 className="card__title">{folder.split(/[\\/]/).filter(Boolean).pop()}</h3>
									<p className="card__meta" dir="ltr">
										{folder}
									</p>
									<p className="card__meta">{formatNumber(count)} فایل</p>
								</div>
							))}
						</div>
					</>
				)}
			</div>

			{wizard && (
				<ProjectWizard
					onClose={() => setWizard(false)}
					onCreated={(record) => {
						setWizard(false);
						setMessage(`پروژهٔ «${record.name}» ثبت شد. حالا پرونده‌اش را باز کن.`);
						void load();
						onFocus(record.id);
					}}
				/>
			)}
		</section>
	);
}

