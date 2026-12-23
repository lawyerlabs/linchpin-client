'use strict';
(function () {
  /* Mirrors @media (max-width: 1100px) and (max-width: 700px) in shell.css. */
  var COMPACT_QUERY = '(max-width: 1100px)';
  var NARROW_QUERY = '(max-width: 700px)';
  var dirty = new Set();
  var net = document.getElementById('net');
  var say = function (t) { net.textContent = t; };
  var hasWork = function () {
    return dirty.size > 0 || !!document.body.dataset.captureBusy || !!document.body.dataset.shareBusy || !!document.body.dataset.signBusy || !!document.body.dataset.busy;
  };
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
  document.addEventListener('reset', function (event) { dirty.delete(event.target); });
  window.addEventListener('beforeunload', function (e) {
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
        var button = document.createElement('button');
        var panel = document.createElement('div');
        button.type = 'button';
        button.id = id + '-tab';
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
          var target = {ArrowLeft: (i + buttons.length - 1) % buttons.length,
                        ArrowRight: (i + 1) % buttons.length, Home: 0, End: buttons.length - 1}[event.key];
          if (target === undefined) { return; }
          event.preventDefault();
          select(target, true);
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
    info: 'M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0zM12 11v6M12 7v1',
    Request: 'M8 6h12M8 12h12M8 18h12M3 6h1M3 12h1M3 18h1',
    Document: 'M14 3H6v18h12V7zM14 3v5h4M9 12h6M9 16h6',
    Files: 'M8 3h8l4 4v12H8zM16 3v4h4M4 7v15h12',
    Fields: 'm4 20 2-6L17 3l4 4L10 18zM14 6l4 4',
    Review: 'M9 5h9v16H6V5h3m0-2h6v4H9zM9 14l2 2 4-4',
    'Link settings': 'M10 13.5a4 4 0 0 0 5.7 0l3-3A4 4 0 0 0 13 4.8l-1.7 1.7m2.7 4a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1.7-1.7',
    'Ask Assistant': 'M5 5h14v11H9l-4 4zM9 10h6M9 13h3',
    Capture: 'M9 6a3 3 0 0 1 6 0v5a3 3 0 0 1-6 0zM6 11a6 6 0 0 0 12 0m-6 6v4m-3 0h6',
    'Share setup': 'M8 6h12M8 12h12M8 18h12M3 6h1M3 12h1M3 18h1',
    Sent: 'M22 2 11 13M22 2l-7 20-4-9-9-4z',
    'Start a task': 'M8 6h12M8 12h12M8 18h12M3 6h1M3 12h1M3 18h1',
    'Go to': 'M8 6h12M8 12h12M8 18h12M3 6h1M3 12h1M3 18h1'
  };
  function railIcon(button, glyph) {
    var svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
    var path = document.createElementNS(svg.namespaceURI, 'path');
    svg.setAttribute('viewBox', '0 0 24 24');
    svg.setAttribute('aria-hidden', 'true');
    path.setAttribute('d', glyph);
    svg.append(path);
    button.append(svg);
    button.classList.add('product-rail-icon');
  }
  function railLabel(button, label) {
    button.setAttribute('aria-label', label);
    button.title = label;
  }
  function railContext(slot, group, panel) {
    if (!panel.classList.contains('product-tools')) { return function () {}; }
    var source = panel.querySelector('#sign-tool-context, #share-tool-context');
    if (!source) { return function () {}; }
    var button = document.createElement('button');
    var tip = document.createElement('div');
    tip.id = group.dataset.productTabs + '-rail-info';
    tip.className = 'product-context-tip';
    tip.setAttribute('role', 'tooltip');
    button.type = 'button';
    railIcon(button, railGlyphs.info);
    railLabel(button, 'Tools context');
    button.setAttribute('aria-describedby', tip.id);
    function describe() { tip.textContent = source.textContent.trim(); }
    var hovered = false;
    var dismissed = false;
    function update() {
      describe();
      tip.hidden = dismissed || !tip.textContent || !(hovered || document.activeElement === button);
    }
    function reset() { dismissed = false; hovered = false; tip.hidden = true; }
    new MutationObserver(describe).observe(source, {childList: true, characterData: true, subtree: true});
    describe();
    tip.hidden = true;
    button.addEventListener('focus', update);
    button.addEventListener('blur', update);
    slot.addEventListener('pointerenter', function () { hovered = true; update(); });
    slot.addEventListener('pointerleave', function () { hovered = false; dismissed = false; update(); });
    button.addEventListener('click', function () { dismissed = false; update(); });
    document.addEventListener('keydown', function (event) {
      if (event.key === 'Escape' && tip.isConnected && !tip.hidden) {
        event.stopPropagation(); dismissed = true; update();
      }
    });
    slot.append(button, tip);
    return reset;
  }
  function productPanels(root) {
    var compact = matchMedia(COMPACT_QUERY);
    var narrow = matchMedia(NARROW_QUERY);
    root.querySelectorAll('.product-grid').forEach(function (grid) {
      var setters = [];
      grid.querySelectorAll(':scope > .product-panel').forEach(function (panel, index) {
        var heading = panel.querySelector('h2');
        var name = heading.textContent;
        if (panel.classList.contains('product-workspace') && grid.dataset.workspaceName) {
          heading.textContent = grid.dataset.workspaceName;
        }
        var title = document.createElement('div');
        var body = document.createElement('div');
        var shortcuts = document.createElement('div');
        var context = document.createElement('div');
        var toggle = document.createElement('button');
        var group = panel.querySelector('[data-product-tabs]') || panel;
        var tabs = Array.from(group.querySelectorAll('[role="tab"]'));
        if (!tabs.length) { return; }
        body.id = group.dataset.productTabs + '-body';
        body.append(...Array.from(panel.children).filter(function (child) { return child !== heading; }));
        title.className = 'product-panel-heading';
        shortcuts.className = 'product-shortcuts';
        context.className = 'product-rail-context';
        toggle.type = 'button';
        railIcon(toggle, railGlyphs.panel);
        toggle.setAttribute('aria-controls', body.id);
        heading.replaceWith(title);
        title.append(heading, toggle);
        panel.append(body, context, shortcuts);
        var hideContext = railContext(context, group, panel);
        var buttons = tabs.map(function (tab) {
          var button = document.createElement('button');
          button.type = 'button';
          var label = tab.textContent;
          railIcon(button, railGlyphs[label] || railGlyphs.Request);
          railLabel(button, 'Open ' + label);
          button.addEventListener('click', function () {
            setOpen(true, false);
            tab.click();
            tab.focus();
          });
          shortcuts.append(button);
          return button;
        });
        function setOpen(open, focus, adapting) {
          var selected = Math.max(0, tabs.findIndex(function (tab) { return tab.getAttribute('aria-selected') === 'true'; }));
          if ((!open && body.contains(document.activeElement)) ||
              (open && (context.contains(document.activeElement) || shortcuts.contains(document.activeElement)))) { focus = true; }
          if (open && (compact.matches || narrow.matches) && !adapting) {
            setters.forEach(function (set, i) { if (i !== index) { set(false, false, true); } });
          }
          body.hidden = !open;
          context.hidden = open;
          shortcuts.hidden = open;
          hideContext();
          panel.dataset.collapsed = open ? 'no' : 'yes';
          toggle.setAttribute('aria-expanded', String(open));
          railLabel(toggle, (open ? 'Collapse ' : 'Expand ') + name);
          if (focus) { (open ? tabs[selected] : buttons[selected]).focus(); }
        }
        setters[index] = setOpen;
        var preferred = grid.querySelector('[data-panel-open]');
        setOpen(panel === preferred || (index === 0 && !narrow.matches && (!preferred || !compact.matches)), false, true);
        toggle.addEventListener('click', function () { setOpen(body.hidden, true); });
      });
      grid.querySelectorAll('[data-panel-tab]').forEach(function (action) {
        var tab = grid.querySelector('#' + action.dataset.panelTab);
        if (!tab) { return; }
        action.hidden = false;
        action.addEventListener('click', function () {
          var panel = tab.closest('.product-panel');
          var index = Array.from(grid.querySelectorAll(':scope > .product-panel')).indexOf(panel);
          setters[index](true, false);
          tab.click();
          var target = action.dataset.panelFocus && grid.querySelector('#' + action.dataset.panelFocus);
          (target || tab).focus();
        });
      });
      var tools = grid.querySelector(':scope > .product-tools');
      var preview = grid.querySelector(':scope > .product-preview');
      function arrange() {
        if (!tools || !preview) { return; }
        // Keep reading and focus order in sync with the visual mobile layout.
        var active = document.activeElement;
        if (narrow.matches) { grid.insertBefore(tools, preview); }
        else { grid.insertBefore(tools, preview.nextSibling); }
        if (tools.contains(active) && document.activeElement !== active) { active.focus({preventScroll: true}); }
      }
      arrange();
      narrow.addEventListener('change', function () {
        if (narrow.matches) { setters.forEach(function (set) { set(false, false, true); }); }
        arrange();
      });
      compact.addEventListener('change', function () {
        if (compact.matches && setters[1]) { setters[1](false, false, true); }
      });
    });
  }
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
    var output = root.querySelector('#sign-tool-context');
    if (!output) { return; }
    var narrow = matchMedia(NARROW_QUERY);
    previewNavigator(root.querySelector('#sign-page-list'));
    var label = root.querySelector('#sign-page-label');
    var overlay = root.querySelector('#sign-overlay');
    var title = root.querySelector('#sign-pkg-title');
    function update() {
      var selected = overlay.querySelector('.sign-field--selected');
      var value = [title.value.trim() || 'Untitled request', label.textContent,
                   selected ? selected.getAttribute('aria-label') || selected.textContent : 'No field selected'].filter(Boolean).join(' · ');
      if (output.textContent !== value) { output.textContent = value; }
    }
    var taskTitle = root.querySelector('#sign-task-title');
    var taskMeta = root.querySelector('#sign-task-meta');
    function updateTask() {
      taskTitle.textContent = title.value.trim() || 'Untitled request';
      taskMeta.textContent = label.textContent && !root.querySelector('#sign-viewer').hidden ? label.textContent : 'Draft request';
    }
    title.addEventListener('input', updateTask);
    new MutationObserver(updateTask).observe(root.querySelector('#sign-status'), {childList: true, characterData: true, subtree: true});
    new MutationObserver(updateTask).observe(label, {childList: true, characterData: true, subtree: true});
    var viewer = root.querySelector('#sign-viewer');
    var instruction = root.querySelector('#sign-empty-instruction');
    function updateEmpty() { instruction.hidden = !viewer.hidden; }
    new MutationObserver(function () { updateTask(); updateEmpty(); }).observe(viewer, {attributes: true, attributeFilter: ['hidden']});
    // On a phone, a newly chosen PDF hands off to the preview once its first page
    // has painted. The module clears data-outcome on a file change, then writes
    // painted or failed; only that first outcome counts. Opening a saved draft disarms it.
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
    // Field tools open once, the first time a page is ready to place fields on.
    var toolsOpened = false;
    new MutationObserver(function () {
      if (viewer.hidden || toolsOpened) { return; }
      toolsOpened = true;
      var tools = root.querySelector('.product-tools');
      if (tools.dataset.collapsed === 'yes' && !narrow.matches) { tools.querySelector('.product-panel-heading button').click(); }
    }).observe(viewer, {attributes: true, attributeFilter: ['hidden']});
    // Opening the Document tab shows current drafts without a separate Refresh click.
    root.querySelector('#sign-workspace-view-1-tab').addEventListener('click', function () {
      var refresh = root.querySelector('#sign-refresh');
      if (!refresh.disabled) { refresh.click(); }
    });
    root.querySelector('#sign-file').addEventListener('change', function () { handoff = matchMedia(NARROW_QUERY).matches; });
    root.querySelector('#sign-drafts').addEventListener('click', function () { handoff = false; });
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
    output.hidden = false;
    title.addEventListener('input', update);
    var changes = new MutationObserver(update);
    changes.observe(label, {childList: true, characterData: true, subtree: true});
    changes.observe(overlay, {childList: true, subtree: true, attributes: true, attributeFilter: ['class', 'aria-label']});
    update();
  }
  var captureCleanup;
  function unmountCapture() {
    var cleanup = captureCleanup;
    captureCleanup = null;
    if (cleanup) { cleanup(); }
  }
  function captureTool(root) {
    var tool = root.querySelector('[data-capture]');
    if (!tool) { return; }
    import('/app/capture/tool.js').then(function (module) {
      if (tool.isConnected) { captureCleanup = module.mount(tool); }
    }).catch(function () {
      tool.querySelector('[data-status]').textContent = 'Capture could not start.';
    });
  }
  productTabs(document);
  productPanels(document);
  signContext(document);
  captureTool(document);

  // Start an in-memory workspace only on a configured Share document. Normal
  // links still work without JS and before Share is opened. Never write files,
  // keys, draft text or protected responses to browser storage or caches.
  var share = document.getElementById('share-compose');
  if (share) {
    var files = document.getElementById('share-files');
    var addFiles = document.getElementById('share-add-files');
    var fileList = document.getElementById('share-file-list');
    previewNavigator(fileList);
    var preview = document.getElementById('share-file-preview');
    var description = document.getElementById('share-file-description');
    var previewHeading = document.getElementById('share-preview-heading');
    var fileNavigation = document.getElementById('share-file-navigation');
    var previousFile = document.getElementById('share-file-prev');
    var nextFile = document.getElementById('share-file-next');
    var context = document.getElementById('share-tool-context');
    var expiry = document.getElementById('share-expiry');
    var once = document.getElementById('share-read-once');
    var password = document.getElementById('share-password-on');
    var emptyAdd = document.getElementById('share-empty-add');
    var taskMeta = document.getElementById('share-task-meta');
    var addWrap = document.getElementById('share-add-wrap');
    var listWrap = document.getElementById('share-list-wrap');
    emptyAdd.addEventListener('click', function () { files.click(); });
    var fileIndex = 0;
    var previewUrl = null;
    function releasePreview() {
      preview.removeAttribute('src');
      if (previewUrl) { URL.revokeObjectURL(previewUrl); previewUrl = null; }
    }
    function selectFile(index) {
      releasePreview();
      fileIndex = index;
      var file = files.files[index];
      preview.hidden = true;
      fileNavigation.hidden = files.files.length < 2;
      var focused = document.activeElement;
      previousFile.disabled = index === 0;
      nextFile.disabled = index + 1 >= files.files.length;
      if (files.files.length > 1) {
        if (focused === previousFile && previousFile.disabled) { nextFile.focus(); }
        if (focused === nextFile && nextFile.disabled) { previousFile.focus(); }
      }
      Array.from(fileList.querySelectorAll('button')).forEach(function (button, position) {
        button.setAttribute('aria-pressed', String(position === index));
      });
      previewHeading.textContent = file ? 'File preview' : 'Add files to preview';
      if (!file) { description.textContent = 'Select the files you want to share. Choose a file to preview it here.'; return; }
      var raster = /^(image\/png|image\/jpeg|image\/webp|image\/gif)$/.test(file.type);
      description.textContent = file.name + ' — ' + (file.type || 'Unknown type') + ', ' + file.size.toLocaleString() + ' bytes.' +
        (raster ? '' : ' A preview isn’t available for this file type.');
      if (raster) {
        previewUrl = URL.createObjectURL(file);
        preview.src = previewUrl;
        preview.alt = 'Preview of ' + file.name;
        preview.hidden = false;
      }
    }
    function listFiles(index) {
      fileList.replaceChildren();
      Array.from(files.files).forEach(function (file, position) {
        var button = document.createElement('button');
        var item = document.createElement('li');
        var icon = document.createElement('span');
        var label = document.createElement('span');
        var name = document.createElement('span');
        var type = document.createElement('small');
        var mime = file.type.toLowerCase();
        var kind = mime === 'application/pdf' ? 'PDF' :
          mime.startsWith('image/') ? 'IMG' : mime.startsWith('text/') ? 'TXT' :
          mime.startsWith('audio/') ? 'AUD' : mime.startsWith('video/') ? 'VID' : 'FILE';
        button.type = 'button';
        icon.className = 'share-file-icon';
        icon.setAttribute('aria-hidden', 'true');
        icon.textContent = kind;
        name.textContent = file.name;
        type.textContent = file.type || 'Unknown type';
        label.append(name, type);
        button.append(icon, label);
        button.addEventListener('click', function () {
          selectFile(position);
          if (matchMedia(NARROW_QUERY).matches) {
            var panel = share.querySelector('.product-workspace');
            if (panel.dataset.collapsed !== 'yes') { panel.querySelector('.product-panel-heading button').click(); }
            description.focus();
            description.scrollIntoView({block: 'nearest'});
          }
        });
        item.append(button);
        fileList.append(item);
      });
      selectFile(index);
      emptyAdd.hidden = files.files.length > 0;
      addWrap.hidden = listWrap.hidden = files.files.length === 0;
      linkContext();
    }
    function linkContext() {
      taskMeta.textContent = files.files.length + (files.files.length === 1 ? ' file' : ' files') + ' · Expires after ' + expiry.selectedOptions[0].textContent;
      context.textContent = 'Expires after ' + expiry.selectedOptions[0].textContent + ' · ' +
        (once.checked ? 'One open' : 'Multiple opens') + ' · ' + (password.checked ? 'Password required' : 'No password');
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
    document.getElementById('share-back').addEventListener('click', function () {
      var workspace = share.querySelector('.product-workspace');
      if (workspace.dataset.collapsed === 'yes') { workspace.querySelector('.product-panel-heading button').click(); }
      var tab = document.getElementById('share-workspace-view-0-tab');
      tab.click();
      // The WASM change handler focuses the file picker; focus the visible tab after click dispatch.
      setTimeout(function () { tab.focus(); }, 0);
    });
    previousFile.addEventListener('click', function () { selectFile(fileIndex - 1); });
    nextFile.addEventListener('click', function () { selectFile(fileIndex + 1); });
    [expiry, once, password].forEach(function (field) { field.addEventListener('change', linkContext); });
    files.form.addEventListener('reset', function () { queueMicrotask(function () { listFiles(0); linkContext(); }); });
    preview.addEventListener('error', function () {
      if (previewUrl) {
        preview.hidden = true;
        description.textContent += ' Image preview could not be opened.';
        releasePreview();
      }
    });
    linkContext();

    var session = share.dataset.sessionTag;
    delete share.dataset.sessionTag;
    var paths = new Set(['/app/', '/app/share', '/app/sign', '/app/admin', '/app/settings', '/app/profile']);
    var retained = new Map();
    var current = '/app/share';
    var switching = false;
    var requested = null;
    var main = document.getElementById('main');
    var rail = document.querySelector('.app-rail');
    function leave(path) {
      requested = null;
      releasePreview();
      retained.clear();
      dirty.clear();
      delete document.body.dataset.shareBusy;
      delete document.body.dataset.signBusy;
      delete document.body.dataset.busy;
      unmountCapture();
      main.replaceChildren();
      location.replace(path);
    }
    function editingNonWorkspaceForm() {
      return current !== '/app/share' && current !== '/app/sign' && Array.from(dirty).some(function (form) { return main.contains(form); });
    }
    function signBootFailed() {
      var heading = document.createElement('h1');
      var message = document.createElement('p');
      var link = document.createElement('a');
      heading.textContent = 'Sign';
      message.textContent = 'Sign could not start here. Open it in a new tab to keep your Share work in this tab.';
      link.href = '/app/sign';
      link.target = '_blank';
      link.rel = 'noopener';
      link.textContent = 'Open Sign in a new tab';
      main.replaceChildren(heading, message, link);
      delete document.body.dataset.signBusy;
      say('Sign could not start in this workspace.');
      main.focus();
    }
    async function switchApp(path, push) {
      if (switching) { requested = {path: path, push: push}; return; }
      if (path === current) { return; }
      if (document.body.dataset.captureBusy) {
        if (!push) { history.replaceState(null, '', current); }
        say('Finish the recording before switching workspaces.');
        return;
      }
      if (editingNonWorkspaceForm()) {
        if (!push) { history.replaceState(null, '', current); }
        say('Finish or discard the current form before switching workspaces.');
        return;
      }
      switching = true;
      var swapped = false;
      try {
        var response = await fetch(path, {cache: 'no-store', redirect: 'error', headers: {'X-Linchpin-Navigation': '1'}});
        if (response.status === 401 || response.status === 403) { leave(path); return; }
        if (!response.ok) { throw new Error('unavailable'); }
        if (response.headers.get('X-Linchpin-Session-Tag') !== session) { leave(path); return; }
        var view = new DOMParser().parseFromString(await response.text(), 'text/html');
        var next = view.querySelector('.staff-shell > #main');
        var nextRail = view.querySelector('.app-rail');
        if (!next || !nextRail) { throw new Error('unavailable'); }
        var saved = retained.get(path);
        var boot = !saved && path === '/app/sign' && next.querySelector('script[src="/app/sign/boot.js"]');
        next.querySelectorAll('script').forEach(function (script) { script.remove(); });
        if (current === '/app/share' || current === '/app/sign') { retained.set(current, main); }
        else { main.querySelectorAll('form[data-guard]').forEach(function (form) { dirty.delete(form); }); }
        var replacement = saved || document.importNode(next, true);
        unmountCapture();
        main.replaceWith(replacement);
        main = replacement;
        retained.delete(path);
        if (!saved) { productTabs(main); productPanels(main); signContext(main); captureTool(main); }
        swapped = true;
        current = path;
        document.title = view.title;
        rail.querySelectorAll('a').forEach(function (link) {
          var href = link.getAttribute('href');
          if (Array.from(nextRail.querySelectorAll('a[aria-current]')).some(function (nextLink) { return nextLink.getAttribute('href') === href; })) {
            link.setAttribute('aria-current', 'page');
          } else { link.removeAttribute('aria-current'); }
        });
        if (push) { history.pushState(null, '', path); }
        if (boot) {
          try { await import('/app/sign/boot.js'); }
          catch (_) { signBootFailed(); return; }
        }
        say('');
        main.focus();
      } catch (_) {
        if (!push && !swapped) { history.replaceState(null, '', current); }
        say(swapped ? 'Part of this workspace could not load. Reload when it is safe to leave.' : 'Cannot open that workspace. Reconnect and try again.');
      } finally {
        switching = false;
        if (requested) {
          var nextRequest = requested;
          requested = null;
          switchApp(nextRequest.path, nextRequest.push);
        }
      }
    }
    document.addEventListener('click', function (event) {
      var link = event.target.closest('a[href]');
      if (!link || link.target || link.hasAttribute('download') || event.defaultPrevented || event.button !== 0 ||
          event.ctrlKey || event.altKey || event.shiftKey || event.metaKey) { return; }
      var url = new URL(link.href);
      if (url.origin !== location.origin || url.hash || url.search || !paths.has(url.pathname)) { return; }
      event.preventDefault();
      switchApp(url.pathname, true);
    });
    window.addEventListener('popstate', function () {
      if (paths.has(location.pathname)) { switchApp(location.pathname, false); }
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
