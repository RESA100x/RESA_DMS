import { useCallback, useEffect, useMemo, useState } from 'react';

import {
	api,
	type GatherReport,
	type ProjectCandidates,
	type ProjectRecord,
	type ProjectRelation,
	type ProjectVariant
} from '../api';
import { openPath, revealPath } from '../desktop';
import ProjectWizard from './ProjectWizard';
import { Badge, Details, EmptyState, StatTile, type Tone } from '../ui/bits';
import { formatBytes, formatNumber } from '../ui/format';
import { Icon } from '../ui/icons';

const RELATION_LABELS: Record<ProjectRelation, string> = {
	exact: 'املای یکسان',
	spelling: 'املای کمی متفاوت',
	transliteration: 'نوشتار لاتین',
	related: 'نام مرتبط'
};

const RELATION_TONES: Record<ProjectRelation, Tone> = {
	exact: 'success',
	spelling: 'teal',
	transliteration: 'info',
	related: 'warning'
};

const RELATION_ORDER: ProjectRelation[] = ['exact', 'spelling', 'transliteration', 'related'];

const SCRIPT_LABELS: Record<string, string> = {
	fa: 'فارسی',
	latin: 'لاتین',
	mixed: 'ترکیبی',
	other: 'نامشخص'
};

const BUCKETS = [
	{ value: 'projects', label: 'پروژه‌ها' },
	{ value: 'areas', label: 'حوزه‌ها' },
	{ value: 'resources', label: 'منابع' },
	{ value: 'archive', label: 'آرشیو' }
];

const EXAMPLES = ['ثامن', 'سامن', 'samen', 'هتل'];

/** Result filter: the recommended set hides the loosest «نام مرتبط» matches. */
type Filter = ProjectRelation | 'all' | 'recommended';

/**
 * «همان‌ندیابی پروژه‌ها» — the visual version.
 *
 * The old screen was a pile of tables and technical chips. This one is built
 * from three visual layers: a big search hero, one card per spelling of the
 * name (colour-coded by how sure the machine is), and a sticky bar that always
 * shows what will be gathered before anything is written.
 */
