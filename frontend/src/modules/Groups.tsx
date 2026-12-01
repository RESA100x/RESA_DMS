import { useCallback, useEffect, useMemo, useState } from 'react';

import { api, type FileGroup, type FsEntry } from '../api';
import { revealPath } from '../desktop';
import { Badge, EmptyState, ExtBadge, StatTile } from '../ui/bits';
import { formatBytes, formatDate, formatNumber } from '../ui/format';
import { Icon } from '../ui/icons';
import { Modal } from '../ui/Modal';
import { FilePreview } from '../ui/preview';

/**
 * «نسخه‌ها و تکراری‌ها» — find exact duplicates and probable versions, then act.
 *
 * Every group asks one question before anything is removed: which copy do you
 * keep? The rest go to the Windows Recycle Bin, so a wrong click is still
 * undoable from Explorer, and the index drops them at the same moment.
 */
export default function Groups() {
	const [duplicates, setDuplicates] = useState<FileGroup[]>([]);
	const [versions, setVersions] = useState<FileGroup[]>([]);
	const [loading, setLoading] = useState(false);
	const [error, setError] = useState<string | null>(null);
	const [openId, setOpenId] = useState<string | null>(null);
	const [preview, setPreview] = useState<FsEntry | null>(null);
	/** Group id → path of the copy the user keeps. */
	const [keep, setKeep] = useState<Record<string, string>>({});
	const [confirming, setConfirming] = useState<FileGroup | null>(null);
	const [deleting, setDeleting] = useState(false);
	const [result, setResult] = useState<string | null>(null);

	const load = useCallback(async () => {
		setLoading(true);
		setError(null);
		try {
			const [nextDuplicates, nextVersions] = await Promise.all([
				api.groups('duplicate', 100),
				api.groups('versions', 100)
			]);
			setDuplicates(nextDuplicates);
			setVersions(nextVersions);
			setKeep((current) => {
				const next = { ...current };
				for (const group of [...nextDuplicates, ...nextVersions]) {
					const stillThere = group.entries.some((entry) => entry.path === next[group.id]);
					if (!stillThere) next[group.id] = group.entries[0]?.path ?? '';
				}
				return next;
			});
		} catch (cause) {
			setDuplicates([]);
			setVersions([]);
			setError(cause instanceof Error ? cause.message : 'ارتباط با موتور ایندکس برقرار نشد');
		} finally {
			setLoading(false);
		}
	}, []);

	useEffect(() => {
		void load();
	}, [load]);

	const wasted = duplicates.reduce((sum, group) => sum + group.wasted, 0);

	const candidates = useMemo(() => {
		if (!confirming) return [];
		const keptPath = keep[confirming.id];
		return confirming.entries.filter((entry) => entry.path !== keptPath);
	}, [confirming, keep]);

	const deleteExtras = async () => {
		if (!confirming) return;
		setDeleting(true);
		setResult(null);
		try {
			const report = await api.deleteFiles(candidates.map((entry) => entry.path));
			const failed = report.failed.length;
			setResult(
				failed === 0
					? `${formatNumber(report.deleted.length)} فایل به سبد بازیافت منتقل شد و ${formatBytes(report.freed)} آزاد شد.`
					: `${formatNumber(report.deleted.length)} فایل منتقل شد؛ ${formatNumber(failed)} فایل نشد: ${report.failed[0]?.error ?? ''}`
			);
			setConfirming(null);
			setOpenId(null);
			await load();
		} catch (cause) {
			setResult(cause instanceof Error ? cause.message : 'حذف انجام نشد');
		} finally {
			setDeleting(false);
		}
	};

	return (
		<section className="module module--flush">
			<div className="stack">
				<div className="tiles tiles--sm">
					<StatTile
						icon="layers"
						value={formatNumber(duplicates.length)}
						label="گروه کاملاً یکسان"
						tone="danger"
					/>
					<StatTile
						icon="copy"
						value={formatNumber(versions.length)}
						label="گروه نسخه‌های احتمالی"
						tone="warning"
					/>
					<StatTile
						icon="database"
						value={formatBytes(wasted)}
						label="حجم قابل آزادسازی"
						tone="info"
					/>
					<div className="tile tile--neutral">
						<span className="tile__icon">
							<Icon name="refresh" size={18} />
						</span>
						<button className="button button--sm" onClick={load} disabled={loading}>
							{loading ? 'در حال بررسی…' : 'به‌روزرسانی'}
						</button>
						<span className="tile__label">دوباره محاسبه کن</span>
					</div>
				</div>

				{error && (
					<div className="notice notice--warning">
						<Icon name="warning" size={16} />
						<span>گروه‌ها خوانده نشد: {error}</span>
						<button className="button button--sm" onClick={load}>
							تلاش دوباره
						</button>
					</div>
				)}

				{result && (
					<div className="notice">
						<Icon name="check" size={16} />
						<span>{result}</span>
					</div>
				)}

				{loading && duplicates.length === 0 && versions.length === 0 && !error && (
					<div className="notice">
						<Icon name="refresh" size={16} />
						<span>در حال گروه‌بندی فایل‌ها؛ برای ایندکس بزرگ چند ثانیه طول می‌کشد…</span>
					</div>
				)}

				<div className="split">
					<div className="panel">
						<h3 className="section__title">
							<Icon name="copy" size={15} />
							فایل‌های کاملاً یکسان
							<Badge tone="danger">{formatNumber(duplicates.length)}</Badge>
						</h3>
						{duplicates.length === 0 ? (
							<EmptyState icon="check" title="فایل کاملاً تکراری پیدا نشد" />
						) : (
							<div className="glist">
								{duplicates.map((group) => (
									<GroupCard
										key={group.id}
										group={group}
										open={openId === group.id}
										keepPath={keep[group.id] ?? group.entries[0]?.path ?? ''}
										onKeep={(path) => setKeep((next) => ({ ...next, [group.id]: path }))}
										onToggle={() => setOpenId(openId === group.id ? null : group.id)}
										onPreview={setPreview}
										onDelete={() => setConfirming(group)}
									/>
								))}
							</div>
						)}
					</div>

					<div className="panel">
						<h3 className="section__title">
							<Icon name="layers" size={15} />
							نسخه‌های احتمالی
							<Badge tone="warning">{formatNumber(versions.length)}</Badge>
						</h3>
						{versions.length === 0 ? (
							<EmptyState icon="check" title="نسخهٔ احتمالی پیدا نشد" />
						) : (
							<div className="glist">
								{versions.map((group) => (
									<GroupCard
										key={group.id}
										group={group}
										open={openId === group.id}
										keepPath={keep[group.id] ?? group.entries[0]?.path ?? ''}
										onKeep={(path) => setKeep((next) => ({ ...next, [group.id]: path }))}
										onToggle={() => setOpenId(openId === group.id ? null : group.id)}
										onPreview={setPreview}
										onDelete={() => setConfirming(group)}
									/>
								))}
							</div>
						)}
					</div>
				</div>
			</div>

			{preview && <FilePreview entry={preview} onClose={() => setPreview(null)} />}

			{confirming && (
				<Modal
					title="انتقال نسخه‌های اضافی به سبد بازیافت"
					hint="این فایل‌ها از ایندکس حذف می‌شوند ولی در سبد بازیافت ویندوز باقی می‌مانند؛ اگر اشتباه بود از آنجا بازگردانید."
					onClose={() => setConfirming(null)}
					footer={
						<>
							<button
								className="button button--danger"
								onClick={() => void deleteExtras()}
								disabled={deleting}
							>
								<Icon name="trash" size={15} />
								{deleting ? 'در حال انتقال…' : `انتقال ${formatNumber(candidates.length)} فایل`}
							</button>
							<button className="button button--ghost" onClick={() => setConfirming(null)}>
								انصراف
							</button>
						</>
					}
				>
					<div className="stack">
						<p className="confirm__keep">
							<Icon name="check" size={15} />
							نگه‌داشتن: <span dir="ltr">{keep[confirming.id]}</span>
						</p>
						<ul className="folders confirm__list">
							{candidates.map((entry) => (
								<li className="folder" key={entry.id}>
									<span className="folder__icon">
										<ExtBadge ext={entry.ext} />
									</span>
									<span className="folder__name" title={entry.path}>
										{entry.name}
									</span>
									<span className="folder__meta">{formatBytes(entry.size)}</span>
									<span className="folder__path" dir="ltr" title={entry.path}>
										{entry.path}
									</span>
								</li>
							))}
						</ul>
					</div>
				</Modal>
			)}
		</section>
	);
}

