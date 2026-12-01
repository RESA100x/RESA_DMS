/**
 * Squarified treemap layout (Bruls, Huizing & van Wijk, 2000).
 *
 * A file map is mostly about proportion: which folder really holds the
 * gigabytes. Rectangles sized by bytes and kept close to square make that
 * readable at a glance, which a plain list cannot do. Everything is computed in
 * the caller's units (percent of the container), so the result drops straight
 * into CSS.
 */

export interface TreemapRect {
	/** Percentages of the container, not pixels. */
	x: number;
	y: number;
	w: number;
	h: number;
}

interface Item<T> {
	value: T;
	area: number;
}

interface Region {
	x: number;
	y: number;
	w: number;
	h: number;
}

export function squarify<T>(
	values: T[],
	weight: (value: T) => number,
	width = 100,
	height = 100
): Array<{ value: T; rect: TreemapRect }> {
	const total = values.reduce((sum, value) => sum + Math.max(0, weight(value)), 0);
	if (total <= 0 || width <= 0 || height <= 0) return [];

	const scale = (width * height) / total;
	const queue: Array<Item<T>> = values
		.map((value) => ({ value, area: Math.max(0, weight(value)) * scale }))
		.filter((item) => item.area > 0)
		.sort((left, right) => right.area - left.area);

	const out: Array<{ value: T; rect: TreemapRect }> = [];
	const region: Region = { x: 0, y: 0, w: width, h: height };
	let row: Array<Item<T>> = [];

	while (queue.length > 0) {
		const side = Math.min(region.w, region.h);
		const next = queue[0];
		if (row.length === 0 || worst([...row, next], side) <= worst(row, side)) {
			row.push(next);
			queue.shift();
		} else {
			layoutRow(row, region, out);
			row = [];
		}
	}
	if (row.length > 0) layoutRow(row, region, out);

	return out;
}

/** Worst aspect ratio a row would have if it were laid out along `side`. */
function worst<T>(row: Array<Item<T>>, side: number): number {
	if (row.length === 0 || side <= 0) return Number.POSITIVE_INFINITY;
	let sum = 0;
	let max = 0;
	let min = Number.POSITIVE_INFINITY;
	for (const item of row) {
		sum += item.area;
		max = Math.max(max, item.area);
		min = Math.min(min, item.area);
	}
	if (sum <= 0 || min <= 0) return Number.POSITIVE_INFINITY;
	const squared = side * side;
	return Math.max((squared * max) / (sum * sum), (sum * sum) / (squared * min));
}

/** Place the finished row along the shorter side and shrink the region. */
function layoutRow<T>(
	row: Array<Item<T>>,
	region: Region,
	out: Array<{ value: T; rect: TreemapRect }>
): void {
	const sum = row.reduce((total, item) => total + item.area, 0);
	if (sum <= 0) return;

	if (region.w >= region.h) {
		const thickness = sum / region.h;
		let y = region.y;
		for (const item of row) {
			const height = item.area / thickness;
			out.push({
				value: item.value,
				rect: { x: region.x, y, w: thickness, h: height }
			});
			y += height;
		}
		region.x += thickness;
		region.w -= thickness;
	} else {
		const thickness = sum / region.w;
		let x = region.x;
		for (const item of row) {
			const width = item.area / thickness;
			out.push({
				value: item.value,
				rect: { x, y: region.y, w: width, h: thickness }
			});
			x += width;
		}
		region.y += thickness;
		region.h -= thickness;
	}
}

/**
 * Keep the treemap honest: many tiny folders become unusable slivers, so
 * everything below `minShare` of the total is folded into one "other" entry.
 */
export function foldSmall<T>(
	values: T[],
	weight: (value: T) => number,
	minShare: number,
	collapse: (folded: T[]) => T
): T[] {
	const total = values.reduce((sum, value) => sum + Math.max(0, weight(value)), 0);
	if (total <= 0) return values;

	const keep: T[] = [];
	const small: T[] = [];
	for (const value of values) {
		if (weight(value) / total >= minShare) keep.push(value);
		else small.push(value);
	}
	if (small.length === 0) return keep;
	return [...keep, collapse(small)];
}
