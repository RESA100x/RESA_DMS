/**
 * Shared Persian formatters.
 *
 * Every module used to carry its own copy of these helpers, which is how the
 * digits and units drifted apart. One module now owns the formatting so the
 * whole app speaks the same language.
 */

export const numberFormat = new Intl.NumberFormat('fa-IR');

function decimals(digits: number): Intl.NumberFormat {
	return new Intl.NumberFormat('fa-IR', {
		minimumFractionDigits: digits,
		maximumFractionDigits: digits
	});
}

const DATE_FORMAT = new Intl.DateTimeFormat('fa-IR', {
	year: 'numeric',
	month: '2-digit',
	day: '2-digit'
});

const UNITS: Array<[string, number]> = [
	['TB', 1024 ** 4],
	['GB', 1024 ** 3],
	['MB', 1024 ** 2],
	['KB', 1024]
];

export function formatNumber(value: number | null | undefined): string {
	return numberFormat.format(Number(value ?? 0));
}

export function formatBytes(bytes: number | null | undefined): string {
	const value = Number(bytes ?? 0);
	if (!Number.isFinite(value) || value <= 0) return '۰ B';
	for (const [unit, size] of UNITS) {
		if (value >= size) {
			const scaled = value / size;
			return `${decimals(scaled < 10 ? 1 : 0).format(scaled)} ${unit}`;
		}
	}
	return `${formatNumber(Math.round(value))} B`;
}

export function formatDate(seconds: number | null | undefined): string {
	if (!seconds) return '—';
	try {
		return DATE_FORMAT.format(new Date(seconds * 1000));
	} catch {
		return '—';
	}
}

/** An ISO timestamp (`2026-11-30T12:00:00Z`) as a short Persian date. */
export function formatStamp(value: string | null | undefined): string {
	if (!value) return '—';
	const date = new Date(value);
	if (Number.isNaN(date.getTime())) return '—';
	return DATE_FORMAT.format(date);
}

/** `1234` → `۱۲۳۴`, for fragments that must not carry thousands separators. */
export function faDigits(value: string | number): string {
	return String(value).replace(/[0-9]/g, (digit) => '۰۱۲۳۴۵۶۷۸۹'[Number(digit)]);
}
