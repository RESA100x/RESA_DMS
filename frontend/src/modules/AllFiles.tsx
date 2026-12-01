import { useMemo, useState } from 'react';

import type { DocumentRecord } from '../api';
import { openPath, revealPath } from '../desktop';
import { EmptyState, ExtBadge } from '../ui/bits';
import { FileGrid, ViewSwitch, useViewMode } from '../ui/fileview';
import { formatBytes, formatNumber } from '../ui/format';
import { Icon } from '../ui/icons';

export default function AllFiles({ documents }: { documents: DocumentRecord[] }) {
	const [text, setText] = useState('');
	const [view, setView] = useViewMode('resa.library.view');

	const visible = useMemo(() => {
		const needle = text.trim().toLowerCase();
		if (!needle) return documents;
		return documents.filter(
			(document) =>
				document.title.toLowerCase().includes(needle) ||
				(document.folder ?? '').toLowerCase().includes(needle) ||
				(document.metadata?.source_path ?? '').toLowerCase().includes(needle)
		);
	}, [documents, text]);

	return (
		<section className="module module--flush">
			<div className="hero hero--compact">
				<div className="hero__search">
					<Icon name="search" size={19} className="hero__search-icon" />
					<input
						className="hero__input"
						value={text}
						onChange={(event) => setText(event.target.value)}
						placeholder="فیلتر در کتابخانه…"
					/>
					<span className="chip">{formatNumber(visible.length)} سند</span>
					<ViewSwitch view={view} onChange={setView} />
				</div>
			</div>

			<div className="stack">
				{visible.length === 0 ? (
					<EmptyState
						icon="file"
						title="کتابخانه خالی است"
						hint="پس از جمع‌آوری فایل‌های یک پروژه، اسناد این‌جا نمایش داده می‌شوند."
					/>
				) : view === 'grid' ? (
					<FileGrid
						items={visible.map((document) => {
							const ext = (document.metadata?.ext as string) ?? nameExt(document.title);
							return {
								id: document.id,
								name: document.title,
								ext,
								path: document.metadata?.library_path ?? '',
								meta: `${formatBytes(Number(document.metadata?.size ?? 0))} · ${document.folder ?? 'بدون پوشه'}`
							};
						})}
						onOpen={(item) => void openPath(item.path)}
						onReveal={(item) => void revealPath(item.path)}
					/>
				) : (
					<ul className="flist">
						{visible.map((document) => {
							const path = document.metadata?.library_path ?? '';
							const ext = (document.metadata?.ext as string) ?? nameExt(document.title);
							return (
								<li className="frow" key={document.id}>
									<ExtBadge ext={ext} />
									<span className="frow__main">
										<span className="frow__title">{document.title}</span>
										<span className="frow__path" dir="ltr" title={document.metadata?.source_path}>
											{document.metadata?.source_path ?? document.folder ?? '—'}
										</span>
									</span>
									<span className="frow__meta">{formatBytes(Number(document.metadata?.size ?? 0))}</span>
									<span className="frow__meta">{document.folder ?? 'بدون پوشه'}</span>
									<span className="frow__actions">
										<button
											className="icon-button"
											title="باز کردن فایل"
											onClick={() => void openPath(path)}
										>
											<Icon name="external" size={15} />
										</button>
										<button
											className="icon-button"
											title="نمایش در ویندوز"
											onClick={() => void revealPath(path)}
										>
											<Icon name="reveal" size={15} />
										</button>
									</span>
								</li>
							);
						})}
					</ul>
				)}
			</div>
		</section>
	);
}

function nameExt(name: string): string {
	const dot = name.lastIndexOf('.');
	return dot > 0 ? name.slice(dot + 1) : '';
}
