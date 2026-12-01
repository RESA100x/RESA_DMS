/**
 * «پروندهٔ پروژه» — everything about one project on a single page.
 *
 * Top to bottom: the شناسنامه (editable), the folders it owns, the review
 * sheet where new files are checked against the version rules before anything
 * is copied, and finally the files themselves grouped by document name so
 * `نسخه ۱ … نسخه ۳` sit on one line.
 */

import { useCallback, useEffect, useMemo, useState } from 'react';

import {
	api,
	type FileVerdict,
	type GatherReport,
	type ProjectFileView,
	type ProjectRecord
} from '../api';
import { openPath, pickFolder, revealPath } from '../desktop';
import { Badge, EmptyState, ExtBadge, StatTile, VerdictBadge } from '../ui/bits';
import { formatBytes, formatDate, formatNumber, formatStamp } from '../ui/format';
import { Icon } from '../ui/icons';

const BUCKETS = [
	{ value: 'projects', label: 'پروژه‌ها' },
	{ value: 'areas', label: 'حوزه‌ها' },
	{ value: 'resources', label: 'منابع' },
	{ value: 'archive', label: 'آرشیو' }
];

/** Verdicts that may be copied in; the rest are informational only. */
const ACCEPTABLE = new Set(['new', 'modified', 'near-duplicate']);

