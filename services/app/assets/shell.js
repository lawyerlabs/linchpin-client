'use strict';
(function () {
  /* The same conditions as in shell.css. A phone on its side is low, not narrow. */
  var COMPACT_QUERY = '(max-width: 1100px)';
  // Below this width, an item with a panel on each side has too little room between them.
  var CROWDED_QUERY = '(max-width: 1400px)';
  var NARROW_QUERY = '(max-width: 700px), (max-width: 950px) and (max-height: 500px)';
  // Every button of this file. The class is one of the shared looks in shell.css; DESIGN.md says when to use each.
  function makeButton(look, words) {
    var button = document.createElement('button');
    button.type = 'button';
    button.className = look;
    if (words) { button.textContent = words; }
    return button;
  }
  function collectionIcon(path) {
    const svg = drawIcon(path);
    svg.classList.add('icon');
    return svg;
  }
  function labelAdd(button) {
    button.prepend(collectionIcon('M12 5v14M5 12h14'));
  }
  document.querySelectorAll('[data-add]').forEach(labelAdd);
  enhanceChoices(document, makeButton, offerCreation);
  document.addEventListener('linchpin:row-added', event => enhanceChoices(event.target, makeButton, offerCreation));
  // The editor and the originating task each decide what the current user may see.
  function offerCreation(select, input, status) {
    const source = select.form;
    const company = /^\/app\/finance\/c\/([a-f0-9]{32})\/$/.exec(source.dataset.register)?.[1];
    if (!company || source.method !== 'post') return;
    const finance = location.origin + source.dataset.register;
    const time = location.origin + '/app/time/' + company;
    const action = new URL(source.getAttribute('action'), location.href);
    if (action.origin !== location.origin || !(action.href.startsWith(finance) || action.href.startsWith(time + '/'))) return;
    const fromTime = action.href.startsWith(time + '/');
    if (fromTime && !source.dataset.timeViewer) return;
    const matter = select.name === 'matter';
    const base = source.dataset.register + (matter ? 'matters/' : 'contacts/');
    const path = base + 'new';
    const label = matter ? 'Create matter' : 'Create client';
    const button = makeButton('quiet-button', label);
    labelAdd(button);
    let pending = false;
    async function read(url, options) {
      const target = new URL(url, location.href);
      if (options ? url !== path : !(target.href.startsWith(finance) || target.href === time + '?new=1')) throw Error();
      const response = await fetch(url, {cache:'no-store', mode:'same-origin', ...options});
      if (!response.ok && response.status !== 422) throw Error();
      const page = new DOMParser().parseFromString(await response.text(), 'text/html');
      return {page, url:new URL(response.url)};
    }
    async function refreshChoices() {
      const {page, url} = await read(source.dataset.refresh);
      if (url.pathname !== new URL(source.dataset.refresh, location.href).pathname) throw Error();
      const fresh = page.querySelector('select[name="' + select.name + '"]');
      const scope = fresh?.form?.dataset;
      if (!scope || (fromTime ? scope.timeViewer !== source.dataset.timeViewer :
          (scope.viewer || scope.registerEditor) !== source.dataset.viewer)) throw Error();
      return fresh.options;
    }
    function editor({page, url}) {
      const form = page.querySelector('form[data-register-editor]');
      if (url.pathname !== path || form?.getAttribute('action') !== path ||
          (source.dataset.viewer && source.dataset.viewer !== form.dataset.registerEditor)) throw Error();
      return form;
    }
    input.addEventListener('focus', async () => {
      if (pending || button.isConnected) return;
      pending = true;
      try {
        editor(await read(path));
        status.after(button);
      } catch (_) {
        // Having a choice of records does not imply permission to create one.
      } finally { pending = false; }
    });
    button.onclick = async () => {
      button.disabled = true;
      const client = matter && source.elements.namedItem('contact');
      const selected = client?.value;
      let form;
      try {
        form = editor(await read(path));
        if (fromTime) await refreshChoices();
      } catch (_) {
        button.disabled = false;
        status.textContent = 'Cannot open the editor. Check access and try again.';
        return;
      }
      button.disabled = false;
      if (!source.isConnected || source.closest('[hidden]')) return;
      const dialog = document.createElement('dialog');
      dialog.className = 'register-panel';
      dialog.setAttribute('aria-label', label);
      const heading = document.createElement('div');
      heading.className = 'product-panel-heading';
      const title = document.createElement('h2');
      title.textContent = label;
      const cancel = makeButton('quiet-button', 'Cancel');
      cancel.onclick = () => dialog.close();
      heading.append(title, cancel);
      const error = document.createElement('p');
      error.setAttribute('role', 'alert');
      dialog.append(heading, error);
      document.body.append(dialog);
      resizePanel(dialog, select.name + '-create', 360);
      dialog.oncancel = event => { if (cancel.disabled) event.preventDefault(); };
      dialog.onclose = () => {
        dirty.delete(form);
        dialog.remove();
        input.focus();
      };
      function fill(next, first) {
        dirty.delete(form);
        form.remove();
        form = next;
        for (const el of form.querySelectorAll('[id]')) el.id = 'create-' + el.id;
        form.id = 'create-' + form.id;
        for (const el of form.querySelectorAll('label[for]')) el.htmlFor = 'create-' + el.htmlFor;
        for (const link of form.querySelectorAll('a')) link.replaceWith(link.textContent);
        const fields = form.elements;
        if (first) {
          if (!select.value) fields.namedItem(matter ? 'title' : 'name').value = input.value;
          if (!matter) fields.client.checked = true;
          if (selected) fields.client.value = selected;
        }
        if (matter) {
          fields.restricted.closest('p').remove();
          if (!client) {
            form.dataset.register = source.dataset.register;
            form.dataset.refresh = path;
            form.dataset.viewer = form.dataset.registerEditor;
          }
        }
        const save = makeButton('main-button', label);
        save.type = 'submit';
        form.append(save);
        dialog.append(form);
        enhanceChoices(form, makeButton, offerCreation);
        form.onsubmit = async event => {
          event.preventDefault();
          event.stopPropagation();
          if (save.disabled) return;
          if ((client && (client.value !== selected || !selected || fields.client.value !== selected)) ||
              (!matter && !fields.client.checked)) {
            error.textContent = 'Choose the matching client before saving.';
            return;
          }
          const data = new URLSearchParams(new FormData(form));
          data.set('editor_scope', form.dataset.registerEditor);
          cancel.disabled = save.disabled = true;
          form.inert = true;
          let saved = false;
          try {
            const result = await read(path, {method:'POST', body:data});
            if (result.url.pathname === path) {
              const retry = editor(result);
              error.textContent = result.page.querySelector('p.error')?.textContent || '';
              fill(retry, false);
              dirty.add(form);
              error.tabIndex = -1;
              error.focus();
              return;
            }
            saved = result.url.searchParams.get('done') === '1';
            const id = result.url.pathname.slice(base.length);
            if (!result.url.pathname.startsWith(base) || !/^[a-f0-9-]+$/.test(id) || !saved) throw Error();
            const option = Array.from(await refreshChoices()).find(o => o.value === id && !o.hidden && !o.matches(':disabled'));
            if (!option || !select.isConnected || client && client.value !== selected) throw Error();
            select.add(option);
            select.value = id;
            select.dispatchEvent(new Event('change', {bubbles:true}));
            dialog.close();
          } catch (_) {
            error.textContent = saved ? 'Saved, but unavailable for this task. Close and check the register.' :
              'Could not confirm the selection. Check the register before retrying.';
            save.disabled = saved;
            if (saved) cancel.textContent = 'Close';
          } finally {
            cancel.disabled = false;
            form.inert = saved;
          }
        };
      }
      fill(form, true);
      dialog.showModal();
      form.querySelector('input:not([type=hidden])')?.focus();
    };
  }
  function rowActions(root) {
    root.querySelectorAll('td.cell-actions').forEach(cell => {
      const actions = Array.from(cell.children).filter(el => el.matches('a, button, .row-edit, form:has(button:only-of-type)'));
      cell.querySelectorAll('.row-action[aria-label]').forEach(el => { el.title = el.getAttribute('aria-label'); });
      if (actions.length <= 3 || cell.querySelector('[data-overflow]')) return;
      const more = document.createElement('details');
      more.dataset.overflow = '';
      const summary = document.createElement('summary');
      summary.className = 'row-action';
      summary.textContent = '⋯';
      railLabel(summary, 'More actions for ' + cell.closest('tr').querySelector('th').firstChild.textContent.trim());
      more.append(summary, ...actions.slice(3));
      cell.append(more);
      more.onkeydown = event => {
        if (event.key === 'Escape' && more.open) {
          event.stopPropagation();
          more.open = false;
          summary.focus();
        }
      };
    });
  }
  rowActions(document);
  // Keep POST search private. Restore only this list, in this tab, for this viewer.
  function liveLists(root) {
    const form = root.querySelector('[data-list-scope]');
    if (!form) return;
    const listURL = new URL(form.action);
    if (listURL.origin !== location.origin || form.method !== 'post' || listURL.search ||
        !/^\/app\/(sign\/(drafts|records)|finance\/c\/[a-f0-9]{32}\/(invoices|bills|credit-notes|supplier-credits|contacts|matters|journal|payments|banking\/\d+))$/.test(listURL.pathname)) return;
    const scope = form.dataset.listScope || form.closest('[data-session-tag]')?.dataset.sessionTag || session;
    if (!scope) return;
    const results = form.parentElement.querySelector('[data-list-results]');
    const key = 'list:' + scope + ':' + form.action;
    const heading = form.closest('.product-preview')?.querySelector('.product-taskbar h1');
    function alignCount() {
      const status = results.querySelector('[role=status]');
      if (!heading || !status) return;
      heading.nextElementSibling?.matches('[role=status]') && heading.nextElementSibling.remove();
      heading.after(status);
    }
    function clearResults() {
      results.replaceChildren();
      form.parentElement.querySelector('.list-head [role=status]')?.replaceChildren();
      if (heading?.nextElementSibling?.matches('[role=status]')) heading.nextElementSibling.remove();
    }
    alignCount();
    const chips = document.createElement('div');
    chips.dataset.selections = '';
    const notice = document.createElement('span');
    notice.setAttribute('role', 'status');
    form.after(chips, notice);
    const fields = Array.from(form.elements).filter(el => ['q','sort','from','to','party'].includes(el.name));
    const defaults = new Map(fields.map(el => [el, el.options ? el.options[0].value : '']));
    let pending, timer;
    function render() {
      chips.replaceChildren();
      const active = fields.filter(el => el.value !== defaults.get(el));
      chips.hidden = !active.length;
      function remove(label, targets) {
        const button = label ? selectionChip(makeButton, label) : makeButton('quiet-button', 'Clear all');
        button.onclick = () => {
          for (const field of targets) {
            field.value = defaults.get(field);
            if (field.hidden) field.dispatchEvent(new Event('change'));
          }
          form.elements.q.focus();
          schedule();
        };
        chips.append(button);
      }
      for (const el of active) {
        const label = el.closest('.field')?.querySelector('label')?.textContent || el.labels[0]?.textContent.trim() || el.name;
        remove(label + ' ' + (el.selectedOptions?.[0]?.label || el.value), [el]);
      }
      if (active.length) remove(null, fields);
    }
    async function refresh() {
      const request = pending = new AbortController();
      const body = new URLSearchParams(new FormData(form));
      try {
        const reply = await fetch(listURL, { method:'POST', mode:'same-origin', body, cache:'no-store', redirect:'error',
          signal:request.signal, headers:{'X-Linchpin-Navigation':'1'} });
        const view = new DOMParser().parseFromString(await reply.text(), 'text/html');
        if (pending !== request || !form.isConnected) return;
        const next = view.querySelector('[data-list-results]');
        const tag = view.querySelector('[data-list-scope]')?.dataset.listScope || reply.headers.get('X-Linchpin-Session-Tag');
        if (!reply.ok || !next || tag !== scope) {
          if (tag !== scope || reply.status === 401 || reply.status === 403) {
            // The filter options and displaced count also belong to the old viewer.
            try { sessionStorage.removeItem(key); } catch (_) {}
            clearResults();
            form.remove();
            chips.remove();
            notice.textContent = 'Access changed. Reload the page.';
            return;
          }
          throw new Error();
        }
        results.replaceChildren(...next.childNodes);
        const count = view.querySelector('.list-head [role=status]');
        if (count) form.parentElement.querySelector('.list-head [role=status]')?.replaceWith(count);
        alignCount();
        localTimes(results);
        rowActions(results);
        notice.textContent = '';
        try { sessionStorage.setItem(key, body.toString()); } catch (_) {}
      } catch (_) {
        if (pending === request && form.isConnected) {
          clearResults();
          notice.textContent = 'Could not refresh results. Retry or reload the page.';
        }
      } finally {
        if (pending === request) results.removeAttribute('aria-busy');
      }
    }
    function schedule() {
      clearTimeout(timer);
      pending?.abort();
      pending = null;
      render();
      results.removeAttribute('aria-busy');
      if (!form.checkValidity()) {
        clearResults();
        notice.textContent = 'Choose a result or clear the field.';
        return;
      }
      results.setAttribute('aria-busy','true');
      timer = setTimeout(refresh, 240);
    }
    form.addEventListener('input', schedule);
    form.addEventListener('change', schedule);
    form.addEventListener('submit', event => { event.preventDefault(); schedule(); });
    let saved;
    try {
      saved = sessionStorage.getItem(key);
      sessionStorage.removeItem(key);
    } catch (_) {}
    const previous = document.referrer && new URL(document.referrer);
    const returning = previous && previous.origin === listURL.origin && previous.pathname.startsWith(listURL.pathname + '/');
    if (saved && (returning || performance.getEntriesByType('navigation')[0]?.type === 'back_forward' || root !== document)) {
      const params = new URLSearchParams(saved);
      for (const el of fields) {
        el.value = params.get(el.name) || defaults.get(el);
        if (el.hidden) el.dispatchEvent(new Event('change'));
        if (el.value && el.closest('details')) el.closest('details').open = true;
      }
      schedule();
    } else render();
  }
  liveLists(document);

  var dirty = new Set();
  var net = document.getElementById('net');
  var say = function (t) { net.textContent = t; };
  var hasWork = function () {
    return dirty.size > 0 || !!document.body.dataset.captureBusy || !!document.body.dataset.shareBusy || !!document.body.dataset.signBusy || !!document.body.dataset.convertBusy || !!document.body.dataset.busy;
  };
  // The server returns the edit URL, new revision and next request key together.
  document.querySelectorAll('form[data-autosave]').forEach(form => {
    let draftURL = new URL(form.action);
    const draftRoute = /^(\/app\/finance\/c\/[a-f0-9]{32}\/(?:invoices|bills|credit-notes|supplier-credits)\/)(new|\d+\/edit)$/;
    const route = draftRoute.exec(draftURL.pathname);
    if (!route || draftURL.origin !== location.origin || draftURL.search || form.method !== 'post' ||
        !form.elements.draft_scope?.value || !form.elements.key?.value || !form.elements.revision) return;
    const status = document.createElement('span');
    status.setAttribute('role', 'status');
    const retry = makeButton('quiet-button', 'Retry');
    retry.hidden = true;
    const saveButton = document.querySelector('button[form="' + form.id + '"]');
    if (saveButton) saveButton.before(status, retry);
    else form.prepend(status, retry);
    let timer, pending, sending = false, edits = 0;
    function schedule() {
      edits++;
      clearTimeout(timer);
      if (!pending) {
        status.textContent = 'Not saved';
        timer = setTimeout(save, 1200);
      }
    }
    async function save() {
      clearTimeout(timer);
      if (sending || !form.isConnected || !dirty.has(form)) return;
      if (!pending) {
        if (!form.checkValidity()) {
          status.textContent = 'Unable to save. Complete the required fields.';
          return;
        }
        const body = new URLSearchParams(new FormData(form));
        body.set('autosave', 'yes');
        pending = {body, edits};
      }
      sending = true;
      retry.hidden = true;
      status.textContent = 'Saving…';
      try {
        const response = await fetch(draftURL, {method:'POST', body:pending.body, mode:'same-origin', redirect:'error'});
        if (response.status === 422) {
          // Finance refused this revision. A newer edit can be submitted with the same key.
          const page = new DOMParser().parseFromString(await response.text(), 'text/html');
          const reason = page.querySelector('main > h1 + p')?.textContent.trim();
          const changed = edits !== pending.edits;
          pending = null;
          if (changed) schedule();
          else {
            status.textContent = 'Unable to save. ' + (reason || 'Check the draft before retrying.');
            retry.hidden = false;
          }
          return;
        }
        if (response.status === 401 || response.status === 403) {
          status.textContent = 'Unable to save. Check your account and access. Your edits are still in this tab.';
          retry.hidden = false;
          return;
        }
        if (!response.ok) throw Error();
        const page = new DOMParser().parseFromString(await response.text(), 'text/html');
        const receipt = page.querySelector('output[data-saved][data-edit]');
        const key = page.querySelector('input[name=key]')?.value;
        if (!receipt?.dataset.saved || !key || !form.isConnected) throw Error();
        const edit = new URL(receipt.dataset.edit, location.href);
        const next = draftRoute.exec(edit.pathname);
        if (edit.origin !== location.origin || edit.search || next?.[1] !== route[1] || next[2] === 'new' ||
            (!draftURL.pathname.endsWith('/new') && edit.pathname !== draftURL.pathname)) throw Error();
        draftURL = edit;
        form.action = edit.href;
        form.elements.revision.value = receipt.dataset.saved;
        form.elements.key.value = key;
        history.replaceState(history.state, '', edit);
        const changed = edits !== pending.edits;
        pending = null;
        if (changed) schedule();
        else {
          dirty.delete(form);
          status.textContent = 'Saved';
        }
      } catch (_) {
        status.textContent = 'Unable to save. Your edits are still in this tab.';
        retry.hidden = false;
      } finally { sending = false; }
    }
    form.addEventListener('input', schedule);
    form.addEventListener('change', schedule);
    retry.onclick = save;
    window.addEventListener('online', () => { if (pending) save(); });
    form.addEventListener('submit', event => {
      clearTimeout(timer);
      if (pending) {
        event.preventDefault();
        event.stopPropagation();
        save();
      }
    });
  });
  let submitting = new WeakSet();
  document.addEventListener('submit', event => {
    const form = event.target;
    if (!form.hasAttribute('data-confirm') && !form.hasAttribute('data-autosave')) return;
    if (submitting.has(form) || (form.dataset.confirm && !confirm(form.dataset.confirm))) {
      event.preventDefault();
      event.stopImmediatePropagation();
      return;
    }
    submitting.add(form);
    queueMicrotask(() => { if (event.defaultPrevented) submitting.delete(form); });
  }, true);
  window.addEventListener('pageshow', () => { submitting = new WeakSet(); });
  function guardEdit(event) {
    var form = event.target.closest('form[data-guard]');
    if (form) { dirty.add(form); }
  }
  document.addEventListener('input', guardEdit);
  document.addEventListener('change', guardEdit);
  document.addEventListener('submit', function (event) {
    // Share intercepts submit for Review; only reset after Publish clears the draft.
    if (!event.target.hasAttribute('data-review-form')) { dirty.delete(event.target); }
  });
  // The server sends a form back with values that are not saved yet.
  document.querySelectorAll('form[data-unsaved]').forEach(function (form) { dirty.add(form); });
  document.addEventListener('reset', function (event) { dirty.delete(event.target); });
  // Set when the person has already agreed to lose the work, so the browser does not ask again.
  // This listener comes before those of the app modules.
  var agreedToLeave = false;
  window.addEventListener('beforeunload', function (e) {
    if (agreedToLeave) { agreedToLeave = false; e.stopImmediatePropagation(); return; }
    if (hasWork()) { e.preventDefault(); e.returnValue = ''; }
  });
  window.addEventListener('offline', function () { say('You are offline. Reconnect before you save work.'); });
  window.addEventListener('online', function () { say('You are back online.'); });
  if (!navigator.onLine) { say('You are offline. Reconnect before you save work.'); }

  // Full-page Settings links keep keyboard focus predictable when the browser goes back.
  document.addEventListener('click', function (event) {
    var link = event.target.closest('a[data-settings-destination]');
    if (!link || link.target || event.defaultPrevented || event.button !== 0 ||
        event.ctrlKey || event.altKey || event.shiftKey || event.metaKey) { return; }
    history.replaceState(Object.assign({}, history.state, {settingsDestination: link.pathname}), '');
  });
  window.addEventListener('pageshow', function (event) {
    var navigation = performance.getEntriesByType('navigation')[0];
    if (!event.persisted && (!navigation || navigation.type !== 'back_forward')) { return; }
    var destination = history.state && history.state.settingsDestination;
    if (!destination || document.activeElement !== document.body) { return; }
    var link = Array.from(document.querySelectorAll('a[data-settings-destination]')).find(function (candidate) {
      return candidate.pathname === destination;
    });
    if (link) { link.focus(); }
  });

  // The server writes times in UTC, because it does not know where the person is.
  function localTimes(root) {
    root.querySelectorAll('time[data-local]').forEach(function (time) {
      var at = new Date(time.dateTime);
      if (isNaN(at)) { return; }
      time.title = time.textContent;
      time.textContent = at.toLocaleString([], {dateStyle: 'medium', timeStyle: 'short'});
      time.removeAttribute('data-local');
    });
  }
  localTimes(document);

  function productTabs(root) {
    root.querySelectorAll('[data-product-tabs]').forEach(function (group) {
      var sections = Array.from(group.querySelectorAll(':scope > details[data-product-tab]'));
      if (!sections.length) { return; }
      var strip = document.createElement('div');
      strip.className = 'product-tablist';
      strip.setAttribute('role', 'tablist');
      strip.setAttribute('aria-label', group.dataset.productTabs.includes('tools') ? 'Tools views' : 'Workspace views');
      group.insertBefore(strip, sections[0]);
      var initial = sections.findIndex(function (section) { return section.open; });
      var panels = [];
      var buttons = sections.map(function (section, i) {
        // A section may pin a stable slug with data-panel-id (e.g. Capture);
        // sections without one keep their positional view-N id.
        var id = group.dataset.productTabs + '-' + (section.dataset.panelId || 'view-' + i);
        var summary = section.querySelector('summary');
        var button = makeButton('product-tab');
        var panel = document.createElement('div');
        button.id = id + '-tab';
        if (section.dataset.pluginApp) { button.dataset.pluginApp = section.dataset.pluginApp; button.hidden = true; }
        var label = summary.textContent;
        var text = document.createElement('span');
        text.className = 'rail-label';
        text.textContent = label;
        railIcon(button, railGlyphs[label] || railGlyphs.Request);
        button.append(text);
        button.setAttribute('role', 'tab');
        button.setAttribute('aria-controls', id);
        panel.id = id;
        panel.setAttribute('role', 'tabpanel');
        panel.setAttribute('aria-labelledby', button.id);
        summary.remove();
        panel.append(...section.childNodes);
        section.replaceWith(panel);
        strip.append(button);
        panels.push(panel);
        button.addEventListener('click', function () { select(i, false); });
        button.addEventListener('keydown', function (event) {
          var shown = buttons.filter(function (other) { return !other.hidden; });
          var at = shown.indexOf(button);
          var target = {ArrowLeft: (at + shown.length - 1) % shown.length,
                        ArrowRight: (at + 1) % shown.length, Home: 0, End: shown.length - 1}[event.key];
          if (target === undefined) { return; }
          event.preventDefault();
          select(buttons.indexOf(shown[target]), true);
        });
        return button;
      });
      function select(index, focus) {
        buttons.forEach(function (button, i) {
          button.setAttribute('aria-selected', String(i === index));
          button.tabIndex = i === index ? 0 : -1;
          panels[i].hidden = i !== index;
        });
        if (focus) { buttons[index].focus(); }
      }
      select(initial < 0 ? 0 : initial, false);
    });
  }
  // First-party glyph geometry from the approved workspace prototype.
  var railGlyphs = {
    panel: 'M3 4h18v16H3zM9 4v16',
    closeRail: 'M14 6l-6 6 6 6',
    openRail: 'M10 6l6 6-6 6',
    panelRight: 'M3 4h18v16H3zM15 4v16',
    more: 'M4 6h16M4 12h16M4 18h16',
    close: 'M5 5l14 14M19 5 5 19',
    Request: 'M8 6h12M8 12h12M8 18h12M3 6h1M3 12h1M3 18h1',
    Document: 'M14 3H6v18h12V7zM14 3v5h4M9 12h6M9 16h6',
    Files: 'M8 3h8l4 4v12H8zM16 3v4h4M4 7v15h12',
    Pages: 'M8 3h8l4 4v12H8zM16 3v4h4M4 7v15h12',
    Text: 'M4 5h16M4 10h16M4 15h16M4 20h9',
    Image: 'M3 5h18v14H3zM3 16l5-5 5 5 3-3 5 5M13.7 9a1.3 1.3 0 1 0 2.6 0 1.3 1.3 0 1 0-2.6 0',
    Sound: 'M4 10v4h4l5 4V6L8 10zM16.5 9a4.5 4.5 0 0 1 0 6',
    Table: 'M4 4h16v16H4zM4 9.5h16M4 15h16M10 4v16',
    Fields: 'm4 20 2-6L17 3l4 4L10 18zM14 6l4 4',
    Plugins: 'M9 3v5M15 3v5M6 8h12v4a6 6 0 0 1-12 0zM12 18v3',
    Review: 'M9 5h9v16H6V5h3m0-2h6v4H9zM9 14l2 2 4-4',
    Case: 'M3 6h6l2 2.5h10V19H3z',
    'To finish': 'M10 6h11M10 12h11M10 18h11M3 6l1.5 1.5L7 5M3 12l1.5 1.5L7 11M3 18h3',
    Versions: 'M12 7v5l3 2M3 12a9 9 0 1 0 3-6.7L3 8M3 3v5h5',
    Outline: 'M4 6h16M8 12h12M12 18h8',
    Research: 'M10 4a6 6 0 1 0 0 12 6 6 0 0 0 0-12zM14.5 14.5 20 20',
    'Share setup': 'M8 6h12M8 12h12M8 18h12M3 6h1M3 12h1M3 18h1'
  };
  function drawIcon(glyph) {
    var svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
    var path = document.createElementNS(svg.namespaceURI, 'path');
    svg.setAttribute('viewBox', '0 0 24 24');
    svg.setAttribute('aria-hidden', 'true');
    path.setAttribute('d', glyph);
    svg.append(path);
    return svg;
  }
  function railIcon(button, glyph) {
    button.append(drawIcon(glyph));
    button.classList.add('product-rail-icon');
  }
  function railLabel(button, label) {
    button.setAttribute('aria-label', label);
    button.title = label;
  }
  function stripButton(label, glyph, controls) {
    var button = makeButton('strip-button');
    var text = document.createElement('span');
    railIcon(button, glyph);
    text.textContent = label;
    button.append(text);
    button.setAttribute('aria-controls', controls);
    button.setAttribute('aria-expanded', 'false');
    return button;
  }
  // The open phone rail or tool covers the page, so the page behind it takes no focus.
  function syncInert() {
    var rail = document.querySelector('.app-rail');
    document.getElementById('main').inert = matchMedia(NARROW_QUERY).matches &&
      (!!rail && rail.dataset.rail === 'open' || !!document.querySelector('.tool-panel:not([hidden])'));
  }
  // The rail stays in the shell. Only the active tool takes space from the workspace.
  window.addEventListener("resize", () => {
    document.querySelectorAll("[data-panel-resize]").forEach(handle => handle.dispatchEvent(new Event("resize")));
  });
  function resizePanel(panel, key, initial) {
    const host = panel.classList.contains('product-tools') ? panel.parentElement : panel;
    const title = panel.querySelector('.product-panel-heading');
    const handle = document.createElement('div');
    handle.tabIndex = 0;
    handle.dataset.panelResize = '';
    handle.setAttribute('role', 'separator');
    handle.setAttribute('aria-label', 'Resize right panel');
    handle.setAttribute('aria-orientation', 'vertical');
    const expand = makeButton('quiet-button', 'Expand');
    expand.dataset.panelExpand = '';
    title.prepend(handle);
    title.querySelector('h2').after(expand);
    const storageKey = 'panel-width:' + key;
    let preferred = initial, expanded = false;
    try {
      const saved = Number(localStorage.getItem(storageKey));
      if (Number.isFinite(saved) && saved >= 280) preferred = saved;
    } catch (_) {}
    function render() {
      const max = Math.max(280, Math.floor(innerWidth * (innerWidth > 1100 ? 0.49 : 0.40)));
      const width = expanded ? max : Math.min(preferred, max);
      host.style.setProperty('--panel-width', width + 'px');
      handle.setAttribute('aria-valuemin', '280');
      handle.setAttribute('aria-valuemax', String(max));
      handle.setAttribute('aria-valuenow', String(width));
      expand.textContent = expanded ? 'Restore' : 'Expand';
      expand.setAttribute('aria-pressed', String(expanded));
    }
    function resize(width) {
      expanded = false;
      preferred = Math.min(Number(handle.getAttribute('aria-valuemax')), Math.max(280, Math.round(width)));
      render();
    }
    function save() {
      try { localStorage.setItem(storageKey, String(preferred)); } catch (_) {}
    }
    expand.onclick = () => { expanded = !expanded; render(); };
    handle.onkeydown = event => {
      const width = Number(handle.getAttribute('aria-valuenow'));
      const sizes = {ArrowLeft:width+24, ArrowRight:width-24, Home:280, End:innerWidth};
      if (!Object.hasOwn(sizes, event.key)) return;
      event.preventDefault();
      resize(sizes[event.key]);
      save();
    };
    handle.onpointerdown = event => {
      if (event.button !== 0) return;
      const start = panel.getBoundingClientRect().width;
      handle.setPointerCapture(event.pointerId);
      handle.onpointermove = move => resize(start + event.clientX - move.clientX);
      handle.onlostpointercapture = () => { handle.onpointermove = null; save(); };
    };
    render();
    handle.addEventListener("resize", render);
  }
  var panelSetters = new WeakMap();
  var itemButtons = new WeakMap();
  // The right strip. Tools above the separator serve the whole app and stay when the page
  // changes. Tools below it serve the open task or document, so each page brings its own.
  function setupStrip() {
    var strip = document.querySelector('.tool-strip');
    if (!strip) { return null; }
    var compact = matchMedia(COMPACT_QUERY);
    var narrow = matchMedia(NARROW_QUERY);
    var itemGroup = strip.querySelector('.strip-item-tools');
    var panels = Array.from(document.querySelectorAll('.tool-panel'));
    // The panels of the page that the open tool closed. They come back when the person closes that tool.
    var displaced = [];
    var opener;
    var clockSelector = 'time[data-elapsed-seconds]';
    var runningClock = clockSelector + '[data-running="true"]';
    var clocks = new WeakMap();
    function updateClocks() {
      var now = performance.now();
      [strip].concat(panels).forEach(function (root) {
        root.querySelectorAll(runningClock).forEach(function (clock) {
          var elapsed = Number(clock.dataset.elapsedSeconds);
          if (!Number.isSafeInteger(elapsed) || elapsed < 0) { return; }
          if (!clocks.has(clock)) { clocks.set(clock, now); }
          var seconds = elapsed + Math.floor((now - clocks.get(clock)) / 1000);
          var value = [Math.floor(seconds / 3600), Math.floor(seconds / 60) % 60, seconds % 60]
            .map(function (part) { return String(part).padStart(2, '0'); }).join(':');
          if (clock.textContent !== value) { clock.textContent = value; }
        });
      });
    }
    function sync() {
      strip.hidden = !strip.querySelector('.strip-button:not([hidden])');
      syncInert();
    }
    function setTool(panel, open, focus) {
      var button = strip.querySelector('[aria-controls="' + panel.id + '"]');
      if (open) {
        panels.forEach(function (other) { if (other !== panel && !other.hidden) { setTool(other, false, false); } });
        document.querySelectorAll('#main .product-panel' + (compact.matches ? '' : '.product-tools')).forEach(function (other) {
          if (!other.hidden && panelSetters.has(other)) { panelSetters.get(other)(false, false, true); displaced.push(other); }
        });
      }
      // Another tab can have changed it.
      if (open && panel.hidden) { refreshTool(panel); }
      panel.hidden = !open;
      if (!open) { panel.dispatchEvent(new Event('toolclosed')); }
      button.setAttribute('aria-expanded', String(open));
      var launch = document.querySelector('.rail-tools [aria-controls="' + panel.id + '"]');
      if (launch) { launch.setAttribute('aria-expanded', String(open)); }
      sync();
      if (focus) { panel.querySelector('h2').focus(); }
    }
    // Another panel or page takes the place of the tool, so nothing comes back.
    function closeTools() {
      displaced = [];
      panels.forEach(function (panel) { if (!panel.hidden) { setTool(panel, false, false); } });
    }
    function dismiss(panel, returnToEditor) {
      var back = displaced;
      displaced = [];
      setTool(panel, false, false);
      if (!returnToEditor || !compact.matches) {
        back.forEach(function (other) { panelSetters.get(other)(true, false); });
      }
      if (returnToEditor) { opener = null; return; }
      var launch = document.querySelector('.rail-tools [aria-controls="' + panel.id + '"]');
      var button = strip.querySelector('[aria-controls="' + panel.id + '"]');
      // On a phone, the tool opens from More, or from its bar while it has a state.
      if (launch && narrow.matches && railState && !button.getClientRects().length) {
        railState.open();
        launch.focus();
      } else {
        (opener && opener.isConnected && opener.getClientRects().length ? opener : button).focus();
      }
      opener = null;
    }
    // The service of an app draws the contents of its tool, such as the timer of Time. They load after the page, so
    // a slow service does not hold it. The forms of the tool work in the panel, so the page and its work stay.
    // `form` is the form that a person sent. Without it, this only reads.
    function fillTool(panel, address, focus, form, submitter) {
      var name = panel.getAttribute('aria-label');
      var body = panel.querySelector('[data-tool-body]');
      var turn = String(Number(panel.dataset.turn || 0) + 1);
      panel.dataset.turn = turn;
      panel.setAttribute('aria-busy', 'true');
      function show(next, status) {
        body.querySelectorAll('form').forEach(function (form) { dirty.delete(form); });
        body.replaceWith(next);
        delete panel.dataset.stale;
        status?.querySelector('[data-tool-detail]')?.remove();
        if (form && panel.id === 'tool-time') changes?.postMessage('refresh');
        enhanceChoices(next, makeButton, offerCreation);
        next.querySelectorAll('form[data-unsaved]').forEach(function (form) { dirty.add(form); });
        strip.querySelector('[aria-controls="' + panel.id + '"] [data-tool-status]').replaceChildren(...(status ? document.importNode(status, true).childNodes : []));
        startClocks();
        // A message about a refused change has its own focus. The other contents start at the title of the tool.
        if (focus && !panel.hidden) { (next.querySelector('[tabindex="-1"]') || panel.querySelector('h2')).focus(); }
      }
      var request = {cache: 'no-store'};
      if (form) { Object.assign(request, {method: 'POST', body: new URLSearchParams(new FormData(form, submitter))}); }
      fetch(address, request).then(function (response) {
        return response.text();
      }).then(function (text) {
        // A form that a person started to use while this was on its way stays.
        if (panel.dataset.turn !== turn || !focus && (typedIn(panel) || body.contains(document.activeElement))) { return; }
        var view = new DOMParser().parseFromString(text, 'text/html');
        var next = view.querySelector('[data-tool-body]');
        if (next) { show(document.importNode(next, true), view.querySelector('[data-tool-status]')); return; }
        if (form) { throw new Error('unconfirmed'); }
        // Signed out, no access, or a service that does not answer. Its page says what to do.
        next = document.createElement('div');
        next.dataset.toolBody = 'failed';
        var note = document.createElement('p');
        var link = document.createElement('a');
        note.setAttribute('role', 'alert');
        note.textContent = name + ' cannot show its contents here. ';
        link.href = panel.dataset.toolSource;
        link.textContent = 'Open ' + name;
        note.append(link);
        next.append(note);
        show(next, null);
      }).catch(function () {
        if (panel.dataset.turn !== turn) { return; }
        panel.dataset.stale = '';
        if (form) {
          // The form stays, with its values.
          dirty.add(form);
          say('Linchpin cannot confirm this change in ' + name + '. Look at the result there before you repeat it.');
        } else {
          body.dataset.toolBody = 'failed';
          body.textContent = name + ' cannot answer now. Close and open it to try again.';
        }
      }).finally(function () {
        if (panel.dataset.turn === turn) { panel.removeAttribute('aria-busy'); delete panel.dataset.sending; }
      });
    }
    function typedIn(panel) { return Array.from(dirty).some(function (form) { return panel.contains(form); }); }
    function refreshTool(panel) {
      if (panel.dataset.toolSource && !panel.dataset.sending && !typedIn(panel)) { fillTool(panel, panel.dataset.toolSource); }
    }
    function serveTool(panel) {
      if (!panel.dataset.toolSource) { return; }
      panel.addEventListener('submit', function (event) {
        var form = event.target;
        event.preventDefault();
        // One change at a time: a second click does not send it again.
        if (panel.dataset.sending) { return; }
        // The answer replaces the contents, so it also clears each other form.
        var other = Array.from(dirty).some(function (item) { return item !== form && panel.contains(item); });
        if (other && !confirm('Another form in ' + panel.getAttribute('aria-label') + ' has values that are not saved. Continue without them?')) { return; }
        panel.dataset.sending = 'true';
        // Not `form.action`: a button of the form can have that name.
        fillTool(panel, form.getAttribute('action'), true, form, event.submitter);
      });
      panel.addEventListener('click', function (event) {
        var link = event.target.closest('a[data-in-tool]');
        if (!link || event.button !== 0 || event.ctrlKey || event.altKey || event.shiftKey || event.metaKey) { return; }
        event.preventDefault();
        event.stopImmediatePropagation();
        fillTool(panel, link.href, true);
      });
      refreshTool(panel);
    }
    const overlay = document.createElement('div');
    overlay.className = 'activity-overlay';
    strip.append(overlay);
    new ResizeObserver(() => {
      strip.closest('.staff-shell').style.setProperty('--activity-height', (overlay.offsetHeight ? overlay.getBoundingClientRect().bottom + 4 : 0) + 'px');
    }).observe(overlay);
    // Only the owning panel can submit an action. The rail never holds a task or recording name.
    function activity(panel, button) {
      const timer = panel.id === 'tool-time';
      if (!timer && panel.id !== 'tool-record') return;
      const name = panel.getAttribute('aria-label');
      const trigger = makeButton('quiet-button');
      const glyph = button.querySelector('svg').cloneNode(true);
      glyph.classList.add('icon');
      const label = document.createElement('span');
      trigger.append(glyph, label);
      if (!timer) {
        const phoneLabel = document.createElement('span');
        phoneLabel.dataset.phoneLabel = '';
        phoneLabel.textContent = name;
        button.append(phoneLabel);
        trigger.dataset.record = '';
      }
      trigger.classList.add('activity-button');
      const pop = document.createElement('div');
      pop.className = 'activity-controls';
      pop.popover = 'auto';
      pop.setAttribute('role', 'group');
      pop.setAttribute('aria-label', name + ' controls');
      const summary = document.createElement('p');
      const started = document.createElement('p');
      started.className = 'hint';
      const actions = document.createElement('div');
      actions.className = 'product-actions';
      const open = makeButton('quiet-button', 'Open ' + name);
      open.onclick = () => {
        pop.hidePopover();
        if (panel.hidden) button.click();
        else panel.querySelector('h2').focus();
      };
      pop.append(summary, started, actions, open);
      panel.addEventListener('tool-removed', () => {
        observer.disconnect();
        trigger.remove();
        pop.remove();
      }, {once:true});
      trigger.popoverTargetElement = pop;
      trigger.addEventListener('click', () => trigger.focus({preventScroll:true}));
      function render() {
        const status = button.querySelector('[data-tool-status]');
        const stale = timer && (!navigator.onLine || panel.hasAttribute('data-stale') ||
          panel.querySelector('[data-tool-body="failed"]'));
        const active = timer ? !!status?.childElementCount : !!document.body.dataset.captureBusy;
        if (narrow.matches && trigger.parentElement !== overlay) overlay.append(trigger, pop);
        if (!narrow.matches && trigger.parentElement !== button.parentElement) button.after(trigger, pop);
        trigger.hidden = !active && !stale;
        const text = stale ? 'Timer unavailable' : timer ?
          [status?.querySelector('span:not([data-tool-detail])')?.textContent, status?.querySelector('time')?.textContent].join(' ').trim() :
          button.querySelector('span').textContent;
        const compact = text.replace(/^(Running|Recording) (?=\d+:)/, '');
        const display = narrow.matches ? compact : '⋯';
        if (label.textContent !== display) label.textContent = display;
        railLabel(trigger, name + ' quick controls' + (narrow.matches && !trigger.hidden ? ', ' + text : ''));
        if (trigger.hidden && (pop.matches(':popover-open') || document.activeElement === trigger)) {
          pop.hidePopover();
          (button.getClientRects().length ? button : overlay.querySelector('.activity-button:not([hidden])') || document.querySelector('.rail-toggle')).focus();
        }
        if (!pop.matches(':popover-open')) return;
        const description = stale ? 'Timer unavailable. Check Time before retrying.' : name + ' · ' + text;
        const start = timer ? status?.querySelector('time')?.dataset.started : button.dataset.started;
        started.hidden = stale || !Number.isFinite(Date.parse(start));
        if (!started.hidden && started.dataset.value !== start) {
          started.dataset.value = start;
          started.textContent = 'Started ' + new Date(start).toLocaleString([], {dateStyle:'medium', timeStyle:'short'});
        }
        if (summary.textContent !== description) summary.textContent = description;
        const controls = stale || panel.hasAttribute('aria-busy') ? [] :
          Array.from(panel.querySelectorAll(timer ? '[data-timer-action]' : '[data-stop]')).filter(el => !el.disabled && !el.hidden);
        if (actions.children.length !== controls.length || controls.some((el,i) => actions.children[i].source !== el)) {
          actions.replaceChildren(...controls.map(el => {
            const action = makeButton('soft-button', el.textContent);
            action.source = el;
            action.onclick = () => {
              pop.hidePopover();
              trigger.focus();
              if (el.isConnected && !el.disabled && !el.hidden) el.click();
            };
            return action;
          }));
        }
        const rect = trigger.getBoundingClientRect();
        const anchor = narrow.matches ? overlay.getBoundingClientRect() : rect;
        pop.style.left = Math.max(4, (narrow.matches ? anchor.right : rect.left - 8) - pop.offsetWidth) + 'px';
        pop.style.top = Math.max(4, Math.min(narrow.matches ? anchor.bottom + 4 : rect.top, innerHeight - pop.offsetHeight - 4)) + 'px';
      }
      pop.ontoggle = render;
      const observer = new MutationObserver(render);
      if (!timer) observer.observe(document.body, {attributes:true, attributeFilter:['data-capture-busy']});
      observer.observe(button, {childList:true, subtree:true, attributes:true});
      observer.observe(panel, {childList:true, subtree:true, attributes:true, attributeFilter:['aria-busy','data-stale','disabled','hidden']});
      panel.addEventListener('activity-update', render);
      render();
    }
    function updateActivities(event) {
      for (const panel of panels) {
        if (panel.id === 'tool-time' && event.type !== 'resize') {
          panel.dataset.stale = '';
          if (event.type !== 'offline' && navigator.onLine && !typedIn(panel) && !panel.dataset.sending) {
            fillTool(panel, panel.dataset.toolSource || location.href);
          }
        }
        panel.dispatchEvent(new Event('activity-update'));
      }
    }
    for (const event of ['resize', 'online', 'offline', 'focus']) window.addEventListener(event, updateActivities);
    const changes = typeof BroadcastChannel === 'function' ? new BroadcastChannel('timer-changed') : null;
    if (changes) changes.onmessage = updateActivities;
    // Time's own page follows a native submission with a fresh page, outside fillTool.
    if (panels.some(panel => panel.id === 'tool-time' && !panel.dataset.toolSource)) changes?.postMessage('refresh');
    function mountPanel(panel) {
      var button = strip.querySelector('[aria-controls="' + panel.id + '"]');
      panel.addEventListener('citation-inserted', function () { dismiss(panel, true); });
      var close = makeButton('close-button');
      railIcon(close, railGlyphs.panelRight);
      railLabel(close, 'Close ' + panel.getAttribute('aria-label'));
      panel.querySelector('.product-panel-heading').append(close);
      resizePanel(panel, panel.id, panel.id === 'tool-research' ? 480 : 400);
      activity(panel, button);
      serveTool(panel);
      close.addEventListener('click', function () { dismiss(panel); });
      button.addEventListener('click', function () {
        if (panel.hidden) { opener = button; setTool(panel, true, true); } else { dismiss(panel); }
      });
      function escape(event) {
        if (event.key !== 'Escape' || event.defaultPrevented || event.isComposing || panel.hidden) { return; }
        event.stopPropagation();
        dismiss(panel);
      }
      panel.addEventListener('keydown', escape);
      // Keyboard events in the script-free Assistant document do not bubble to the host.
      var chat = panel.querySelector('iframe[name="assistant-panel"]');
      if (chat) {
        function bindEscape() {
          if (chat.contentDocument) { chat.contentDocument.addEventListener('keydown', escape); }
        }
        chat.addEventListener('load', bindEscape);
        bindEscape();
      }
      panel.addEventListener('click', function (event) { if (event.target.closest('a[href]')) { showPage(); } });
    }
    panels.forEach(mountPanel);
    // On a phone a tool covers the page, so choosing a destination must show it.
    function showPage() { if (narrow.matches) { closeTools(); } }
    document.querySelector('.app-rail').addEventListener('click', function (event) {
      if (event.target.closest('a[href], .rail-toggle')) { showPage(); }
      var launch = event.target.closest('.rail-tool');
      if (!launch) { return; }
      var panel = document.getElementById(launch.getAttribute('aria-controls'));
      if (!panels.includes(panel)) { return; }
      railState.close();
      setTool(panel, true, true);
    });
    document.addEventListener('click', function (event) {
      var launch = event.target.closest('[data-open-tool]');
      var panel = launch && document.getElementById('tool-' + launch.dataset.openTool);
      if (!panels.includes(panel)) { return; }
      event.preventDefault();
      opener = launch;
      setTool(panel, true, true);
    });
    var clockTimer;
    function startClocks() {
      var running = [strip].concat(panels).some(function (root) { return root.querySelector(runningClock); });
      if (running) {
        if (!clockTimer) { clockTimer = setInterval(updateClocks, 250); }
        updateClocks();
      } else {
        clearInterval(clockTimer);
        clockTimer = undefined;
      }
    }
    function refreshClocks(current, next) {
      var updates = Array.from(next.querySelectorAll(clockSelector));
      current.querySelectorAll(clockSelector).forEach(function (clock) {
        var update = updates.shift();
        if (update) { clock.replaceWith(document.importNode(update, true)); } else { clock.remove(); }
      });
    }
    startClocks();
    narrow.addEventListener('change', syncInert);
    return {
      sync: sync,
      closeTools: closeTools,
      showPage: showPage,
      open: function (panel) { if (panel.hidden) { setTool(panel, true, false); } },
      refreshAppTools: function (view) {
        var group = strip.querySelector('.strip-app-tools');
        var next = Array.from(view.querySelectorAll('.staff-shell > .tool-strip .strip-app-tools > li'));
        var ids = new Set(next.map(function (item) { return item.firstElementChild.getAttribute('aria-controls'); }));
        panels = panels.filter(function (panel) {
          if (ids.has(panel.id)) { return true; }
          if (panel.id === 'tool-record' && endRecording) {
            endRecording();
            endRecording = null;
          }
          panel.querySelectorAll('form').forEach(form => dirty.delete(form));
          delete panel.dataset.turn;
          group.querySelector('[aria-controls="' + panel.id + '"]').closest('li').remove();
          panel.dispatchEvent(new Event('tool-removed'));
          panel.remove();
          return false;
        });
        next.forEach(function (item) {
          var id = item.firstElementChild.getAttribute('aria-controls');
          var existing = panels.find(function (panel) { return panel.id === id; });
          if (existing && id === 'tool-record') return;
          if (existing && !existing.dataset.toolSource) {
            refreshClocks(group.querySelector('[aria-controls="' + id + '"]'), item);
            refreshClocks(existing, view.getElementById(id));
          }
          if (existing) {
            document.querySelector('.rail-tools [aria-controls="' + id + '"]').setAttribute('aria-expanded', String(!existing.hidden));
            return;
          }
          var panel = document.importNode(view.getElementById(id), true);
          strip.before(panel);
          const entry = document.importNode(item, true);
          if (id === 'tool-record') group.prepend(entry);
          else group.append(entry);
          panels.push(panel);
          mountPanel(panel);
          if (id === 'tool-record') recordTool();
        });
        startClocks();
      },
      showItemTools: function (root) {
        displaced = [];
        var tools = root.querySelector('.product-tools');
        itemGroup.replaceChildren(...(tools && !tools.closest('section[hidden]:not(.product-panel)') && itemButtons.get(tools) || []));
        sync();
      }
    };
  }
  var toolStrip = setupStrip();
  // Selections outlive individual searches in this workspace only. Only opaque source
  // handles travel to the host. The server resolves them and rechecks the model destination.
  function researchSources(panel, session, signal, reset, discover) {
    var box = panel.querySelector('[data-research-sources]');
    var list = box.querySelector('[data-research-list]');
    var progress = box.querySelector('[data-research-progress]');
    var preview = box.querySelector('[data-research-preview]');
    var confirm = box.querySelector('[data-research-confirm]');
    var answer = box.querySelector('[data-research-answer]');
    var sources = new Map();
    var deployment, pending;
    function invalidate() {
      if (pending) { pending.abort(); pending = null; }
      deployment = null;
      progress.textContent = '';
      preview.hidden = confirm.hidden = answer.hidden = true;
      box.querySelector('[data-research-model]').textContent = '';
      answer.querySelector('[data-research-text]').textContent = '';
    }
    function update() {
      invalidate();
      list.replaceChildren();
      box.hidden = !sources.size;
      preview.hidden = false;
      sources.forEach(function (source, id) {
        var item = document.createElement('li');
        var name = '[' + (list.childElementCount + 1) + '] ' + source.name;
        var link = document.createElement('a');
        link.textContent = source.url;
        link.href = source.url;
        link.target = '_blank';
        link.rel = 'noopener noreferrer';
        var excerpt = document.createElement('p');
        excerpt.textContent = source.excerpt;
        var remove = makeButton('icon-button');
        remove.append(collectionIcon('M5 12h14'));
        railLabel(remove, 'Remove ' + name);
        remove.addEventListener('click', function () { sources.delete(id); update(); });
        item.append(name, excerpt, link, ' ', remove);
        list.append(item);
      });
      (box.hidden ? panel.querySelector('h2') : box.querySelector('h3')).focus();
    }
    function discard() {
      sources.clear();
      invalidate();
      box.hidden = true;
      list.replaceChildren();
    }
    async function submit(mode) {
      if (pending || !sources.size || (mode === 'compare' && sources.size !== 2) || (mode !== 'preview' && !deployment)) { return; }
      var payload = {mode: mode, sources: Array.from(sources.keys())};
      if (mode !== 'preview') { payload.deployment = deployment; }
      invalidate();
      progress.textContent = mode === 'preview' ? 'Checking the model destination…' : 'Waiting for the model…';
      pending = new AbortController();
      var request = pending.signal;
      try {
        var response = await fetch('/app/research/synthesis', {
          method: 'POST', cache: 'no-store', redirect: 'error', signal: request,
          headers: {'Content-Type': 'application/json', 'X-Linchpin-Session-Tag': session},
          body: JSON.stringify(payload)
        });
        if (request.aborted) { return; }
        if (response.status === 403 || response.status === 410) {
          discard();
          discover();
          return;
        }
        if (response.status === 401 || (response.ok && response.headers.get('X-Linchpin-Session-Tag') !== session)) {
          discard();
          reset();
          return;
        }
        if (!response.ok) { throw new Error(); }
        var reply = await response.json();
        if (request.aborted) { return; }
        if (mode === 'preview') {
          if (!reply.model || !reply.deployment) { throw new Error(); }
          deployment = reply.deployment;
          box.querySelector('[data-research-model]').textContent = reply.model;
          confirm.hidden = false;
          var compare = confirm.querySelector('[data-research-mode="compare"]');
          compare.disabled = sources.size !== 2;
          progress.textContent = 'Check the sources and destination before sending.';
          if (!panel.hidden) { confirm.querySelector('button:enabled').focus(); }
        } else {
          if (typeof reply.answer !== 'string') { throw new Error(); }
          answer.querySelector('[data-research-text]').textContent = reply.answer === 'INSUFFICIENT_EVIDENCE'
            ? 'The selected sources do not provide enough evidence.' : reply.answer;
          answer.hidden = preview.hidden = false;
          progress.textContent = 'Response received. Check the evidence.';
          if (!panel.hidden) { answer.querySelector('h4').focus(); }
        }
      } catch (_) {
        if (request.aborted) { return; }
        preview.hidden = false;
        progress.textContent = 'Could not complete the request. Check access, sources and model destination before trying again.';
      } finally {
        if (!request.aborted) { pending = null; }
      }
    }
    signal.addEventListener('abort', discard);
    panel.addEventListener('click', function (event) {
      var pick = event.target.closest('[data-research-select]');
      var mode = event.target.closest('[data-research-mode]');
      if (pick) {
        var id = pick.dataset.researchSelect;
        var source = pick.dataset;
        if (!id || !source.excerpt || !/^https:\/\//.test(source.url)) { return; }
        if (sources.size >= 4) { progress.textContent = 'Remove a source before adding another. The limit is four.'; return; }
        sources.set(id, {name: source.name, excerpt: source.excerpt, url: source.url});
        update();
      } else if (event.target.closest('[data-research-cancel]')) {
        discard();
        panel.querySelector('h2').focus();
      } else if (event.target === preview) { submit('preview'); }
      else if (mode) { submit(mode.dataset.researchMode); }
    }, {signal: signal});
    return discard;
  }

  // Discovery only consults the firm. The chosen provider receives values only on a run click.
  var researchView;
  function setupResearch(session) {
    var panel = document.getElementById('tool-research');
    if (!panel || !toolStrip) { return; }
    researchView = new AbortController();
    var signal = researchView.signal;
    var provider = panel.querySelector('#research-provider');
    var action = panel.querySelector('#research-action');
    var content = panel.querySelector('[data-research-content]');
    var state = panel.querySelector('[data-research-state]');
    var retry = panel.querySelector('[data-research-refresh]');
    var providers = [];
    var selected, buttons, pending;
    var tag = 'X-Linchpin-Session-Tag';
    var discardSources = researchSources(panel, session, signal, reset, discover);
    function show(available) {
      if (!available && !panel.hidden) { toolStrip.closeTools(); }
      document.querySelectorAll('[aria-controls="tool-research"]').forEach(function (button) {
        button.hidden = !available;
        var row = button.closest('li');
        if (row) { row.hidden = !available; }
      });
      toolStrip.sync();
    }
    function clear() {
      if (pending) { pending.abort(); pending = null; }
      if (selected) { selected.querySelector('[data-research-result]').replaceChildren(); }
      state.textContent = '';
    }
    function reset(keepOpen) {
      clear();
      selected = null;
      providers = [];
      content.replaceChildren();
      [provider, action].forEach(function (menu) { menu.replaceChildren(); menu.parentNode.hidden = true; });
      retry.hidden = true;
      back.hidden = true;
      if (!keepOpen) { show(false); }
    }
    function fields() { return Array.from(selected.querySelectorAll('[data-research-field]')); }
    function chooseAction() {
      clear();
      var active = buttons[action.selectedIndex];
      var inputs = active ? active.dataset.inputs.split(',') : [];
      buttons.forEach(function (button) { button.closest('p').hidden = button !== active; });
      fields().forEach(function (field) { field.closest('.field').hidden = !inputs.includes(field.dataset.researchField); });
    }
    function chooseProvider() {
      clear();
      selected = providers[provider.selectedIndex];
      providers.forEach(function (section) { section.hidden = section !== selected; });
      buttons = Array.from(selected.querySelectorAll('[data-research-run]'));
      action.replaceChildren(...buttons.map(function (button) { return new Option(button.textContent, button.dataset.researchRun); }));
      action.parentNode.hidden = buttons.length < 2;
      chooseAction();
    }
    async function request(search) {
      var headers = {[tag]: session};
      if (document.querySelector('#draft-editor[data-read-only="false"]')) { headers['X-Linchpin-Research-Draft'] = '1'; }
      var options = {cache: 'no-store', redirect: 'error', headers: headers, signal: pending.signal};
      if (search) {
        if (assistant) { headers['X-Linchpin-Research-Sources'] = '1'; }
        headers['Content-Type'] = 'application/json';
        options.method = 'POST';
        options.body = JSON.stringify(search);
      }
      var response = await fetch(back.hidden ? '/app/research' : assisted, options);
      if (options.signal.aborted) { return null; }
      if ([204, 401, 403].includes(response.status)) { discardSources(); reset(); return null; }
      if (!response.ok) { throw new Error(); }
      if (response.headers.get(tag) !== session) { discardSources(); reset(); return null; }
      return search ? response.json() : response.text();
    }
    function populate() {
      providers = Array.from(content.querySelectorAll('[data-research-plugin]'));
      provider.replaceChildren(...providers.map(function (section) {
        return new Option(section.querySelector('h3').textContent, section.dataset.researchPlugin);
      }));
      provider.parentNode.hidden = providers.length < 2;
      if (providers.length) { chooseProvider(); }
      else { state.textContent = 'No research providers could be loaded.'; retry.hidden = false; }
    }
    async function discover(event) {
      reset(!!event);
      if (event) { state.textContent = 'Loading providers…'; panel.querySelector('h2').focus(); }
      pending = new AbortController();
      var loading = pending.signal;
      try {
        var html = await request();
        if (loading.aborted) { return; }
        // Host-rendered controls, never HTML from a provider.
        content.innerHTML = html;
        populate();
      } catch (_) {
        if (loading.aborted) { return; }
        state.textContent = 'Could not load research providers.';
        retry.hidden = false;
      }
      show(true);
    }
    async function run(event) {
      var button = event.target.closest('[data-research-run]');
      if (!button || button !== buttons[action.selectedIndex] || button.disabled || pending) { return; }
      var inputs = fields().filter(function (field) { return !field.closest('.field').hidden; });
      var values = Object.fromEntries(inputs.map(function (field) { return [field.dataset.researchField, field.value]; }));
      clear();
      if (!back.hidden) { back.textContent = 'Return to Assistant'; }
      state.textContent = 'Searching…';
      pending = new AbortController();
      var searching = pending.signal;
      try {
        var reply = await request({package: provider.value, revision: selected.dataset.revision, action: action.value, values: values});
        if (searching.aborted) { return; }
        var result = selected.querySelector('[data-research-result]');
        result.innerHTML = reply.html;
        if (!assistant) { result.querySelectorAll('[data-research-select]').forEach(function (pick) { pick.remove(); }); }
        state.textContent = reply.changed ? 'Reload providers before searching again.' : 'Search complete. Review the response.';
        if (reply.changed) { retry.hidden = false; buttons.forEach(function (item) { item.disabled = true; }); }
        if (document.activeElement === button) { result.focus(); }
      } catch (_) {
        if (!searching.aborted) { state.textContent = 'Could not complete the search. Try again.'; }
      } finally {
        if (!searching.aborted) { pending = null; }
      }
    }
    // The Assistant frame has no scripts. Build proposals from host-approved actions only.
    // Nothing reads the conversation, and only the Research panel can dispatch a lookup.
    var assistant = document.querySelector('#tool-assistant iframe[name="assistant-panel"]');
    var back = panel.querySelector('[data-research-back]');
    var assisted = '/app/research/assisted';
    var attached, discovering;
    // Share only overlapping reads in this session. Later loads must recheck access.
    async function assistantActions() {
      var response = await fetch(assisted, {cache: 'no-store', redirect: 'error', headers: {[tag]: session}, signal: signal});
      if (response.status === 204) { return null; }
      if (!response.ok || response.headers.get(tag) !== session) { return ''; }
      return response.text();
    }
    async function connectAssistant() {
      var doc = assistant.contentDocument;
      var proposal = doc && doc.querySelector('[data-research-proposal]');
      if (!proposal || attached === doc) { return; }
      attached = doc;
      var fallback = doc.querySelector('[data-research-legacy]');
      var choices = proposal.querySelector('select');
      var inputs = proposal.querySelector('[data-research-inputs]');
      var review = proposal.querySelector('button');
      proposal.hidden = true;
      fallback.hidden = true;
      inputs.replaceChildren();
      choices.replaceChildren();
      var source = document.createElement('div');
      try {
        if (!discovering) { discovering = assistantActions().finally(function () { discovering = null; }); }
        var html = await discovering;
        if (signal.aborted || doc !== assistant.contentDocument) { return; }
        if (html === null) { fallback.hidden = false; return; }
        source.innerHTML = html;
      } catch (_) { return; }
      var actions = Array.from(source.querySelectorAll('[data-research-run]:not(:disabled)'));
      if (!actions.length) { return; }
      actions.forEach(function (button) {
        var name = button.closest('[data-research-plugin]').querySelector('h3').textContent;
        choices.add(new Option(name + ' — ' + button.textContent));
      });
      function pick() {
        var button = actions[choices.selectedIndex];
        var names = button.dataset.inputs.split(',');
        var section = button.closest('[data-research-plugin]');
        inputs.replaceChildren();
        section.querySelectorAll('[data-research-field]').forEach(function (field) {
          if (names.includes(field.dataset.researchField)) { inputs.append(field.closest('.field').cloneNode(true)); }
        });
      }
      pick();
      choices.addEventListener('change', pick, {signal: signal});
      review.addEventListener('click', function () {
        var button = actions[choices.selectedIndex];
        var section = button.closest('[data-research-plugin]').cloneNode(true);
        section.querySelectorAll('[data-research-run]').forEach(function (other) {
          if (other.dataset.researchRun !== button.dataset.researchRun) { other.closest('p').remove(); }
        });
        reset(true);
        back.textContent = 'Cancel and return to Assistant';
        back.hidden = false;
        content.append(section);
        populate();
        var values = Array.from(inputs.querySelectorAll('[data-research-field]'));
        fields().forEach(function (field) {
          var match = values.find(function (value) { return value.dataset.researchField === field.dataset.researchField; });
          if (match) { field.value = match.value; }
        });
        pick();
        show(true);
        toolStrip.open(panel);
        panel.querySelector('h2').focus();
        state.textContent = 'Review the fields and destination. Nothing has been sent.';
      }, {signal: signal});
      proposal.hidden = false;
    }
    if (assistant) {
      // A later direct search must never inherit an assisted dispatch.
      panel.addEventListener('toolclosed', function () { if (!back.hidden) { discover(); } }, {signal: signal});
      assistant.addEventListener('load', connectAssistant, {signal: signal});
      connectAssistant();
      back.addEventListener('click', function () {
        discover();
        toolStrip.open(assistant.closest('.tool-panel'));
        var review = assistant.contentDocument.querySelector('[data-research-proposal] button');
        (review || assistant).focus();
      }, {signal: signal});
    }
    signal.addEventListener('abort', function () {
      reset();
      if (attached) {
        var form = attached.querySelector('[data-research-proposal]');
        form.hidden = true;
        form.querySelector('[data-research-inputs]').replaceChildren();
      }
    });
    provider.addEventListener('change', chooseProvider, {signal: signal});
    action.addEventListener('change', chooseAction, {signal: signal});
    content.addEventListener('input', clear, {signal: signal});
    content.addEventListener('click', run, {signal: signal});
    retry.addEventListener('click', discover, {signal: signal});
    discover();
  }

  function productPanels(root) {
    var compact = matchMedia(COMPACT_QUERY);
    var narrow = matchMedia(NARROW_QUERY);
    root.querySelectorAll('.product-grid').forEach(function (grid) {
      var setters = new Map();
      var preview = grid.querySelector(':scope > .product-preview');
      var bar = preview.querySelector(':scope > .product-taskbar, :scope > .task-head > .product-taskbar');
      // Most tools wait until a person opens them. These are part of the item, and a narrow window shows them first.
      var toolsFirst = !!grid.querySelector(':scope > .product-tools[data-starts-open]');
      grid.querySelectorAll(':scope > .product-panel').forEach(function (panel) {
        var heading = panel.querySelector('h2');
        var name = panel.dataset.panelName || heading.textContent;
        var setup = panel.classList.contains('product-workspace');
        if (setup && grid.dataset.workspaceName) { heading.textContent = grid.dataset.workspaceName; }
        var title = document.createElement('div');
        var body = document.createElement('div');
        var toggle = makeButton('close-button');
        var opener = makeButton('product-panel-open');
        var group = panel.querySelector('[data-product-tabs]') || panel;
        var tabs = Array.from(group.querySelectorAll('[role="tab"]'));
        if (!tabs.length) { return; }
        var groupName = heading.textContent;
        heading.tabIndex = -1;
        function selectedIndex() { return Math.max(0, tabs.findIndex(function (tab) { return tab.getAttribute('aria-selected') === 'true'; })); }
        function shownTabs() { return tabs.filter(function (tab) { return !tab.hidden; }); }
        // One view is not a choice, so the heading names it. The right strip stays beside its open panel
        // and already has each view, so only a phone, which has no strip, shows a row of tabs for them.
        function arrangeTabs() {
          var row = shownTabs().length > 1 && (setup || !toolStrip || narrow.matches);
          tabs[0].parentElement.hidden = !row;
          if (!setup) { heading.textContent = row ? groupName : tabs[selectedIndex()].textContent; }
          return row;
        }
        body.id = group.dataset.productTabs + '-body';
        body.append(...Array.from(panel.children).filter(function (child) { return child !== heading; }));
        title.className = 'product-panel-heading';
        railIcon(toggle, setup ? railGlyphs.panel : railGlyphs.panelRight);
        railLabel(toggle, 'Close ' + name);
        toggle.setAttribute('aria-controls', body.id);
        toggle.setAttribute('aria-expanded', 'true');
        heading.replaceWith(title);
        title.append(heading, toggle);
        panel.append(body);
        if (!setup) resizePanel(panel, group.dataset.productTabs, name === 'Assistant' ? 400 : 520);
        // A closed panel leaves an icon strip. A phone has no room for one, so there a
        // named button waits in the workspace header.
        var icons = tabs.map(function (tab) {
          var label = tab.textContent;
          var icon = stripButton(label, railGlyphs[label] || railGlyphs.Request, body.id);
          icon.addEventListener('click', function () {
            var showing = !panel.hidden && tab.getAttribute('aria-selected') === 'true';
            tab.click();
            setOpen(!showing, true);
          });
          new MutationObserver(syncIcons).observe(tab, {attributes: true, attributeFilter: ['aria-selected', 'hidden']});
          return icon;
        });
        var strip;
        if (setup) {
          strip = document.createElement('div');
          strip.className = 'product-strip';
          strip.setAttribute('role', 'group');
          strip.setAttribute('aria-label', name);
          strip.append(...icons);
          panel.before(strip);
        } else {
          itemButtons.set(panel, icons);
        }
        function syncIcons() {
          arrangeTabs();
          opener.hidden = !panel.hidden || !shownTabs().length;
          icons.forEach(function (icon, i) {
            icon.hidden = tabs[i].hidden;
            icon.setAttribute('aria-expanded', String(!panel.hidden && tabs[i].getAttribute('aria-selected') === 'true'));
          });
          if (toolStrip) { toolStrip.sync(); }
        }
        // The opener shows only on a phone, where the header has room for one short word.
        opener.textContent = panel.dataset.shortName || name;
        opener.setAttribute('aria-controls', body.id);
        opener.setAttribute('aria-expanded', 'false');
        if (!bar) {
          bar = document.createElement('header');
          bar.className = 'product-taskbar product-taskbar-panels';
          preview.prepend(bar);
        }
        if (setup) { bar.prepend(opener); } else { bar.append(opener); }
        function setOpen(open, focus, adapting) {
          if (!open && body.contains(document.activeElement)) { focus = true; }
          if (open && (compact.matches || narrow.matches) && !adapting) {
            setters.forEach(function (set, other) { if (other !== panel) { set(false, false, true); } });
          }
          if (open && !adapting && toolStrip && (!setup || compact.matches)) { toolStrip.closeTools(); }
          panel.hidden = !open;
          if (strip) { strip.hidden = open; }
          syncIcons();
          panel.dataset.collapsed = open ? 'no' : 'yes';
          if (bar.classList.contains('product-taskbar-panels')) {
            bar.hidden = !Array.from(bar.children).some(function (child) { return !child.hidden; });
          }
          if (focus) {
            var selected = selectedIndex();
            (open ? (arrangeTabs() ? tabs[selected] : heading) : narrow.matches ? opener : icons[selected]).focus();
          }
        }
        setters.set(panel, setOpen);
        panelSetters.set(panel, setOpen);
        setOpen(setup ? !narrow.matches && !(toolsFirst && matchMedia(CROWDED_QUERY).matches) : toolsFirst, false, true);
        narrow.addEventListener('change', syncIcons);
        toggle.addEventListener('click', function () { setOpen(panel.hidden, true); });
        opener.addEventListener('click', function () { setOpen(true, true); });
      });
      var tools = grid.querySelector(':scope > .product-tools');
      // A workspace that is still loading, or has no open item, shows no tools for it.
      var host = grid.closest('section[id]');
      if (toolStrip && tools && host) {
        new MutationObserver(function () { if (host.isConnected) { toolStrip.showItemTools(host.closest('#main')); } })
          .observe(host, {attributes: true, attributeFilter: ['hidden']});
      }
      function arrange() {
        if (!tools) { return; }
        // Keep reading and focus order in sync with the visual mobile layout.
        var active = document.activeElement;
        if (narrow.matches && !toolsFirst) { grid.insertBefore(tools, preview); }
        else { grid.insertBefore(tools, preview.nextSibling); }
        if (tools.contains(active) && document.activeElement !== active) { active.focus({preventScroll: true}); }
      }
      arrange();
      narrow.addEventListener('change', function () {
        if (narrow.matches) { setters.forEach(function (set) { set(false, false, true); }); }
        arrange();
      });
      compact.addEventListener('change', function () {
        var open = Array.from(setters.keys()).filter(function (panel) { return !panel.hidden; });
        if (compact.matches && open.length > 1) { setters.get(tools)(false, false, true); }
      });
    });
  }
  // The rail opens to show names. It stays as the person left it, on every page, for this
  // tab's session. It is a layout preference only.
  function setupRail() {
    var rail = document.querySelector('.app-rail');
    var toggle = rail && rail.querySelector('.rail-toggle');
    if (!toggle) { return; }
    var narrow = matchMedia(NARROW_QUERY);
    var compact = matchMedia(COMPACT_QUERY);
    var key = 'linchpin-rail';
    function choice() { try { return sessionStorage.getItem(key); } catch (_) { return null; } }
    function set(open) {
      rail.dataset.rail = open ? 'open' : 'closed';
      toggle.setAttribute('aria-expanded', String(open));
      // The phone bar shows some places already, so its button opens the rest and has a visible name.
      toggle.querySelector('.rail-label').textContent = narrow.matches ? 'More' : 'Menu';
      toggle.querySelector('path').setAttribute('d', !narrow.matches ? (open ? railGlyphs.closeRail : railGlyphs.openRail) : open ? railGlyphs.close : railGlyphs.more);
      toggle.title = narrow.matches ? '' : open ? 'Close menu' : 'Open menu';
      syncInert();
    }
    function settle() {
      // A tablet has no room for the names beside a list, so there the rail starts closed.
      set(!narrow.matches && (choice() || (compact.matches ? 'closed' : 'open')) === 'open');
    }
    rail.dataset.railReady = '';
    toggle.hidden = false;
    settle();
    toggle.addEventListener('click', function () {
      var open = rail.dataset.rail !== 'open';
      set(open);
      if (narrow.matches) { return; }
      try { sessionStorage.setItem(key, open ? 'open' : 'closed'); } catch (_) { /* The default stays. */ }
    });
    return {settle: settle, open: function () { set(true); }, close: function () {
      if (narrow.matches && rail.dataset.rail === 'open') { set(false); toggle.focus(); }
    }};
  }
  var railState = setupRail();
  [NARROW_QUERY, COMPACT_QUERY].forEach(function (query) {
    matchMedia(query).addEventListener('change', function () { if (railState) { railState.settle(); } });
  });
  document.addEventListener('keydown', function (event) { if (event.key === 'Escape' && railState) { railState.close(); } });
  // Ordinary buttons remain individually tabbable. Arrow keys move focus only;
  // Enter/Space activate, so inspection never changes merely by moving focus.
  function previewNavigator(container) {
    container.addEventListener('keydown', function (event) {
      var buttons = Array.from(container.querySelectorAll('button:not(:disabled)'));
      var index = buttons.indexOf(document.activeElement);
      if (index < 0) { return; }
      var target = event.key === 'Home' ? 0 : event.key === 'End' ? buttons.length - 1 :
        (event.key === 'ArrowDown' || event.key === 'ArrowRight') ? Math.min(index + 1, buttons.length - 1) :
        (event.key === 'ArrowUp' || event.key === 'ArrowLeft') ? Math.max(index - 1, 0) : -1;
      if (target < 0) { return; }
      event.preventDefault();
      buttons[target].focus();
    });
  }
  function signContext(root) {
    var overlay = root.querySelector('#sign-overlay');
    if (!overlay) { return; }
    var narrow = matchMedia(NARROW_QUERY);
    previewNavigator(root.querySelector('#sign-page-list'));
    var label = root.querySelector('#sign-page-label');
    var title = root.querySelector('#sign-pkg-title');
    var taskTitle = root.querySelector('#sign-task-title');
    var taskMeta = root.querySelector('#sign-task-meta');
    var status = root.querySelector('#sign-status');
    function updateTask() {
      var unopened = !root.querySelector('#sign-unopened').hidden;
      taskTitle.textContent = unopened ? 'Draft not open' : title.value.trim() || 'Untitled request';
      taskMeta.textContent = unopened ? '' : label.textContent && !root.querySelector('#sign-viewer').hidden ? label.textContent : 'Draft request';
      // The header already shows the page, so that message is only for assistive technology.
      status.classList.toggle('visually-hidden', status.textContent === taskMeta.textContent);
    }
    title.addEventListener('input', updateTask);
    new MutationObserver(updateTask).observe(status, {childList: true, characterData: true, subtree: true});
    new MutationObserver(updateTask).observe(label, {childList: true, characterData: true, subtree: true});
    // The message stands below the header while the workspace shows. Before that, it says why there is none.
    var workspace = root.querySelector('#sign-workspace');
    function placeStatus() { if (!workspace.hidden) { workspace.querySelector('.task-head').append(status); } }
    placeStatus();
    new MutationObserver(placeStatus).observe(workspace, {attributes: true, attributeFilter: ['hidden']});
    var viewer = root.querySelector('#sign-viewer');
    var instruction = root.querySelector('#sign-empty-instruction');
    var replace = root.querySelector('#sign-drop-replace');
    function updateEmpty() { instruction.hidden = !viewer.hidden; replace.hidden = viewer.hidden; }
    new MutationObserver(function () { updateTask(); updateEmpty(); }).observe(viewer, {attributes: true, attributeFilter: ['hidden']});
    // On a phone, a newly chosen PDF hands off to the preview once its first page
    // has painted. The module clears data-outcome on a file change, then writes
    // painted or failed; only that first outcome counts.
    var handoff = false;
    // The drop zone wraps the one PDF input; drops hand the file to it so the module sees an ordinary change.
    var fileInput = root.querySelector('#sign-file');
    var drop = root.querySelector('[data-sign-drop]');
    function hasPdf(event) { return Array.from(event.dataTransfer && event.dataTransfer.types || []).indexOf('Files') !== -1; }
    ['dragenter', 'dragover'].forEach(function (name) {
      drop.addEventListener(name, function (event) {
        if (!hasPdf(event)) { return; }
        event.preventDefault();
        drop.classList.add('is-dragging');
      });
    });
    drop.addEventListener('dragleave', function () { drop.classList.remove('is-dragging'); });
    drop.addEventListener('drop', function (event) {
      drop.classList.remove('is-dragging');
      if (!hasPdf(event)) { return; }
      event.preventDefault();
      if (!event.dataTransfer.files.length || fileInput.disabled) { return; }
      fileInput.files = event.dataTransfer.files;
      fileInput.dispatchEvent(new Event('change', {bubbles: true}));
    });
    // On a phone the panel stands before the page. It closes after a person adds a field, so that they see it.
    // The module has put the field on the page and the focus on the field before this listener runs.
    workspace.addEventListener('click', function (event) {
      if (!event.target.closest('#sign-field-add')) { return; }
      var field = document.activeElement;
      if (!narrow.matches || !field || !field.closest('#sign-overlay')) { return; }
      panelSetters.get(root.querySelector('.product-tools'))(false, false, true);
      field.focus();
      field.scrollIntoView({block: 'center'});
    });
    // Field tools open once, the first time a page is ready to place fields on.
    var toolsOpened = false;
    new MutationObserver(function () {
      if (viewer.hidden || toolsOpened) { return; }
      toolsOpened = true;
      var tools = root.querySelector('.product-tools');
      if (tools.dataset.collapsed === 'yes' && !narrow.matches) { tools.querySelector('.product-panel-heading button').click(); }
    }).observe(viewer, {attributes: true, attributeFilter: ['hidden']});
    root.querySelector('#sign-file').addEventListener('change', function () { handoff = matchMedia(NARROW_QUERY).matches; });
    new MutationObserver(function () {
      var outcome = viewer.getAttribute('data-outcome');
      if (!handoff || !outcome) { return; }
      handoff = false;
      if (outcome !== 'painted') { return; }
      var panel = root.querySelector('.product-workspace');
      if (panel.dataset.collapsed !== 'yes') { panel.querySelector('.product-panel-heading button').click(); }
      viewer.focus();
      viewer.scrollIntoView({block: 'start'});
    }).observe(viewer, {attributes: true, attributeFilter: ['data-outcome']});
    updateEmpty();
    updateTask();
  }
  // Record belongs to the shell, not to a page, so a recording continues when the app changes.
  var endRecording;
  var closeTranscripts;
  var wantedTranscript = new URLSearchParams(location.search).get('session');
  var openTranscript = function (id) { location.assign('/app/capture?session=' + encodeURIComponent(id)); };
  function recordTool() {
    var tool = document.getElementById('tool-record');
    if (!tool || !toolStrip) { return; }
    import('/app/capture/tool.js').then(function (module) {
      if (!tool.isConnected) return;
      endRecording = module.mountRecorder(tool, {
        button: document.querySelector('.tool-strip [aria-controls="tool-record"]'),
        open: function (id) { toolStrip.showPage(); openTranscript(id); },
        problem: function (message) { toolStrip.open(tool); say(message); }
      });
    }).catch(function () {
      tool.querySelector('[data-status]').textContent = 'Record could not start. Reload the page to try again.';
    });
  }
  function transcripts(root) {
    if (closeTranscripts) { closeTranscripts(); closeTranscripts = null; }
    var page = root.querySelector('[data-transcripts]');
    if (!page) { return; }
    var wanted = wantedTranscript;
    wantedTranscript = null;
    import('/app/capture/tool.js').then(function (module) {
      if (page.isConnected) { closeTranscripts = module.mountTranscripts(page, wanted); }
    }).catch(function () {
      page.querySelector('[data-search-status]').textContent = 'Transcripts could not start. Reload the page to try again.';
    });
  }
  // The arrow keys move through the pages of Convert. The app module makes the buttons.
  function convertContext(root) {
    var pages = root.querySelector('#convert-page-list');
    if (pages) { previewNavigator(pages); }
  }
  // Keep the scroll hints and keyboard focus clear of the pinned cells.
  function dataTables(root) {
    root.querySelectorAll('.data-scroll').forEach(function (region) {
      var table = region.querySelector('.data-table');
      function edges() {
        region.toggleAttribute('data-more-left', region.scrollLeft > 0);
        region.toggleAttribute('data-more-right', region.scrollLeft + region.clientWidth < region.scrollWidth - 1);
      }
      var resize = new ResizeObserver(function () {
        region.style.scrollPadding = (table.tHead.offsetHeight + 6) + 'px 8px 6px ' + (table.rows[0].cells[0].offsetWidth + 6) + 'px';
        edges();
      });
      resize.observe(region);
      resize.observe(table);
      region.addEventListener('scroll', edges, {passive: true});
      // Native tabbing can leave a partially visible control cut off at either edge.
      region.addEventListener('focusin', function (event) {
        if (event.target.closest('td')) { event.target.scrollIntoView({block: 'nearest', inline: 'nearest'}); }
      });
    });
  }
  dataTables(document);
  productTabs(document);
  productPanels(document);
  signContext(document);
  convertContext(document);
  if (toolStrip) { toolStrip.showItemTools(document); }
  recordTool();
  transcripts(document);

  var releasePreview = function () {};
  function shareFiles(root) {
    var share = root.querySelector('#share-compose');
    if (!share) { return; }
    var files = document.getElementById('share-files');
    var addFiles = document.getElementById('share-add-files');
    var fileList = document.getElementById('share-file-list');
    previewNavigator(fileList);
    var preview = document.getElementById('share-file-preview');
    var description = document.getElementById('share-file-description');
    var previewHeading = document.getElementById('share-preview-heading');
    var fileView = document.getElementById('share-file-view');
    var dropText = document.querySelector('#share-files-replace .sign-drop-link');
    var previousFile = document.getElementById('share-file-prev');
    var nextFile = document.getElementById('share-file-next');
    var taskMeta = document.getElementById('share-task-meta');
    var fileIndex = 0;
    var previewed = 0;
    // The preview is drawn on a canvas, so no page needs a policy that allows object URLs.
    releasePreview = function () {
      previewed += 1;
      preview.hidden = true;
      preview.width = preview.height = 0;
    };
    async function drawPreview(file) {
      var request = previewed;
      try {
        var image = await createImageBitmap(file);
        if (request === previewed) {
          var scale = Math.min(1, 2048 / Math.max(image.width, image.height));
          preview.width = Math.max(1, Math.round(image.width * scale));
          preview.height = Math.max(1, Math.round(image.height * scale));
          preview.getContext('2d').drawImage(image, 0, 0, preview.width, preview.height);
          preview.setAttribute('aria-label', 'Preview of ' + file.name);
          preview.hidden = false;
        }
        image.close();
      } catch (_) {
        if (request === previewed) { description.textContent = 'The image preview could not be opened. Your recipient still gets the file.'; }
      }
    }
    // The same units as the review and the Sent page.
    function sizeWords(bytes) {
      if (bytes < 1000) { return bytes + ' B'; }
      var unit = bytes < 1e6 ? ['KB', 1e3] : bytes < 1e9 ? ['MB', 1e6] : ['GB', 1e9];
      return (bytes / unit[1]).toLocaleString(undefined, {maximumFractionDigits: unit[0] === 'KB' ? 0 : 1}) + ' ' + unit[0];
    }
    function selectFile(index) {
      releasePreview();
      fileIndex = index;
      var file = files.files[index];
      fileView.hidden = !file;
      dropText.textContent = file ? 'Choose files to replace all of these' : 'Choose files';
      var focused = document.activeElement;
      previousFile.hidden = nextFile.hidden = files.files.length < 2;
      previousFile.disabled = index === 0;
      nextFile.disabled = index + 1 >= files.files.length;
      if (files.files.length > 1) {
        if (focused === previousFile && previousFile.disabled) { nextFile.focus(); }
        if (focused === nextFile && nextFile.disabled) { previousFile.focus(); }
      }
      Array.from(fileList.querySelectorAll('button')).forEach(function (button, position) {
        button.setAttribute('aria-pressed', String(position === index));
      });
      previewHeading.textContent = file ? file.name + ', ' + sizeWords(file.size) : '';
      if (!file) { description.textContent = ''; return; }
      var raster = /^(image\/png|image\/jpeg|image\/webp|image\/gif)$/.test(file.type);
      description.textContent = raster ? '' : 'There is no preview for this type of file. Your recipient still gets the file.';
      if (raster) { drawPreview(file); }
    }
    function listFiles(index) {
      fileList.replaceChildren();
      Array.from(files.files).forEach(function (file, position) {
        var button = makeButton('row');
        var item = document.createElement('li');
        var label = document.createElement('span');
        var name = document.createElement('span');
        var type = document.createElement('small');
        var mime = file.type.toLowerCase();
        var kind = mime.startsWith('image/') ? 'Image' : mime.startsWith('audio/') ? 'Sound' : /csv|spreadsheet|excel/.test(mime) ? 'Table' : 'Document';
        var icon = drawIcon(railGlyphs[kind]);
        icon.setAttribute('class', 'icon');
        label.className = 'grow';
        name.textContent = file.name;
        type.textContent = file.type || 'Unknown type';
        label.append(name, type);
        button.append(icon, label);
        button.addEventListener('click', function () {
          selectFile(position);
          if (matchMedia(NARROW_QUERY).matches) {
            var panel = share.querySelector('.product-workspace');
            if (panel.dataset.collapsed !== 'yes') { panel.querySelector('.product-panel-heading button').click(); }
            previewHeading.focus();
            previewHeading.scrollIntoView({block: 'nearest'});
          }
        });
        item.append(button);
        fileList.append(item);
      });
      selectFile(index);
      var total = files.files.length;
      taskMeta.textContent = (total === 0 ? '' : total === 1 ? '1 file. ' : total + ' files. ') + 'Nothing is shared until you publish.';
    }
    // Replace the selection, then reuse the #share-files change path (listFiles, WASM review).
    function replaceFiles(list) {
      var transfer = new DataTransfer();
      Array.from(list).forEach(function (file) { transfer.items.add(file); });
      files.files = transfer.files;
      files.dispatchEvent(new Event('change', {bubbles: true}));
    }
    files.addEventListener('change', function () { listFiles(0); });
    addFiles.addEventListener('change', function () {
      if (!addFiles.files.length) { return; }
      var firstAdded = files.files.length;
      var combined = [...files.files, ...addFiles.files];
      addFiles.value = '';
      replaceFiles(combined);
      selectFile(firstAdded);
    });
    // Drop support is additive to the picker. Keyboard users use the labelled input.
    var dropZone = share.querySelector('[data-share-drop]');
    var dragDepth = 0;
    function hasFiles(event) { return Array.from(event.dataTransfer && event.dataTransfer.types || []).indexOf('Files') !== -1; }
    dropZone.addEventListener('dragenter', function (event) {
      if (!hasFiles(event)) { return; }
      event.preventDefault();
      dragDepth += 1;
      dropZone.classList.add('is-dragging');
    });
    dropZone.addEventListener('dragover', function (event) {
      if (!hasFiles(event)) { return; }
      event.preventDefault();
      event.dataTransfer.dropEffect = 'copy';
    });
    dropZone.addEventListener('dragleave', function () {
      dragDepth = Math.max(0, dragDepth - 1);
      if (dragDepth === 0) { dropZone.classList.remove('is-dragging'); }
    });
    dropZone.addEventListener('drop', function (event) {
      if (!hasFiles(event)) { return; }
      event.preventDefault();
      dragDepth = 0;
      dropZone.classList.remove('is-dragging');
      if (event.dataTransfer.files.length) { replaceFiles(event.dataTransfer.files); }
    });
    previousFile.addEventListener('click', function () { selectFile(fileIndex - 1); });
    nextFile.addEventListener('click', function () { selectFile(fileIndex + 1); });
    files.form.addEventListener('reset', function () { queueMicrotask(function () { listFiles(0); }); });
    listFiles(0);
    // Draft can open Share with one file. It arrives as a normal selection, so review stays the same.
    if (window.opener) {
      var ready = function () {
        if (!share.hidden) { window.opener.postMessage('linchpin:share-ready', location.origin); return true; }
        return false;
      };
      var takeFile = function (event) {
        if (event.origin !== location.origin || event.source !== window.opener || !event.data ||
            event.data.type !== 'linchpin:share-file' || !(event.data.file instanceof File) || files.files.length) { return; }
        window.removeEventListener('message', takeFile);
        replaceFiles([event.data.file]);
      };
      window.addEventListener('message', takeFile);
      if (!ready()) {
        new MutationObserver(function (_, observer) { if (ready()) { observer.disconnect(); } }).observe(share, {attributes: true, attributeFilter: ['hidden']});
      }
    }
  }
  shareFiles(document);

  // The whole row opens its item. The name stays the real link or button, for the keyboard and a screen reader.
  document.addEventListener('click', function (event) {
    var row = event.target.closest('.list-table tbody tr');
    if (!row || event.target.closest('a, button, input, select, label, .cell-actions') || String(getSelection())) { return; }
    var open = row.querySelector('th :is(a, .link-button)');
    if (open) { open.dispatchEvent(new MouseEvent('click', {bubbles: true, cancelable: true, ctrlKey: event.ctrlKey, metaKey: event.metaKey, shiftKey: event.shiftKey})); }
  });

  // Switch between places in memory, so that unfinished Share and Sign work stays in this tab
  // (ADR 0027). A page without a session tag does not start this, and normal links work without it.
  // Never write files, keys, draft text or protected responses to browser storage or caches.
  var frame = document.querySelector('.staff-shell[data-session-tag]');
  if (frame) {
    var session = frame.dataset.sessionTag;
    delete frame.dataset.sessionTag;
    setupResearch(session);
    var editor = document.getElementById('draft-editor');
    if (editor) {
      editor.addEventListener('draft-lock', function () { if (researchView) { researchView.abort(); } });
      editor.addEventListener('draft-unlock', function (event) { if (event.detail) { setupResearch(event.detail); } });
    }
    window.addEventListener('pagehide', function () { if (researchView) { researchView.abort(); } });
  }
  // Draft owns the editor lifetime and its unsaved-work prompt.
  if (frame && !document.getElementById("draft-editor")) {
    var paths = new Set(['/app/', '/app/search', '/app/share', '/app/share/sent', '/app/sign', '/app/sign/drafts', '/app/sign/records', '/app/convert', '/app/capture', '/app/admin', '/app/settings', '/app/profile']);
    var retained = new Map();
    var current = location.pathname;
    var switching = false;
    var requested = null;
    var main = document.getElementById('main');
    var rail = document.querySelector('.app-rail');
    // The apps that keep one unfinished item in this tab, and what to call it.
    var KEEPS = {
      '/app/sign': {busy: 'signBusy', kind: 'signature request', loss: 'Only what you saved as a draft is kept.', name: function (root) {
        var title = root.querySelector('#sign-pkg-title');
        return title && title.value.trim() || 'Untitled request';
      }},
      '/app/share': {busy: 'shareBusy', kind: 'share', loss: '', name: function (root) {
        var input = root.querySelector('#share-files');
        var chosen = input ? Array.from(input.files) : [];
        return !chosen.length ? 'Untitled share' : chosen[0].name + (chosen.length > 1 ? ' and ' + (chosen.length - 1) + ' more' : '');
      }},
      '/app/convert': {busy: 'convertBusy', kind: 'conversion', loss: 'Linchpin does not keep the text.', name: function (root) {
        return root.querySelector('#convert-file-name').textContent || 'Untitled file';
      }}
    };
    // The unfinished item of one app, or null.
    function unfinished(path) {
      var app = KEEPS[path];
      var root = path === current ? main : retained.get(path);
      if (!root || !(document.body.dataset[app.busy] || Array.from(dirty).some(function (form) { return root.contains(form); }))) { return null; }
      return {path: path, kind: app.kind, loss: app.loss, name: app.name(root)};
    }
    function allUnfinished() { return Object.keys(KEEPS).map(unfinished).filter(Boolean); }
    // Work that is out of view is marked in the rail and listed on Home.
    function showUnfinished() {
      var away = allUnfinished().filter(function (item) { return item.path !== current; });
      Object.keys(KEEPS).forEach(function (path) {
        var link = rail.querySelector('a[href="' + path + '"]');
        if (!link) { return; }
        var marked = away.some(function (item) { return item.path === path; });
        link.toggleAttribute('data-unfinished', marked);
        if (marked) { link.title = 'Unfinished work'; } else { link.removeAttribute('title'); }
      });
      var old = main.querySelector('[data-continue-list]');
      if (old) { old.remove(); }
      var title = main.querySelector('h1');
      if (current !== '/app/' || !away.length || !title) { return; }
      var section = document.createElement('section');
      section.dataset.continueList = '';
      section.setAttribute('aria-labelledby', 'continue-heading');
      var heading = document.createElement('h2');
      heading.id = 'continue-heading';
      heading.textContent = 'Continue';
      var list = document.createElement('ul');
      list.className = 'workspace-items';
      away.forEach(function (item) {
        var row = document.createElement('li');
        var link = document.createElement('a');
        var name = document.createElement('strong');
        var note = document.createElement('span');
        link.className = 'workspace-item';
        link.href = item.path;
        link.dataset.continue = '';
        name.textContent = item.name;
        note.textContent = 'Unfinished ' + item.kind + ', kept only in this tab';
        link.append(name, note);
        row.append(link);
        list.append(row);
      });
      section.append(heading, list);
      title.after(section);
    }
    // An upload or a save can finish after the person has moved on.
    new MutationObserver(showUnfinished).observe(document.body, {attributes: true, attributeFilter: ['data-sign-busy', 'data-share-busy', 'data-convert-busy']});
    // New work needs a page load, which clears everything kept in this tab. Name what that is.
    function askBeforeNew(path, lost) {
      var mine = lost.find(function (item) { return item.path === path; });
      var others = lost.filter(function (item) { return item !== mine; });
      var dialog = document.createElement('dialog');
      dialog.className = 'ask-dialog';
      dialog.setAttribute('aria-labelledby', 'ask-heading');
      var heading = document.createElement('h2');
      heading.id = 'ask-heading';
      heading.textContent = 'Continue or start new?';
      dialog.append(heading);
      lost.forEach(function (item) {
        var text = document.createElement('p');
        text.textContent = 'Starting new clears your unfinished ' + item.kind + ' \u201c' + item.name + '\u201d from this tab. ' + item.loss;
        dialog.append(text);
      });
      var actions = document.createElement('div');
      actions.className = 'product-actions';
      function choice(look, label, run) {
        var button = makeButton(look, label);
        button.addEventListener('click', function () { dialog.close(); run(); });
        actions.append(button);
      }
      var keep = mine || others[0];
      choice('main-button', 'Continue \u201c' + keep.name + '\u201d', function () { switchApp(keep.path, true); });
      choice('danger-button', 'Start new', function () { agreedToLeave = true; location.assign(path); });
      choice('quiet-button', 'Cancel', function () {});
      dialog.append(actions);
      dialog.addEventListener('close', function () { dialog.remove(); });
      document.body.append(dialog);
      dialog.showModal();
    }
    function leave(path) {
      if (researchView) { researchView.abort(); }
      requested = null;
      releasePreview();
      retained.clear();
      dirty.clear();
      delete document.body.dataset.shareBusy;
      delete document.body.dataset.signBusy;
      delete document.body.dataset.convertBusy;
      delete document.body.dataset.busy;
      if (endRecording) { endRecording(); }
      main.replaceChildren();
      location.replace(path);
    }
    function editingNonWorkspaceForm() {
      return !KEEPS[current] && Array.from(dirty).some(function (form) { return main.contains(form); });
    }
    function bootFailed(app) {
      var heading = document.createElement('h1');
      var message = document.createElement('p');
      var link = document.createElement('a');
      heading.textContent = app;
      message.textContent = app + ' could not start here. Open it in a new tab to keep your other work in this tab.';
      link.href = current;
      link.target = '_blank';
      link.rel = 'noopener';
      link.textContent = 'Open ' + app + ' in a new tab';
      main.replaceChildren(heading, message, link);
      delete document.body.dataset[app.toLowerCase() + 'Busy'];
      say(app + ' could not start in this workspace.');
      main.focus();
    }
    openTranscript = function (id) {
      wantedTranscript = id;
      if (current === '/app/capture') { transcripts(main); } else { switchApp('/app/capture', true); }
    };
    // `query` is the body of a list filter or a search. It never goes in the URL.
    async function switchApp(path, push, query) {
      if (switching) { requested = {path: path, push: push, query: query}; return; }
      if (path === current && !query) { return; }
      if (editingNonWorkspaceForm()) {
        if (!push) { history.replaceState(null, '', current); }
        say('Finish or discard the current form before switching workspaces.');
        return;
      }
      switching = true;
      var swapped = false;
      try {
        var response = await fetch(path, {method: query ? 'POST' : 'GET', body: query, cache: 'no-store', redirect: 'error', headers: {'X-Linchpin-Navigation': '1'}});
        if (response.status === 401 || response.status === 403) { leave(path); return; }
        if (!response.ok) { throw new Error('unavailable'); }
        if (response.headers.get('X-Linchpin-Session-Tag') !== session) { leave(path); return; }
        var view = new DOMParser().parseFromString(await response.text(), 'text/html');
        var next = view.querySelector('.staff-shell > #main');
        var nextRail = view.querySelector('.app-rail');
        if (!next || !nextRail) { throw new Error('unavailable'); }
        const recordingRevoked = document.body.dataset.captureBusy && !view.getElementById('tool-record');
        var saved = retained.get(path);
        var app = {'/app/sign': 'Sign', '/app/share': 'Share', '/app/convert': 'Convert'}[path];
        var boot = !saved && app && next.querySelector('script[src="' + path + '/boot.js"]');
        next.querySelectorAll('script').forEach(function (script) { script.remove(); });
        if (KEEPS[current]) { retained.set(current, main); }
        else { main.querySelectorAll('form[data-guard]').forEach(function (form) { dirty.delete(form); }); }
        var replacement = saved || document.importNode(next, true);
        localTimes(replacement);
        main.replaceWith(replacement);
        main = replacement;
        retained.delete(path);
        if (!saved) { enhanceChoices(main, makeButton, offerCreation); rowActions(main); liveLists(main); dataTables(main); productTabs(main); productPanels(main); signContext(main); convertContext(main); shareFiles(main); }
        transcripts(main);
        swapped = true;
        current = path;
        document.title = view.title;
        rail.replaceChildren(...Array.from(nextRail.children).map(function (child) { return document.importNode(child, true); }));
        railState = setupRail();
        if (toolStrip) {
          if (researchView) { researchView.abort(); }
          toolStrip.refreshAppTools(view);
          setupResearch(session);
          toolStrip.showItemTools(main);
        }
        if (push && path !== location.pathname) { history.pushState(null, '', path); }
        if (boot) {
          try { await import(path + '/boot.js'); }
          catch (_) { bootFailed(app); return; }
        }
        showUnfinished();
        say(recordingRevoked ? 'Access to Record changed. Recording stopped. The last part may not have been saved.' : '');
        main.focus();
      } catch (_) {
        if (!push && !swapped) { history.replaceState(null, '', current); }
        say(swapped ? 'Part of this workspace could not load. Reload when it is safe to leave.' : 'Cannot open that workspace. Reconnect and try again.');
      } finally {
        switching = false;
        if (requested) {
          var nextRequest = requested;
          requested = null;
          switchApp(nextRequest.path, nextRequest.push, nextRequest.query);
        }
      }
    }
    document.addEventListener('click', function (event) {
      var link = event.target.closest('a[href]');
      if (!link || link.target || link.hasAttribute('download') || event.defaultPrevented || event.button !== 0 ||
          event.ctrlKey || event.altKey || event.shiftKey || event.metaKey) { return; }
      var url = new URL(link.href);
      if (url.origin !== location.origin || url.hash || url.search || !paths.has(url.pathname)) { return; }
      // New request, New share and the tasks on Home start new work. The app's own rail link and
      // Continue go back to the work that is there.
      if (KEEPS[url.pathname] && link.closest('nav nav, #main') && !('continue' in link.dataset) &&
          (url.pathname === current || retained.has(url.pathname))) {
        var lost = allUnfinished();
        if (document.body.dataset.captureBusy) {
          event.preventDefault();
          say('Finish the recording before you start new work.');
        } else if (lost.length) {
          event.preventDefault();
          askBeforeNew(url.pathname, lost);
        }
        return;
      }
      if (url.pathname === current && link.closest('nav nav')) { return; }
      event.preventDefault();
      switchApp(url.pathname, true);
    });
    document.addEventListener('submit', function (event) {
      var form = event.target;
      var path = form.matches('.list-filter') && new URL(form.action).pathname;
      if (event.defaultPrevented || !paths.has(path)) { return; }
      event.preventDefault();
      switchApp(path, true, new URLSearchParams(new FormData(form)));
    });
    window.addEventListener('popstate', function () {
      if (paths.has(location.pathname)) { switchApp(location.pathname, false); }
      else { location.reload(); }
    });
    window.addEventListener('pageshow', function (event) {
      if (event.persisted) { leave(location.pathname); }
    });
  }

  if (!('serviceWorker' in navigator)) { return; }
  var had = !!navigator.serviceWorker.controller;
  var bar = document.getElementById('update');
  var btn = document.getElementById('update-now');
  var offer = function (reg) {
    bar.hidden = false;
    btn.onclick = function () {
      if (hasWork()) { say('Finish or discard your current work, then update.'); return; }
      reg.waiting.postMessage('skip-waiting');
    };
  };
  navigator.serviceWorker.register('/app/sw.js', { scope: '/app/' }).then(function (reg) {
    if (reg.waiting && had) { offer(reg); }
    reg.addEventListener('updatefound', function () {
      var w = reg.installing;
      w.addEventListener('statechange', function () {
        if (w.state === 'installed' && navigator.serviceWorker.controller) { offer(reg); }
      });
    });
  });
  var reloading = false;
  navigator.serviceWorker.addEventListener('controllerchange', function () {
    if (!had || reloading) { return; }
    if (hasWork()) {
      say('An update is ready. Reload after finishing or discarding your current work.');
      return;
    }
    reloading = true;
    location.reload();
  });
})();
