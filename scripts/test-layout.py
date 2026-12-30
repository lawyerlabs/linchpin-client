"""Exercise the synthetic catalogue layout using Blood Browser."""
import argparse
import json
import subprocess

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--blood", default="blood-browser")
parser.add_argument("--origin", default="http://127.0.0.1:4173")
args = parser.parse_args()

layout = """(async () => {
  const select = document.querySelector('#client');
  const client = document.querySelector('[role=combobox]');
  const date = document.querySelector('input[type=date]');
  const reference = document.querySelector('#reference');
  const row = client.closest(".field-row").getBoundingClientRect();
  const controls = [client, document.querySelector('#matter'), reference, date, document.querySelector('#due-date')]
    .map(el => el.hidden ? el.previousElementSibling : el);
  const boxes = controls.map(el => el.getBoundingClientRect());
  const overlap = (a,b) => Math.min(a.right,b.right) - Math.max(a.left,b.left) > 1 &&
                           Math.min(a.bottom,b.bottom) - Math.max(a.top,b.top) > 1;
  function type(value) {
    client.value = value;
    client.dispatchEvent(new Event("input", {bubbles:true}));
  }
  function press(key) { client.dispatchEvent(new KeyboardEvent("keydown", {key})); }
  client.click();
  const list = document.getElementById(client.getAttribute("aria-controls"));
  list.children[2].click();
  const pointer = select.value === "harbor-pine-north" && list.hidden;
  type("harbor");
  const filtered = document.querySelectorAll("[role=option]").length === 2;
  press("ArrowDown"); press("ArrowDown"); press("Enter");
  const chosen = new FormData(select.form).get("client") === "harbor-pine-south" && client.checkValidity();
  type("unknown");
  const cleared = !client.checkValidity() && !select.value;
  type("pine"); press("Escape");
  const details = document.querySelector("[data-choices]");
  details.open = true;
  const filter = details.querySelector("input[type=search]");
  filter.value = "edit";
  filter.dispatchEvent(new Event("input"));
  const rows = details.querySelectorAll("p:not([hidden])");
  rows[0].querySelector("input").click();
  const one = document.querySelector('#matter');
  const matter = one.previousElementSibling;
  matter.value = 'lease';
  matter.dispatchEvent(new Event('input'));
  matter.dispatchEvent(new KeyboardEvent('keydown', {key:'ArrowDown'}));
  matter.dispatchEvent(new KeyboardEvent('keydown', {key:'Enter'}));
  const single = one.value === 'm42';
  matter.value = '';
  matter.dispatchEvent(new Event('input'));
  const roles = new FormData(details.closest("form")).getAll("role");
  document.querySelector('[data-selections] [aria-label="Remove Read"]').click();
  const removed = !document.querySelector('[value=read]').checked;
  const retained = rows.length === 1 && roles.join() === "read,edit" && details.querySelector("[data-count]").textContent === "1";
  const chips = details.previousElementSibling;
  filter.value = "";
  filter.dispatchEvent(new Event("input"));
  for (const box of [...details.querySelectorAll('[type=checkbox]')].slice(2,6)) box.click();
  details.open = false;
  await new Promise(resolve => details.addEventListener('toggle', resolve, {once:true}));
  const more = chips.lastElementChild;
  const compact = chips.childElementCount === 4 && more.textContent === '+2 more';
  more.click();
  await new Promise(resolve => details.addEventListener('toggle', resolve, {once:true}));
  const review = chips.childElementCount === 5 && document.activeElement === details.querySelector('summary');
  chips.children[2].focus();
  document.activeElement.click();
  const next = document.activeElement.getAttribute('aria-label') === 'Remove Publish' &&
    new FormData(details.closest('form')).getAll('role').join() === 'edit,approve,publish,export';
  chips.lastElementChild.click();
  const previous = document.activeElement.getAttribute('aria-label') === 'Remove Publish';
  for (let i = 0; i < 3; i++) chips.lastElementChild.click();
  const empty = chips.hidden && document.activeElement === details.querySelector('summary');
  return {
    compact, review, next, previous, empty,
    single, removed, clearedOptional: !one.value && matter.checkValidity(),
    summaryFits: innerWidth < 900 || details.querySelector("summary span").offsetHeight < 32,
    retained,
    pointer, filtered, chosen, cleared, closed: client.getAttribute("aria-expanded") === "false",
    contained: boxes.every(b => b.left >= row.left - 1 && b.right <= row.right + 1),
    separate: boxes.every((a,i) => boxes.slice(i+1).every(b => !overlap(a,b))),
    aligned: row.width < 1040 || (boxes.every(b => Math.abs(b.top - boxes[0].top) < 2) && boxes[3].width < boxes[0].width),
    paired: row.width < 336 || boxes[3].top === boxes[4].top,
    labelled: controls.every(el => el.labels.length),
    options: select.options.length >= 8,
    fits: document.documentElement.scrollWidth <= innerWidth + 1,
  };
})()"""
for scheme in ("light", "dark"):
    for width in (390, 900, 1440):
        url = f"{args.origin}/view/{scheme}/layout"
        output = subprocess.check_output([args.blood, "eval", "--width", str(width), url, "--script", layout])
        checks = json.loads(output)
        if not checks or not all(checks.values()):
            raise SystemExit(f"{scheme} {width}px: {checks}")
        print(f"{scheme} {width}px passed")

