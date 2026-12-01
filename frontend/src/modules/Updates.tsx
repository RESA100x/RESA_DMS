import { useCallback, useEffect, useRef, useState } from 'react';

import {
	onUpdateInstalled,
	onUpdateProgress,
	openUrl,
	updateCheck,
	updateConfigGet,
	updateInstall,
	updateLast,
	type UpdateCheckReport,
	type UpdateProgress
} from '../desktop';
import { Badge } from '../ui/bits';
import { Icon } from '../ui/icons';

type Phase = 'idle' | 'checking' | 'ready' | 'uptodate' | 'installing' | 'done';

const RELEASES_PAGE = 'https://github.com/RESA100x/RESA_DMS/releases';

/** Turn a raw updater error into a sentence the user can act on. */
function explain(cause: unknown): string {
	const text = cause instanceof Error ? cause.message : String(cause);
	if (/40[13]/.test(text)) {
		return 'دسترسی به سرور به‌روزرسانی رد شد. کمی بعد دوباره امتحان کنید.';
	}
	if (/404|not found/i.test(text)) {
		return 'نسخهٔ به‌روزرسانی پیدا نشد. یا هنوز نسخهٔ تازه‌ای منتشر نشده، یا اتصال به گیت‌هاب برقرار نیست.';
	}
	if (/dns|connect|timed? ?out|network|tls|certificate/i.test(text)) {
		return 'اتصال به سرور به‌روزرسانی برقرار نشد. اینترنت یا پروکسی سیستم را بررسی کنید.';
	}
	if (/signature|verify|public key/i.test(text)) {
		return 'امضای فایل به‌روزرسانی معتبر نبود؛ به‌خاطر امنیت نصب متوقف شد.';
	}
	return text;
}

function clock(date: Date): string {
	return date.toLocaleTimeString('fa-IR', { hour: '2-digit', minute: '2-digit' });
}

export default function Updates() {
	const [currentVersion, setCurrentVersion] = useState<string | null>(null);
	const [report, setReport] = useState<UpdateCheckReport | null>(null);
	const [phase, setPhase] = useState<Phase>('idle');
	const [error, setError] = useState<string | null>(null);
	const [progress, setProgress] = useState<UpdateProgress | null>(null);
	const [checkedAt, setCheckedAt] = useState<Date | null>(null);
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
			const [config, last] = await Promise.all([updateConfigGet(), updateLast()]);
			if (!mounted.current) return;
			if (config) setCurrentVersion(config.currentVersion);
			if (last) {
				setReport(last);
				setPhase(last.available ? 'ready' : 'uptodate');
			}
			// Check once on open so the page never looks like it does nothing.
			if (config && !autoChecked.current) {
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
								{currentVersion ?? '—'}
							</strong>
						</div>
						<Icon name="refresh" size={22} className="upd__arrow" />
						<div className="upd__version upd__version--latest">
							<span className="upd__version-label">نسخهٔ قابل دریافت</span>
							<strong className="upd__version-value" dir="ltr">
								{report?.version ?? (phase === 'uptodate' ? currentVersion : '—')}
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
						<button
							className="button button--ghost button--sm upd__release-link"
							onClick={() => void openUrl(RELEASES_PAGE)}
						>
							<Icon name="external" size={14} />
							دیدن صفحهٔ ریلیزها در گیت‌هاب
						</button>
					</div>
				)}

				{error && (
					<div className="panel upd__error">
						<Icon name="warning" size={16} />
						<span>{error}</span>
					</div>
				)}
			</div>
		</section>
	);
}
