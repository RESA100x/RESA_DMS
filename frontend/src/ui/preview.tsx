/**
 * A quick look at a file without leaving the app.
 *
 * Images and PDFs render inside the window (the webview can decode both, and
 * the Tauri asset protocol serves the file straight from disk). Everything
 * else — Office documents, archives, CAD — has no in-app renderer, so the
 * dialog offers the two actions that always work: open it in its own program,
 * or show it in Explorer.
 */

import { openPath, revealPath, thumbUrl } from '../desktop';
import { formatBytes, formatDate } from './format';
import { Icon } from './icons';
import { Modal } from './Modal';

const IMAGE_EXTS = new Set(['jpg', 'jpeg', 'png', 'gif', 'webp', 'bmp', 'ico', 'avif', 'svg']);
const TEXT_EXTS = new Set([
	'txt',
	'md',
	'csv',
	'log',
	'json',
	'xml',
	'html',
	'css',
	'js',
	'ts',
	'ini',
	'yml',
	'yaml'
]);

export interface PreviewTarget {
	path: string;
	name: string;
	ext: string;
	size: number;
	modified_at: number;
}

export function FilePreview({ entry, onClose }: { entry: PreviewTarget; onClose: () => void }) {
	const ext = entry.ext.toLowerCase();
	const url = thumbUrl(entry.path);
	const kind = IMAGE_EXTS.has(ext) ? 'image' : ext === 'pdf' ? 'pdf' : 'other';

	return (
		<Modal
			title={entry.name}
			hint={`${formatBytes(entry.size)} · ${formatDate(entry.modified_at)}`}
			onClose={onClose}
			wide
			footer={
				<>
					<button className="button button--primary" onClick={() => void openPath(entry.path)}>
						<Icon name="external" size={15} />
						باز کردن با برنامه پیش‌فرض
					</button>
					<button className="button" onClick={() => void revealPath(entry.path)}>
						<Icon name="reveal" size={15} />
						نمایش در ویندوز
					</button>
					<button className="button button--ghost" onClick={onClose}>
						بستن
					</button>
				</>
			}
		>
			<div className="preview">
				{kind === 'image' && url && (
					<img className="preview__image" src={url} alt={entry.name} />
				)}
				{kind === 'pdf' && url && (
					<iframe className="preview__frame" src={url} title={entry.name} />
				)}
				{kind === 'other' && (
					<div className="preview__placeholder">
						<Icon name="file" size={34} />
						<p>
							پیش‌نمایش درون‌برنامه‌ای برای فایل‌های <span dir="ltr">.{ext || '—'}</span>{' '}
							وجود ندارد.
						</p>
						<p className="preview__hint">
							{TEXT_EXTS.has(ext)
								? 'این فایل متنی است؛ با دکمهٔ پایین در برنامهٔ پیش‌فرض باز می‌شود.'
								: 'با دکمهٔ پایین در برنامهٔ پیش‌فرض ویندوز باز می‌شود.'}
						</p>
					</div>
				)}
				<p className="preview__path" dir="ltr">
					{entry.path}
				</p>
			</div>
		</Modal>
	);
}