actions = """(() => {
  const overflow = document.querySelector('[data-overflow]');
  const summary = overflow.querySelector('summary');
  summary.click();
  const open = overflow.open;
  overflow.querySelector('a').dispatchEvent(new KeyboardEvent('keydown', {key:'Escape', bubbles:true}));
  const centred = el => getComputedStyle(el).textAlign === 'center';
  const scroll = document.querySelector('.data-scroll');
  const heading = scroll.querySelector('thead th');
  const identifier = scroll.querySelector('tbody th');
  const before = heading.getBoundingClientRect();
  const left = identifier.getBoundingClientRect().left;
  scroll.scrollTo(scroll.scrollWidth, scroll.scrollHeight);
  const after = heading.getBoundingClientRect();
  return {
    pinned: Math.abs(after.top - before.top) < 1 && Math.abs(identifier.getBoundingClientRect().left - left) < 1,
    scrolled: innerWidth > 390 || (scroll.scrollLeft > 0 && scroll.scrollTop > 0),
    menu: open && !overflow.open && document.activeElement === summary,
    limit: overflow.parentNode.querySelectorAll(':scope > .row-action').length === 3,
    headers: [...document.querySelectorAll('.data-table thead th,.list-table thead th')].every(centred),
    values: [...document.querySelectorAll('.data-table td.data-number')].every(el => getComputedStyle(el).textAlign === 'end'),
    labelled: [...overflow.parentNode.querySelectorAll('.row-action')].every(el => el.title && el.getAttribute('aria-label')),
    fits: document.documentElement.scrollWidth <= innerWidth + 1,
  };
})()"""
for scheme in ("light", "dark"):
    for width in (390, 900, 1440):
        url = f"{args.origin}/view/{scheme}/parts"
        checks = json.loads(subprocess.check_output([args.blood, "eval", "--width", str(width), url, "--script", actions]))
        if not checks or not all(checks.values()):
            raise SystemExit(f"actions {scheme} {width}px: {checks}")
        print(f"actions {scheme} {width}px passed")

