import { useCallback, useEffect, useRef, useState } from 'react';

import {
	onUpdateInstalled,
	onUpdateProgress,
	openUrl,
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

/** Turn a raw updater error into a sentence the user can act on. */
function explain(cause: unknown): string {
	const text = cause instanceof Error ? cause.message : String(cause);
	if (/40[13]/.test(text)) {
		return 'دسترسی به مانیفست رد شد. اگر مخزن خصوصی است، در «تنظیمات پیشرفته» یک توکن دسترسی وارد کنید.';
	}
	if (/404|not found/i.test(text)) {
		return 'مانیفست به‌روزرسانی پیدا نشد. یا هنوز ریلیزی منتشر نشده، یا آدرس مانیفست اشتباه است.';
	}
	if (/dns|connect|timed? ?out|network|tls|certificate/i.test(text)) {
		return 'اتصال به سرور به‌روزرسانی برقرار نشد. اینترنت یا پروکسی سیستم را بررسی کنید.';
	}
	if (/signature|verify|public key/i.test(text)) {
		return 'امضای فایل به‌روزرسانی معتبر نبود؛ به‌خاطر امنیت نصب متوقف شد.';
	}
	return text;
}

/** `https://github.com/owner/repo/releases/...` → the releases page. */
function releasesPage(endpoint: string | null | undefined): string | null {
	if (!endpoint) return null;
	const match = endpoint.match(/^(https?:\/\/[^/]+\/[^/]+\/[^/]+)\/releases/i);
	return match ? `${match[1]}/releases` : null;
}

function clock(date: Date): string {
	return date.toLocaleTimeString('fa-IR', { hour: '2-digit', minute: '2-digit' });
}

export default function Updates() {
	const [config, setConfig] = useState<UpdateConfigView | null>(null);
	const [report, setReport] = useState<UpdateCheckReport | null>(null);
	const [phase, setPhase] = useState<Phase>('idle');
	const [error, setError] = useState<string | null>(null);
	const [progress, setProgress] = useState<UpdateProgress | null>(null);
	const [checkedAt, setCheckedAt] = useState<Date | null>(null);
	const [advanced, setAdvanced] = useState(false);
	const [endpoint, setEndpoint] = useState('');
	const [token, setToken] = useState('');
	const [saving, setSaving] = useState(false);
	const mounted = useRef(true);
	const autoChecked = useRef(false);

	const runCheck = useCallback(async () => {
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
			setCheckedAt(new Date());
			setPhase(next.available ? 'ready' : 'uptodate');
		} catch (cause) {
			if (!mounted.current) return;
			setError(explain(cause));
			setPhase('idle');
		}
	}, []);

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
			// Check once on open so the page never looks like it does nothing.
			if (cfg && !autoChecked.current) {
				autoChecked.current = true;
				void runCheck();
			}
		})();
		return () => {
			mounted.current = false;
		};
	}, [runCheck]);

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

	const install = useCallback(async () => {
		setError(null);
		setProgress(null);
		setPhase('installing');
		try {
			await updateInstall();
		} catch (cause) {
			if (!mounted.current) return;
			setError(explain(cause));
			setPhase('ready');
		}
	}, []);

	const saveSettings = useCallback(async () => {
		setSaving(true);
		setError(null);
		try {
			const next = await updateConfigSet({
				endpoint,
				token: token.trim() ? token : undefined
			});
			if (!mounted.current) return;
			if (next) setConfig(next);
			setToken('');
			setAdvanced(false);
			void runCheck();
		} catch (cause) {
			if (!mounted.current) return;
			setError(explain(cause));
		} finally {
			if (mounted.current) setSaving(false);
		}
	}, [endpoint, token, runCheck]);

	const clearToken = useCallback(async () => {
		setSaving(true);
		setError(null);
		try {
			const next = await updateConfigSet({ clearToken: true });
			if (!mounted.current) return;
			if (next) setConfig(next);
		} catch (cause) {
			if (!mounted.current) return;
			setError(explain(cause));
		} finally {
			if (mounted.current) setSaving(false);
		}
	}, []);

	const busy = phase === 'checking' || phase === 'installing';
	const percent =
		progress && progress.total && progress.total > 0
			? Math.min(100, Math.round((progress.downloaded / progress.total) * 100))
			: null;
	const releases = releasesPage(config?.endpoint ?? config?.defaultEndpoint);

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
						<button className="button" onClick={() => void runCheck()} disabled={busy}>
							<Icon name="refresh" size={15} />
							{phase === 'checking' ? 'در حال بررسی…' : 'بررسی به‌روزرسانی'}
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
					{checkedAt && phase !== 'checking' && (
						<span className="upd__checked">آخرین بررسی: {clock(checkedAt)}</span>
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
							یادداشت نسخهٔ {report.version}
						</h3>
						<pre className="upd__notes">{report.notes}</pre>
						{releases && (
							<button
								className="button button--ghost button--sm upd__release-link"
								onClick={() => void openUrl(releases)}
							>
								<Icon name="external" size={14} />
								دیدن صفحهٔ ریلیزها در گیت‌هاب
							</button>
						)}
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
						برنامه نسخهٔ تازه را از این آدرس می‌خواند و نصب‌کنندهٔ امضاشده را
						می‌گیرد. این تنظیمات در فایل <code>update.json</code> کنار دادهٔ برنامه
						ذخیره می‌شود و لازم نیست هر بار وارد شود.
					</p>
					<div className="upd__source">
						<span className="upd__source-label">آدرس فعلی</span>
						<code className="upd__source-url" dir="ltr">
							{config?.endpoint ?? config?.defaultEndpoint ?? '—'}
						</code>
						<Badge
							tone={config?.hasToken ? 'success' : 'neutral'}
							icon={config?.hasToken ? 'check' : 'info'}
						>
							{config?.hasToken ? 'توکن تنظیم شده' : 'بدون نیاز به توکن'}
						</Badge>
					</div>
					<p className="upd__note">
						برای مخزن عمومی هیچ توکنی لازم نیست. توکن فقط وقتی لازم است که فایل‌های
						ریلیز روی یک سرور خصوصی باشند.
					</p>
					<div className="upd__source-actions">
						<button
							className="button button--ghost button--sm"
							onClick={() => {
								setAdvanced((value) => !value);
								setEndpoint(config?.endpoint ?? '');
								setToken('');
							}}
						>
							<Icon name="edit" size={14} />
							تنظیمات پیشرفته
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

					{advanced && (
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
								<span>توکن دسترسی (فقط برای سرور خصوصی)</span>
								<input
									className="field"
									dir="ltr"
									type="password"
									value={token}
									placeholder={config?.hasToken ? 'توکن ذخیره شده است' : 'اختیاری'}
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
									ذخیره و بررسی
								</button>
								<button
									className="button button--ghost button--sm"
									onClick={() => setAdvanced(false)}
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
