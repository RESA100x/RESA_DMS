/**
 * «تعریف پروژه» — the one place a project is created.
 *
 * Three short steps, each one visual: the شناسنامه (name, PARA bucket, the
 * project document, accepted types), then the folders — either typed by hand,
 * picked from Windows, or found by name through همان‌ندیابی — and finally a
 * review sheet that says exactly what is about to be registered.
 */

import { useCallback, useEffect, useMemo, useState } from 'react';

import {
	api,
	type ProjectCandidates,
	type ProjectRecord,
	type ProjectRelation
} from '../api';
import { pickFolder } from '../desktop';
import { Modal } from '../ui/Modal';
import { Badge } from '../ui/bits';
import { formatBytes, formatNumber } from '../ui/format';
import { Icon, type IconName } from '../ui/icons';

interface FolderPick {
	path: string;
	note: string;
	files: number;
	bytes: number;
	/** Totals were read from the index (or the folder may not be indexed yet). */
	loaded: boolean;
}

export interface WizardSeed {
	name?: string;
	variants?: string[];
	folders?: string[];
}

const BUCKETS: { value: string; label: string; icon: IconName; blurb: string }[] = [
	{ value: 'projects', label: 'پروژه', icon: 'play', blurb: 'کاری که الان روی آن تمرکز داری' },
	{ value: 'areas', label: 'حوزه', icon: 'shield', blurb: 'مسئولیتی که همیشه ادامه دارد' },
	{ value: 'resources', label: 'منبع', icon: 'layers', blurb: 'دانش و مرجعی که نگه می‌داری' },
	{ value: 'archive', label: 'آرشیو', icon: 'inbox', blurb: 'کار تمام‌شده که کنار گذاشته‌ای' }
];

const EXT_PRESETS: { label: string; exts: string[] }[] = [
	{ label: 'همهٔ فایل‌ها', exts: [] },
	{
		label: 'اسناد و آفیس',
		exts: ['pdf', 'doc', 'docx', 'xls', 'xlsx', 'csv', 'ppt', 'pptx', 'txt']
	},
	{ label: 'فنی و نقشه', exts: ['dwg', 'dxf', 'skp', 'pdf', 'zip', 'rar', '7z'] },
	{ label: 'تصویر', exts: ['jpg', 'jpeg', 'png', 'tif', 'tiff', 'webp', 'svg'] },
	{ label: 'قرارداد و امضا', exts: ['pdf', 'doc', 'docx', 'jpg', 'png'] }
];

const RELATION_LABELS: Record<ProjectRelation, string> = {
	exact: 'یکسان',
	spelling: 'املای نزدیک',
	transliteration: 'لاتین',
	related: 'مرتبط'
};