panels = """(async () => {
  const panel = document.querySelector('#tool-record');
  const button = document.querySelector('.tool-strip [aria-controls=tool-record]');
  const handle = panel.querySelector('[data-panel-resize]');
  const expand = panel.querySelector('[data-panel-expand]');
  const main = document.querySelector('main');
  const message = document.querySelector('#sign-pkg-message');
  message.value = 'Unsent signing instructions';
  message.dispatchEvent(new Event('input', {bubbles:true}));
  const original = main.offsetWidth;
  button.click();
  const before = panel.offsetWidth;
  handle.focus();
  handle.dispatchEvent(new KeyboardEvent('keydown', {key:'ArrowRight'}));
  const resized = panel.offsetWidth;
  expand.click();
  const expanded = panel.offsetWidth;
  expand.click();
  const restored = panel.offsetWidth;
  button.click();
  const closed = panel.hidden && main.offsetWidth === original;
  const research = document.querySelector('#tool-research');
  const search = document.querySelector('.tool-strip [aria-controls=tool-research]');
  button.click();
  for (let i = 0; i < 3; i++) {
    search.click();
    if (!panel.hidden || research.hidden) return {exclusive:false};
    button.click();
    if (panel.hidden || !research.hidden) return {exclusive:false};
  }
  const frame = document.createElement('iframe');
  frame.width = '1440';
  frame.src = location.href;
  await new Promise(resolve => { frame.onload = resolve; document.body.append(frame); });
  const doc = frame.contentDocument;
  const reopen = id => {
    doc.querySelector('.tool-strip [aria-controls=' + id + ']').click();
    return doc.getElementById(id).offsetWidth;
  };
  const remembered = reopen('tool-record') === resized && reopen('tool-research') === 480;
  frame.remove();
  return {
    closed,
    remembered: innerWidth <= 700 || remembered,
    draft: document.querySelector('#sign-pkg-message').value === 'Unsent signing instructions',
    resized: innerWidth <= 700 ? !handle.offsetWidth : resized === before - 24 && expanded > resized,
    restored: restored === resized && panel.offsetWidth === resized,
    rail: innerWidth <= 700 || panel.getBoundingClientRect().right <= button.closest('.tool-strip').getBoundingClientRect().left + 1,
    fits: document.documentElement.scrollWidth <= innerWidth + 1,
  };
})()"""
for width in (390, 900, 1101, 1440):
    url = f"{args.origin}/view/light/sign"
    checks = json.loads(subprocess.check_output([args.blood, "eval", "--width", str(width), url, "--script", panels]))
    if not checks or not all(checks.values()):
        raise SystemExit(f"panels {width}px: {checks}")
    print(f"panels {width}px passed")

record = """(async () => {
  const panel = document.querySelector('#tool-record');
  const stop = panel.querySelector('[data-stop]');
  const trigger = document.querySelector('[aria-label="Record quick controls"]');
  const mobile = innerWidth <= 700;
  const idle = trigger.hidden && !document.querySelector('.activity-overlay').offsetHeight;
  const record = document.querySelector('.tool-strip [aria-controls=tool-record]');
  record.querySelector('span').textContent = 'Recording 04:21';
  record.dataset.recording = '';
  record.dataset.started = '2026-01-04T15:15:00Z';
  document.body.dataset.captureBusy = 'true';
  stop.hidden = stop.disabled = false;
  let count = 0;
  stop.onclick = () => count++;
  const wait = () => new Promise(resolve => setTimeout(resolve, 50));
  await wait();
  trigger.click();
  await wait();
  const pop = document.querySelector('.activity-controls:popover-open');
  const actions = pop.querySelectorAll('.soft-button');
  const box = trigger.getBoundingClientRect();
  const menu = pop.getBoundingClientRect();
  const anchored = !mobile || (box.height >= 44 && box.top < 20 && box.right >= innerWidth - 20 &&
    trigger.textContent === '04:21' && trigger.querySelector('svg') && !trigger.textContent.includes('Started') && menu.top >= box.bottom && menu.right <= innerWidth);
  actions[0].click();
  const focus = document.activeElement === trigger;
  delete document.body.dataset.captureBusy;
  await wait();
  const metadata = pop.textContent.includes('Recording 04:21') && pop.textContent.includes('Started ');
  return {idle, anchored, metadata, focus, exclusive:actions.length === 1, stopped:count === 1, independent:panel.hidden,
          cleared:trigger.hidden && !document.querySelector('.activity-overlay').offsetHeight};
})()"""
for width in (390, 1440):
    checks = json.loads(subprocess.check_output([args.blood, "eval", "--width", str(width), args.origin + "/view/light/sign", "--script", record]))
    if not checks or not all(checks.values()):
        raise SystemExit(f"record controls {width}px: {checks}")
    print(f"record controls {width}px passed")

