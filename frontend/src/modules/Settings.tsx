import { useEffect, useMemo, useState } from 'react';
import { open } from '@tauri-apps/plugin-dialog';

import { api, type BackupReport, type ScanScope } from '../api';
import { revealPath } from '../desktop';
import { Badge, EmptyState, StatTile } from '../ui/bits';
import { formatBytes, formatDate, formatNumber } from '../ui/format';
import { Icon } from '../ui/icons';

/**
 * «تنظیمات اسکن» — the drives and folders the index is allowed to touch.
 *
 * Everything except `C:` is scanned by default. The user can switch a drive
 * off, or keep a drive but leave one folder out (`D:\soft`), and the change is
 * applied to the index immediately: rows outside the scope are deleted, so the
 * totals on the dashboard and the map agree with what is shown here.
 */
export default function Settings() {
	const [scope, setScope] = useState<ScanScope | null>(null);
	const [include, setInclude] = useState<Set<string>>(new Set());
	const [excludes, setExcludes] = useState<string[]>([]);
	const [busy, setBusy] = useState(false);
	const [message, setMessage] = useState<string | null>(null);
	const [error, setError] = useState<string | null>(null);
	const [backup, setBackup] = useState<BackupReport | null>(null);
	const [backupBusy, setBackupBusy] = useState(false);
	const [backupMessage, setBackupMessage] = useState<string | null>(null);

	const apply = (next: ScanScope) => {
		setScope(next);
		setInclude(new Set(next.drives.filter((drive) => drive.included).map((drive) => drive.root)));
		setExcludes(next.exclude_paths);
	};

	useEffect(() => {
		api
			.scanScope()
			.then(apply)
			.catch((cause) => setError(cause instanceof Error ? cause.message : String(cause)));
		api
			.backups()
			.then(setBackup)
			.catch(() => setBackup(null));
	}, []);

	const runBackup = async () => {
		setBackupBusy(true);
		setBackupMessage(null);
		try {
			const report = await api.createBackup();
			setBackup(report);
			setBackupMessage('پشتیبان ساخته شد.');
		} catch (cause) {
			setBackupMessage(cause instanceof Error ? cause.message : 'پشتیبان‌گیری انجام نشد');
		} finally {
			setBackupBusy(false);
		}
	};

	const drives = scope?.drives ?? [];
	const allIncluded = drives.length > 0 && drives.every((drive) => include.has(drive.root));

	const totals = useMemo(() => {
		let files = 0;
		let bytes = 0;
		for (const drive of drives) {
			if (!include.has(drive.root)) continue;
			files += drive.files;
			bytes += drive.bytes;
		}
		return { files, bytes };
	}, [drives, include]);

	const toggleDrive = (root: string) => {
		setMessage(null);
		setInclude((current) => {
			const next = new Set(current);
			if (next.has(root)) next.delete(root);
			else next.add(root);
			return next;
		});
	};

	const addFolder = async () => {
		try {
			const picked = await open({ directory: true, multiple: false, title: 'پوشه‌ای که نباید اسکن شود' });
			if (typeof picked !== 'string') return;
			const trimmed = picked.replace(/[\\/]+$/, '');
			if (!trimmed) return;
			setExcludes((current) =>
				current.some((path) => path.toLowerCase() === trimmed.toLowerCase())
					? current
					: [...current, trimmed]
			);
			setMessage(null);
		} catch (cause) {
			setError(cause instanceof Error ? cause.message : String(cause));
		}
	};

	const removeFolder = (path: string) => {
		setExcludes((current) => current.filter((entry) => entry !== path));
		setMessage(null);
	};

	/** An empty list means "every drive", so it is sent back as an empty list. */
	const includeForSave = () => (allIncluded ? [] : [...include]);

	const save = async () => {
		if (include.size === 0) {
			setError('دست‌کم یک درایو باید فعال بماند؛ خالی‌بودن فهرست یعنی «همهٔ درایوها».');
			return;
		}
		setBusy(true);
		setError(null);
		setMessage(null);
		try {
			const result = await api.saveScanScope({
				include_drives: includeForSave(),
				exclude_paths: excludes
			});
			apply(result);
			setMessage(
				result.removed > 0
					? `محدوده ذخیره شد · ${formatNumber(result.removed)} ردیف خارج از محدوده از ایندکس حذف شد`
					: 'محدوده ذخیره شد · چیزی برای حذف نبود'
			);
		} catch (cause) {
			setError(cause instanceof Error ? cause.message : String(cause));
		} finally {
			setBusy(false);
		}
	};

	const scanNow = async () => {
		setBusy(true);
		setError(null);
		setMessage(null);
		try {
			const roots = allIncluded ? drives.map((drive) => drive.root) : [...include];
			if (roots.length === 0) {
				setError('هیچ درایوی انتخاب نشده است');
				return;
			}
			const job = await api.scan(roots, 'auto');
			setMessage(`اسکن شروع شد · ${job.message || 'در حال فهرست‌برداری'}`);
		} catch (cause) {
			setError(cause instanceof Error ? cause.message : String(cause));
		} finally {
			setBusy(false);
		}
	};

	if (!scope) {
		return (
			<section className="module module--flush">
				{error ? (
					<div className="notice notice--warning">{error}</div>
				) : (
					<EmptyState icon="gear" title="در حال خواندن تنظیمات…" hint="یک لحظه" />
				)}
			</section>
		);
	}

	return (
		<section className="module module--flush">
			<div className="stack">
				<div className="panel">
					<h3 className="section__title">
						<Icon name="drive" size={15} />
						درایوهایی که اسکن می‌شوند
					</h3>
					<p className="module__hint">
						به‌صورت پیش‌فرض همهٔ درایوها به‌جز <span dir="ltr">C:</span> اسکن می‌شوند. هر درایوی را که نمی‌خواهید
						ایندکس شود، خاموش کنید.
					</p>

					<div className="tiles tiles--sm" style={{ margin: 'var(--space-3) 0' }}>
						<StatTile icon="file" value={formatNumber(totals.files)} label="فایل در محدوده" />
						<StatTile icon="database" value={formatBytes(totals.bytes)} label="حجم در محدوده" tone="info" />
						<StatTile
							icon="drive"
							value={`${formatNumber(include.size)} / ${formatNumber(drives.length)}`}
							label="درایو فعال"
							tone={include.size > 0 ? 'success' : 'danger'}
						/>
					</div>

					<ul className="scope-list">
						{drives.map((drive) => {
							const on = include.has(drive.root);
							return (
								<li className={on ? 'scope-row scope-row--on' : 'scope-row'} key={drive.root}>
									<button
										className="scope-row__toggle"
										data-on={on}
										onClick={() => toggleDrive(drive.root)}
										title={on ? 'خارج کردن از اسکن' : 'افزودن به اسکن'}
										type="button"
									>
										<Icon name={on ? 'check' : 'close'} size={14} />
									</button>
									<span className="scope-row__name" dir="ltr">
										{drive.root}
									</span>
									<span className="scope-row__meta">
										{drive.files > 0
											? `${formatNumber(drive.files)} فایل · ${formatBytes(drive.bytes)}`
											: 'هنوز ایندکس نشده'}
									</span>
								</li>
							);
						})}
					</ul>
				</div>

				<div className="panel">
					<h3 className="section__title">
						<Icon name="filter" size={15} />
						پوشه‌های استثنا
						<span className="chip">{formatNumber(excludes.length)}</span>
					</h3>
					<p className="module__hint">
						این پوشه‌ها و همهٔ زیرپوشه‌هایشان هرگز ایندکس نمی‌شوند؛ حتی اگر داخل یک درایو فعال باشند. مثلاً
						<span dir="ltr"> D:\soft </span>
						برای نرم‌افزارها.
					</p>

					{excludes.length === 0 ? (
						<EmptyState
							icon="folder"
							title="پوشهٔ استثنایی تعریف نشده"
							hint="اگر جایی در درایوها هست که نباید ایندکس شود، این‌جا اضافه کنید."
						/>
					) : (
						<ul className="scope-list" style={{ marginTop: 'var(--space-3)' }}>
							{excludes.map((path) => (
								<li className="scope-row scope-row--off" key={path}>
									<span className="scope-row__name" dir="ltr" title={path}>
										{path}
									</span>
									<button
										className="icon-button"
										onClick={() => removeFolder(path)}
										title="حذف از استثناها"
										type="button"
									>
										<Icon name="close" size={15} />
									</button>
								</li>
							))}
						</ul>
					)}

					<div className="row" style={{ marginTop: 'var(--space-3)' }}>
						<button className="button" onClick={addFolder} disabled={busy} type="button">
							<Icon name="plus" size={15} />
							افزودن پوشه
						</button>
					</div>
				</div>

				<div className="panel">
					<h3 className="section__title">
						<Icon name="shield" size={15} />
						پشتیبان‌گیری از ایندکس
						{backup && backup.files.length > 0 && (
							<span className="chip">{formatNumber(backup.files.length)}</span>
						)}
					</h3>
					<p className="module__hint">
						هر روز یک نسخهٔ کامل از دیتابیس ایندکس (پروژه‌ها، برچسب‌ها و فهرست فایل‌ها) کنار دادهٔ
						برنامه ذخیره می‌شود و ۱۴ نسخهٔ آخر نگه داشته می‌شود. فایل‌های اصلی روی درایوها دست‌نخورده
						می‌مانند؛ این نسخه برای بازگرداندن فهرست و تنظیمات است.
					</p>

					<div className="row row--wrap" style={{ marginTop: 'var(--space-3)' }}>
						<button
							className="button button--primary"
							onClick={() => void runBackup()}
							disabled={backupBusy}
							type="button"
						>
							<Icon name="shield" size={15} />
							{backupBusy ? 'در حال پشتیبان‌گیری…' : 'همین حالا پشتیبان بگیر'}
						</button>
						{backup && (
							<button
								className="button"
								onClick={() => void revealPath(backup.folder)}
								type="button"
							>
								<Icon name="reveal" size={15} />
								نمایش پوشهٔ پشتیبان‌ها
							</button>
						)}
					</div>

					{backupMessage && (
						<div className="notice notice--live" style={{ marginTop: 'var(--space-3)' }}>
							{backupMessage}
						</div>
					)}

					{backup && backup.files.length > 0 ? (
						<ul className="scope-list" style={{ marginTop: 'var(--space-3)' }}>
							{backup.files.map((file) => (
								<li className="scope-row" key={file.path}>
									<span className="scope-row__name" dir="ltr" title={file.path}>
										{file.name}
									</span>
									<span className="scope-row__meta">
										{formatBytes(file.size)} · {formatDate(file.modified_at)}
									</span>
								</li>
							))}
						</ul>
					) : (
						<EmptyState
							icon="shield"
							title="هنوز پشتیبانی ساخته نشده"
							hint="اولین نسخه با دکمهٔ بالا یا در اجرای بعدی برنامه ساخته می‌شود."
						/>
					)}
				</div>

				<div className="panel">
					<div className="row row--wrap">
						<button className="button button--primary button--lg" onClick={save} disabled={busy} type="button">
							<Icon name="check" size={16} />
							{busy ? 'در حال اعمال…' : 'ذخیرهٔ محدوده'}
						</button>
						<button className="button" onClick={scanNow} disabled={busy} type="button">
							<Icon name="play" size={15} />
							اسکن همین محدوده
						</button>
						<Badge tone="neutral" icon="info">
							ذخیره، فایل‌های خارج از محدوده را همین حالا از ایندکس حذف می‌کند
						</Badge>
					</div>
					{message && <div className="notice notice--live" style={{ marginTop: 'var(--space-3)' }}>{message}</div>}
					{error && <div className="notice notice--warning" style={{ marginTop: 'var(--space-3)' }}>{error}</div>}
				</div>
			</div>
		</section>
	);
}