export default function ProjectDetail({
	id,
	onBack,
	onDeleted,
	onChanged
}: {
	id: string;
	onBack: () => void;
	onDeleted: () => void;
	onChanged: () => void;
}) {
	const [project, setProject] = useState<ProjectRecord | null>(null);
	const [files, setFiles] = useState<ProjectFileView[]>([]);
	const [review, setReview] = useState<FileVerdict[] | null>(null);
	const [picked, setPicked] = useState<Set<string>>(new Set());
	const [report, setReport] = useState<GatherReport | null>(null);
	const [busy, setBusy] = useState(false);
	const [message, setMessage] = useState<string | null>(null);
	const [error, setError] = useState<string | null>(null);
	const [editing, setEditing] = useState(false);
	const [draft, setDraft] = useState({ name: '', bucket: 'projects', note: '', spec: '', exts: '' });
	const [folderDraft, setFolderDraft] = useState('');

	const load = useCallback(async () => {
		try {
			const [nextProject, nextFiles] = await Promise.all([api.project(id), api.projectFiles(id)]);
			setProject(nextProject);
			setFiles(nextFiles);
			setDraft({
				name: nextProject.name,
				bucket: nextProject.bucket.toLowerCase(),
				note: nextProject.note ?? '',
				spec: nextProject.spec ?? '',
				exts: nextProject.accepted_exts.join(' ')
			});
			setError(null);
		} catch (caught) {
			setError(textOf(caught));
		}
	}, [id]);

	useEffect(() => {
		void load();
	}, [load]);

	const versions = useMemo(() => {
		const groups = new Map<string, ProjectFileView[]>();
		for (const file of files) {
			const list = groups.get(file.base) ?? [];
			list.push(file);
			groups.set(file.base, list);
		}
		return [...groups.entries()]
			.map(([base, rows]) => ({
				base,
				rows: rows.slice().sort((a, b) => (a.version ?? 1) - (b.version ?? 1))
			}))
			.sort((a, b) => b.rows.length - a.rows.length || a.base.localeCompare(b.base));
	}, [files]);

	const totals = useMemo(
		() => ({
			folders: project?.folders.length ?? 0,
			files: files.length,
			bytes: files.reduce((sum, file) => sum + file.size, 0),
			dupes: files.filter((file) => file.verdict === 'duplicate').length
		}),
		[files, project]
	);

	const run = async (work: () => Promise<void>) => {
		setBusy(true);
		setError(null);
		try {
			await work();
		} catch (caught) {
			setError(textOf(caught));
		} finally {
			setBusy(false);
		}
	};

	/** Check a folder (or the project's own folders) against the version rules. */
	const check = (paths: string[]) =>
		run(async () => {
			const result = await api.projectFilesAction(id, { action: 'check', paths });
			setReview(result.verdicts);
			setReport(null);
			setPicked(
				new Set(
					result.verdicts
						.filter((verdict) => verdict.verdict === 'new' && verdict.allowed)
						.map((verdict) => verdict.path)
				)
			);
			setMessage(
				`${formatNumber(result.verdicts.length)} فایل بررسی شد — ${formatNumber(
					result.verdicts.filter((verdict) => verdict.verdict === 'new').length
				)} فایل تازه.`
			);
		});

	const accept = () =>
		run(async () => {
			const paths = [...picked];
			if (paths.length === 0) return;
			const result = await api.projectFilesAction(id, { action: 'accept', paths });
			setMessage(`${formatNumber(result.accepted)} فایل در پوشهٔ پروژه ثبت شد.`);
			setReview(null);
			setPicked(new Set());
			await load();
			onChanged();
		});

	const forget = (file: ProjectFileView) =>
		run(async () => {
			await api.projectFilesAction(id, { action: 'forget', paths: [file.source_path] });
			setMessage(`«${file.name}» از فهرست پروژه برداشته شد.`);
			await load();
			onChanged();
		});

	const saveSpec = () =>
		run(async () => {
			const next = await api.updateProject(id, {
				name: draft.name.trim(),
				bucket: draft.bucket,
				note: draft.note,
				spec: draft.spec,
				accepted_exts: draft.exts.split(/[\s,،]+/).filter(Boolean)
			});
			setProject(next);
			setEditing(false);
			setMessage('شناسنامهٔ پروژه ذخیره شد.');
			onChanged();
		});

	const addFolders = (paths: string[]) =>
		run(async () => {
			if (paths.length === 0) return;
			const next = await api.updateProjectFolders(id, { folders: paths });
			setProject(next);
			setMessage(`${formatNumber(paths.length)} پوشه به پروژه اضافه شد.`);
			onChanged();
		});

	const dropFolder = (path: string) =>
		run(async () => {
			const next = await api.updateProjectFolders(id, { remove: [path] });
			setProject(next);
			setMessage('پوشه از پروژه جدا شد.');
			await load();
			onChanged();
		});

	const gather = (dryRun: boolean) =>
		run(async () => {
			if (
				!dryRun &&
				!window.confirm('همهٔ فایل‌های تازهٔ پروژه در پوشهٔ کتابخانه کپی شوند؟ اصل فایل‌ها دست‌نخورده می‌ماند.')
			) {
				return;
			}
			const result = await api.gatherProject(id, dryRun);
			setReport(result);
			setMessage(
				dryRun
					? `برآورد: ${formatNumber(result.files)} فایل (${formatBytes(result.bytes)})`
					: `${formatNumber(result.copied)} فایل کپی شد؛ ${formatNumber(result.skipped)} مورد کنار گذاشته شد.`
			);
			await load();
			onChanged();
		});

	const removeProject = () =>
		run(async () => {
			if (!project || !window.confirm(`پروژهٔ «${project.name}» و فهرست فایل‌هایش حذف شود؟`)) return;
			await api.deleteProject(project.id);
			onDeleted();
		});

	if (!project) {
		return (
			<section className="module module--flush">
				{error ? (
					<div className="notice notice--warning">{error}</div>
				) : (
					<EmptyState icon="folder" title="در حال خواندن پروژه…" />
				)}
			</section>
		);
	}

	return (
		<section className="module module--flush">
			<div className="stack">
				<div className="detailhead">
					<button className="button button--ghost" onClick={onBack} type="button">
						<Icon name="back" size={15} />
						همهٔ پروژه‌ها
					</button>
					<span className="detailhead__titles">
						<span className="detailhead__name">{project.name}</span>
						<Badge tone="teal" icon="layers">
							{BUCKETS.find((entry) => entry.value === project.bucket.toLowerCase())?.label ??
								project.bucket}
						</Badge>
						{project.variants.length > 0 && (
							<span className="detailhead__variants" dir="auto">
								{project.variants.slice(0, 6).join(' · ')}
							</span>
						)}
					</span>
					<span className="grow" />
					<button className="button button--sm" onClick={() => void gather(true)} disabled={busy} type="button">
						<Icon name="eye" size={14} />
						برآورد
					</button>
					<button
						className="button button--primary button--sm"
						onClick={() => void gather(false)}
						disabled={busy}
						type="button"
					>
						<Icon name="play" size={14} />
						جمع‌آوری در کتابخانه
					</button>
				</div>

				{message && <div className="notice notice--live">{message}</div>}
				{error && <div className="notice notice--warning">{error}</div>}

				<div className="tiles tiles--sm">
					<StatTile icon="folder" value={formatNumber(totals.folders)} label="پوشه" />
					<StatTile icon="file" value={formatNumber(totals.files)} label="فایل ثبت‌شده" tone="info" />
					<StatTile icon="database" value={formatBytes(totals.bytes)} label="حجم" tone="success" />
					<StatTile
						icon="version"
						value={formatNumber(versions.filter((group) => group.rows.length > 1).length)}
						label="سند چندنسخه‌ای"
						tone="warning"
					/>
				</div>

				<div className="panel">
					<h3 className="section__title">
						<Icon name="info" size={15} />
						شناسنامهٔ پروژه
						<span className="grow" />
						<button
							className="button button--sm button--ghost"
							onClick={() => setEditing(!editing)}
							type="button"
						>
							<Icon name={editing ? 'close' : 'edit'} size={14} />
							{editing ? 'انصراف' : 'ویرایش'}
						</button>
					</h3>

					{editing ? (
						<div className="stack">
							<div className="row">
								<input
									className="field"
									value={draft.name}
									onChange={(event) => setDraft({ ...draft, name: event.target.value })}
									placeholder="نام پروژه"
								/>
								<select
									className="field field--select"
									value={draft.bucket}
									onChange={(event) => setDraft({ ...draft, bucket: event.target.value })}
								>
									{BUCKETS.map((bucket) => (
										<option key={bucket.value} value={bucket.value}>
											{bucket.label}
										</option>
									))}
								</select>
							</div>
							<input
								className="field"
								value={draft.note}
								onChange={(event) => setDraft({ ...draft, note: event.target.value })}
								placeholder="یادداشت کوتاه"
							/>
							<textarea
								className="field field--area"
								rows={5}
								value={draft.spec}
								onChange={(event) => setDraft({ ...draft, spec: event.target.value })}
								placeholder="سند پروژه: چه چیزی به این پروژه تعلق دارد؟"
							/>
							<input
								className="field"
								value={draft.exts}
								onChange={(event) => setDraft({ ...draft, exts: event.target.value })}
								placeholder="پسوندهای پذیرفته‌شده: pdf docx dwg (خالی = همه)"
								dir="ltr"
							/>
							<div className="row">
								<button className="button button--primary" onClick={() => void saveSpec()} disabled={busy} type="button">
									<Icon name="check" size={15} />
									ذخیره
								</button>
								<button
									className="button button--ghost"
									onClick={() => void removeProject()}
									disabled={busy}
									type="button"
								>
									<Icon name="close" size={15} />
									حذف پروژه
								</button>
							</div>
						</div>
					) : (
						<dl className="kv">
							<div className="kv__row">
								<dt>یادداشت</dt>
								<dd>{project.note || '—'}</dd>
							</div>
							<div className="kv__row">
								<dt>انواع پذیرفته‌شده</dt>
								<dd dir="ltr">
									{project.accepted_exts.length > 0
										? project.accepted_exts.map((ext) => `.${ext}`).join(' ')
										: 'همهٔ انواع'}
								</dd>
							</div>
							<div className="kv__row">
								<dt>سند پروژه</dt>
								<dd className="kv__text">{project.spec || '—'}</dd>
							</div>
							{project.gathered && (
								<div className="kv__row">
									<dt>آخرین جمع‌آوری</dt>
									<dd>
										{formatStamp(project.gathered.ran_at)} · {formatNumber(project.gathered.copied)} فایل
									</dd>
								</div>
							)}
						</dl>
					)}
				</div>

				<div className="panel">
					<h3 className="section__title">
						<Icon name="folder" size={15} />
						پوشه‌های پروژه
						<span className="chip">{formatNumber(project.folders.length)}</span>
						<span className="grow" />
						<button
							className="button button--sm"
							onClick={() =>
								void pickFolder('پوشهٔ تازه را انتخاب کن').then((path) => {
									if (path) void addFolders([path]);
								})
							}
							disabled={busy}
							type="button"
						>
							<Icon name="plus" size={14} />
							افزودن پوشه
						</button>
					</h3>

					<div className="row">
						<input
							className="field"
							value={folderDraft}
							onChange={(event) => setFolderDraft(event.target.value)}
							onKeyDown={(event) => {
								if (event.key === 'Enter') {
									event.preventDefault();
									void addFolders([folderDraft]).then(() => setFolderDraft(''));
								}
							}}
							placeholder="یا مسیر پوشه را بنویس و Enter بزن"
							dir="auto"
						/>
					</div>

					{project.folders.length === 0 ? (
						<EmptyState icon="folder" title="پوشه‌ای وصل نشده" hint="از دکمهٔ بالا یا کادر مسیر اضافه کن." />
					) : (
						<ul className="folders">
							{project.folders.map((folder) => (
								<li className="folder" key={folder.path}>
									<span className="folder__icon">
										<Icon name="folder" size={15} />
									</span>
									<span className="folder__name">{folder.note || folder.path.split('\\').filter(Boolean).pop()}</span>
									<span className="folder__meta">
										{formatNumber(folder.files)} فایل · {formatBytes(folder.bytes)}
									</span>
									<span className="folder__path" dir="ltr" title={folder.path}>
										{folder.path}
									</span>
									<span className="folder__actions">
										<button className="icon-button" title="باز کردن" onClick={() => void openPath(folder.path)} type="button">
											<Icon name="external" size={14} />
										</button>
										<button
											className="icon-button"
											title="بررسی فایل‌های این پوشه"
											onClick={() => void check([folder.path])}
											type="button"
										>
											<Icon name="search" size={14} />
										</button>
										<button className="icon-button" title="جدا کردن از پروژه" onClick={() => void dropFolder(folder.path)} type="button">
											<Icon name="close" size={14} />
										</button>
									</span>
								</li>
							))}
						</ul>
					)}
				</div>

				<div className="panel">
					<h3 className="section__title">
						<Icon name="scan" size={15} />
						بازبینی فایل‌های تازه
						<span className="grow" />
						<button className="button button--sm" onClick={() => void check([])} disabled={busy} type="button">
							<Icon name="scan" size={14} />
							بررسی پوشه‌های پروژه
						</button>
						<button
							className="button button--sm"
							onClick={() =>
								void pickFolder('پوشه‌ای که می‌خواهی بررسی شود').then((path) => {
									if (path) void check([path]);
								})
							}
							disabled={busy}
							type="button"
						>
							<Icon name="plus" size={14} />
							بررسی پوشهٔ دیگر
						</button>
					</h3>

					{!review ? (
						<p className="muted">
							پیش از کپی، فایل‌ها را با فایل‌های ثبت‌شده مقایسه می‌کنیم تا تکراری وارد نشود و نسخه‌ها
							شماره بخورند.
						</p>
					) : review.length === 0 ? (
						<EmptyState icon="check" title="فایلی برای بررسی پیدا نشد" />
					) : (
						<>
							<ul className="reviewlist">
								{review.map((verdict) => {
									const addable = ACCEPTABLE.has(verdict.verdict) && verdict.allowed;
									const on = picked.has(verdict.path);
									return (
										<li className={on ? 'review review--on' : 'review'} key={verdict.path}>
											<button
												className={on ? 'review__pick review__pick--on' : 'review__pick'}
												onClick={() =>
													setPicked((current) => {
														const next = new Set(current);
														if (next.has(verdict.path)) next.delete(verdict.path);
														else next.add(verdict.path);
														return next;
													})
												}
												disabled={!addable}
												title={addable ? 'انتخاب' : 'این فایل کپی نمی‌شود'}
												type="button"
											>
												<Icon name={on ? 'check' : 'plus'} size={14} />
											</button>
											<ExtBadge ext={verdict.ext} />
											<span className="review__main">
												<span className="review__name">{verdict.name}</span>
												<span className="review__path" dir="ltr" title={verdict.path}>
													{verdict.path}
												</span>
											</span>
											<span className="review__meta">
												{formatBytes(verdict.size)} · {formatDate(verdict.modified_at)}
											</span>
											<span className="review__verdict">
												<VerdictBadge verdict={verdict.verdict} />
												{!verdict.allowed && <Badge tone="danger">نوع ناپذیرفته</Badge>}
												{verdict.version && addable && (
													<span className="versionchip">نسخهٔ {formatNumber(verdict.version)}</span>
												)}
											</span>
											<span className="review__label">{verdict.label}</span>
										</li>
									);
								})}
							</ul>
							<div className="actionbar">
								<div className="actionbar__summary">
									<span className="actionbar__big">{formatNumber(picked.size)} فایل انتخاب شده</span>
									<span className="actionbar__small">
										{formatNumber(review.length)} بررسی‌شده · {formatNumber(review.filter((v) => v.verdict === 'duplicate').length)} تکراری کنار گذاشته می‌شود
									</span>
								</div>
								<button
									className="button button--primary button--lg"
									onClick={() => void accept()}
									disabled={busy || picked.size === 0}
									type="button"
								>
									<Icon name="plus" size={16} />
									افزودن به پروژه
								</button>
							</div>
						</>
					)}

					{report && (
						<p className="muted">
							آخرین جمع‌آوری: {formatNumber(report.copied)} کپی · {formatNumber(report.skipped)} کنارگذاشته
							· {formatNumber(report.failed)} خطا
						</p>
					)}
				</div>

				<h3 className="section__title section__title--loose">
					<Icon name="version" size={15} />
					اسناد و نسخه‌ها
					<span className="chip">{formatNumber(files.length)}</span>
				</h3>

				{files.length === 0 ? (
					<EmptyState
						icon="file"
						title="هنوز فایلی ثبت نشده"
						hint="از بخش بازبینی، فایل‌های پوشه‌ها را بررسی و اضافه کن."
					/>
				) : (
					<ul className="vlist">
						{versions.map((group) => (
							<li className="docgroup" key={group.base}>
								<header className="docgroup__head">
									<Icon name="version" size={15} />
									<span className="docgroup__base" dir="auto">
										{group.base || group.rows[0]?.name}
									</span>
									<Badge tone={group.rows.length > 1 ? 'info' : 'neutral'}>
										{formatNumber(group.rows.length)} نسخه
									</Badge>
									<span className="grow" />
									<span className="docgroup__meta">
										{formatBytes(group.rows.reduce((sum, row) => sum + row.size, 0))}
									</span>
								</header>
								<ul className="vchain">
									{group.rows.map((row) => (
										<li className="vrow" key={row.source_path}>
											<span className="vrow__version">نسخهٔ {formatNumber(row.version ?? 1)}</span>
											<ExtBadge ext={row.ext} />
											<span className="vrow__main">
												<span className="vrow__name" dir="auto">
													{row.name}
												</span>
												<span className="vrow__path" dir="ltr" title={row.source_path}>
													{row.source_path}
												</span>
											</span>
											{row.missing && <Badge tone="warning">مبدأ پیدا نشد</Badge>}
											<VerdictBadge verdict={row.verdict} />
											<span className="vrow__meta">
												{formatBytes(row.size)} · {formatDate(row.modified_at)}
											</span>
											<span className="vrow__actions">
												<button
													className="icon-button"
													title="باز کردن فایل"
													onClick={() => void openPath(row.source_path)}
													type="button"
												>
													<Icon name="external" size={14} />
												</button>
												<button
													className="icon-button"
													title="نمایش در ویندوز"
													onClick={() => void revealPath(row.source_path)}
													type="button"
												>
													<Icon name="reveal" size={14} />
												</button>
												{row.library_path && (
													<button
														className="icon-button"
														title="کپی کتابخانه"
														onClick={() => void revealPath(row.library_path)}
														type="button"
													>
														<Icon name="copy" size={14} />
													</button>
												)}
												<button
													className="icon-button"
													title="برداشتن از پروژه"
													onClick={() => void forget(row)}
													type="button"
												>
													<Icon name="close" size={14} />
												</button>
											</span>
										</li>
									))}
								</ul>
							</li>
						))}
					</ul>
				)}
			</div>
		</section>
	);
}

function textOf(error: unknown): string {
	return error instanceof Error ? error.message : String(error);
}
