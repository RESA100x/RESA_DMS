import { useEffect, useRef, useState } from 'react';

import { api, type ScanJob } from '../api';
import { formatNumber } from '../ui/format';
import { Icon } from '../ui/icons';

/** Progress of one scan, `0`–`100`. Mirrors the Collector's own bar. */
function progressOf(job: ScanJob): number {
	if (job.state === 'done') return 100;
	if (job.phase === 'map' || job.phase === 'search') return 100;
	if (job.phase === 'hash') {
		const total = job.hashed + job.pending;
		return total > 0 ? Math.min(100, (job.hashed / total) * 100) : 100;
	}
	return job.scanned > 0 ? Math.min(100, (job.indexed / Math.max(job.scanned, 1)) * 100) : 0;
}

function lineOf(job: ScanJob): string {
	if (job.state !== 'running') return job.message || 'پایان';
	switch (job.phase) {
		case 'hash':
			return `اثر انگشت فایل‌ها — انجام‌شده ${formatNumber(job.hashed)} · باقی‌مانده ${formatNumber(job.pending)}`;
		case 'map':
			return 'ساخت نقشهٔ پوشه‌ها…';
		case 'search':
			return 'ساخت ایندکس جست‌وجو…';
		default:
			return `فهرست‌برداری — ${formatNumber(job.scanned)} فایل دیده شد · ${formatNumber(job.indexed)} ثبت شد`;
	}
}

const PHASE_LABEL: Record<string, string> = {
	walk: 'فهرست‌برداری',
	hash: 'اثر انگشت',
	map: 'نقشه',
	search: 'جست‌وجو',
	done: 'پایان'
};

/// The app-level scan strip.
///
/// The app starts an index scan by itself on first launch; this follows that
/// job from memory (`/index/scan/current`) and only polls while it runs, so
/// the bar costs nothing once the catalogue is built.
export default function ScanBanner() {
	const [job, setJob] = useState<ScanJob | null>(null);
	const [finished, setFinished] = useState<string | null>(null);
	const timer = useRef<number | null>(null);

	useEffect(() => {
		let cancelled = false;

		const poll = async () => {
			try {
				const current = await api.scanCurrent();
				if (cancelled) return;
				setJob(current);
				if (current?.state === 'running') {
					timer.current = window.setTimeout(poll, 1500);
				} else if (current) {
					setFinished(current.message || 'ایندکس کامل شد');
				}
			} catch {
				if (!cancelled) timer.current = window.setTimeout(poll, 5000);
			}
		};

		void poll();
		return () => {
			cancelled = true;
			if (timer.current) window.clearTimeout(timer.current);
		};
	}, []);

	if (job?.state === 'running') {
		return (
			<div className="scanbar">
				<span className="dot dot--busy" />
				<span className="scanbar__label">
					<Icon name="scan" size={15} />
					{PHASE_LABEL[job.phase] ?? 'اسکن'} — ایندکس اولیه در جریان است
				</span>
				<span className="progress progress--inline">
					<span className="progress__bar" style={{ width: `${progressOf(job)}%` }} />
				</span>
				<span className="scanbar__detail">{lineOf(job)}</span>
			</div>
		);
	}

	if (finished) {
		return (
			<div className="scanbar scanbar--done">
				<Icon name="check" size={15} />
				<span className="scanbar__detail">{finished}</span>
			</div>
		);
	}

	return null;
}