# Exercise native forms before and after enhancement, including disallowed background POST routes.
requests = r"""(async () => {
  const frame = document.createElement('iframe');
  frame.src = '/app/shell.css';
  await new Promise(resolve => { frame.onload = resolve; document.body.append(frame); });
  const doc = frame.contentDocument;
  const base = '/app/finance/c/' + 'a'.repeat(32);
  const allowed = base + '/invoices/new';
  const sent = [];
  frame.contentWindow.fetch = async (url, options) => {
    sent.push([new URL(url).pathname, options.body.get('test')]);
    throw Error('offline');
  };
  const forms = [allowed, '/app/plugins/run', base + '/invoices/1/issue', base + '/payments/new',
    base + '/banking/lines/1/post', base + '/banking/lines/1/pay', base + '/banking/lines/1/transfer',
    '/app/record/start', '/app/share/send', 'https://example.invalid' + allowed];
  for (const [index, path] of forms.entries()) {
    const form = doc.createElement('form');
    form.action = new URL(path, location.href);
    form.method = 'post';
    form.dataset.autosave = '';
    form.dataset.guard = '';
    form.innerHTML = '<input name="key" value="test"><input name="draft_scope" value="test"><input name="revision"><input name="test">';
    form.elements.test.value = String(index);
    doc.body.append(form);
  }
  const sizes = [1, 7, 8, 100];
  for (const size of sizes) {
    const select = doc.createElement('select');
    select.dataset.combobox = '';
    select.name = 'entity' + size;
    select.add(new frame.contentWindow.Option('Choose', '', true, true));
    for (let i = 0; i < size; i++) select.add(new frame.contentWindow.Option('Same name · office ' + i, 'id-' + i));
    doc.forms[1].append(select);
  }
  const script = doc.createElement('script');
  script.src = location.origin + '/app/shell.js';
  await new Promise((resolve, reject) => {
    script.onload = resolve;
    script.onerror = reject;
    doc.body.append(script);
  });
  const choices = doc.forms[1];
  for (const size of sizes) {
    const select = choices.elements['entity' + size];
    const input = select.previousElementSibling;
    const list = doc.getElementById(input.getAttribute('aria-controls'));
    const press = key => input.dispatchEvent(new frame.contentWindow.KeyboardEvent('keydown', {key}));
    const type = value => { input.value = value; input.dispatchEvent(new frame.contentWindow.Event('input')); };
    type('missing');
    if (!list.hidden || input.checkValidity()) return {noMatches:false};
    type('office ' + (size - 1));
    press('ArrowDown');
    press('Enter');
    if (new frame.contentWindow.FormData(choices).get(select.name) !== 'id-' + (size - 1)) return {id:false};
    type('office 0');
    press('ArrowDown');
    select.options[1].disabled = true;
    press('Enter');
    if (select.value || input.checkValidity()) return {revocation:false};
  }
  choices.reset();
  await new Promise(resolve => setTimeout(resolve, 30));
  const reset = sizes.every(size => {
    const input = choices.elements['entity' + size].previousElementSibling;
    return !input.value && input.checkValidity();
  });
  for (const form of doc.forms) form.elements.test.dispatchEvent(new Event('input', {bubbles:true}));
  await new Promise(resolve => setTimeout(resolve, 1500));
  const form = doc.forms[0];
  for (const other of Array.from(doc.forms).slice(1)) other.reset();
  const retry = form.querySelector('button');
  const status = form.querySelector('[role=status]');
  const guarded = () => {
    const event = new frame.contentWindow.Event('beforeunload', {cancelable:true});
    frame.contentWindow.dispatchEvent(event);
    return event.defaultPrevented;
  };
  const onlyDraft = sent.length === 1 && sent[0][0] === allowed && sent[0][1] === '0';
  const offline = guarded() && !retry.hidden && status.textContent.startsWith('Unable to save');
  const wait = () => new Promise(resolve => setTimeout(resolve, 60));
  frame.contentWindow.fetch = async () => new Response('', {status:403});
  retry.click();
  await wait();
  const denied = guarded() && status.textContent.includes('account') && !retry.hidden;
  frame.contentWindow.fetch = async () => new Response('<main><h1>Request refused</h1><p>Draft changed elsewhere.</p></main>', {status:422});
  retry.click();
  await wait();
  const conflict = guarded() && status.textContent.includes('Draft changed elsewhere.') &&
    form.elements.test.value === '0' && !form.elements.revision.value && !retry.hidden;
  const posts = [];
  let answer;
  frame.contentWindow.fetch = (url, options) => new Promise(resolve => {
    posts.push([new URL(url).pathname, options.body.toString()]);
    answer = resolve;
  });
  const edit = base + '/invoices/42/edit';
  const receipt = rev => new Response('<output data-saved="' + rev + '" data-edit="' + edit +
    '"></output><input name="key" value="next-' + rev + '">');
  retry.click();
  const submit = () => form.dispatchEvent(new frame.contentWindow.Event('submit', {cancelable:true, bubbles:true}));
  const blocked = !submit() && !submit() && posts.length === 1;
  answer(new Response('', {status:401}));
  await wait();
  const signedOut = guarded() && status.textContent.includes('account') && !retry.hidden;
  form.elements.test.value = 'newer';
  form.elements.test.dispatchEvent(new frame.contentWindow.Event('input', {bubbles:true}));
  retry.click();
  const replay = posts.length === 2 && posts[1][1] === posts[0][1];
  answer(receipt('one'));
  await wait();
  const newerPending = guarded() && status.textContent !== 'Saved';
  await new Promise(resolve => setTimeout(resolve, 1400));
  const latest = new URLSearchParams(posts.at(-1)[1]);
  const rebased = posts.length === 3 && posts[2][0] === edit && latest.get('revision') === 'one' &&
    latest.get('key') === 'next-one' && latest.get('test') === 'newer';
  answer(receipt('two'));
  await wait();
  const saved = !guarded() && status.textContent === 'Saved' && form.elements.revision.value === 'two';
  const payment = doc.forms[3];
  delete payment.dataset.autosave;
  payment.dataset.confirm = 'Record this payment now?';
  payment.elements.test.dispatchEvent(new Event('input', {bubbles:true}));
  let prompts = 0;
  frame.contentWindow.confirm = message => ++prompts === 2 && message === payment.dataset.confirm;
  const pay = () => payment.dispatchEvent(new frame.contentWindow.Event('submit', {cancelable:true, bubbles:true}));
  const cancelled = !pay() && guarded();
  const confirmedOnce = pay() && !guarded() && !pay() && prompts === 2;
  return {reset, onlyDraft, offline, denied, conflict, blocked, signedOut, replay, newerPending, rebased, saved,
    cancelled, confirmedOnce};
})()"""
checks = json.loads(subprocess.check_output([args.blood, "eval", args.origin + "/view/light/layout", "--script", requests]))
if not checks or not all(checks.values()):
    raise SystemExit(f"entity choices and background requests: {checks}")
