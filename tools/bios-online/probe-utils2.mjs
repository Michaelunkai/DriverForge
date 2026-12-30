import { chromium } from 'playwright-core';
const b = await chromium.launch({ channel: 'msedge', headless: false, args:['--window-position=-32000,-32000'] });
const p = await b.newPage();
await p.goto('https://www.gigabyte.com/Motherboard/X870E-AORUS-PRO-rev-11/support', { waitUntil: 'domcontentloaded', timeout: 45000 });
await p.waitForSelector('a[href*="/FileList/"]', { timeout: 30000 }).catch(() => {});
const links = await p.$$eval('a[href*="FileList"]', as => as.map(a => a.href + ' | ' + (a.innerText||'').trim().slice(0,50)));
console.log(JSON.stringify({ n: links.length, links: [...new Set(links)].slice(0, 40) }, null, 1));
await b.close();
