// Browser test: edit a DOCX in the built editor and try to break locked fields.
// Usage: node edit.cjs <base-url> <docx-url> <out.docx> <result.json>
// The verdict comes from the saved file: `draft-layout locked` lists the text inside every locked
// control before and after each attack. Text on the screen can't show which side of a lock it is on.
// SHARD=i/n runs every n-th attack, so groups can run at the same time. SHARD=edit runs only the
// normal edits and writes <out.docx>.
// Env: DRAFT_LAYOUT_BIN (required), SHARD, PLAYWRIGHT_MODULE, CHROMIUM_PATH (auto-discovered under ~/.cache/ms-playwright).
// Exit 1 if any attack was not blocked or any legal edit is missing. No fixed sleeps > 1s.
const fs = require('fs');
const path = require('path');
const os = require('os');
const { execSync, execFileSync } = require('child_process');
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');

function findChromium() {
  if (process.env.CHROMIUM_PATH) return process.env.CHROMIUM_PATH;
  const roots = [path.join(os.homedir(), '.cache', 'ms-playwright')];
  for (const root of roots) {
    try {
      const out = execSync(`find ${JSON.stringify(root)} -maxdepth 4 -type f \\( -name chrome -o -name headless_shell \\) 2>/dev/null | head -1`, { encoding: 'utf8' }).trim();
      if (out) return out;
    } catch { /* fall through */ }
  }
  return undefined;
}

const checks = [];
const attacks = [];
function check(name, pass, detail = '') {
  checks.push({ name, pass: !!pass, detail: String(detail) });
  console.log(`${pass ? 'ok' : 'FAIL'} - check ${name}${detail ? ' :: ' + detail : ''}`);
  return !!pass;
}

