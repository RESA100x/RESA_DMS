import { spawn } from 'node:child_process';
import { writeFileSync, mkdirSync } from 'node:fs';
import { setTimeout as sleep } from 'node:timers/promises';

const CHROME = process.env.CHROME_PATH;
const OUT = process.argv[2] ?? 'shot.png';
const NAV = process.argv[3] ?? 'نسخه';
const WAIT = Number(process.argv[4] ?? 9000);

const profile = `${process.env.TEMP}\\resa-shot-profile`;
mkdirSync(profile, { recursive: true });

const chrome = spawn(
	CHROME,
	[
		'--headless=new',
		'--disable-gpu',
		'--no-first-run',
		'--remote-debugging-port=9333',
		`--user-data-dir=${profile}`,
		'--window-size=1680,1050',
		'about:blank'
	],
	{ stdio: 'ignore' }
);

async function targets() {
	for (let i = 0; i < 40; i += 1) {
		try {
			const res = await fetch('http://127.0.0.1:9333/json/list');
			const list = await res.json();
			if (list.length) return list;
		} catch {
			/* not up yet */
		}
		await sleep(250);
	}
	throw new Error('chrome did not start');
}

const list = await targets();
const page = list.find((t) => t.type === 'page');
const ws = new WebSocket(page.webSocketDebuggerUrl);
let id = 0;
const pending = new Map();
ws.addEventListener('message', (event) => {
	const msg = JSON.parse(event.data);
	if (msg.id && pending.has(msg.id)) {
		pending.get(msg.id)(msg);
		pending.delete(msg.id);
	}
});
await new Promise((resolve) => ws.addEventListener('open', resolve));
const send = (method, params = {}) =>
	new Promise((resolve) => {
		id += 1;
		pending.set(id, resolve);
		ws.send(JSON.stringify({ id, method, params }));
	});

await send('Page.enable');
await send('Runtime.enable');
await send('Page.navigate', { url: 'http://127.0.0.1:4173/' });
await sleep(4000);

const click = await send('Runtime.evaluate', {
	expression: `(() => {
		const nodes = [...document.querySelectorAll('button,a')];
		const hit = nodes.find((n) => (n.textContent || '').includes(${JSON.stringify(NAV)}));
		if (!hit) return 'not-found:' + nodes.length;
		hit.click();
		return 'clicked:' + hit.textContent.trim().slice(0, 40);
	})()`,
	returnByValue: true
});
console.log('nav', click.result?.result?.value);
await sleep(WAIT);

const diag = await send('Runtime.evaluate', {
	expression: `(() => {
		const cards = [...document.querySelectorAll('.gcard')];
		const first = cards[0];
		const box = first ? first.getBoundingClientRect() : null;
		const head = first ? first.querySelector('.gcard__head') : null;
		const hs = head ? getComputedStyle(head) : null;
		const cs = first ? getComputedStyle(first) : null;
		return JSON.stringify({
			cards: cards.length,
			glist: document.querySelectorAll('.glist').length,
			firstBox: box && { w: Math.round(box.width), h: Math.round(box.height) },
			cardStyle: cs && { display: cs.display, height: cs.height, overflow: cs.overflow, position: cs.position },
			headStyle: hs && {
				display: hs.display,
				height: hs.height,
				padding: hs.padding,
				overflow: hs.overflow,
				fontSize: hs.fontSize,
				lineHeight: hs.lineHeight
			},
			firstText: first ? first.innerText.slice(0, 80) : null,
			bodyText: document.body.innerText.slice(0, 300)
		});
	})()`,
	returnByValue: true
});
console.log('diag', diag.result?.result?.value);

const shot = await send('Page.captureScreenshot', { format: 'png' });
writeFileSync(OUT, Buffer.from(shot.result.data, 'base64'));
console.log('saved', OUT);

ws.close();
chrome.kill();
