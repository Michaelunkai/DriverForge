import { chromium } from 'playwright-core';
const b = await chromium.launch({ channel: 'msedge', headless: true });
const p = await b.newPage();
const out = [];
for (const u of ['https://www.gigabyte.com/Motherboard/X870E-AORUS-PRO-rev-11/support#support-dl-utility','https://www.gigabyte.com/Motherboard/X870E-AORUS-PRO-rev-11/support']) {
  try { await p.goto(u, { waitUntil: 'domcontentloaded', timeout: 45000 }); await p.waitForTimeout(4000);
    const links = await p.$$eval('a', as => as.map(a => a.href + ' | ' + (a.innerText||'').trim().slice(0,60)).filter(s => /@BIOS|Q-Flash|Flash|BIOS|Utility/i.test(s)));
    out.push({ u, n: links.length, links: links.slice(0, 25) });
  } catch (e) { out.push({ u, err: String(e).slice(0, 200) }); }
}
await b.close();
console.log(JSON.stringify(out, null, 1));