export default function ProjectWizard({
	seed,
	onClose,
	onCreated
}: {
	seed?: WizardSeed;
	onClose: () => void;
	onCreated: (record: ProjectRecord) => void;
}) {
	const [step, setStep] = useState(0);
	const [name, setName] = useState(seed?.name ?? '');
	const [bucket, setBucket] = useState('projects');
	const [spec, setSpec] = useState('');
	const [variants, setVariants] = useState<string[]>(seed?.variants ?? []);
	const [variantDraft, setVariantDraft] = useState('');
	const [exts, setExts] = useState<string[]>([]);
	const [extDraft, setExtDraft] = useState('');
	const [folders, setFolders] = useState<FolderPick[]>(() =>
		(seed?.folders ?? []).map((path) => ({ path, note: '', files: 0, bytes: 0, loaded: false }))
	);
	const [pathDraft, setPathDraft] = useState('');
	const [query, setQuery] = useState(seed?.name ?? '');
	const [candidates, setCandidates] = useState<ProjectCandidates | null>(null);
	const [found, setFound] = useState<Set<string>>(new Set());
	const [busy, setBusy] = useState(false);
	const [error, setError] = useState<string | null>(null);

	const preview = useCallback(async (path: string) => {
		try {
			const report = await api.searchFiles({ prefix: path, limit: 1 });
			setFolders((current) =>
				current.map((folder) =>
					folder.path === path
						? { ...folder, files: report.total, bytes: report.total_bytes, loaded: true }
						: folder
				)
			);
		} catch {
			setFolders((current) =>
				current.map((folder) => (folder.path === path ? { ...folder, loaded: true } : folder))
			);
		}
	}, []);

	useEffect(() => {
		for (const folder of (seed?.folders ?? []).slice(0, 24)) void preview(folder);
	}, [preview, seed?.folders]);

	const addFolders = (paths: string[]) => {
		const fresh = paths.map((path) => path.trim()).filter(Boolean);
		if (fresh.length === 0) return;
		setFolders((current) => {
			const known = new Set(current.map((folder) => folder.path.toLowerCase()));
			const added = fresh
				.filter((path) => !known.has(path.toLowerCase()))
				.map((path) => ({ path, note: '', files: 0, bytes: 0, loaded: false }));
			return [...current, ...added];
		});
		for (const path of fresh.slice(0, 40)) void preview(path);
	};

	const removeFolder = (path: string) =>
		setFolders((current) => current.filter((folder) => folder.path !== path));

	const setNote = (path: string, note: string) =>
		setFolders((current) =>
			current.map((folder) => (folder.path === path ? { ...folder, note } : folder))
		);

	const runSearch = async () => {
		const needle = query.trim();
		if (!needle) return;
		setBusy(true);
		setError(null);
		try {
			const report = await api.projectCandidates({ q: needle });
			setCandidates(report);
			// Tick only the confident spellings; a Latin look-alike or a loosely
			// related name stays unticked so it is a deliberate choice.
			setFound(
				new Set(
					report.folders
						.filter(
							(hit) =>
								!hit.nested && (hit.relation === 'exact' || hit.relation === 'spelling')
						)
						.map((hit) => hit.path)
				)
			);
			if (report.folders_total === 0) {
				setError('پوشه‌ای با این نام پیدا نشد؛ املای دیگری را امتحان کن.');
			}
		} catch (caught) {
			setError(textOf(caught));
		} finally {
			setBusy(false);
		}
	};

	const totals = useMemo(() => {
		return folders.reduce(
			(acc, folder) => {
				acc.files += folder.files;
				acc.bytes += folder.bytes;
				return acc;
			},
			{ files: 0, bytes: 0 }
		);
	}, [folders]);

	const addVariant = () => {
		const value = variantDraft.trim();
		if (!value) return;
		setVariants((current) => (current.includes(value) ? current : [...current, value]));
		setVariantDraft('');
	};

	const addExt = () => {
		const value = extDraft.trim().replace(/^\./, '').toLowerCase();
		if (!value) return;
		setExts((current) => (current.includes(value) ? current : [...current, value]));
		setExtDraft('');
	};

	const samePreset = (preset: string[]) =>
		preset.length === exts.length && preset.every((ext) => exts.includes(ext));

	const create = async () => {
		if (!name.trim() || busy) return;
		setBusy(true);
		setError(null);
		try {
			const record = await api.createProject({
				name: name.trim(),
				bucket,
				variants,
				folders: folders.map((folder) => folder.path),
				spec: spec.trim() || undefined,
				accepted_exts: exts,
				folder_notes: Object.fromEntries(
					folders.filter((folder) => folder.note.trim()).map((folder) => [folder.path, folder.note])
				)
			});
			onCreated(record);
		} catch (caught) {
			setError(textOf(caught));
		} finally {
			setBusy(false);
		}
	};

	const steps = ['شناسنامه', 'پوشه‌ها', 'بازبینی'];
	const canNext = step === 0 ? Boolean(name.trim()) : true;

	return (
		<Modal
			wide
			title="تعریف پروژهٔ تازه"
			hint="یک شناسنامه برای پروژه بساز، پوشه‌هایش را وصل کن، و از این به بعد هر فایل تازه با نسخه‌های قبلی سنجیده می‌شود."
			onClose={onClose}
			footer={
				<>
					<button
						className="button button--ghost"
						onClick={() => (step === 0 ? onClose() : setStep(step - 1))}
						type="button"
					>
						<Icon name="back" size={15} />
						{step === 0 ? 'انصراف' : 'قبلی'}
					</button>
					<span className="grow" />
					{error && <span className="wizard__error">{error}</span>}
					{step < 2 ? (
						<button
							className="button button--primary"
							onClick={() => setStep(step + 1)}
							disabled={!canNext}
							type="button"
						>
							ادامه
							<Icon name="chevron" size={15} className="icon--flip" />
						</button>
					) : (
						<button
							className="button button--primary button--lg"
							onClick={() => void create()}
							disabled={busy || !name.trim()}
							type="button"
						>
							<Icon name="check" size={16} />
							ثبت پروژه
						</button>
					)}
				</>
			}
		>
			<ol className="steps">
				{steps.map((label, index) => (
					<li
						key={label}
						className={
							index === step ? 'step step--on' : index < step ? 'step step--done' : 'step'
						}
					>
						<span className="step__dot">
							{index < step ? <Icon name="check" size={13} /> : index + 1}
						</span>
						<span className="step__label">{label}</span>
					</li>
				))}
			</ol>

			{step === 0 && (
				<div className="stack">
					<label className="formrow">
						<span className="formrow__label">نام پروژه</span>
						<input
							className="field"
							value={name}
							onChange={(event) => setName(event.target.value)}
							placeholder="مثلاً: هتل ثامن"
							autoFocus
						/>
					</label>

					<div className="formrow">
						<span className="formrow__label">
							نام‌های دیگر همین پروژه
							<span className="formrow__hint">
								هر املایی که در سیستم استفاده شده: فارسی، لاتین، با غلط تایپی
							</span>
						</span>
						<div className="chimaker">
							{variants.map((variant) => (
								<span className="tag" key={variant} dir="auto">
									{variant}
									<button
										className="tag__x"
										onClick={() => setVariants((current) => current.filter((item) => item !== variant))}
										title="حذف"
										type="button"
									>
										<Icon name="close" size={11} />
									</button>
								</span>
							))}
							<input
								className="field field--inline"
								value={variantDraft}
								onChange={(event) => setVariantDraft(event.target.value)}
								onKeyDown={(event) => {
									if (event.key === 'Enter') {
										event.preventDefault();
										addVariant();
									}
								}}
								placeholder="مثلاً samen و بعد Enter"
							/>
						</div>
					</div>

					<div className="formrow">
						<span className="formrow__label">این پروژه در کدام دسته بنشیند؟</span>
						<div className="pickgrid">
							{BUCKETS.map((entry) => (
								<button
									key={entry.value}
									className={bucket === entry.value ? 'pickcard pickcard--on' : 'pickcard'}
									onClick={() => setBucket(entry.value)}
									type="button"
								>
									<span className="pickcard__icon">
										<Icon name={entry.icon} size={18} />
									</span>
									<span className="pickcard__title">{entry.label}</span>
									<span className="pickcard__blurb">{entry.blurb}</span>
								</button>
							))}
						</div>
					</div>

					<label className="formrow">
						<span className="formrow__label">
							سند پروژه
							<span className="formrow__hint">چه چیزی به این پروژه تعلق دارد و چه چیزی نه</span>
						</span>
						<textarea
							className="field field--area"
							rows={5}
							value={spec}
							onChange={(event) => setSpec(event.target.value)}
							placeholder="مثلاً: قراردادها، صورت‌جلسه‌ها و نقشه‌های هتل ثامن. فایل‌های پروژهٔ اداری ثامن جدا ثبت می‌شوند."
						/>
					</label>

					<div className="formrow">
						<span className="formrow__label">
							چه نوع فایل‌هایی پذیرفته شوند؟
							<span className="formrow__hint">
								{exts.length === 0 ? 'الان همهٔ انواع پذیرفته می‌شوند' : `${formatNumber(exts.length)} نوع`}
							</span>
						</span>
						<div className="chips">
							{EXT_PRESETS.map((preset) => (
								<button
									key={preset.label}
									className={samePreset(preset.exts) ? 'chip chip--active' : 'chip chip--click'}
									onClick={() => setExts(preset.exts)}
									type="button"
								>
									{preset.label}
								</button>
							))}
						</div>
						<div className="chimaker">
							{exts.map((ext) => (
								<span className="tag" key={ext} dir="ltr">
									.{ext}
									<button
										className="tag__x"
										onClick={() => setExts((current) => current.filter((item) => item !== ext))}
										title="حذف"
										type="button"
									>
										<Icon name="close" size={11} />
									</button>
								</span>
							))}
							<input
								className="field field--inline"
								value={extDraft}
								onChange={(event) => setExtDraft(event.target.value)}
								onKeyDown={(event) => {
									if (event.key === 'Enter') {
										event.preventDefault();
										addExt();
									}
								}}
								placeholder="پسوند دیگر…"
							/>
						</div>
					</div>
				</div>
			)}

			{step === 1 && (
				<div className="stack">
					<div className="toolbar">
						<button
							className="button"
							onClick={() => void pickFolder('پوشه‌های پروژه را انتخاب کن').then((path) => path && addFolders([path]))}
							type="button"
						>
							<Icon name="folder" size={15} />
							انتخاب از ویندوز
						</button>
						<input
							className="field"
							value={pathDraft}
							onChange={(event) => setPathDraft(event.target.value)}
							onKeyDown={(event) => {
								if (event.key === 'Enter') {
									event.preventDefault();
									addFolders([pathDraft]);
									setPathDraft('');
								}
							}}
							placeholder="یا مسیر پوشه را بنویس:  D:\کار\ثامن"
							dir="auto"
						/>
						<button
							className="button"
							onClick={() => {
								addFolders([pathDraft]);
								setPathDraft('');
							}}
							disabled={!pathDraft.trim()}
							type="button"
						>
							<Icon name="plus" size={15} />
							افزودن
						</button>
					</div>

					<div className="panel">
						<div className="stack">
						<label className="formrow">
							<span className="formrow__label">
								پیدا کردن پوشه‌ها با نام
								<span className="formrow__hint">همهٔ املاءها را می‌گردد</span>
							</span>
							<div className="row">
								<input
									className="field"
									value={query}
									onChange={(event) => setQuery(event.target.value)}
									onKeyDown={(event) => {
										if (event.key === 'Enter') {
											event.preventDefault();
											void runSearch();
										}
									}}
									placeholder="ثامن / samen"
									dir="auto"
								/>
								<button className="button" onClick={() => void runSearch()} disabled={busy} type="button">
									<Icon name="search" size={15} />
									جست‌وجو
								</button>
							</div>
						</label>

						{candidates && (
							<div className="formrow">
								<span className="formrow__label">
									پوشه‌های پیشنهادی
									<span className="formrow__hint">
										{formatNumber(candidates.folders_total)} پوشه ·{' '}
										{formatNumber(candidates.files_total)} فایل
									</span>
								</span>
								{candidates.folders.length === 0 ? (
									<p className="muted">چیزی پیدا نشد.</p>
								) : (
									<>
										<ul className="flowlist">
											{candidates.folders
												.filter((hit) => !hit.nested)
												.slice(0, 20)
												.map((hit) => (
													<li
														className={found.has(hit.path) ? 'flow flow--on' : 'flow'}
														key={hit.path}
													>
														<button
															className="flow__pick"
															onClick={() =>
																setFound((current) => {
																	const next = new Set(current);
																	if (next.has(hit.path)) next.delete(hit.path);
																	else next.add(hit.path);
																	return next;
																})
															}
															title="انتخاب"
															type="button"
														>
															<Icon name={found.has(hit.path) ? 'check' : 'folder'} size={14} />
														</button>
														<span className="flow__name">{hit.name}</span>
														<Badge tone={hit.relation === 'exact' ? 'success' : 'teal'}>
															{RELATION_LABELS[hit.relation]}
														</Badge>
														<span className="flow__meta">
															{formatNumber(hit.files)} فایل · {formatBytes(hit.bytes)}
														</span>
														<span className="flow__path" dir="ltr" title={hit.path}>
															{hit.path}
														</span>
													</li>
												))}
										</ul>
										<button
											className="button button--primary button--sm"
											onClick={() => addFolders([...found])}
											disabled={found.size === 0}
											type="button"
										>
											<Icon name="plus" size={14} />
											افزودن {formatNumber(found.size)} پوشه به پروژه
										</button>
									</>
								)}
							</div>
						)}
						</div>
					</div>

					<div className="formrow">
						<span className="formrow__label">
							پوشه‌های این پروژه
							<span className="formrow__hint">
								{formatNumber(folders.length)} پوشه · {formatNumber(totals.files)} فایل ·{' '}
								{formatBytes(totals.bytes)}
							</span>
						</span>
						{folders.length === 0 ? (
							<p className="muted">هنوز پوشه‌ای وصل نشده. می‌توانی بعداً هم اضافه کنی.</p>
						) : (
							<ul className="picker">
								{folders.map((folder) => (
									<li className="picker__row" key={folder.path}>
										<span className="picker__icon">
											<Icon name="folder" size={15} />
										</span>
										<span className="picker__path" dir="ltr" title={folder.path}>
											{folder.path}
										</span>
										<input
											className="field field--inline picker__note"
											value={folder.note}
											onChange={(event) => setNote(folder.path, event.target.value)}
											placeholder="نقش این پوشه (اختیاری)"
										/>
										<span className="picker__meta">
											{folder.loaded
												? `${formatNumber(folder.files)} فایل · ${formatBytes(folder.bytes)}`
												: '…'}
										</span>
										<button
											className="icon-button"
											onClick={() => removeFolder(folder.path)}
											title="حذف"
											type="button"
										>
											<Icon name="close" size={14} />
										</button>
									</li>
								))}
							</ul>
						)}
					</div>
				</div>
			)}

			{step === 2 && (
				<div className="stack">
					<div className="summary">
						<div className="summary__head">
							<span className="summary__icon">
								<Icon name="folder" size={20} />
							</span>
							<span className="summary__titles">
								<span className="summary__name">{name || 'بدون نام'}</span>
								<Badge tone="teal" icon="layers">
									{BUCKETS.find((entry) => entry.value === bucket)?.label ?? bucket}
								</Badge>
							</span>
						</div>
						<dl className="kv">
							<div className="kv__row">
								<dt>نام‌های دیگر</dt>
								<dd>{variants.length > 0 ? variants.join('، ') : '—'}</dd>
							</div>
							<div className="kv__row">
								<dt>پوشه‌ها</dt>
								<dd>
									{formatNumber(folders.length)} پوشه · {formatNumber(totals.files)} فایل ·{' '}
									{formatBytes(totals.bytes)}
								</dd>
							</div>
							<div className="kv__row">
								<dt>انواع پذیرفته‌شده</dt>
								<dd dir="ltr">{exts.length > 0 ? exts.map((ext) => `.${ext}`).join(' ') : 'همه'}</dd>
							</div>
							<div className="kv__row">
								<dt>سند پروژه</dt>
								<dd className="kv__text">{spec.trim() || '—'}</dd>
							</div>
						</dl>
					</div>

					<div className="notice notice--warning">
						<Icon name="info" size={15} />
						از این پس هر فایلی که به این پروژه اضافه شود، اول با فایل‌های ثبت‌شده سنجیده می‌شود:
						تکراری‌ها کنار گذاشته می‌شوند، نسخه‌های تغییریافته شماره می‌خورند، و پیش از هر کپی
						می‌توانی نتیجه را ببینی.
					</div>

					{folders.slice(0, 12).map((folder) => (
						<div className="kv__row" key={folder.path}>
							<dt className="kv__dt">
								<Icon name="folder" size={13} /> {folder.note.trim() || 'پوشه'}
							</dt>
							<dd className="kv__path" dir="ltr">
								{folder.path}
							</dd>
						</div>
					))}
				</div>
			)}
		</Modal>
	);
}

function textOf(error: unknown): string {
	return error instanceof Error ? error.message : String(error);
}
