import { useCallback, useEffect, useRef, useState } from 'react';

import {
	onUpdateInstalled,
	onUpdateProgress,
	updateCheck,
	updateConfigGet,
	updateConfigSet,
	updateInstall,
	updateLast,
	type UpdateCheckReport,
	type UpdateConfigView,
	type UpdateProgress
} from '../desktop';
import { Badge } from '../ui/bits';
import { Icon } from '../ui/icons';

type Phase = 'idle' | 'checking' | 'ready' | 'uptodate' | 'installing' | 'done';

export default function Updates() {
	const [config, setConfig] = useState<UpdateConfigView | null>(null);
	const [report, setReport] = useState<UpdateCheckReport | null>(null);
	const [phase, setPhase] = useState<Phase>('idle');
	const [error, setError] = useState<string | null>(null);
	const [progress, setProgress] = useState<UpdateProgress | null>(null);
	const [showSettings, setShowSettings] = useState(false);
	const [endpoint, setEndpoint] = useState('');
	const [token, setToken] = useState('');
	const [saving, setSaving] = useState(false);
	const mounted = useRef(true);

	useEffect(() => {
		mounted.current = true;
		void (async () => {
			const [cfg, last] = await Promise.all([updateConfigGet(), updateLast()]);
			if (!mounted.current) return;
			if (cfg) {
				setConfig(cfg);
				setEndpoint(cfg.endpoint ?? '');
			}
			if (last) {
				setReport(last);
				setPhase(last.available ? 'ready' : 'uptodate');
			}
		})();
		return () => {
			mounted.current = false;
		};
	}, []);

	useEffect(() => {
		let unlisten: (() => void) | undefined;
		void onUpdateProgress((next) => setProgress(next)).then((fn) => {
			unlisten = fn;
		});
		return () => unlisten?.();
	}, []);

	useEffect(() => {
		let unlisten: (() => void) | undefined;
		void onUpdateInstalled(() => setPhase('done')).then((fn) => {
			unlisten = fn;
		});
		return () => unlisten?.();
	}, []);

	const check = useCallback(async () => {
		setError(null);
		setPhase('checking');
		try {
			const next = await updateCheck();
			if (!mounted.current) return;
			if (!next) {
				setError('این صفحه فقط در نسخهٔ نصب‌شدهٔ ویندوز کار می‌کند.');
				setPhase('idle');
				return;
			}
			setReport(next);
			setPhase(next.available ? 'ready' : 'uptodate');
		} catch (cause) {
			if (!mounted.current) return;
			setError(cause instanceof Error ? cause.message : String(cause));
			setPhase('idle');
		}
	}, []);

	const install = useCallback(async () => {
		setError(null);
		setProgress(null);
		setPhase('installing');
		try {
			await updateInstall();
		} catch (cause) {
			if (!mounted.current) return;
			setError(cause instanceof Error ? cause.message : String(cause));
			setPhase('ready');
		}
	}, []);

	const saveSettings = useCallback(async () => {
		setSaving(true);
		setError(null);
		try {
			const next = await updateConfigSet({
				endpoint,
				token: token.trim() ? token : undefined,
				clearToken: !token.trim() && false
			});
			if (!mounted.current) return;
			if (next) setConfig(next);
			setToken('');
			setShowSettings(false);
		} catch (cause) {
			if (!mounted.current) return;
			setError(cause instanceof Error ? cause.message : String(cause));
		} finally {
			if (mounted.current) setSaving(false);
		}
	}, [endpoint, token]);

	const clearToken = useCallback(async () => {
		setSaving(true);
		setError(null);
		try {
			const next = await updateConfigSet({ clearToken: true });
			if (!mounted.current) return;
			if (next) setConfig(next);
		} catch (cause) {
			if (!mounted.current) return;
			setError(cause instanceof Error ? cause.message : String(cause));
		} finally {
			if (mounted.current) setSaving(false);
		}
	}, []);

	const busy = phase === 'checking' || phase === 'installing';
	const percent =
		progress && progress.total && progress.total > 0
			? Math.min(100, Math.round((progress.downloaded / progress.total) * 100))
			: null;

	return (
		<section className="module module--flush">
			<div className="stack">
				<div className="upd__hero">
					<div className="upd__versions">
						<div className="upd__version">
							<span className="upd__version-label">نسخهٔ نصب‌شده</span>
							<strong className="upd__version-value" dir="ltr">
								{config?.currentVersion ?? '—'}
							</strong>
						</div>
						<Icon name="refresh" size={22} className="upd__arrow" />
						<div className="upd__version upd__version--latest">
							<span className="upd__version-label">نسخهٔ قابل دریافت</span>
							<strong className="upd__version-value" dir="ltr">
								{report?.version ?? (phase === 'uptodate' ? config?.currentVersion : '—')}
							</strong>
						</div>
					</div>

					<div className="upd__actions">
						<button
							className="button"
							onClick={() => void check()}
							disabled={busy}
						>
							<Icon name="refresh" size={15} />
							بررسی به‌روزرسانی
						</button>
						<button
							className="button button--primary"
							onClick={() => void install()}
							disabled={busy || phase !== 'ready'}
						>
							<Icon name="play" size={15} />
							دانلود و نصب
						</button>
					</div>
				</div>

				<div className="upd__status">
					{phase === 'checking' && (
						<Badge tone="info" icon="clock">
							در حال بررسی نسخهٔ جدید…
						</Badge>
					)}
					{phase === 'ready' && (
						<Badge tone="success" icon="sparkles">
							نسخهٔ جدید آمادهٔ نصب است
						</Badge>
					)}
					{phase === 'uptodate' && (
						<Badge tone="success" icon="check">
							برنامه به‌روز است
						</Badge>
					)}
					{phase === 'installing' && (
						<Badge tone="warning" icon="clock">
							در حال دانلود و نصب…
						</Badge>
					)}
					{phase === 'done' && (
						<Badge tone="success" icon="check">
							نصب انجام شد؛ برنامه دوباره باز می‌شود
						</Badge>
					)}
					{phase === 'idle' && !report && (
						<Badge tone="neutral" icon="info">
							برای دیدن نسخهٔ تازه، «بررسی به‌روزرسانی» را بزنید
						</Badge>
					)}
					{report?.status && phase !== 'checking' && (
						<span className="upd__status-text">{report.status}</span>
					)}
				</div>

				{(phase === 'installing' || phase === 'done') && (
					<div className="panel panel--progress">
						<div className="progress">
							<div
								className="progress__bar"
								style={{ width: percent === null ? '35%' : `${percent}%` }}
							/>
						</div>
						<p className="upd__progress-text">
							{percent === null
								? 'در حال دریافت فایل نصب…'
								: `${percent}٪ دریافت شد`}
						</p>
					</div>
				)}

				{report?.notes && phase !== 'checking' && (
					<div className="panel">
						<h3 className="section__title">
							<Icon name="file" size={15} />
							یادداشت نسخهٔ جدید
						</h3>
						<pre className="upd__notes">{report.notes}</pre>
					</div>
				)}

				{error && (
					<div className="panel upd__error">
						<Icon name="warning" size={16} />
						<span>{error}</span>
					</div>
				)}

				<div className="panel">
					<h3 className="section__title">
						<Icon name="link" size={15} />
						منبع به‌روزرسانی
					</h3>
					<p className="upd__hint">
						برنامه نسخهٔ تازه را از این آدرس می‌خواند. اگر مخزن خصوصی است، یک توکن
						دسترسی هم لازم است. این تنظیمات در فایل <code>update.json</code> کنار دادهٔ
						برنامه ذخیره می‌شود و لازم نیست هر بار وارد شود.
					</p>
					<div className="upd__source">
						<span className="upd__source-label">آدرس فعلی</span>
						<code className="upd__source-url" dir="ltr">
							{config?.endpoint ?? config?.defaultEndpoint ?? '—'}
						</code>
						<Badge tone={config?.hasToken ? 'success' : 'neutral'} icon={config?.hasToken ? 'check' : 'info'}>
							{config?.hasToken ? 'توکن تنظیم شده' : 'بدون توکن'}
						</Badge>
					</div>
					<div className="upd__source-actions">
						<button
							className="button button--ghost button--sm"
							onClick={() => {
								setShowSettings((value) => !value);
								setEndpoint(config?.endpoint ?? '');
								setToken('');
							}}
						>
							<Icon name="edit" size={14} />
							تنظیم آدرس و توکن
						</button>
						{config?.hasToken && (
							<button
								className="button button--ghost button--sm"
								onClick={() => void clearToken()}
								disabled={saving}
							>
								حذف توکن
							</button>
						)}
					</div>

					{showSettings && (
						<div className="upd__form">
							<label className="upd__field">
								<span>آدرس مانیفست (latest.json)</span>
								<input
									className="field"
									dir="ltr"
									value={endpoint}
									placeholder={config?.defaultEndpoint}
									onChange={(event) => setEndpoint(event.target.value)}
								/>
							</label>
							<label className="upd__field">
								<span>توکن دسترسی (اختیاری)</span>
								<input
									className="field"
									dir="ltr"
									type="password"
									value={token}
									placeholder={config?.hasToken ? 'توکن ذخیره شده است' : 'برای مخزن خصوصی'}
									onChange={(event) => setToken(event.target.value)}
								/>
							</label>
							<div className="upd__form-actions">
								<button
									className="button button--primary button--sm"
									onClick={() => void saveSettings()}
									disabled={saving}
								>
									<Icon name="check" size={14} />
									ذخیره
								</button>
								<button
									className="button button--ghost button--sm"
									onClick={() => setShowSettings(false)}
								>
									انصراف
								</button>
							</div>
						</div>
					)}
				</div>
			</div>
		</section>
	);
}