print("entity choices and background requests passed")

# Navigate with a changed server grant. Retain an allowed open panel but drop
# its entry, quick controls and editor when the next shell revokes access.
grants = """(async () => {
  const html = await (await fetch(location.href)).text();
  const view = new DOMParser().parseFromString(html, 'text/html');
  const granted = view.documentElement.outerHTML;
  view.querySelector('.strip-phone-tool').remove();
  view.getElementById('tool-record').remove();
  let permitted = true;
  window.fetch = async (_, options) => options?.headers?.['X-Linchpin-Navigation'] !== '1' ? new Response('') :
    new Response(permitted ? granted : view.documentElement.outerHTML,
    {headers:{'X-Linchpin-Session-Tag':'catalog'}});
  const go = async path => {
    document.querySelector('.app-rail a[href="' + path + '"]').click();
    for (let n = 0; n < 30 && location.pathname !== path; n++)
      await new Promise(resolve => setTimeout(resolve, 20));
    if (location.pathname !== path) throw Error('navigation failed ' + path);
  };
  const entry = '.tool-strip [aria-controls=tool-record]';
  const panel = document.getElementById('tool-record');
  document.querySelector(entry).click();
  await go('/app/search');
  const kept = panel.isConnected && panel.hidden === (innerWidth <= 700);
  permitted = false;
  await go('/app/settings');
  const removed = !panel.isConnected && !document.querySelector(entry) &&
    !document.querySelector('.activity-button[data-record]') && !document.querySelector('main').inert;
  permitted = true;
  await go('/app/search');
  const button = document.querySelector(entry);
  button?.click();
  const restored = document.querySelectorAll(entry).length === 1 &&
    document.querySelectorAll('.activity-button[data-record]').length === 1 &&
    document.getElementById('tool-record')?.hidden === false;
  return {kept, removed, restored};
})()"""
for width in (390, 1440):
    checks = json.loads(subprocess.check_output([args.blood, "eval", "--width", str(width), args.origin + "/view/light/sign", "--script", grants]))
    if not checks or not all(checks.values()):
        raise SystemExit(f"tool grants {width}px: {checks}")
    print(f"tool grants {width}px passed")

