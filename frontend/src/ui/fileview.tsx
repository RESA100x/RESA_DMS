/**
 * The list / thumbnails switch and the thumbnail grid, shared by every page
 * that lists files (search, library, index). One implementation keeps the
 * three pages behaving the same, and the choice is remembered per page.
 */

import { useEffect, useRef, useState } from 'react';

import { thumbApiUrl } from '../api';
import { ExtBadge } from './bits';
import { Icon } from './icons';

export type ViewMode = 'list' | 'grid';

/** Extensions Windows can preview, so a card can show the picture. */
const IMAGE_EXTS = new Set(['jpg', 'jpeg', 'png', 'gif', 'webp', 'bmp', 'ico', 'avif', 'svg']);

/**
 * How many cards are mounted at once. Each visible picture costs a request,
 * so a long result set grows in steps instead of all at once.
 */
const GRID_PAGE = 120;

/**
 * A preview that only asks the server once the card is near the viewport.
 *
 * The server renders a 256px PNG (cached), so the webview never decodes the
 * full-size original. If Windows has no preview the badge behind stays put.
 */
function Thumb({ path }: { path: string }) {
	const host = useRef<HTMLSpanElement | null>(null);
	const [visible, setVisible] = useState(false);
	const [failed, setFailed] = useState(false);

	useEffect(() => {
		const node = host.current;
		if (!node) return;
		if (typeof IntersectionObserver === 'undefined') {
			setVisible(true);
			return;
		}
		const observer = new IntersectionObserver(
			(entries) => {
				if (entries.some((entry) => entry.isIntersecting)) {
					setVisible(true);
					observer.disconnect();
				}
			},
			// Start loading a little before the card scrolls into view.
			{ rootMargin: '400px' }
		);
		observer.observe(node);
		return () => observer.disconnect();
	}, []);

	return (
		<span className="fcard__shot" ref={host}>
			{visible && !failed && (
				<img
					src={thumbApiUrl(path)}
					alt=""
					loading="lazy"
					decoding="async"
					onError={() => setFailed(true)}
				/>
			)}
		</span>
	);
}

/** The view a page used last time. `key` is a `localStorage` key. */
export function useViewMode(key: string): [ViewMode, (mode: ViewMode) => void] {
	const [view, setView] = useState<ViewMode>(() => {
		try {
			return localStorage.getItem(key) === 'grid' ? 'grid' : 'list';
		} catch {
			return 'list';
		}
	});
	useEffect(() => {
		try {
			localStorage.setItem(key, view);
		} catch {
			// A private-mode webview can refuse storage; the toggle still works
			// for this session.
		}
	}, [key, view]);
	return [view, setView];
}

export function ViewSwitch({
	view,
	onChange
}: {
	view: ViewMode;
	onChange: (mode: ViewMode) => void;
}) {
	return (
		<div className="viewswitch" role="group" aria-label="حالت نمایش">
			<button
				className="viewswitch__button"
				data-on={view === 'list'}
				onClick={() => onChange('list')}
				title="نمای فهرست"
				type="button"
			>
				<Icon name="list" size={16} />
			</button>
			<button
				className="viewswitch__button"
				data-on={view === 'grid'}
				onClick={() => onChange('grid')}
				title="نمای تصویری"
				type="button"
			>
				<Icon name="grid" size={16} />
			</button>
		</div>
	);
}

export interface FileGridItem {
	id: string;
	name: string;
	ext: string;
	/** Path on disk; only images get a thumbnail from it. */
	path: string;
	/** One short line under the name: size, date, folder. */
	meta: string;
	/** A tickable card (the index page's import selection). */
	selected?: boolean;
	onToggle?: () => void;
}

export function FileGrid({
	items,
	onOpen,
	onReveal
}: {
	items: FileGridItem[];
	onOpen: (item: FileGridItem) => void;
	onReveal: (item: FileGridItem) => void;
}) {
	const [limit, setLimit] = useState(GRID_PAGE);
	const signature = items.length > 0 ? items[0].id : '';
	useEffect(() => {
		setLimit(GRID_PAGE);
	}, [signature, items.length]);

	const shown = items.length > limit ? items.slice(0, limit) : items;

	return (
		<>
			<div className="fgrid">
				{shown.map((item) => (
					<FileCard item={item} key={item.id} onOpen={onOpen} onReveal={onReveal} />
				))}
			</div>
			{items.length > limit && (
				<div className="fgrid__more">
					<button
						className="button"
						onClick={() => setLimit((current) => current + GRID_PAGE)}
						type="button"
					>
						نمایش بیشتر ({items.length - limit} مورد دیگر)
					</button>
				</div>
			)}
		</>
	);
}

function FileCard({
	item,
	onOpen,
	onReveal
}: {
	item: FileGridItem;
	onOpen: (item: FileGridItem) => void;
	onReveal: (item: FileGridItem) => void;
}) {
	const preview = IMAGE_EXTS.has(item.ext.toLowerCase());
	const className = item.selected ? 'fcard fcard--on' : 'fcard';
	return (
		<article className={className}>
			<button
				className="fcard__thumb"
				onClick={() => onOpen(item)}
				title={item.path}
				type="button"
			>
				<ExtBadge ext={item.ext} />
				{preview && <Thumb path={item.path} />}
			</button>
			{item.onToggle && (
				<label className="fcard__pick" title="انتخاب">
					<input type="checkbox" checked={!!item.selected} onChange={item.onToggle} />
				</label>
			)}
			<div className="fcard__body">
				<span className="fcard__name" title={item.name}>
					{item.name}
				</span>
				<span className="fcard__meta">{item.meta}</span>
			</div>
			<div className="fcard__actions">
				<button
					className="icon-button"
					title="باز کردن فایل"
					onClick={() => onOpen(item)}
					type="button"
				>
					<Icon name="external" size={14} />
				</button>
				<button
					className="icon-button"
					title="نمایش در ویندوز"
					onClick={() => onReveal(item)}
					type="button"
				>
					<Icon name="reveal" size={14} />
				</button>
			</div>
		</article>
	);
}
