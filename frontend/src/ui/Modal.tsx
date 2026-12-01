/**
 * One dialog shell for the whole app: a dimmed backdrop, a centred card, and
 * Esc-to-close. Kept deliberately small so a module can drop its own layout
 * straight inside `children`.
 */

import { useEffect, type ReactNode } from 'react';

import { Icon } from './icons';

export function Modal({
	title,
	hint,
	onClose,
	children,
	footer,
	wide = false
}: {
	title: string;
	hint?: string;
	onClose: () => void;
	children: ReactNode;
	footer?: ReactNode;
	wide?: boolean;
}) {
	useEffect(() => {
		const onKey = (event: KeyboardEvent) => {
			if (event.key === 'Escape') onClose();
		};
		window.addEventListener('keydown', onKey);
		return () => window.removeEventListener('keydown', onKey);
	}, [onClose]);

	return (
		<div className="modal" role="dialog" aria-modal="true" onMouseDown={onClose}>
			<div
				className={wide ? 'modal__panel modal__panel--wide' : 'modal__panel'}
				onMouseDown={(event) => event.stopPropagation()}
			>
				<header className="modal__head">
					<div className="modal__titles">
						<h2 className="modal__title">{title}</h2>
						{hint && <p className="modal__hint">{hint}</p>}
					</div>
					<button className="icon-button" onClick={onClose} title="بستن" type="button">
						<Icon name="close" size={16} />
					</button>
				</header>

				<div className="modal__body">{children}</div>

				{footer && <footer className="modal__foot">{footer}</footer>}
			</div>
		</div>
	);
}
