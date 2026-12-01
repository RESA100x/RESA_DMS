/**
 * «وضعیت پیشنهادی» — the reviewable draft of a folder organisation.
 *
 * The page is a wall of proposed projects. Each card carries a name the user
 * can rewrite, a PARA bucket, and the folders that look like they belong to
 * it as tickable chips. Nothing here is real until «ایجاد پروژه‌ها» is
 * pressed; the draft itself is saved as you edit, so closing the app does not
 * lose the review.
 */

import { useCallback, useEffect, useMemo, useRef, useState } from 'react';

import {
	api,
	type CommitReport,
	type ProjectProposal,
	type ProposalBucketPlan,
	type ProposalFolder,
	type ProposalSuggestion
} from '../api';
import { Badge, EmptyState, StatTile } from '../ui/bits';
import { formatBytes, formatNumber, formatStamp } from '../ui/format';
import { Icon, type IconName } from '../ui/icons';

const BUCKETS: Array<{ id: string; label: string; icon: IconName; hint: string }> = [
	{ id: 'Projects', label: 'پروژه', icon: 'folder', hint: 'کارهای فعال و در جریان' },
	{ id: 'Areas', label: 'حوزه', icon: 'layers', hint: 'مسئولیت‌های همیشگی' },
	{ id: 'Resources', label: 'منبع', icon: 'file', hint: 'مرجع، آموزش و جزوه' },
	{ id: 'Archive', label: 'آرشیو', icon: 'database', hint: 'کارهای تمام‌شده و بایگانی' }
];

const CONFIDENCE: Record<string, { label: string; tone: 'success' | 'info' | 'warning' }> = {
	high: { label: 'اطمینان بالا', tone: 'success' },
	medium: { label: 'اطمینان متوسط', tone: 'info' },
	low: { label: 'اطمینان کم', tone: 'warning' }
};

function leafName(path: string): string {
	const parts = path.split(/[\\/]/).filter(Boolean);
	return parts[parts.length - 1] ?? path;
}

function sum(folders: ProposalFolder[], key: 'files' | 'bytes'): number {
	return folders.filter((folder) => folder.include).reduce((total, folder) => total + folder[key], 0);
}

function planOf(list: ProposalSuggestion[]): ProposalBucketPlan[] {
	return BUCKETS.flatMap(({ id, label }) => {
		const picked = list.filter((item) => item.bucket === id && !item.existing_id);
		if (picked.length === 0) return [];
		return [
			{
				bucket: id,
				label,
				projects: picked.length,
				folders: picked.reduce((total, item) => total + item.folders.length, 0),
				files: picked.reduce((total, item) => total + item.files, 0),
				bytes: picked.reduce((total, item) => total + item.bytes, 0)
			}
		];
	});
}

function text(caught: unknown): string {
	return caught instanceof Error ? caught.message : String(caught);
}

