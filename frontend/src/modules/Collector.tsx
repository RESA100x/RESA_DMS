import { useEffect, useRef, useState } from 'react';
import { open } from '@tauri-apps/plugin-dialog';

import { api, type FsEntry, type IndexSources, type ScanJob } from '../api';
import { openPath, revealPath } from '../desktop';
import { Badge, EmptyState, ExtBadge, StatTile } from '../ui/bits';
import { FileGrid, ViewSwitch, useViewMode } from '../ui/fileview';
import { formatBytes, formatNumber } from '../ui/format';
import { Icon } from '../ui/icons';

const SOURCES = [
	{ value: 'auto', label: 'خودکار', hint: 'اگر موتور Everything آماده باشد از آن استفاده می‌شود' },
	{ value: 'everything', label: 'Everything', hint: 'فقط از موتور Everything' },
	{ value: 'walk', label: 'اسکن مستقیم', hint: 'پیمایش مستقیم پوشه‌ها بدون موتور' }
] as const;

export default function Collector({ onImported }: { onImported: () => void }) {
	const [root, setRoot] = useState('D:\\');
	const [job, setJob] = useState<ScanJob | null>(null);
	const [entries, setEntries] = useState<FsEntry[]>([]);
	const [selected, setSelected] = useState<Set<string>>(new Set());
	const [text, setText] = useState('');
	const [ext, setExt] = useState('');
	const [project, setProject] = useState('');
	const [bucket, setBucket] = useState('projects');
	const [busy, setBusy] = useState(false);
	const [message, setMessage] = useState<string | null>(null);
	const [sources, setSources] = useState<IndexSources | null>(null);
	const [source, setSource] = useState<'auto' | 'everything' | 'walk'>('auto');
	const [view, setView] = useViewMode('resa.collect.view');
	const pollRef = useRef<number | null>(null);

	const loadEntries = async (nextText = text, nextExt = ext) => {
		try {
			setEntries(await api.entries({ text: nextText, ext: nextExt, limit: 300 }));
		} catch {
			setEntries([]);
		}
	};

	useEffect(() => {
		void loadEntries('', '');
		void api.sources().then(setSources).catch(() => setSources(null));
		return () => {
			if (pollRef.current) window.clearInterval(pollRef.current);
		};
	}, []);

	const startScan = async () => {
		setBusy(true);
		setMessage(null);
		try {
			const started = await api.scan([root], source);
			setJob(started);
			let ticks = 0;
			pollRef.current = window.setInterval(async () => {
				try {
					const current = await api.job(started.id);
					setJob(current);
					ticks += 1;
					if (ticks % 4 === 0) await loadEntries();
					if (current.state !== 'running') {
						if (pollRef.current) window.clearInterval(pollRef.current);
						pollRef.current = null;
						setBusy(false);
						await loadEntries();
					}
				} catch {
					if (pollRef.current) window.clearInterval(pollRef.current);
					pollRef.current = null;
					setBusy(false);
				}
			}, 800);
		} catch (error) {
			setBusy(false);
			setMessage(error instanceof Error ? error.message : String(error));
		}
	};

	const pickFolder = async () => {
		try {
			const picked = await open({ directory: true, multiple: false, title: 'انتخاب مسیر اسکن' });
			if (typeof picked === 'string') setRoot(picked);
		} catch (error) {
			setMessage(error instanceof Error ? error.message : String(error));
		}
	};

	const toggle = (id: string) => {
		setSelected((current) => {
			const next = new Set(current);
			if (next.has(id)) next.delete(id);
			else next.add(id);
			return next;
		});
	};

	const importSelected = async () => {
		if (!project.trim() || selected.size === 0) return;
		setBusy(true);
		try {
			const outcome = await api.importFiles([...selected], project.trim(), bucket);
			setMessage(`${formatNumber(outcome.imported.length)} فایل به «${project}» اضافه شد`);
			setSelected(new Set());
			await loadEntries();
			onImported();
		} catch (error) {
			setMessage(error instanceof Error ? error.message : String(error));
		} finally {
			setBusy(false);
		}
	};

	const progress = (() => {
		if (!job) return 0;
		if (job.state === 'done') return 100;
		if (job.phase === 'map' || job.phase === 'search') return 100;
		if (job.phase === 'hash') {
			const total = job.hashed + job.pending;
			return total > 0 ? Math.min(100, (job.hashed / total) * 100) : 100;
		}
		return job.scanned > 0 ? Math.min(100, (job.indexed / Math.max(job.scanned, 1)) * 100) : 0;
	})();

	const statusLine = (() => {
		if (!job) return '';
		if (job.state !== 'running') return job.message || 'پایان یافت';
		if (job.phase === 'map') return 'در حال ساخت نقشهٔ پوشه‌ها…';
		if (job.phase === 'search') return 'در حال ساخت ایندکس جست‌وجو…';
		if (job.phase === 'hash') {
			return `اثر انگشت ${formatNumber(job.hashed)} · باقی‌مانده ${formatNumber(job.pending)}`;
		}
		return `${formatNumber(job.scanned)} فایل دیده شد · ${formatNumber(job.indexed)} ثبت شد`;
	})();

	const engine = sources?.everything;

	return (
		<section className="module module--flush">
			<div className="stack">
				<div className="panel">
					<h3 className="section__title">
						<Icon name="scan" size={15} />
						منبع فهرست‌برداری
					</h3>
					<div className="toolbar toolbar--bare">
						<div className="toolbar__group">
							{SOURCES.map((entry) => (
								<button
									key={entry.value}
									className="example"
									data-on={source === entry.value}
									title={entry.hint}
									disabled={entry.value === 'everything' && !sources?.everything.available}
									onClick={() => setSource(entry.value)}
									type="button"
								>
									{entry.label}
								</button>
							))}
						</div>
						{engine && (
							<Badge tone={engine.live ? 'success' : 'warning'} icon={engine.live ? 'check' : 'warning'}>
								{engine.detail}
							</Badge>
						)}
					</div>

					<div className="row" style={{ marginTop: 'var(--space-3)' }}>
						<input
							className="field"
							value={root}
							onChange={(event) => setRoot(event.target.value)}
							placeholder="مسیر اسکن، مثلاً D:\\"
							dir="ltr"
						/>
						<button className="button" onClick={pickFolder} disabled={busy} title="انتخاب پوشه">
							<Icon name="folder" size={15} />
						</button>
						<button className="button button--primary button--lg" onClick={startScan} disabled={busy}>
							<Icon name="play" size={16} />
							{busy ? 'در حال کار…' : 'شروع اسکن'}
						</button>
					</div>
					<p className="module__hint" style={{ marginTop: 'var(--space-2)' }}>
						اسکن فقط می‌خواند؛ هیچ فایلی جابه‌جا یا حذف نمی‌شود.
					</p>
				</div>

				{job && (
					<div className="panel panel--progress">
						<div className="progress">
							<div className="progress__bar" style={{ width: `${progress}%` }} />
						</div>
						<p className="module__hint" style={{ marginTop: 'var(--space-2)' }}>
							{statusLine}
						</p>
						<div className="tiles tiles--sm" style={{ marginTop: 'var(--space-3)' }}>
							<StatTile icon="eye" value={formatNumber(job.scanned)} label="دیده‌شده" />
							<StatTile icon="database" value={formatNumber(job.indexed)} label="ثبت‌شده" tone="success" />
							<StatTile icon="shield" value={formatNumber(job.hashed)} label="اثر انگشت" tone="info" />
							<StatTile
								icon="warning"
								value={formatNumber(job.errors)}
								label="خطا"
								tone={job.errors > 0 ? 'danger' : 'neutral'}
							/>
						</div>
					</div>
				)}

				{message && <div className="notice notice--live">{message}</div>}

				<div className="panel">
					<h3 className="section__title">
						<Icon name="file" size={15} />
						فایل‌های ایندکس‌شده
						<span className="chip">{formatNumber(entries.length)}</span>
						<span style={{ marginInlineStart: 'auto' }}>
							<ViewSwitch view={view} onChange={setView} />
						</span>
					</h3>

					<div className="row" style={{ marginBottom: 'var(--space-3)' }}>
						<input
							className="field"
							value={text}
							onChange={(event) => setText(event.target.value)}
							onKeyDown={(event) => event.key === 'Enter' && void loadEntries()}
							placeholder="جست‌وجو در نام یا مسیر…"
						/>
						<select
							className="field field--select"
							value={ext}
							onChange={(event) => {
								setExt(event.target.value);
								void loadEntries(text, event.target.value);
							}}
						>
							<option value="">همه انواع</option>
							<option value="pdf">PDF</option>
							<option value="docx">Word</option>
							<option value="xlsx">Excel</option>
							<option value="pptx">PowerPoint</option>
							<option value="dwg">AutoCAD</option>
							<option value="jpg">تصویر</option>
							<option value="zip">ZIP</option>
						</select>
					</div>

					{entries.length === 0 ? (
						<EmptyState
							icon="inbox"
							title="فایلی برای نمایش نیست"
							hint="یک مسیر انتخاب کن و «شروع اسکن» را بزن."
						/>
					) : view === 'grid' ? (
						<FileGrid
							items={entries.map((entry) => ({
								id: entry.id,
								name: entry.name,
								ext: entry.ext,
								path: entry.path,
								meta: formatBytes(entry.size),
								selected: selected.has(entry.id),
								onToggle: () => toggle(entry.id)
							}))}
							onOpen={(item) => void openPath(item.path)}
							onReveal={(item) => void revealPath(item.path)}
						/>
					) : (
						<ul className="flist flist--pick">
							{entries.map((entry) => (
								<li
									className={selected.has(entry.id) ? 'frow frow--on' : 'frow'}
									key={entry.id}
								>
									<label className="frow__pick">
										<input
											type="checkbox"
											checked={selected.has(entry.id)}
											onChange={() => toggle(entry.id)}
										/>
									</label>
									<ExtBadge ext={entry.ext} />
									<span className="frow__main">
										<span className="frow__title">{entry.name}</span>
										<span className="frow__path" dir="ltr" title={entry.path}>
											{entry.path}
										</span>
									</span>
									<span className="frow__meta">{formatBytes(entry.size)}</span>
									<span className="frow__actions">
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

					<div className="row row--wrap" style={{ marginTop: 'var(--space-3)' }}>
						<input
							className="field"
							value={project}
							onChange={(event) => setProject(event.target.value)}
							placeholder="نام پروژه برای افزودن انتخاب‌شده‌ها"
						/>
						<select
							className="field field--select"
							value={bucket}
							onChange={(event) => setBucket(event.target.value)}
						>
							<option value="projects">پروژه‌ها</option>
							<option value="areas">حوزه‌ها</option>
							<option value="resources">منابع</option>
							<option value="archive">آرشیو</option>
						</select>
						<button
							className="button button--primary"
							onClick={importSelected}
							disabled={busy || selected.size === 0 || !project.trim()}
						>
							<Icon name="plus" size={15} />
							افزودن {selected.size > 0 ? `(${formatNumber(selected.size)})` : ''}
						</button>
					</div>
				</div>
			</div>
		</section>
	);
}