# Synthetic Register responses exercise the host's selection boundary. The
# Finance and Time service suites cover actual grants and duplicate checks.
creation = """(async () => {
  const frame = document.createElement('iframe');
  frame.src = '/app/shell.css';
  await new Promise(resolve => { frame.onload = resolve; document.body.append(frame); });
  const doc = frame.contentDocument;
  frame.width = '390';
  const style = doc.createElement('link');
  style.rel = 'stylesheet';
  style.href = '/view/light/shell.css';
  await new Promise((resolve, reject) => { style.onload = resolve; style.onerror = reject; doc.head.append(style); });
  const company = 'a'.repeat(32);
  const base = '/app/finance/c/' + company + '/';
  const time = '/app/time/' + company;
  const matter = FIELD === 'matter';
  const path = base + (matter ? 'matters' : 'contacts') + '/new';
  const form = doc.createElement('form');
  form.method = 'post';
  form.action = matter ? time + '/entries' : base + 'invoices/new';
  form.dataset.register = base;
  form.dataset.refresh = matter ? time + '?new=1' : base + 'invoices/new';
  const viewer = matter ? 'data-time-viewer' : 'data-viewer';
  form.setAttribute(viewer, 'original');
  form.innerHTML = '<select name="' + FIELD + '" data-combobox><option value="">Choose</option></select>';
  doc.body.append(form);
  const select = form.querySelector('select');
  const script = doc.createElement('script');
  script.src = location.origin + '/app/shell.js';
  await new Promise(resolve => { script.onload = resolve; script.onerror = resolve; doc.body.append(script); });
  const input = select.previousElementSibling;
  const wait = () => new Promise(resolve => setTimeout(resolve, 40));
  const create = () => form.querySelector('button');
  let mode = 'denied', posts = 0;
  frame.contentWindow.fetch = async (url, options) => {
    if (mode === 'denied') throw Error();
    const post = options.method === 'POST';
    let html = '<form action="' + path + '" data-register-editor="original"><input name="key" value="same">' +
      (matter ? '<input name="title"><select name="client"><option value="a">Client</option></select><p><input name="restricted"></p>'
              : '<input name="name"><input name="client" type="checkbox" checked>') + '</form>';
    if (post) {
      posts++;
      if (options.body.get('key') !== 'same' || options.body.get('editor_scope') !== 'original') throw Error();
      if (mode === 'duplicate') html += '<p class="error">Already exists</p>';
      else url = path.replace(/new$/, 'abcd?done=1');
    } else if (url === form.dataset.refresh) {
      const scope = mode === 'switched' ? 'other' : 'original';
      html = '<form ' + viewer + '="' + scope + '"><select name="' + FIELD + '"><option value="abcd">Created</option></select></form>';
    }
    return {ok:true, url:new URL(url, location.href).href, text:async () => html};
  };
  input.focus();
  await wait();
  const denied = !create();
  input.blur();
  mode = 'allowed';
  input.focus();
  input.value = 'Example';
  input.dispatchEvent(new frame.contentWindow.Event('input'));
  await wait();
  const dialog = () => doc.querySelector('dialog[open]');
  const open = async () => { create().click(); await wait(); };
  const save = async () => { dialog().querySelector('form').requestSubmit(); await wait(); };
  await open();
  const phoneWidth = dialog().offsetWidth === frame.contentWindow.innerWidth;
  dialog().close();
  await wait();
  const cancel = doc.activeElement === input && input.value === 'Example' && !select.value;
  await open();
  mode = 'duplicate';
  await save();
  const duplicate = dialog().querySelector('[role=alert]').textContent === 'Already exists' && !select.value;
  mode = 'switched';
  await save();
  const refused = dialog()?.querySelector('[role=alert]').textContent.includes('unavailable') && !select.value;
  dialog().close();
  await wait();
  mode = 'allowed';
  await open();
  await save();
  const selected = !dialog() && select.value === 'abcd' && input.value === 'Created' && doc.activeElement === input;
  return {phoneWidth, denied, cancel, duplicate, refused, selected, posts:posts === 3};
})()"""
for field in ("contact", "matter"):
    checks = json.loads(subprocess.check_output([args.blood, "eval", args.origin + "/view/light/layout", "--script", creation.replace("FIELD", json.dumps(field))]))
    if not checks or not all(checks.values()):
        raise SystemExit(f"Register {field}: {checks}")
    print(f"Register {field} passed")

