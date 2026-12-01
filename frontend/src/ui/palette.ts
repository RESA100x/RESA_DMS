/**
 * One categorical palette for every proportional visual (treemap tiles,
 * share bars, drive segments). Keeping it in one place is what makes a
 * folder keep the same colour in the map and in the dashboard.
 */

export const PALETTE = [
	'#4fc9da',
	'#69d1c0',
	'#8ed6a8',
	'#b8d98f',
	'#e2d489',
	'#f0bd8c',
	'#eda19a',
	'#d99ac2',
	'#a89ee0',
	'#8fb8e6'
];

export function colorAt(index: number): string {
	return PALETTE[index % PALETTE.length];
}