export default function Consolidate({
	onRegistered
}: {
	/** Called with the new project's id so the shell can open its profile. */
	onRegistered?: (id: string) => void;
}) {
	const [query, setQuery] = useState('');
	const [report, setReport] = useState<ProjectCandidates | null>(null);
	const [busy, setBusy] = useState(false);
	const [message, setMessage] = useState<string | null>(null);
	const [failed, setFailed] = useState(false);
	const [selected, setSelected] = useState<Set<string>>(new Set());
	const [openVariant, setOpenVariant] = useState<string | null>(null);
	const [filter, setFilter] = useState<Filter>('recommended');

	const [name, setName] = useState('');
	const [wizard, setWizard] = useState(false);
	const [projects, setProjects] = useState<ProjectRecord[]>([]);
	const [gather, setGather] = useState<Record<string, GatherReport>>({});

	const loadProjects = useCallback(async () => {
		try {
			setProjects(await api.projects());
		} catch (error) {
			setMessage(textOf(error));
			setFailed(true);
		}
	}, []);

	useEffect(() => {
		void loadProjects();
	}, [loadProjects]);

	const run = useCallback(
		async (term: string) => {
			const needle = term.trim();
			if (!needle || busy) return;
			setBusy(true);
			setMessage(null);
			setFailed(false);
			setFilter('recommended');
			setOpenVariant(null);
			try {
				const next = await api.projectCandidates({ q: needle });
				setReport(next);
				setName(next.suggested_name || needle);
				const pre = new Set<string>();
				for (const folder of next.folders) {
					const variant = next.variants.find((entry) => entry.norm === normalize(folder.phrase));
					if (!folder.nested && (variant?.preselected ?? folder.relation === 'exact')) {
						pre.add(folder.path);
					}
				}
				setSelected(pre);
				if (next.folders_total === 0) {
					setFailed(true);
					setMessage('پوشه‌ای با این نام پیدا نشد؛ املای دیگری را امتحان کنید.');
				}
			} catch (error) {
				setFailed(true);
				setMessage(textOf(error));
			} finally {
				setBusy(false);
			}
		},
		[busy]
	);

	const folders = useMemo(() => report?.folders ?? [], [report]);

	/** Folder paths of one spelling; every card acts on all of them at once. */
	const pathsOf = useCallback(
		(variant: ProjectVariant) =>
			folders
				.filter((folder) => normalize(folder.phrase) === variant.norm)
				.map((folder) => folder.path),
		[folders]
	);

	const toggleVariant = (variant: ProjectVariant) => {
		const paths = pathsOf(variant);
		const allIn = paths.length > 0 && paths.every((path) => selected.has(path));
		setSelected((current) => {
			const next = new Set(current);
			for (const path of paths) {
				if (allIn) next.delete(path);
				else next.add(path);
			}
			return next;
		});
	};

	const toggleFolder = (path: string) => {
		setSelected((current) => {
			const next = new Set(current);
			if (next.has(path)) next.delete(path);
			else next.add(path);
			return next;
		});
	};

	const selectRelations = (relations: ProjectRelation[]) => {
		setSelected((current) => {
			const next = new Set(current);
			for (const folder of folders) {
				if (folder.nested) continue;
				const variant = report?.variants.find((entry) => entry.norm === normalize(folder.phrase));
				if (variant && relations.includes(variant.relation)) next.add(folder.path);
			}
			return next;
		});
	};

	const selectedFolders = folders.filter((folder) => selected.has(folder.path));
	const selectedFiles = selectedFolders.reduce((sum, folder) => sum + folder.files, 0);
	const selectedBytes = selectedFolders.reduce((sum, folder) => sum + folder.bytes, 0);

	const remove = async (record: ProjectRecord) => {
		if (!window.confirm(`پروژه «${record.name}» و سابقه جمع‌آوری‌اش حذف شود؟`)) return;
		try {
			await api.deleteProject(record.id);
			await loadProjects();
		} catch (error) {
			setFailed(true);
			setMessage(textOf(error));
		}
	};

	const runGather = async (record: ProjectRecord, dryRun: boolean) => {
		if (
			!dryRun &&
			!window.confirm(
				`همهٔ فایل‌های «${record.name}» در پوشهٔ کتابخانه کپی شوند؟ فایل‌های اصلی دست‌نخورده می‌مانند.`
			)
		) {
			return;
		}
		setBusy(true);
		try {
			const result = await api.gatherProject(record.id, dryRun);
			setGather((current) => ({ ...current, [record.id]: result }));
			setMessage(
				dryRun
					? `برآورد «${record.name}»: ${formatNumber(result.files)} فایل (${formatBytes(result.bytes)})`
					: `«${record.name}»: ${formatNumber(result.copied)} فایل در کتابخانه کپی شد`
			);
			setFailed(false);
			await loadProjects();
		} catch (error) {
			setFailed(true);
			setMessage(textOf(error));
		} finally {
			setBusy(false);
		}
	};

	const matches = (relation: ProjectRelation) =>
		filter === 'all' ? true : filter === 'recommended' ? relation !== 'related' : filter === relation;

	const recommendedCount = (report?.variants ?? []).filter((variant) => variant.relation !== 'related')
		.length;

	const groups = RELATION_ORDER.map((relation) => ({
		relation,
		variants: (report?.variants ?? []).filter(
			(variant) => variant.relation === relation && matches(relation)
		)
	})).filter((group) => group.variants.length > 0);

	return (
		<section className="module module--flush">
			<div className="hero">
				<div className="hero__intro">
					<span className="hero__eyebrow">
						<Icon name="merge" size={14} />
						همان‌ندیابی پروژه
					</span>
					<h2 className="hero__title">اسم پروژه را بنویس</h2>
					<p className="hero__lead">
						هر پوشه‌ای که با هر املایی (فارسی، لاتین، حتی با غلط املایی) به این نام مربوط
						است پیدا می‌شود. پوشه‌های درست را انتخاب کن تا فایل‌هایشان یک‌جا جمع شود.
					</p>
					<div className="hero__search">
						<Icon name="search" size={19} className="hero__search-icon" />
						<input
							className="hero__input"
							value={query}
							onChange={(event) => setQuery(event.target.value)}
							onKeyDown={(event) => event.key === 'Enter' && void run(query)}
							placeholder="نام پروژه، مثلاً: ثامن"
						/>
						{query && (
							<button
								className="icon-button"
								title="پاک کردن"
								onClick={() => setQuery('')}
								type="button"
							>
								<Icon name="close" size={15} />
							</button>
						)}
						<button
							className="button button--primary button--lg"
							onClick={() => void run(query)}
							disabled={busy}
						>
							{busy ? 'در حال جست‌وجو…' : 'همان‌ندیابی'}
						</button>
					</div>
					<div className="hero__examples">
						<span className="hero__examples-label">نمونه:</span>
						{EXAMPLES.map((example) => (
							<button
								key={example}
								className="example"
								onClick={() => {
									setQuery(example);
									void run(example);
								}}
								dir="auto"
							>
								{example}
							</button>
						))}
					</div>
				</div>
			</div>

			<div className="stack">
				{message && (
					<div className={failed ? 'notice notice--warning' : 'notice notice--live'}>
						<Icon name={failed ? 'warning' : 'check'} size={15} />
						{message}
					</div>
				)}

				{report && (
					<>
						<div className="tiles tiles--sm">
							<StatTile
								icon="sparkles"
								value={formatNumber(report.variants_total)}
								label="نوشتار پیدا شد"
							/>
							<StatTile
								icon="folder"
								value={formatNumber(report.folders_total)}
								label="پوشه"
								tone="warning"
							/>
							<StatTile
								icon="file"
								value={formatNumber(report.files_total)}
								label="فایل"
								tone="info"
							/>
							<StatTile
								icon="database"
								value={formatBytes(report.bytes_total)}
								label="حجم"
								tone="success"
							/>
						</div>

						<div className="toolbar">
							<div className="toolbar__group">
								<button
									className="chip chip--click"
									onClick={() => setFilter('recommended')}
									data-on={filter === 'recommended'}
									type="button"
								>
									پیشنهادی ({formatNumber(recommendedCount)})
								</button>
								<button
									className="chip chip--click"
									onClick={() => setFilter('all')}
									data-on={filter === 'all'}
									type="button"
								>
									همه ({formatNumber(report.variants_total)})
								</button>
								{RELATION_ORDER.map((relation) => {
									const count = (report.variants ?? []).filter(
										(variant) => variant.relation === relation
									).length;
									if (count === 0) return null;
									return (
										<button
											key={relation}
											className="chip chip--click"
											data-on={filter === relation}
											onClick={() => setFilter(relation)}
											type="button"
										>
											{RELATION_LABELS[relation]} ({formatNumber(count)})
										</button>
									);
								})}
							</div>
							<div className="toolbar__group">
								<button
									className="button button--sm"
									onClick={() => selectRelations(['exact', 'spelling'])}
								>
									<Icon name="check" size={14} />
									انتخاب موارد مطمئن
								</button>
								<button
									className="button button--sm"
									onClick={() => selectRelations(RELATION_ORDER)}
								>
									انتخاب همه
								</button>
								<button
									className="button button--sm button--ghost"
									onClick={() => setSelected(new Set())}
								>
									پاک کردن
								</button>
							</div>
						</div>

						{groups.map((group) => (
							<section className="vgroup" key={group.relation}>
								<h3 className="vgroup__title">
									<Badge tone={RELATION_TONES[group.relation]}>
										{RELATION_LABELS[group.relation]}
									</Badge>
									<span className="vgroup__hint">{hintFor(group.relation)}</span>
								</h3>
								<div className="vgrid">
									{group.variants.map((variant) => {
										const paths = pathsOf(variant);
										const chosen = paths.filter((path) => selected.has(path)).length;
										const allIn = paths.length > 0 && chosen === paths.length;
										const partIn = chosen > 0 && !allIn;
										const open = openVariant === variant.norm;
										return (
											<div
												className={`vcard${allIn ? ' vcard--on' : ''}${partIn ? ' vcard--part' : ''}`}
												key={variant.norm}
											>
												<button
													className="vcard__select"
													onClick={() => toggleVariant(variant)}
													aria-pressed={allIn}
													type="button"
												>
													<span className="vcard__check">
														<Icon name="check" size={14} />
													</span>
													<span className="vcard__main">
														<span className="vcard__label" dir="auto">
															{variant.label}
														</span>
														<span className="vcard__stats">
															<span className="vcard__stat">
																<Icon name="folder" size={13} />
																{formatNumber(variant.folders)} پوشه
															</span>
															<span className="vcard__stat">
																<Icon name="file" size={13} />
																{formatNumber(variant.files)} فایل
															</span>
															<span className="vcard__stat">
																<Icon name="database" size={13} />
																{formatBytes(variant.bytes)}
															</span>
														</span>
													</span>
													<span className="vcard__badges">
														<Badge icon="link">
															{SCRIPT_LABELS[variant.script] ?? variant.script}
														</Badge>
													</span>
												</button>
												{paths.length > 0 && (
													<>
														<button
															className="vcard__more"
															onClick={() => setOpenVariant(open ? null : variant.norm)}
															type="button"
														>
															{open
																? 'بستن پوشه‌ها'
																: `نمایش ${formatNumber(paths.length)} پوشه`}
															<Icon
																name="chevron"
																size={14}
																className={
																	open
																		? 'vcard__chevron vcard__chevron--open'
																		: 'vcard__chevron'
																}
															/>
														</button>
														{open && (
															<ul className="folders">
																{paths.map((path) => {
																	const folder = folders.find(
																		(entry) => entry.path === path
																	);
																	if (!folder) return null;
																	return (
																		<li
																			className={
																				selected.has(path)
																					? 'folder folder--on'
																					: 'folder'
																			}
																			key={path}
																		>
																			<label className="folder__pick">
																				<input
																					type="checkbox"
																					checked={selected.has(path)}
																					onChange={() =>
																						toggleFolder(path)
																					}
																				/>
																			</label>
																			<span className="folder__name">
																				<Icon name="folder" size={15} />
																				{folder.name}
																				{folder.nested && (
																					<Badge tone="warning">
																						داخل پوشهٔ دیگر
																					</Badge>
																				)}
																			</span>
																			<span className="folder__meta">
																				{formatNumber(folder.files)} فایل ·{' '}
																				{formatBytes(folder.bytes)}
																			</span>
																			<span
																				className="folder__path"
																				dir="ltr"
																				title={folder.path}
																			>
																				{folder.path}
																			</span>
																			<span className="folder__actions">
																				<button
																					className="icon-button"
																					title="باز کردن پوشه"
																					onClick={() =>
																						void openPath(folder.path)
																					}
																				>
																					<Icon
																						name="external"
																						size={14}
																					/>
																				</button>
																				<button
																					className="icon-button"
																					title="نمایش در ویندوز"
																					onClick={() =>
																						void revealPath(folder.path)
																					}
																				>
																					<Icon
																						name="reveal"
																						size={14}
																					/>
																				</button>
																			</span>
																		</li>
																	);
																})}
															</ul>
														)}
													</>
												)}
											</div>
										);
									})}
								</div>
							</section>
						))}

						<Details label="جزئیات فنی">
							<dl className="facts">
								<div className="facts__row">
									<dt>هستهٔ نام</dt>
									<dd dir="ltr">{report.query_skeleton}</dd>
								</div>
								<div className="facts__row">
									<dt>پوشه‌های بررسی‌شده</dt>
									<dd>{formatNumber(report.scanned)}</dd>
								</div>
								<div className="facts__row">
									<dt>زمان پاسخ</dt>
									<dd>{formatNumber(report.took_ms)} میلی‌ثانیه</dd>
								</div>
								{report.generic_skipped > 0 && (
									<div className="facts__row">
										<dt>نام‌های عمومی نادیده‌گرفته‌شده</dt>
										<dd>{formatNumber(report.generic_skipped)}</dd>
									</div>
								)}
							</dl>
						</Details>

						<div className="actionbar">
							<div className="actionbar__summary">
								<span className="actionbar__big">
									{formatNumber(selected.size)} پوشه انتخاب شده
								</span>
								<span className="actionbar__small">
									{formatNumber(selectedFiles)} فایل · {formatBytes(selectedBytes)} — آمادهٔ ثبت
									به‌عنوان یک پروژه
								</span>
							</div>
							<div className="actionbar__form">
								<button
									className="button button--ghost"
									onClick={() => setSelected(new Set())}
									type="button"
								>
									پاک کردن انتخاب
								</button>
								<button
									className="button button--primary button--lg"
									onClick={() => setWizard(true)}
									disabled={busy || selected.size === 0}
									type="button"
								>
									<Icon name="sparkles" size={16} />
									تعریف پروژه از این انتخاب
								</button>
							</div>
						</div>
					</>
				)}

				<h3 className="section__title section__title--loose">
					<Icon name="folder" size={15} />
					پروژه‌های ثبت‌شده
					<span className="chip">{formatNumber(projects.length)}</span>
				</h3>

				{projects.length === 0 ? (
					<EmptyState
						icon="folder"
						title="لیست پروژه‌ها خالی است"
						hint="پس از همان‌ندیابی و انتخاب پوشه‌ها، پروژه را ثبت کن تا همین‌جا بیاید."
					/>
				) : (
					<div className="cards cards--projects">
						{projects.map((record) => {
							const result = gather[record.id] ?? record.gathered ?? null;
							const files = record.folders.reduce((sum, folder) => sum + folder.files, 0);
							const bytes = record.folders.reduce((sum, folder) => sum + folder.bytes, 0);
							return (
								<article className="pcard" key={record.id}>
									<header className="pcard__head">
										<span className="pcard__icon">
											<Icon name="folder" size={18} />
										</span>
										<span className="pcard__titles">
											<span className="pcard__title">{record.name}</span>
											<Badge tone="info" icon="layers">
												{bucketLabel(record.bucket)}
											</Badge>
										</span>
									</header>

									<div className="pcard__stats">
										<span className="pcard__stat">
											<Icon name="folder" size={13} />
											{formatNumber(record.folders.length)} پوشه
										</span>
										<span className="pcard__stat">
											<Icon name="file" size={13} />
											{formatNumber(files)} فایل
										</span>
										<span className="pcard__stat">
											<Icon name="database" size={13} />
											{formatBytes(bytes)}
										</span>
									</div>

									{record.variants.length > 0 && (
										<div className="pcard__variants">
											{record.variants.slice(0, 8).map((variant) => (
												<span className="tag" key={variant} dir="auto">
													{variant}
												</span>
											))}
											{record.variants.length > 8 && (
												<span className="tag tag--more">
													+{formatNumber(record.variants.length - 8)}
												</span>
											)}
										</div>
									)}

									{result && (
										<div className="pcard__report">
											<Badge
												tone={result.dry_run ? 'warning' : 'success'}
												icon={result.dry_run ? 'clock' : 'check'}
											>
												{result.dry_run ? 'برآورد' : 'کپی شد'}
											</Badge>
											<span>
												{formatNumber(result.dry_run ? result.files : result.copied)} فایل ·{' '}
												{formatBytes(result.bytes)}
											</span>
										</div>
									)}

									<footer className="pcard__actions">
										{onRegistered && (
											<button
												className="button button--sm"
												onClick={() => onRegistered(record.id)}
												title="پروندهٔ پروژه، پوشه‌ها و نسخه‌ها"
												type="button"
											>
												<Icon name="external" size={14} />
												پرونده
											</button>
										)}
										<button
											className="button button--sm"
											onClick={() => void runGather(record, true)}
											disabled={busy}
										>
											<Icon name="eye" size={14} />
											برآورد
										</button>
										<button
											className="button button--primary button--sm"
											onClick={() => void runGather(record, false)}
											disabled={busy}
										>
											<Icon name="play" size={14} />
											جمع‌آوری در کتابخانه
										</button>
										<button
											className="button button--ghost button--sm"
											onClick={() => void remove(record)}
										>
											<Icon name="close" size={14} />
										</button>
									</footer>
								</article>
							);
						})}
					</div>
				)}
			</div>

			{wizard && (
				<ProjectWizard
					seed={{
						name: name.trim() || query.trim(),
						variants: [...new Set(selectedFolders.map((folder) => folder.phrase))],
						folders: [...selected]
					}}
					onClose={() => setWizard(false)}
					onCreated={(record) => {
						setWizard(false);
						setReport(null);
						setSelected(new Set());
						setMessage(`پروژه «${record.name}» ثبت شد و پرونده‌اش باز شد.`);
						void loadProjects();
						onRegistered?.(record.id);
					}}
				/>
			)}
		</section>
	);
}