# A late list response must never restore the previous viewer's filters.
lists = """(async () => {
  const frame = document.createElement('iframe');
  frame.src = '/app/shell.css';
  await new Promise(resolve => { frame.onload = resolve; document.body.append(frame); });
  const doc = frame.contentDocument;
  const url = '/app/finance/c/' + 'a'.repeat(32) + '/invoices';
  doc.body.innerHTML = '<div class="product-preview"><div class="product-taskbar"><h1>Invoices</h1></div>' +
    '<form method="post" action="' + url + '" data-list-scope="original"><label>Find<input name="q"></label>' +
    '<select name="party"><option value="">All</option><option value="p">Example</option></select></form>' +
    '<div data-list-results><p role="status">2</p></div></div>';
  const replies = [];
  frame.contentWindow.fetch = () => new Promise(resolve => replies.push((scope, word) => resolve(
    new Response('<form data-list-scope="' + scope + '"></form><div data-list-results><p role="status">1</p>' + word + '</div>'))));
  const script = doc.createElement('script');
  script.src = location.origin + '/app/shell.js';
  await new Promise((resolve, reject) => { script.onload = resolve; script.onerror = reject; doc.body.append(script); });
  const form = doc.querySelector('form');
  const key = 'list:original:' + form.action;
  const wait = ms => new Promise(resolve => setTimeout(resolve, ms));
  for (const term of ['first','latest']) {
    form.elements.q.value = term;
    form.elements.q.dispatchEvent(new frame.contentWindow.Event('input', {bubbles:true}));
    await wait(320);
  }
  replies[1]('original','latest');
  replies[0]('original','first');
  await wait(50);
  const results = doc.querySelector('[data-list-results]');
  const current = results.textContent === 'latest' && sessionStorage.getItem(key)?.includes('latest');
  const fetchList = frame.contentWindow.fetch;
  frame.contentWindow.fetch = async () => { throw Error('offline'); };
  form.elements.q.value = 'retry';
  form.requestSubmit();
  await wait(320);
  const offline = !results.textContent && !doc.querySelector('.product-taskbar [role=status]') &&
    !results.hasAttribute('aria-busy') && doc.body.textContent.includes('Could not refresh') && form.elements.q.value === 'retry';
  frame.contentWindow.fetch = fetchList;
  form.requestSubmit();
  await wait(320);
  replies[2]('original','recovered');
  await wait(50);
  const recovered = results.textContent === 'recovered' && doc.querySelector('.product-taskbar [role=status]')?.textContent === '1' &&
    !doc.body.textContent.includes('Could not refresh');
  doc.querySelector('[data-selections] button').click();
  await wait(320);
  replies[3]('other','wrong');
  await wait(50);
  return {current, offline, recovered, erased:!results.textContent && !doc.querySelector('form,[data-selections],.product-taskbar [role=status]') &&
    !sessionStorage.getItem(key) && doc.body.textContent.includes('Access changed')};
})()"""
checks = json.loads(subprocess.check_output([args.blood, "eval", args.origin + "/view/light/layout", "--script", lists]))
if not checks or not all(checks.values()):
    raise SystemExit(f"list scope: {checks}")