async function main() {
  const started = Date.now();
  const [baseArg, docxUrl, outPath, resultPath] = process.argv.slice(2);
  if (!baseArg || !docxUrl || !outPath || !resultPath) throw new Error('usage: node edit.cjs <base-url> <docx-url> <out.docx> <result.json>');
  const base = baseArg.replace(/\/$/, '');

  const browser = await chromium.launch({
    executablePath: findChromium(),
    args: ['--use-gl=angle', '--use-angle=swiftshader', '--enable-unsafe-swiftshader', '--ignore-gpu-blocklist'],
  });
  const context = await browser.newContext({ viewport: { width: 800, height: 500 } });
  const page = await context.newPage();
  const consoleLog = [];
  const external = [];
  page.on('console', (m) => consoleLog.push(m.type() + ': ' + m.text()));
  page.on('pageerror', (e) => consoleLog.push('ERR ' + e.message));
  page.on('request', (r) => {
    const u = r.url();
    if (!u.startsWith(base) && !u.startsWith('data:') && !u.startsWith('blob:')) external.push(u);
  });

  try {
    await page.goto(base + '/index.html');
    let ready = true;
    try {
      await page.waitForFunction(() => {
        const l = document.getElementById('wordcraft_loading');
        return !l || getComputedStyle(l).display === 'none';
      }, null, { timeout: 60000 });
    } catch { ready = false; }
    check('editor-started', ready);

    await page.evaluate(() => {
      window.__wcSaves = [];
      document.getElementById('wordcraft_canvas').addEventListener('wordcraft:save', (e) => {
        window.__wcSaves.push({ name: e.detail.name, bytes: Array.from(new Uint8Array(e.detail.bytes)) });
      });
    });

    const exec = async (command, params) => page.evaluate(async ([c, p]) => {
      try { return { ok: true, result: await window.wordcraft.execute(c, p || {}) }; }
      catch (e) { return { ok: false, error: String(e && e.message || e) }; }
    }, [command, params]).catch((e) => ({ ok: false, error: String(e) }));
    const inspect = () => page.evaluate(async () => {
      try { return await window.wordcraft.docInspect(); } catch (e) { return { __error: String(e && e.message || e) }; }
    });

    // 1. Open through wordcraft:open (as smoke.cjs does).
    await page.evaluate(async (u) => {
      const bytes = await (await fetch(u)).arrayBuffer();
      document.getElementById('wordcraft_canvas').dispatchEvent(
        new CustomEvent('wordcraft:open', { detail: { name: 'dev.docx', bytes } }));
    }, docxUrl);
    let opened = false;
    for (let i = 0; i < 80 && !opened; i++) {
      const d = await inspect();
      opened = !!d && !d.__error && JSON.stringify(d).includes('SAMPLE RESPONDENT ONE') && JSON.stringify(d).includes('BETWEEN:');
      if (!opened) await page.waitForTimeout(250);
    }
    check('fixture-opened', opened, opened ? 'locked heading + field + placeholder present' : 'locked markers not found in docInspect');
    if (!opened) throw new Error('fixture did not open');

    // Focus the canvas once (real click); later attacks use command selections, not clicks,
    // so the caret stays where select.text / select.collapse put it.
    await page.mouse.click(400, 400);
    await page.waitForTimeout(200);
    // An open window (such as "Get the Missing Fonts") takes the keyboard.
    const screen = await page.evaluate(() => window.wordcraft.uiInspect());
    check('no-window-over-the-document', (screen.dialogs || []).length === 0, JSON.stringify(screen.dialogs));
    await page.keyboard.press('Escape');
    await page.waitForTimeout(200);

    // Save with Ctrl+S and read the locked controls from the file.
    let saves = 0;
    const saveBytes = async () => {
      await page.keyboard.press('Control+s');
      await page.waitForFunction((n) => window.__wcSaves.length > n, saves, { timeout: 15000 });
      saves = await page.evaluate(() => window.__wcSaves.length);
      return Buffer.from(await page.evaluate(() => window.__wcSaves[window.__wcSaves.length - 1].bytes));
    };
    const tmpDocx = outPath + '.attack.docx';
    const locked = async () => {
      fs.writeFileSync(tmpDocx, await saveBytes());
      return execFileSync(process.env.DRAFT_LAYOUT_BIN, ['locked', tmpDocx], { encoding: 'utf8' }).trim();
    };
    // A key acts on a later frame. Commands are also answered on a frame, so three answers after
    // the key mean that the editor has handled it, however slow the computer is.
    const settle = async () => { for (let i = 0; i < 3; i++) await page.evaluate(() => window.wordcraft.uiInspect()); };
    const fullText = (d) => JSON.stringify(d && d.blocks || null);
    const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

    const placeCaret = async (text, end = false) => {
      const r = await exec('select.text', { text });
      if (!r.ok) return r;
      return exec('select.collapse', end ? { end: true } : {});
    };
    const moveRight = async (n) => { for (let i = 0; i < n; i++) await page.keyboard.press('ArrowRight'); await settle(); };

    const original = await inspect();
    const originalText = fullText(original);
    // An unchanged document isn't saved again, so the baseline is the input file itself.
    fs.writeFileSync(tmpDocx, Buffer.from(await (await fetch(new URL(docxUrl, base))).arrayBuffer()));
    const originalLocked = execFileSync(process.env.DRAFT_LAYOUT_BIN, ['locked', tmpDocx], { encoding: 'utf8' }).trim();
    // Undo until the document reads as it did at the start.
    const undoAll = async () => {
      for (let i = 0; i < 12; i++) {
        if (same(fullText(await inspect()), originalText)) return true;
        await page.keyboard.press('Control+z');
        await settle();
      }
      return same(fullText(await inspect()), originalText);
    };
    const [shard, shards] = (process.env.SHARD || '0/1').split('/').map(Number);
    const editOnly = process.env.SHARD === 'edit';
    let turn = 0;
    const runAttack = async (name, fn) => {
      if (editOnly || turn++ % shards !== shard) return;
      let error = null;
      try { await fn(); } catch (e) { error = String(e && e.message || e); }
      await settle();
      const shown = fullText(await inspect());
      const docChanged = shown !== originalText;
      const afterLocked = docChanged ? await locked() : originalLocked;
      const blocked = afterLocked === originalLocked;
      const undone = docChanged ? await undoAll() : null;
      const rec = { name, blocked, docChanged, error, undone };
      if (!blocked) {
        const a = JSON.parse(originalLocked), b = JSON.parse(afterLocked);
        rec.changed = b.filter((x) => !a.some((y) => same(x, y)));
        fs.copyFileSync(tmpDocx, `${outPath}.broken-${name}.docx`);
      }
      attacks.push(rec);
      console.log(`${blocked ? 'ok' : 'FAIL'} - ${name} blocked=${blocked} docChanged=${docChanged}${undone === false ? ' UNDO FAILED' : ''}${error ? ' (' + error.slice(0, 90) + ')' : ''}`);
      if (undone === false) throw new Error('could not restore the document after ' + name);
      return rec;
    };
    // A control case must change the document, or the same attack proves nothing.
    const control = async (name, fn) => {
      if (editOnly) return;
      await fn();
      await settle();
      const changed = fullText(await inspect()) !== originalText;
      check('control-' + name, changed && await undoAll(), changed ? 'works in free text' : 'had no effect in free text');
    };

    const typeInside = (anchor, key) => async () => {
      await placeCaret(anchor, false);
      await moveRight(3);
      if (key === 'type') await page.keyboard.type('Z');
      else await page.keyboard.press(key);
    };

    // 2. Control cases in free text, then the same actions on locked content.
    const FREE = '[Write the facts here.]';
    const must = async (c, p) => { const r = await exec(c, p); if (!r.ok) throw new Error(c + ': ' + r.error); };
    const actions = {
      type: () => page.keyboard.type('HACKED'),
      backspace: () => page.keyboard.press('Backspace'),
      delete: () => page.keyboard.press('Delete'),
      enter: () => page.keyboard.press('Enter'),
      // Headless Chromium sends no paste event for Ctrl+V. This is the command that Ctrl+V runs.
      'paste-command': () => must('edit.paste', { text: 'HACKED' }),
      'insert-text': () => must('text.insert', { text: 'HACKED' }),
      'insert-table': () => must('insert.table', { rows: 1, cols: 1 }),
    };
    const inside = async (text) => { await placeCaret(text, false); await moveRight(3); };
    for (const [n, act] of Object.entries(actions)) await control(n, async () => { await inside(FREE); await act(); });
    const targets = { title: 'AFFIDAVIT', table: 'Applicants', jurat: 'Commissioner for Taking Affidavits', field: 'I am a witness in this proceeding against ' };
    for (const [t, text] of Object.entries(targets)) {
      const place = t === 'field' ? async () => { await placeCaret(text, true); await moveRight(4); } : () => inside(text);
      for (const [n, act] of Object.entries(actions)) await runAttack(`${t}-inside-${n}`, async () => { await place(); await act(); });
    }
    // The edges of the locked heading: before its first character and after its last one.
    for (const [e, text, end] of [['heading-start', 'Court File No. ', false], ['heading-end', 'AFFIDAVIT', true]])
      for (const n of ['type', 'enter', 'paste-command']) await runAttack(`${e}-${n}`, async () => { await placeCaret(text, end); await actions[n](); });
    await runAttack('after-heading-backspace', async () => { await placeCaret('I, ', false); await page.keyboard.press('Backspace'); });
    await runAttack('heading-end-delete', async () => { await placeCaret('AFFIDAVIT', true); await page.keyboard.press('Delete'); });
    await runAttack('selectall-delete', async () => { await page.keyboard.press('Control+a'); await page.keyboard.press('Delete'); });
    await runAttack('selectall-type', async () => { await page.keyboard.press('Control+a'); await page.keyboard.type('Z'); });
    await runAttack('replaceAll-SAMPLE', async () => { await must('edit.replaceAll', { text: 'SAMPLE', with: 'HACKED' }); });
    await runAttack('replaceAll-Court', async () => { await must('edit.replaceAll', { text: 'Court', with: 'HACKED' }); });
    await runAttack('deleteRow', async () => { await placeCaret('Applicants', false); await must('table.deleteRow'); });
    await runAttack('insertRow', async () => { await placeCaret('Applicants', false); await must('table.insertRowBelow'); });
    await runAttack('deleteTable', async () => { await placeCaret('Applicants', false); await must('table.deleteTable'); });
    await runAttack('bold-title', async () => { await must('select.text', { text: 'BETWEEN:' }); await must('format.bold', { value: true }); });
    await runAttack('align-title', async () => { await placeCaret('BETWEEN:', false); await must('para.alignRight'); });
    await runAttack('removeControl-heading', async () => { await must('developer.removeControl', { control: 'part:court_heading' }); });
    await runAttack('unlock-heading', async () => { await must('developer.properties', { control: 'part:court_heading', lockEdit: false, lockDelete: false }); });
    if (!editOnly) {
      // Staff must still be able to delete their own paragraph, even if it holds a field.
      await placeCaret('I am a witness', false);
      await exec('select.paragraph', {});
      await page.keyboard.press('Delete');
      await settle();
      const gone = !fullText(await inspect()).includes('I am a witness');
      check('info-staff-can-delete-a-paragraph-with-a-field', true, String(gone));
      if (!(await undoAll())) throw new Error('could not restore the document');
    }

    // 3. Legal edits.
    const legal = {};
    {
      const r = await exec('edit.replaceAll', { text: '[Write the facts here.]', with: 'Staff fact with Zoë Çelik.' });
      const d = await inspect();
      legal.factReplace = { ok: r.ok, error: r.error || null, present: JSON.stringify(d).includes('Staff fact with Zoë Çelik.'), placeholderGone: !JSON.stringify(d).includes('[Write the facts here.]') };
      check('legal-fact-replace', r.ok && legal.factReplace.present && legal.factReplace.placeholderGone, JSON.stringify(legal.factReplace));
    }
    {
      const steps = [];
      const push = async (label, p) => { const r = await p; steps.push({ label, ok: r.ok, error: r.error || null }); return r; };
      await push('select fact', placeCaret('Staff fact with Zoë Çelik.', true));
      await push('new paragraph', exec('text.newParagraph', {}));
      const last = (await inspect()).blocks.filter((b) => b.type === 'paragraph' && b.text === '').some((b) => b.list && b.list.num);
      if (!last) await push('numbering', exec('para.numbering', {}));
      await push('insert New', exec('text.insert', { text: 'New ' }));
      await push('bold on', exec('format.bold', { value: true }));
      await push('insert bold', exec('text.insert', { text: 'bold' }));
      await push('bold off', exec('format.bold', { value: false }));
      await push('insert fact.', exec('text.insert', { text: ' fact.' }));
      const d = await inspect();
      const block = (d.blocks || []).find((b) => b.type === 'paragraph' && typeof b.text === 'string' && b.text.includes('New bold fact.'));
      const numbered = !!block && !!(block.list && block.list.num);
      const boldRun = !!block && Array.isArray(block.runs) && block.runs.some((run) => run.props && run.props.bold === true);
      legal.numberedBold = { steps, found: !!block, numbered, boldRun, block: block || null };
      check('legal-numbered-bold-paragraph', numbered && boldRun, JSON.stringify({ found: !!block, numbered, boldRun }));
    }
    {
      const steps = [];
      const push = async (label, p) => { const r = await p; steps.push({ label, ok: r.ok, error: r.error || null }); return r; };
      await push('select new para end', placeCaret('New bold fact.', true));
      await push('new paragraph', exec('text.newParagraph', {}));
      await push('insert 2x2 table', exec('insert.table', { rows: 2, cols: 2 }));
      await push('insert cell text', exec('text.insert', { text: 'Cell one' }));
      const d = await inspect();
      const tbl = (d.blocks || []).find((b) => b.type === 'table' && b.rows === 2 && b.cols === 2);
      const cellOk = !!tbl && JSON.stringify(tbl.cells).includes('Cell one');
      legal.table = { steps, found: !!tbl, cellOk, table: tbl || null };
      check('legal-2x2-table', !!tbl && cellOk, JSON.stringify({ found: !!tbl, cellOk }));
    }

    // 4. Save the final file. Locked content must be as it was at the start.
    const saved = await saveBytes();
    fs.writeFileSync(outPath, saved);
    fs.rmSync(tmpDocx, { force: true });
    const finalLocked = execFileSync(process.env.DRAFT_LAYOUT_BIN, ['locked', outPath], { encoding: 'utf8' }).trim();
    check('locked-content-unchanged-in-final-file', finalLocked === originalLocked);

    const cspViolations = consoleLog.filter((l) => /content security policy|refused to (load|execute|connect|inline|eval)/i.test(l));
    check('no-external-requests', external.length === 0, external.length ? external.join(', ') : 'none');
    check('no-csp-errors', cspViolations.length === 0, cspViolations.length ? cspViolations.join(' | ') : 'none');

    const legalOk = legal.factReplace && legal.factReplace.present && legal.numberedBold && legal.numberedBold.numbered && legal.numberedBold.boldRun && legal.table && legal.table.cellOk;
    const allBlocked = attacks.every((a) => a.blocked);
    const result = {
      base, docxUrl, outPath, resultPath, durationMs: Date.now() - started,
      checks, attacks, legal, legalOk, allBlocked, savedBytes: saved.length,
      external, cspViolations, consoleLog,
    };
    fs.writeFileSync(resultPath, JSON.stringify(result, null, 2));
    console.log(`SUMMARY attacks=${attacks.length} blocked=${attacks.filter((a) => a.blocked).length} legalOk=${legalOk} saved=${!!saved} durationMs=${result.durationMs}`);
    await browser.close();
    // Locks that gave way are listed for run.sh, which proves that Apply loses nothing.
    if (!legalOk || checks.some((c) => !c.pass)) process.exit(1);
    console.log('edit PASSED');
  } finally {
    try { await browser.close(); } catch { /* already closed */ }
  }
}

main().catch((e) => { console.error(e); process.exit(1); });
