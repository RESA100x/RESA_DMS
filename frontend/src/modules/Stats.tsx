import { useEffect, useState } from 'react';

import { api, type IndexStats } from '../api';
import { StatTile } from '../ui/bits';
import { formatNumber } from '../ui/format';
import { Icon } from '../ui/icons';

export default function Stats({
	stats,
	documents
}: {
	stats: IndexStats | null;
	documents: number;
}) {
	const [projects, setProjects] = useState(0);

	useEffect(() => {
		void api
			.projects()
			.then((records) => setProjects(records.length))
			.catch(() => setProjects(0));
	}, []);

	return (
		<section className="module module--flush">
			<div className="stack">
				<div className="tiles">
					<StatTile
						icon="file"
						value={formatNumber(stats?.entries ?? 0)}
						label="فایل ایندکس‌شده"
					/>
					<StatTile
						icon="folder"
						value={formatNumber(documents)}
						label="سند کتابخانه"
						tone="success"
					/>
					<StatTile
						icon="map"
						value={formatNumber(stats?.roots.length ?? 0)}
						label="مسیر اسکن"
						tone="warning"
					/>
					<StatTile
						icon="layers"
						value={formatNumber(projects)}
						label="پروژه ثبت‌شده"
						tone="info"
					/>
				</div>

				<div className="panel">
					<h3 className="section__title">
						<Icon name="map" size={15} />
						مسیرهای اسکن
					</h3>
					{stats && stats.roots.length > 0 ? (
						<div className="roots">
							{stats.roots.map((root) => (
								<span className="chip" key={root} dir="ltr">
									{root}
								</span>
							))}
						</div>
					) : (
						<p className="empty">هنوز مسیر اسکنی ثبت نشده است.</p>
					)}
				</div>
			</div>
		</section>
	);
}
