// Finds the BIOS list on Gigabyte's support page with the installed Chrome or Edge
// (plain HTTP clients get 403 from this PC). Prints one JSON line:
// {"ok":true,"versions":[{"version":"FB2e","url":"https://download.gigabyte.com/..."}...]} newest first.
// Usage: node find-latest-bios.mjs <supportPageUrl> [<altUrl>...]
import { chromium } from 'playwright-core';

const urls = process.argv.slice(2);
const channels = ['msedge', 'chrome'];
const log = [];

for (const channel of channels) {
  for (const headless of [false, true]) {
    let browser;
    try {
      browser = await chromium.launch({
        channel, headless,
        args: headless ? ['--disable-blink-features=AutomationControlled'] :
          ['--disable-blink-features=AutomationControlled', '--window-position=-32000,-32000', '--window-size=1280,900'],
      });
      const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
      for (const url of urls) {
        try {
          const resp = await page.goto(url, { waitUntil: 'domcontentloaded', timeout: 20000 });
          await page.waitForSelector('a[href*="/FileList/BIOS/"]', { timeout: 10000 }).catch(() => {});
          const rows = await page.$$eval('a[href*="/FileList/BIOS/"]', as => as.map(a => {
            let el = a, txt = '';
            for (let i = 0; i < 8 && el; i++, el = el.parentElement) {
              if (el.querySelectorAll('a[href*="/FileList/BIOS/"]').length > 1) { txt = ''; break; }
              txt = el.innerText || '';
              if (/checksum/i.test(txt)) break;
            }
            return { href: a.href, text: txt };
          }));
          const seen = new Set(); const versions = [];
          for (const { href: h, text } of rows) {
            const m = h.match(/_(f[a-z]\d+[a-z]?)\.zip/i);
            if (!m) continue;
            const v = m[1].toUpperCase().replace(/([A-Z]+\d+)([A-Z]?)$/, (s, a, b) => a + b.toLowerCase());
            if (seen.has(v)) continue; seen.add(v);
            const cs = (text.match(/checksum\s*[:：]?\s*([0-9A-F]{4})\b/i) || [])[1] || '';
            versions.push({ version: v, url: h.split('?')[0], checksum: cs.toUpperCase() });
          }
          log.push(`${channel} headless=${headless} ${url}: HTTP ${resp ? resp.status() : '?'} versions=${versions.length}`);
          if (versions.length) {
            console.log(JSON.stringify({ ok: true, route: `${channel} headless=${headless}`, page: url, versions, log }));
            await browser.close(); process.exit(0);
          }
        } catch (e) { log.push(`${channel} headless=${headless} ${url}: ${e.message.split('\n')[0]}`); }
      }
    } catch (e) { log.push(`${channel} headless=${headless}: launch failed ${e.message.split('\n')[0]}`); }
    finally { if (browser) await browser.close().catch(() => {}); }
  }
}
console.log(JSON.stringify({ ok: false, versions: [], log }));
process.exit(1);

