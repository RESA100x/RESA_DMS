import { useCallback, useEffect, useState } from 'react';

import { api, type FileGroup } from '../api';
import { revealPath } from '../desktop';
import { Badge, EmptyState, ExtBadge, StatTile } from '../ui/bits';
import { formatBytes, formatNumber } from '../ui/format';
import { Icon } from '../ui/icons';

export default function Groups() {
	const [duplicates, setDuplicates] = useState<FileGroup[]>([]);
	const [versions, setVersions] = useState<FileGroup[]>([]);
	const [loading, setLoading] = useState(false);
	const [openId, setOpenId] = useState<string | null>(null);

	const load = useCallback(async () => {
		setLoading(true);
		try {
			const [nextDuplicates, nextVersions] = await Promise.all([
				api.groups('duplicate', 100),
				api.groups('versions', 100)
			]);
			setDuplicates(nextDuplicates);
			setVersions(nextVersions);
		} catch {
			setDuplicates([]);
			setVersions([]);
		} finally {
			setLoading(false);
		}
	}, []);

	useEffect(() => {
		void load();
	}, [load]);

	const wasted = duplicates.reduce((sum, group) => sum + group.wasted, 0);

	return (
		<section className="module module--flush">
			<div className="stack">
				<div className="tiles tiles--sm">
					<StatTile
						icon="layers"
						value={formatNumber(duplicates.length)}
						label="گروه کاملاً یکسان"
						tone="danger"
					/>
					<StatTile
						icon="copy"
						value={formatNumber(versions.length)}
						label="گروه نسخه‌های احتمالی"
						tone="warning"
					/>
					<StatTile
						icon="database"
						value={formatBytes(wasted)}
						label="حجم قابل آزادسازی"
						tone="info"
					/>
					<div className="tile tile--neutral">
						<span className="tile__icon">
							<Icon name="refresh" size={18} />
						</span>
						<button className="button button--sm" onClick={load} disabled={loading}>
							{loading ? 'در حال بررسی…' : 'به‌روزرسانی'}
						</button>
						<span className="tile__label">دوباره محاسبه کن</span>
					</div>
				</div>

				<div className="split">
					<div className="panel">
						<h3 className="section__title">
							<Icon name="copy" size={15} />
							فایل‌های کاملاً یکسان
							<Badge tone="danger">{formatNumber(duplicates.length)}</Badge>
						</h3>
						{duplicates.length === 0 ? (
							<EmptyState icon="check" title="فایل کاملاً تکراری پیدا نشد" />
						) : (
							<div className="glist">
								{duplicates.map((group) => (
									<GroupCard
										key={group.id}
										group={group}
										open={openId === group.id}
										onToggle={() => setOpenId(openId === group.id ? null : group.id)}
									/>
								))}
							</div>
						)}
					</div>

					<div className="panel">
						<h3 className="section__title">
							<Icon name="layers" size={15} />
							نسخه‌های احتمالی
							<Badge tone="warning">{formatNumber(versions.length)}</Badge>
						</h3>
						{versions.length === 0 ? (
							<EmptyState icon="check" title="نسخهٔ احتمالی پیدا نشد" />
						) : (
							<div className="glist">
								{versions.map((group) => (
									<GroupCard
										key={group.id}
										group={group}
										open={openId === group.id}
										onToggle={() => setOpenId(openId === group.id ? null : group.id)}
									/>
								))}
							</div>
						)}
					</div>
				</div>
			</div>
		</section>
	);
}

function GroupCard({
	group,
	open,
	onToggle
}: {
	group: FileGroup;
	open: boolean;
	onToggle: () => void;
}) {
	return (
		<article className={open ? 'gcard gcard--open' : 'gcard'}>
			<button className="gcard__head" onClick={onToggle} type="button">
				<span className="gcard__icon">
					<Icon name={group.kind === 'duplicate' ? 'copy' : 'layers'} size={16} />
				</span>
				<span className="gcard__text">
					<span className="gcard__label">{group.label}</span>
					<span className="gcard__meta">
						{formatNumber(group.entries.length)} نسخه · {formatBytes(group.wasted)} قابل آزادسازی
					</span>
				</span>
				<span className="gcard__size">{formatBytes(group.wasted)}</span>
				<Icon
					name="chevron"
					size={15}
					className={open ? 'gcard__chevron gcard__chevron--open' : 'gcard__chevron'}
				/>
			</button>
			{open && (
				<ul className="folders">
					{group.entries.map((entry) => (
						<li className="folder" key={entry.id}>
							<span className="folder__icon">
								<ExtBadge ext={entry.ext} />
							</span>
							<span className="folder__name" title={entry.path}>
								{entry.name}
							</span>
							<span className="folder__meta">{formatBytes(entry.size)}</span>
							<span className="folder__path" dir="ltr" title={entry.path}>
								{entry.path}
							</span>
							<span className="folder__actions">
								<button
									className="icon-button"
									title="نمایش در ویندوز"
									onClick={() => void revealPath(entry.path)}
								>
									<Icon name="reveal" size={14} />
								</button>
							</span>
						</li>
					))}
				</ul>
			)}
		</article>
	);
}
