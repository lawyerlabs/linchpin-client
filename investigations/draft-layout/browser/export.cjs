// Open a DOCX in the built editor and export it as PDF, to check pages and layout.
// Usage: node export.cjs <base-url> <in.docx> <out.pdf>. Env: PLAYWRIGHT_MODULE.
const fs = require('fs');
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');

(async () => {
  const [base, input, output] = process.argv.slice(2);
  const browser = await chromium.launch({
    args: ['--use-gl=angle', '--use-angle=swiftshader', '--enable-unsafe-swiftshader', '--ignore-gpu-blocklist'],
  });
  try {
    const page = await browser.newPage({ viewport: { width: 800, height: 500 } });
    await page.goto(base + '/index.html');
    await page.waitForFunction(() => window.wordcraft && window.wordcraft.docInspect, null, { timeout: 60000 });
    await page.evaluate((bytes) => {
      const canvas = document.getElementById('wordcraft_canvas');
      window.saves = [];
      canvas.addEventListener('wordcraft:save', (e) => window.saves.push(Array.from(new Uint8Array(e.detail.bytes))));
      canvas.dispatchEvent(new CustomEvent('wordcraft:open', { detail: { name: 'x.docx', bytes: new Uint8Array(bytes).buffer } }));
    }, Array.from(fs.readFileSync(input)));
    await page.waitForFunction(async () => JSON.stringify(await window.wordcraft.docInspect()).includes('BETWEEN:'), null, { timeout: 30000 });
    await page.evaluate(() => window.wordcraft.execute('file.exportPdf', {}));
    await page.waitForFunction(() => window.saves.length > 0, null, { timeout: 30000 });
    fs.writeFileSync(output, Buffer.from(await page.evaluate(() => window.saves[0])));
    console.log('ok - exported ' + output.split('/').pop());
  } finally {
    await browser.close();
  }
})().catch((e) => { console.error(String(e).slice(0, 400)); process.exit(1); });