function GroupCard({
	group,
	open,
	keepPath,
	onKeep,
	onToggle,
	onPreview,
	onDelete
}: {
	group: FileGroup;
	open: boolean;
	keepPath: string;
	onKeep: (path: string) => void;
	onToggle: () => void;
	onPreview: (entry: FsEntry) => void;
	onDelete: () => void;
}) {
	const isDuplicate = group.kind === 'duplicate';
	const total = group.total_bytes ?? group.entries.reduce((sum, entry) => sum + entry.size, 0);
	const count = group.total_entries ?? group.entries.length;
	const extras = group.entries.filter((entry) => entry.path !== keepPath);

	return (
		<article className={open ? 'gcard gcard--open' : 'gcard'}>
			<button className="gcard__head" onClick={onToggle} type="button">
				<span className="gcard__icon">
					<Icon name={isDuplicate ? 'copy' : 'layers'} size={16} />
				</span>
				<span className="gcard__text">
					<span className="gcard__label">{group.label}</span>
					<span className="gcard__meta">
						{formatNumber(count)} نسخه ·{' '}
						{isDuplicate
							? `${formatBytes(group.wasted)} قابل آزادسازی`
							: `${formatBytes(total)} در مجموع`}
						{group.entries.length < count && ` · نمایش ${formatNumber(group.entries.length)} مورد`}
					</span>
				</span>
				<span className={isDuplicate ? 'gcard__size' : 'gcard__size gcard__size--muted'}>
					{formatBytes(isDuplicate ? group.wasted : total)}
				</span>
				<Icon
					name="chevron"
					size={15}
					className={open ? 'gcard__chevron gcard__chevron--open' : 'gcard__chevron'}
				/>
			</button>

			{open && (
				<>
					<p className="gcard__hint">
						یکی را به‌عنوان نسخهٔ اصلی انتخاب کنید؛ بقیه به سبد بازیافت می‌روند.
					</p>
					<ul className="folders">
						{group.entries.map((entry) => {
							const kept = entry.path === keepPath;
							return (
								<li className={kept ? 'folder folder--on' : 'folder'} key={entry.id}>
									<label className="folder__pick" title="این نسخه را نگه دار">
										<input
											type="radio"
											name={`keep-${group.id}`}
											checked={kept}
											onChange={() => onKeep(entry.path)}
										/>
									</label>
									<button
										className="folder__name folder__name--button"
										title={`پیش‌نمایش ${entry.name}`}
										onClick={() => onPreview(entry)}
										type="button"
									>
										<ExtBadge ext={entry.ext} />
										<span className="folder__label">{entry.name}</span>
									</button>
									<span className="folder__meta">
										{formatBytes(entry.size)}
										{entry.modified_at > 0 && (
											<span className="folder__date"> · {formatDate(entry.modified_at)}</span>
										)}
									</span>
									<span className="folder__path" dir="ltr" title={entry.path}>
										{entry.path}
									</span>
									<span className="folder__actions">
										<button
											className="icon-button"
											title="نمایش در ویندوز"
											onClick={() => void revealPath(entry.path)}
										>
											<Icon name="reveal" size={14} />
										</button>
									</span>
								</li>
							);
						})}
					</ul>
					<div className="gcard__foot">
						<span className="gcard__foot-text">
							{formatNumber(extras.length)} فایل برای انتقال ·{' '}
							{formatBytes(extras.reduce((sum, entry) => sum + entry.size, 0))}
						</span>
						<button
							className="button button--sm button--danger"
							onClick={onDelete}
							disabled={extras.length === 0}
						>
							<Icon name="trash" size={14} />
							انتقال بقیه به سبد بازیافت
						</button>
					</div>
				</>
			)}
		</article>
	);
}
