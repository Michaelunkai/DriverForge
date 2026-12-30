import { chromium } from 'playwright-core';
const b = await chromium.launch({ channel: 'msedge', headless: false, args: ['--window-position=-32000,-32000'] });
const p = await b.newPage();
await p.goto('https://www.gigabyte.com/Motherboard/X870E-AORUS-PRO-rev-11/support', { waitUntil: 'domcontentloaded', timeout: 45000 });
await p.waitForSelector('a[href*="/FileList/"]', { timeout: 30000 }).catch(() => {});
try { await p.getByText('Utility', { exact: true }).first().click({ timeout: 8000 }); await p.waitForTimeout(3000); } catch (e) { console.log('click-fail', String(e).slice(0, 120)); }
const links = await p.$$eval('a[href*="FileList"]', as => [...new Set(as.map(a => a.href))]);
const hit = links.filter(l => /Utility|BIOS/i.test(l));
console.log(JSON.stringify({ total: links.length, utilOrBios: hit.slice(0, 40) }, null, 1));
await b.close();