export default function Proposal({ onOpenProjects }: { onOpenProjects: () => void }) {
	const [draft, setDraft] = useState<ProjectProposal | null>(null);
	const [phase, setPhase] = useState<'loading' | 'idle' | 'building' | 'committing'>('loading');
	const [error, setError] = useState<string | null>(null);
	const [notice, setNotice] = useState<string | null>(null);
	const [report, setReport] = useState<CommitReport | null>(null);
	const [bucket, setBucket] = useState('all');
	const [query, setQuery] = useState('');
	const [merging, setMerging] = useState<string | null>(null);
	const [saved, setSaved] = useState<string | null>(null);
	const [expanded, setExpanded] = useState<string[]>([]);
	/** A second click is needed before a large batch is created. */
	const [confirming, setConfirming] = useState(false);
	/** True while there are edits that have not reached the server yet. */
	const dirty = useRef(false);

	const load = useCallback(async () => {
		try {
			setDraft(await api.proposal());
			setError(null);
		} catch (caught) {
			setError(text(caught));
		} finally {
			setPhase('idle');
		}
	}, []);

	useEffect(() => {
		void load();
	}, [load]);

	// The draft is saved as it is edited, so a restart does not lose a review.
	useEffect(() => {
		if (!draft || !dirty.current) return;
		const timer = setTimeout(() => {
			dirty.current = false;
			void api
				.saveProposal(draft.suggestions)
				.then(() => setSaved(new Date().toLocaleTimeString('fa-IR')))
				.catch((caught) => setError(text(caught)));
		}, 900);
		return () => clearTimeout(timer);
	}, [draft]);

	const edit = useCallback((fn: (list: ProposalSuggestion[]) => ProposalSuggestion[]) => {
		dirty.current = true;
		setDraft((current) => {
			if (!current) return current;
			const suggestions = fn(current.suggestions);
			return { ...current, suggestions, buckets: planOf(suggestions) };
		});
	}, []);

	const runBuild = async () => {
		setPhase('building');
		setError(null);
		setNotice(null);
		setReport(null);
		try {
			const next = await api.buildProposal({ min_files: 1 });
			setDraft(next);
			setNotice(
				next.suggestions.length === 0
					? 'چیزی برای پیشنهاد پیدا نشد. ایندکس را کامل کن یا بعد از اسکن دوباره بساز.'
					: `پیشنهاد تازه ساخته شد: ${formatNumber(next.suggestions.length)} پروژهٔ پیشنهادی از ${formatNumber(next.scanned)} پوشه در ${formatNumber(Math.max(1, Math.round(next.took_ms / 1000)))} ثانیه.`
			);
		} catch (caught) {
			setError(text(caught));
		} finally {
			setPhase('idle');
		}
	};

	const runCommit = async () => {
		if (!draft) return;
		const ids = draft.suggestions
			.filter((item) => item.include && item.folders.some((folder) => folder.include))
			.map((item) => item.id);
		if (ids.length === 0) {
			setError('هیچ پروژه‌ای تیک نخورده است. اول کارت‌ها را روشن کن.');
			return;
		}
		setPhase('committing');
		setError(null);
		try {
			await api.saveProposal(draft.suggestions);
			const result = await api.commitProposal(ids);
			setReport(result);
			setNotice(
				`${formatNumber(result.created)} پروژه ساخته شد: ${formatNumber(result.folders)} پوشه و ${formatNumber(result.files)} فایل.`
			);
			await load();
		} catch (caught) {
			setError(text(caught));
		} finally {
			setPhase('idle');
		}
	};

	const runDiscard = async () => {
		setError(null);
		try {
			await api.discardProposal();
			setDraft({ ...(draft as ProjectProposal), suggestions: [], buckets: [] });
			setNotice('پیشنهاد دور ریخته شد. هر وقت خواستی از نو بساز.');
			setReport(null);
		} catch (caught) {
			setError(text(caught));
		}
	};

	const picked = useMemo(
		() => (draft?.suggestions ?? []).filter((item) => item.include && item.folders.some((f) => f.include)),
		[draft]
	);

	const visible = useMemo(() => {
		const needle = query.trim();
		return (draft?.suggestions ?? []).filter((item) => {
			if (bucket !== 'all' && item.bucket !== bucket) return false;
			if (!needle) return true;
			return (
				item.name.includes(needle) ||
				item.variants.some((variant) => variant.includes(needle)) ||
				item.folders.some((folder) => folder.path.includes(needle))
			);
		});
	}, [draft, bucket, query]);

	const totals = useMemo(
		() => ({
			folders: picked.reduce((sum, item) => sum + item.folders.filter((f) => f.include).length, 0),
			files: picked.reduce((sum, item) => sum + item.files, 0),
			bytes: picked.reduce((sum, item) => sum + item.bytes, 0)
		}),
		[picked]
	);

	const toggleInclude = (id: string) =>
		edit((list) =>
			list.map((item) => (item.id === id ? { ...item, include: !item.include } : item))
		);

	const toggleFolder = (id: string, path: string) =>
		edit((list) =>
			list.map((item) => {
				if (item.id !== id) return item;
				const folders = item.folders.map((folder) =>
					folder.path === path ? { ...folder, include: !folder.include } : folder
				);
				return { ...item, folders, files: sum(folders, 'files'), bytes: sum(folders, 'bytes') };
			})
		);

	const rename = (id: string, name: string) =>
		edit((list) => list.map((item) => (item.id === id ? { ...item, name } : item)));

	const chooseBucket = (id: string, next: string) =>
		edit((list) =>
			list.map((item) =>
				item.id === id ? { ...item, bucket: item.bucket === next ? 'Projects' : next } : item
			)
		);

	const remove = (id: string) => {
		setMerging((current) => (current === id ? null : current));
		edit((list) => list.filter((item) => item.id !== id));
	};

	const merge = (targetId: string, sourceId: string) => {
		edit((list) => {
			const source = list.find((item) => item.id === sourceId);
			if (!source || sourceId === targetId) return list;
			return list
				.filter((item) => item.id !== sourceId)
				.map((item) => {
					if (item.id !== targetId) return item;
					const known = new Set(item.folders.map((folder) => folder.path));
					const folders = [
						...item.folders,
						...source.folders.filter((folder) => !known.has(folder.path))
					];
					const variants = [...new Set([...item.variants, ...source.variants, source.name])];
					return {
						...item,
						folders,
						variants,
						files: sum(folders, 'files'),
						bytes: sum(folders, 'bytes')
					};
				});
		});
		setMerging(null);
	};

	const split = (id: string, path: string) => {
		const source = draft?.suggestions.find((item) => item.id === id);
		const folder = source?.folders.find((entry) => entry.path === path);
		if (!source || !folder) return;
		const fresh: ProposalSuggestion = {
			id: `local-${Date.now().toString(36)}-${folder.path.length}`,
			name: leafName(path),
			bucket: source.bucket,
			variants: [],
			folders: [folder],
			files: folder.files,
			bytes: folder.bytes,
			confidence: 'low',
			reason: 'با دست جدا شد',
			include: true,
			existing_id: null,
			existing_name: null
		};
		edit((list) => {
			const next: ProposalSuggestion[] = [];
			for (const item of list) {
				if (item.id !== id) {
					next.push(item);
					continue;
				}
				const rest = item.folders.filter((entry) => entry.path !== path);
				if (rest.length > 0) {
					next.push({ ...item, folders: rest, files: sum(rest, 'files'), bytes: sum(rest, 'bytes') });
				}
			}
			next.push(fresh);
			return next;
		});
	};

	const busy = phase === 'building' || phase === 'committing';
	const suggestions = draft?.suggestions ?? [];

	const toggleExpand = (id: string) =>
		setExpanded((list) => (list.includes(id) ? list.filter((entry) => entry !== id) : [...list, id]));

	const setAll = (value: boolean) =>
		edit((list) => list.map((item) => ({ ...item, include: value })));

	return (
		<section className="module module--flush">
			<div className="stack">
				{draft && suggestions.length > 0 && (
					<>
						<div className="toolbar toolbar--bare">
							<button
								className="button button--primary"
								onClick={() => void runBuild()}
								disabled={busy}
								type="button"
							>
								<Icon name="refresh" size={16} />
								{phase === 'building' ? 'در حال خواندن ایندکس…' : 'بازسازی پیشنهاد'}
							</button>
							<input
								className="field field--inline"
								placeholder="جست‌وجو در نام‌ها و مسیرها…"
								value={query}
								onChange={(event) => setQuery(event.target.value)}
							/>
							<button
								className="button button--sm"
								onClick={() => setAll(true)}
								disabled={busy}
								type="button"
							>
								<Icon name="check" size={14} />
								انتخاب همه
							</button>
							<button
								className="button button--sm button--ghost"
								onClick={() => setAll(false)}
								disabled={busy}
								type="button"
							>
								لغو همه
							</button>
							<span className="grow" />
							<span className="muted">
								{saved ? `پیش‌نویس ذخیره شد (${saved})` : 'تغییرها خودکار ذخیره می‌شوند'}
							</span>
							<button
								className="button button--ghost"
								onClick={() => void runDiscard()}
								disabled={busy}
								type="button"
							>
								<Icon name="close" size={16} />
								دور ریختن پیشنهاد
							</button>
						</div>

						<div className="tiles tiles--sm">
							<StatTile icon="folder" value={formatNumber(picked.length)} label="پروژهٔ پیشنهادی" />
							<StatTile
								icon="map"
								value={formatNumber(totals.folders)}
								label="پوشهٔ انتخابی"
								tone="warning"
							/>
							<StatTile icon="file" value={formatNumber(totals.files)} label="فایل زیرمجموعه" tone="info" />
							<StatTile
								icon="database"
								value={formatBytes(totals.bytes)}
								label="حجم کل"
								tone="success"
							/>
						</div>

						<div className="planstrip">
							<button
								className={bucket === 'all' ? 'plancard plancard--on' : 'plancard'}
								onClick={() => setBucket('all')}
								type="button"
							>
								<span className="plancard__label">همه</span>
								<span className="plancard__meta">{formatNumber(suggestions.length)} پیشنهاد</span>
							</button>
							{BUCKETS.map((entry) => {
								const plan = draft?.buckets.find((item) => item.bucket === entry.id);
								const count = suggestions.filter((item) => item.bucket === entry.id).length;
								return (
									<button
										key={entry.id}
										className={bucket === entry.id ? 'plancard plancard--on' : 'plancard'}
										onClick={() => setBucket(entry.id)}
										title={entry.hint}
										type="button"
									>
										<span className="plancard__label">
											<Icon name={entry.icon} size={14} />
											{entry.label}
										</span>
										<span className="plancard__meta">
											{formatNumber(count)} پیشنهاد · {formatNumber(plan?.files ?? 0)} فایل
										</span>
										<span className="plancard__path" dir="ltr">
											{entry.id}
										</span>
									</button>
								);
							})}
						</div>

						<p className="muted">
							بعد از ساخت، در «پروندهٔ پروژه» فایل‌ها را بررسی می‌کنی و نسخه‌ها کنار هم در{' '}
							<span dir="ltr">library\&lt;دسته&gt;\&lt;نام پروژه&gt;</span> چیده می‌شوند؛ فایل
							اصلی هیچ‌وقت جابه‌جا یا حذف نمی‌شود.
						</p>
					</>
				)}

				{notice && <div className="notice">{notice}</div>}
				{error && <div className="notice notice--warning">{error}</div>}

				{report && report.projects.length > 0 && (
					<div className="summary">
						<div className="summary__head">
							<span className="summary__icon">
								<Icon name="check" size={18} />
							</span>
							<strong>{formatNumber(report.created)} پروژه ساخته شد</strong>
							<button className="button button--sm" onClick={onOpenProjects} type="button">
								<Icon name="folder" size={14} />
								دیدن پروژه‌ها
							</button>
						</div>
						<div className="chips">
							{report.projects.map((project) => (
								<span className="chip" key={project.id}>
									{project.name}
									<span className="chip__meta">{formatNumber(project.files)} فایل</span>
								</span>
							))}
						</div>
					</div>
				)}

				{phase === 'loading' && <div className="muted">در حال خواندن پیش‌نویس…</div>}

				{draft && suggestions.length === 0 && phase !== 'loading' && (
					<EmptyState
						icon="sparkles"
						title="هنوز پیشنهادی ساخته نشده"
						hint="برنامه با خواندن ایندکس، پوشه‌هایی که نام یکسان دارند (فارسی، لاتین، با غلط املایی) را پیدا می‌کند و به‌صورت پروژه‌های پیشنهادی در یک دسته‌بندی PARA نشان می‌دهد. بعد تو اصلاح می‌کنی، حذف می‌کنی یا ادغام می‌کنی و در آخر پروژه‌ها ساخته می‌شوند."
					>
						<button
							className="button button--primary button--lg"
							onClick={() => void runBuild()}
							disabled={busy}
							type="button"
						>
							<Icon name="play" size={16} />
							{phase === 'building' ? 'در حال خواندن ایندکس…' : 'ساخت پیشنهاد'}
						</button>
					</EmptyState>
				)}

				{visible.length > 0 && (
					<div className="sugggrid">
						{visible.map((item) => {
							const confidence = CONFIDENCE[item.confidence] ?? CONFIDENCE.low;
							return (
								<article
									className={item.include ? 'sugg' : 'sugg sugg--off'}
									key={item.id}
									onDragOver={
										merging && merging !== item.id
											? (event) => event.preventDefault()
											: undefined
									}
									onDrop={
										merging && merging !== item.id
											? (event) => {
													event.preventDefault();
													merge(item.id, merging);
												}
											: undefined
									}
								>
									<header className="sugg__head">
										<label className="pswitch" title="این پروژه ساخته شود">
											<input
												type="checkbox"
												checked={item.include}
												onChange={() => toggleInclude(item.id)}
											/>
											<span className="pswitch__track" />
										</label>
										<input
											className="sugg__name"
											value={item.name}
											onChange={(event) => rename(item.id, event.target.value)}
											dir="auto"
											title="نام پروژه"
										/>
										<Badge tone={confidence.tone} icon="info">
											{confidence.label}
										</Badge>
										{item.existing_id && (
											<Badge tone="neutral" icon="check">
												قبلاً ثبت شده: {item.existing_name}
											</Badge>
										)}
									</header>

									<div className="sugg__buckets">
										{BUCKETS.map((entry) => (
											<button
												key={entry.id}
												className="chip chip--click"
												data-on={item.bucket === entry.id}
												onClick={() => chooseBucket(item.id, entry.id)}
												title={entry.hint}
												type="button"
											>
												<Icon name={entry.icon} size={12} />
												{entry.label}
											</button>
										))}
										<span className="grow" />
										<span className="muted">{item.reason}</span>
									</div>

									{item.variants.length > 1 && (
										<div className="chips">
											{item.variants.map((variant) => (
												<span className="tag" key={variant} dir="auto">
													{variant}
												</span>
											))}
										</div>
									)}

									<ul className="pflist">
										{(expanded.includes(item.id) ? item.folders : item.folders.slice(0, 8)).map((folder) => (
											<li
												className={folder.include ? 'pfolder' : 'pfolder pfolder--off'}
												key={folder.path}
											>
												<button
													className="pfolder__pick"
													onClick={() => toggleFolder(item.id, folder.path)}
													title={folder.include ? 'از این پروژه بردار' : 'به این پروژه اضافه کن'}
													type="button"
												>
													<Icon name={folder.include ? 'check' : 'plus'} size={13} />
													<span className="pfolder__name" dir="auto">
														{leafName(folder.path)}
													</span>
													<span className="pfolder__meta">
														{formatNumber(folder.files)} فایل · {formatBytes(folder.bytes)}
													</span>
												</button>
												<span className="pfolder__path" dir="ltr" title={folder.path}>
													{folder.path}
												</span>
												{folder.roles.length > 0 && (
													<span className="pfolder__roles">
														{folder.roles.slice(0, 4).map((role) => (
															<span className="tag tag--more" key={role} dir="auto">
																{role}
															</span>
														))}
													</span>
												)}
												<button
													className="icon-button"
													onClick={() => split(item.id, folder.path)}
													title="جدا کن و پروژهٔ مستقل بساز"
													type="button"
												>
													<Icon name="merge" size={13} />
												</button>
											</li>
										))}
									</ul>
									{item.folders.length > 8 && (
										<button
											className="button button--sm button--ghost"
											onClick={() => toggleExpand(item.id)}
											type="button"
										>
											<Icon name="chevron" size={13} />
											{expanded.includes(item.id)
												? 'بستن فهرست پوشه‌ها'
												: `نمایش ${formatNumber(item.folders.length - 8)} پوشهٔ دیگر`}
										</button>
									)}

									<footer className="sugg__foot">
										<span className="sugg__stat">
											{formatNumber(item.folders.filter((folder) => folder.include).length)} پوشه
										</span>
										<span className="sugg__stat">{formatNumber(item.files)} فایل</span>
										<span className="sugg__stat">{formatBytes(item.bytes)}</span>
										<span className="grow" />
										{merging === item.id ? (
											<span className="muted">روی کارت دیگر بکش یا «ادغام اینجا» را بزن</span>
										) : (
											<button
												className="button button--sm"
												onClick={() => setMerging(item.id)}
												disabled={Boolean(merging)}
												type="button"
											>
												<Icon name="merge" size={13} />
												ادغام در…
											</button>
										)}
										{merging && merging !== item.id && (
											<button
												className="button button--sm button--primary"
												onClick={() => merge(item.id, merging)}
												type="button"
											>
												ادغام اینجا
											</button>
										)}
										<button
											className="button button--sm button--ghost"
											onClick={() => remove(item.id)}
											type="button"
										>
											<Icon name="close" size={13} />
											حذف
										</button>
									</footer>
								</article>
							);
						})}
					</div>
				)}

				{draft && suggestions.length > 0 && visible.length === 0 && (
					<div className="muted">با این فیلتر چیزی نیست. فیلتر را عوض کن.</div>
				)}

				{draft?.built_at && (
					<p className="muted">
						پیشنهاد بر اساس ایندکس ساخته شده در {formatStamp(draft.built_at)} ·{' '}
						{formatNumber(draft.scanned)} پوشه بررسی شد · {formatNumber(draft.owned)} پیشنهاد از قبل
						ثبت شده بود.
					</p>
				)}

				{draft && suggestions.length > 0 && (
				<>
				{confirming && (
					<div className="notice notice--warning">
						با این کار {formatNumber(picked.length)} پروژه یک‌جا ساخته می‌شود. مطمئنی؟
						<span className="toolbar__group">
							<button
								className="button button--sm button--primary"
								onClick={() => {
									setConfirming(false);
									void runCommit();
								}}
								type="button"
							>
								بله، بساز
							</button>
							<button
								className="button button--sm button--ghost"
								onClick={() => setConfirming(false)}
								type="button"
							>
								لغو
							</button>
						</span>
					</div>
				)}
				<div className="actionbar">
					<span className="actionbar__summary">
						{formatNumber(picked.length)} پروژه · {formatNumber(totals.folders)} پوشه ·{' '}
						{formatNumber(totals.files)} فایل · {formatBytes(totals.bytes)}
					</span>
					<span className="toolbar__group">
						{merging && (
							<button
								className="button button--sm button--ghost"
								onClick={() => setMerging(null)}
								type="button"
							>
								لغو ادغام
							</button>
						)}
						<button
							className="button button--primary"
							onClick={() => {
								if (picked.length > 25 && !confirming) {
									setConfirming(true);
									return;
								}
								void runCommit();
							}}
							disabled={busy || picked.length === 0}
							type="button"
						>
							<Icon name="check" size={16} />
							{phase === 'committing'
								? 'در حال ساخت…'
								: confirming
									? `تأیید ساخت ${formatNumber(picked.length)} پروژه`
									: `ایجاد ${formatNumber(picked.length)} پروژه`}
						</button>
					</span>
				</div>
				</>
				)}
			</div>
		</section>
	);
}
