// The editor embedded between two app columns: type, change fields, Apply, and check both sides.
// Usage: node embed.cjs <base-url> <screenshot.png>. Env: PLAYWRIGHT_MODULE, CHROMIUM_PATH.
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');

(async () => {
  const [base, shot] = process.argv.slice(2);
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM_PATH,
    args: ['--use-gl=angle', '--use-angle=swiftshader', '--enable-unsafe-swiftshader', '--ignore-gpu-blocklist'],
  });
  let failed = false;
  const check = (ok, what) => { failed ||= !ok; console.log((ok ? 'ok - ' : 'FAIL - ') + what); };
  try {
    const page = await browser.newPage({ viewport: { width: 1360, height: 760 } });
    const problems = [], outside = [];
    page.on('console', (m) => { if (/content security policy|refused to/i.test(m.text())) problems.push(m.text()); });
    page.on('pageerror', (e) => problems.push(e.message));
    page.on('request', (r) => { if (!r.url().startsWith(base) && !/^(data|blob):/.test(r.url())) outside.push(r.url()); });
    await page.goto(base + '/');
    await page.waitForFunction(() => document.getElementById('state').textContent === 'Ready', null, { timeout: 60000 });
    const text = () => page.evaluate(async () => JSON.stringify((await window.wordcraft.docInspect()).blocks));
    const until = async (s) => { for (let i = 0; i < 60; i++) { if ((await text()).includes(s)) return true; await page.waitForTimeout(150); } return false; };
    const run = (c, p) => page.evaluate(([c, p]) => window.wordcraft.execute(c, p), [c, p || {}]);
    check(await until('SAMPLE RESPONDENT ONE'), 'the document opened inside the page');
    const boxes = await page.evaluate(() => ['nav', 'main', 'aside'].map((s) => { const r = document.querySelector(s).getBoundingClientRect(); return [Math.round(r.left), Math.round(r.right)]; }));
    check(boxes[0][1] <= boxes[1][0] && boxes[1][1] <= boxes[2][0], 'three columns side by side: ' + JSON.stringify(boxes));
    check(await page.locator('#apply').evaluate((button) => button.getBoundingClientRect().bottom <= innerHeight),
      'Apply stays visible before scrolling the desktop field panel');

    // Real mouse and keyboard, first in the document and then in the panel.
    await run('select.text', { text: '[Write the facts here.]' });
    await page.keyboard.press('Escape');
    await page.keyboard.type('The staff typed this.');
    check(await until('The staff typed this.'), 'typing goes into the document');
    await page.click('input[name=lawyer_phone]');
    await page.fill('input[name=lawyer_phone]', '');
    await page.keyboard.type('555-555-0142');
    await page.fill('textarea[name=respondents]', 'SAMPLE RESPONDENT ONE\nSAMPLE RESPONDENT TWO\nADDED RESPONDENT');
    check(!(await text()).includes('0142'), 'typing in the panel does not go into the document');
    await page.click('#apply');
    check(await until('ADDED RESPONDENT'), 'Apply changed the document');
    const after = await text();
    check(after.includes('555-555-0142'), 'the backsheet has the new telephone number');
    check(after.includes('The staff typed this.'), 'the staff text is still there');
    await page.screenshot({ path: shot });

    // Text directly after the locked title: the editor refuses it.
    await run('select.text', { text: 'AFFIDAVIT' });
    await run('select.collapse', { end: true });
    await run('edit.paste', { text: 'MISPLACED' }).catch(() => {});
    check(!(await text()).includes('MISPLACED'), 'the editor refuses text beside a locked part');

    // A refused Apply keeps the open document.
    const open = await text();
    await page.route('**/apply', (r) => r.fulfill({ status: 422, contentType: 'application/json', body: '{"error":"a part is damaged"}' }));
    await page.click('#apply');
    await page.waitForFunction(() => document.getElementById('message').textContent !== '', null, { timeout: 20000 });
    check((await text()) === open, 'a refused Apply keeps the document: ' + (await page.textContent('#message')));
    for (const width of [640, 390, 320]) {
      await page.setViewportSize({ width, height: 700 });
      const layout = await page.evaluate(() => {
        const editor = document.querySelector('main').getBoundingClientRect();
        const fields = document.querySelector('aside').getBoundingClientRect();
        const form = document.querySelector('#fields');
        return { editorWidth: editor.width, stacked: editor.bottom <= fields.top,
          fieldsFit: form.scrollWidth === form.clientWidth, scrollWidth: document.documentElement.scrollWidth };
      });
      check(layout.editorWidth === width && layout.stacked && layout.fieldsFit && layout.scrollWidth === width,
        'editor and fields stack without clipping at ' + width + 'px: ' + JSON.stringify(layout));
      await page.locator('input[name=court_file_number]').focus();
      await page.keyboard.press('Tab');
      check(await page.locator('input[name=court_location]').evaluate((input) => input === document.activeElement),
        'Tab reaches the next field at ' + width + 'px');
    }
    check(problems.length === 0, 'no policy or page errors ' + problems.join(' | '));
    check(outside.length === 0, 'no request to another origin ' + outside.join(' '));
  } finally { await browser.close(); }
  process.exit(failed ? 1 : 0);
})().catch((e) => { console.error(String(e).slice(0, 400)); process.exit(1); });
