/**
 * The list / thumbnails switch and the thumbnail grid, shared by every page
 * that lists files (search, library, index). One implementation keeps the
 * three pages behaving the same, and the choice is remembered per page.
 */

import { useEffect, useState } from 'react';

import { thumbUrl } from '../desktop';
import { ExtBadge } from './bits';
import { Icon } from './icons';

export type ViewMode = 'list' | 'grid';

/** Extensions the webview can decode itself, so a card can show the picture. */
const IMAGE_EXTS = new Set(['jpg', 'jpeg', 'png', 'gif', 'webp', 'bmp', 'ico', 'avif', 'svg']);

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
	return (
		<div className="fgrid">
			{items.map((item) => {
				const thumb = IMAGE_EXTS.has(item.ext.toLowerCase()) ? thumbUrl(item.path) : null;
				const className = item.selected ? 'fcard fcard--on' : 'fcard';
				return (
					<article className={className} key={item.id}>
						<button
							className="fcard__thumb"
							onClick={() => onOpen(item)}
							title={item.path}
							type="button"
						>
							<ExtBadge ext={item.ext} />
							{thumb && (
								<img
									src={thumb}
									alt=""
									loading="lazy"
									decoding="async"
									onError={(event) => event.currentTarget.remove()}
								/>
							)}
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
			})}
		</div>
	);
}
