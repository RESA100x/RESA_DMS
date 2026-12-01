import type { IconName } from './ui/icons';

export type PageId =
	| 'home'
	| 'consolidate'
	| 'proposal'
	| 'search'
	| 'map'
	| 'groups'
	| 'projects'
	| 'files'
	| 'collect'
	| 'updates'
	| 'settings'
	| 'stats';

export interface PageDef {
	id: PageId;
	label: string;
	icon: IconName;
	group: string;
	/** One line under the page title. */
	hint: string;
	/** The longer sentence used on the dashboard card. */
	detail: string;
}

/** Navigation groups, outermost first, in the order the sidebar shows them. */
export const GROUPS = ['اصلی', 'کار روزمره', 'سیستم'] as const;

export const PAGES: PageDef[] = [
	{
		id: 'home',
		label: 'داشبورد',
		icon: 'home',
		group: 'اصلی',
		hint: 'یک نگاه کلی به آرشیو، پروژه‌ها و وضعیت موتور ایندکس',
		detail: 'وضعیت کلی سیستم در یک صفحه.'
	},
	{
		id: 'consolidate',
		label: 'همان‌ندیابی پروژه‌ها',
		icon: 'merge',
		group: 'کار روزمره',
		hint: 'یک نام بنویسید تا همه پوشه‌های مربوط به آن پروژه — با هر املایی — پیدا شوند',
		detail: 'فایل‌های پراکنده یک پروژه را پیدا کن، کنار هم ببین و یک‌جا جمع کن.'
	},
	{
		id: 'proposal',
		label: 'وضعیت پیشنهادی',
		icon: 'sparkles',
		group: 'کار روزمره',
		hint: 'برنامه پیشنهادی برای نظم دادن به پوشه‌ها: پروژه‌های پیشنهادی، دسته‌بندی PARA و ساختار پوشه‌ها را ببین، اصلاح کن و بساز',
		detail: 'پیشنهاد آمادهٔ بازبینی بگیر، غلط‌ها را اصلاح یا حذف کن، بعد پروژه‌ها را بساز.'
	},
	{
		id: 'search',
		label: 'جست‌وجوی فایل',
		icon: 'search',
		group: 'کار روزمره',
		hint: 'جست‌وجوی سراسری بین یک‌میلیون فایل ایندکس‌شده، با فیلتر نوع، حجم و تاریخ',
		detail: 'هر فایلی که ایندکس شده را با فیلترهای دقیق پیدا کن.'
	},
	{
		id: 'map',
		label: 'نقشه فایل‌ها',
		icon: 'map',
		group: 'کار روزمره',
		hint: 'اندازه هر پوشه را به‌نسبت حجم واقعی ببینید و داخل پوشه‌ها حرکت کنید',
		detail: 'فضای دیسک را روی نقشهٔ پوشه‌ها ببین و داخل هر مسیر برو.'
	},
	{
		id: 'groups',
		label: 'نسخه‌ها و تکراری‌ها',
		icon: 'layers',
		group: 'کار روزمره',
		hint: 'فایل‌های کاملاً یکسان و نسخه‌های احتمالی یک سند، مرتب بر اساس حجم قابل آزادسازی',
		detail: 'تکراری‌ها را پیدا کن تا فضای اشغال‌شده آزاد شود.'
	},
	{
		id: 'projects',
		label: 'پروژه‌ها',
		icon: 'folder',
		group: 'کار روزمره',
		hint: 'پروژه‌های ثبت‌شده، نوشتارهای هر نام و گزارش جمع‌آوری',
		detail: 'هر پروژه‌ای که ساخته‌ای، با همه املاءهایش یک‌جا.'
	},
	{
		id: 'files',
		label: 'کتابخانه اسناد',
		icon: 'file',
		group: 'کار روزمره',
		hint: 'همه اسنادی که در کتابخانه RESA_DMS ثبت شده‌اند',
		detail: 'فایل‌های سازمان‌یافته در کتابخانه را مرور و باز کن.'
	},
	{
		id: 'collect',
		label: 'ایندکس و اسکن',
		icon: 'inbox',
		group: 'سیستم',
		hint: 'موتور ایندکس، منبع فهرست‌برداری و پیشرفت اسکن فعلی',
		detail: 'اسکن دیسک‌ها و پیگیری موتور Everything.'
	},
	{
		id: 'updates',
		label: 'به‌روزرسانی',
		icon: 'refresh',
		group: 'سیستم',
		hint: 'نسخهٔ فعلی و نسخهٔ قابل دریافت را ببینید و برنامه را از داخل خودش به‌روز کنید',
		detail: 'نسخهٔ تازه را بررسی، دانلود و نصب کن.'
	},
	{
		id: 'settings',
		label: 'تنظیمات اسکن',
		icon: 'gear',
		group: 'سیستم',
		hint: 'انتخاب درایوهایی که اسکن می‌شوند و پوشه‌هایی که باید نادیده گرفته شوند',
		detail: 'محدودهٔ اسکن را تعیین کن: کدام درایوها و کدام پوشه‌ها نه.'
	},
	{
		id: 'stats',
		label: 'آمار',
		icon: 'chart',
		group: 'سیستم',
		hint: 'شمارش فایل‌ها، مسیرهای اسکن و اندازه کتابخانه',
		detail: 'اعداد کلیدی آرشیو در یک نگاه.'
	}
];

export const PAGE_BY_ID: Record<PageId, PageDef> = PAGES.reduce(
	(map, page) => ({ ...map, [page.id]: page }),
	{} as Record<PageId, PageDef>
);
