/**
 * Small visual primitives shared by every module: badges, stat tiles,
 * extension tiles for file rows, empty states and a fold-away details block.
 */

import type { ReactNode } from 'react';

import { Icon, type IconName } from './icons';

export type Tone = 'teal' | 'success' | 'warning' | 'danger' | 'info' | 'neutral';

export function Badge({
	tone = 'neutral',
	icon,
	children
}: {
	tone?: Tone;
	icon?: IconName;
	children: ReactNode;
}) {
	return (
		<span className={`badge badge--${tone}`}>
			{icon && <Icon name={icon} size={13} />}
			{children}
		</span>
	);
}

export function StatTile({
	icon,
	value,
	label,
	tone = 'teal',
	hint
}: {
	icon: IconName;
	value: ReactNode;
	label: string;
	tone?: Tone;
	hint?: string;
}) {
	return (
		<div className={`tile tile--${tone}`}>
			<span className="tile__icon">
				<Icon name={icon} size={18} />
			</span>
			<span className="tile__value">{value}</span>
			<span className="tile__label">{label}</span>
			{hint && <span className="tile__hint">{hint}</span>}
		</div>
	);
}

export function EmptyState({
	icon,
	title,
	hint,
	children
}: {
	icon: IconName;
	title: string;
	hint?: string;
	children?: ReactNode;
}) {
	return (
		<div className="empty-state">
			<span className="empty-state__icon">
				<Icon name={icon} size={26} />
			</span>
			<p className="empty-state__title">{title}</p>
			{hint && <p className="empty-state__hint">{hint}</p>}
			{children}
		</div>
	);
}

export function Details({ label, children }: { label: string; children: ReactNode }) {
	return (
		<details className="details">
			<summary className="details__summary">
				<Icon name="info" size={14} />
				{label}
			</summary>
			<div className="details__body">{children}</div>
		</details>
	);
}

/** The five answers the version check can give, in one place. */
export const VERDICT_LABELS: Record<string, string> = {
	new: 'جدید',
	unchanged: 'ثبت‌شده',
	duplicate: 'تکراری',
	modified: 'نسخهٔ تغییریافته',
	'near-duplicate': 'نام مشابه'
};

const VERDICT_STYLE: Record<string, { tone: Tone; icon: IconName }> = {
	new: { tone: 'success', icon: 'plus' },
	unchanged: { tone: 'neutral', icon: 'check' },
	duplicate: { tone: 'warning', icon: 'copy' },
	modified: { tone: 'info', icon: 'version' },
	'near-duplicate': { tone: 'warning', icon: 'warning' }
};

export function VerdictBadge({ verdict }: { verdict: string }) {
	const style = VERDICT_STYLE[verdict] ?? { tone: 'neutral' as Tone, icon: 'info' as IconName };
	return (
		<Badge tone={style.tone} icon={style.icon}>
			{VERDICT_LABELS[verdict] ?? verdict}
		</Badge>
	);
}

/** Document families, so a row's colour already says what kind of file it is. */
const KINDS: Record<string, string> = {
	pdf: 'pdf',
	doc: 'word',
	docx: 'word',
	rtf: 'word',
	odt: 'word',
	xls: 'sheet',
	xlsx: 'sheet',
	csv: 'sheet',
	ods: 'sheet',
	ppt: 'slide',
	pptx: 'slide',
	odp: 'slide',
	dwg: 'cad',
	dxf: 'cad',
	skp: 'cad',
	rvt: 'cad',
	pln: 'cad',
	jpg: 'image',
	jpeg: 'image',
	png: 'image',
	gif: 'image',
	bmp: 'image',
	tif: 'image',
	tiff: 'image',
	webp: 'image',
	svg: 'image',
	zip: 'archive',
	rar: 'archive',
	'7z': 'archive',
	tar: 'archive',
	gz: 'archive',
	mp4: 'media',
	avi: 'media',
	mkv: 'media',
	mov: 'media',
	mp3: 'media',
	wav: 'media',
	txt: 'text',
	md: 'text',
	json: 'code',
	xml: 'code',
	html: 'code',
	js: 'code',
	ts: 'code',
	py: 'code',
	sql: 'code',
	exe: 'app',
	msi: 'app',
	bat: 'app'
};

export function extKind(ext: string): string {
	return KINDS[(ext || '').toLowerCase().replace(/^\./, '')] ?? 'other';
}

export function extLabel(ext: string): string {
	const clean = (ext || '').replace(/^\./, '').toUpperCase();
	if (!clean) return '—';
	return clean.length > 4 ? clean.slice(0, 4) : clean;
}

/** The coloured square that opens every file row. */
export function ExtBadge({ ext }: { ext: string }) {
	const kind = extKind(ext);
	return (
		<span className={`ext ext--${kind}`} title={ext ? `.${ext}` : 'بدون پسوند'}>
			{extLabel(ext)}
		</span>
	);
}
