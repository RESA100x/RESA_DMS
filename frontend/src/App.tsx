import { useCallback, useEffect, useState } from 'react';

import { api, type DocumentRecord, type IndexStats } from './api';
import AllFiles from './modules/AllFiles';
import Collector from './modules/Collector';
import Consolidate from './modules/Consolidate';
import Dashboard from './modules/Dashboard';
import FileMap from './modules/FileMap';
import Groups from './modules/Groups';
import Proposal from './modules/Proposal';
import Projects from './modules/Projects';
import ScanBanner from './modules/ScanBanner';
import Search from './modules/Search';
import Settings from './modules/Settings';
import Stats from './modules/Stats';
import Updates from './modules/Updates';
import { Icon } from './ui/icons';
import { formatNumber } from './ui/format';
import { GROUPS, PAGES, PAGE_BY_ID, type PageId } from './pages';

export default function App() {
	const [stats, setStats] = useState<IndexStats | null>(null);
	const [documents, setDocuments] = useState<DocumentRecord[]>([]);
	const [offline, setOffline] = useState(false);
	const [page, setPage] = useState<PageId>('home');
	/** The project whose profile is open on the «پروژه‌ها» page. */
	const [openProject, setOpenProject] = useState<string | null>(null);
	/** A folder the dashboard asked the «نقشه فایل‌ها» page to open. */
	const [mapFocus, setMapFocus] = useState<string | null>(null);

	const refresh = useCallback(async () => {
		try {
			const [nextStats, nextDocuments] = await Promise.all([api.stats(), api.documents()]);
			setStats(nextStats);
			setDocuments(nextDocuments);
			setOffline(false);
		} catch {
			setOffline(true);
		}
	}, []);

	useEffect(() => {
		void refresh();
	}, [refresh]);

	const current = PAGE_BY_ID[page];

	const counters: Partial<Record<PageId, string>> = {
		files: documents.length > 0 ? formatNumber(documents.length) : undefined
	};

	return (
		<div className="shell">
			<aside className="sidenav">
				<div className="sidenav__brand">
					<span className="sidenav__logo">R</span>
					<span className="sidenav__brand-text">
						<strong>RESA_DMS</strong>
						<small>آرشیو و مدیریت فایل</small>
					</span>
				</div>

				<nav className="sidenav__nav">
					{GROUPS.map((group) => (
						<div className="sidenav__group" key={group}>
							<span className="sidenav__group-label">{group}</span>
							{PAGES.filter((entry) => entry.group === group).map((entry) => {
								const active = entry.id === page;
								return (
									<button
										key={entry.id}
										className={active ? 'navitem navitem--active' : 'navitem'}
										onClick={() => setPage(entry.id)}
										title={entry.hint}
										aria-current={active ? 'page' : undefined}
									>
										<Icon name={entry.icon} size={18} className="navitem__icon" />
										<span className="navitem__label">{entry.label}</span>
										{counters[entry.id] && (
											<span className="navitem__count">{counters[entry.id]}</span>
										)}
									</button>
								);
							})}
						</div>
					))}
				</nav>

				<div className="sidenav__foot">
					<span className="sidenav__status">
						<span className={offline ? 'dot dot--error' : 'dot'} />
						{offline ? 'ارتباط با موتور قطع است' : `موتور فعال · ${formatNumber(documents.length)} سند`}
					</span>
					<span className="sidenav__version">RESA_DMS · نسخه محلی</span>
				</div>
			</aside>

			<div className="shell__main">
				<header className="pagehead">
					<div className="pagehead__text">
						<h1 className="pagehead__title">
							<Icon name={current.icon} size={20} className="pagehead__icon" />
							{current.label}
						</h1>
						<p className="pagehead__hint">{current.hint}</p>
					</div>
				</header>

				<ScanBanner />

				<main className="grid grid--single">
					{page === 'home' && (
						<Dashboard
							stats={stats}
							documents={documents}
							onOpen={setPage}
							onOpenFolder={(path) => {
								setMapFocus(path);
								setPage('map');
							}}
						/>
					)}
					{page === 'consolidate' && (
						<Consolidate
							onRegistered={(id) => {
								setOpenProject(id);
								setPage('projects');
							}}
						/>
					)}
					{page === 'search' && <Search />}
					{page === 'proposal' && <Proposal onOpenProjects={() => setPage('projects')} />}
					{page === 'map' && <FileMap focus={mapFocus} onFocus={setMapFocus} />}
					{page === 'groups' && <Groups />}
					{page === 'projects' && (
						<Projects documents={documents} focus={openProject} onFocus={setOpenProject} />
					)}
					{page === 'files' && <AllFiles documents={documents} />}
					{page === 'collect' && <Collector onImported={refresh} />}
					{page === 'settings' && <Settings />}
					{page === 'updates' && <Updates />}
					{page === 'stats' && <Stats stats={stats} documents={documents.length} />}
				</main>
			</div>
		</div>
	);
}