print("list scope passed")

# Exercise the shared picker without sending a document to a service.
upload = """(() => {
  const label = document.querySelector('.sign-drop-zone');
  const input = label.control;
  const preview = label.closest('.product-preview');
  const selected = preview.querySelector('#sign-viewer, #share-file-view, #convert-file');
  const phone = innerWidth <= 700;
  const icon = label.querySelector('svg');
  const initial = (!phone || label.getBoundingClientRect().left === 16) &&
    label.offsetHeight === (phone ? 120 : 160) && icon.getBoundingClientRect().width === 32 &&
    label.querySelector('.sign-drop-hint').getClientRects().length === (phone ? 0 : 1);
  input.focus();
  const keyboard = document.activeElement === input && getComputedStyle(label).outlineStyle === 'solid';
  const transfer = new DataTransfer();
  transfer.items.add(new File(['sample'], 'example.pdf', {type:'application/pdf'}));
  if (input.multiple) transfer.items.add(new File(['second'], 'second.txt', {type:'text/plain'}));
  const drag = (target, type) => target.dispatchEvent(new DragEvent(type, {dataTransfer:transfer, bubbles:true, cancelable:true}));
  let changes = 0;
  input.addEventListener('change', () => changes++);
  drag(preview, 'dragover');
  const highlighted = label.classList.contains('is-dragging') && getComputedStyle(label).borderStyle === 'solid';
  drag(preview, 'dragleave');
  const cleared = !label.classList.contains('is-dragging');
  input.disabled = true;
  drag(preview, 'drop');
  const disabled = !changes;
  input.disabled = false;
  drag(preview, 'drop');
  const picked = changes === 1 && input.files.length === transfer.files.length;
  selected.hidden = false;
  const compact = label.offsetHeight >= 44 && label.offsetHeight < 100 && !label.querySelector('.sign-drop-hint').getClientRects().length;
  drag(preview, 'drop');
  const protectedPreview = changes === 1;
  drag(icon, 'drop');
  return {initial, keyboard, highlighted, cleared, disabled, picked, compact, protectedPreview, replacement: changes === 2,
    fits: document.documentElement.scrollWidth <= innerWidth};
})()"""
for screen in ("sign", "share", "convert"):
    for scheme in ("light", "dark"):
        for width in (320, 390, 1440):
            url = f"{args.origin}/view/{scheme}/{screen}"
            checks = json.loads(subprocess.check_output([args.blood, "eval", "--width", str(width), url, "--script", upload]))
            if not checks or not all(checks.values()):
                raise SystemExit(f"upload {screen} {scheme} {width}px: {checks}")
            print(f"upload {screen} {scheme} {width}px passed")