function hintFor(relation: ProjectRelation): string {
	switch (relation) {
		case 'exact':
			return 'همان نام، دقیقاً';
		case 'spelling':
			return 'شبیه همان نام، با یک یا دو حرف تفاوت';
		case 'transliteration':
			return 'همان نام نوشته‌شده با حروف لاتین';
		default:
			return 'نام‌های مرتبط که ممکن است به همین پروژه تعلق داشته باشند';
	}
}

function bucketLabel(bucket: string): string {
	return BUCKETS.find((entry) => entry.value.toLowerCase() === bucket.toLowerCase())?.label ?? bucket;
}

function textOf(error: unknown): string {
	return error instanceof Error ? error.message : String(error);
}

/** Mirror the server's `normalize` closely enough to group UI rows. */
function normalize(value: string): string {
	return value
		.replace(/[\u064A\u0649\u0626]/g, 'ی')
		.replace(/[\u0643]/g, 'ک')
		.replace(/[\u0629\u06C0]/g, 'ه')
		.replace(/[\u0622\u0623\u0625\u0671\u0621]/g, 'ا')
		.replace(/[\u064B-\u065F\u0670\u0640\u200B-\u200F\uFEFF]/g, '')
		.replace(/[۰-۹]/g, (digit) => String('۰۱۲۳۴۵۶۷۸۹'.indexOf(digit)))
		.replace(/[٠-٩]/g, (digit) => String('٠١٢٣٤٥٦٧٨٩'.indexOf(digit)))
		.toLowerCase()
		.replace(/[^\p{L}\p{N}]+/gu, ' ')
		.trim();
}
