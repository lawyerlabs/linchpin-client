// Only the original select can submit an identifier.
let choiceId = 0;
function selectionChip(makeButton, label) {
  const chip = makeButton('quiet-button', label + ' ×');
  chip.title = 'Remove ' + label;
  chip.setAttribute('aria-label', chip.title);
  return chip;
}
function enhanceChoices(root, makeButton, offerCreation) {
  'use strict';
  root.querySelectorAll('select[data-combobox]').forEach(function (select) {
    const options = Array.from(select.options).filter(o => !o.matches(':disabled') && !o.hidden);
    const create = offerCreation && select.form?.dataset.register && ['contact', 'client', 'matter'].includes(select.name);
    if (select.multiple || select.disabled || select.hidden || (!create && !options.some(o => o.value))) return;
    const input = document.createElement('input');
    const list = document.createElement('div');
    const status = document.createElement('span');
    input.id = 'choice-input-' + ++choiceId;
    list.id = input.id + '-list';
    input.autocomplete = 'off';
    input.spellcheck = false;
    input.placeholder = options.find(o => !o.value)?.label || 'Search choices';
    input.setAttribute('role', 'combobox');
    input.setAttribute('aria-autocomplete', 'list');
    input.setAttribute('aria-controls', list.id);
    list.setAttribute('role', 'listbox');
    status.setAttribute('role', 'status');
    for (const key of ['aria-label', 'aria-labelledby', 'aria-describedby', 'aria-invalid']) {
      if (select.hasAttribute(key)) input.setAttribute(key, select.getAttribute(key));
    }
    const labels = Array.from(select.labels);
    list.setAttribute('aria-label', select.getAttribute('aria-label') || labels[0]?.firstChild?.textContent.trim() || 'Choices');
    labels.forEach(label => { label.htmlFor = input.id; });
    input.required = select.required || !options.some(o => !o.value);
    select.required = false;
    select.hidden = true;
    select.before(input);
    (select.closest('label') || select).after(list, status);

    if (create) offerCreation(select, input, status);
    let active;
    function close() {
      list.hidden = true;
      status.textContent = '';
      active = null;
      input.removeAttribute('aria-activedescendant');
      input.setAttribute('aria-expanded', 'false');
    }
    function sync() {
      input.value = select.value ? select.selectedOptions[0].label : '';
      input.setCustomValidity('');
      close();
    }
    function change(option) {
      if (!select.contains(option) || option.matches(':disabled') || option.hidden) {
        select.value = '';
        input.setCustomValidity('Choose an available result.');
        close();
        return;
      }
      select.selectedIndex = option.index;
      select.dispatchEvent(new Event('change', { bubbles: true }));
    }
    function show() {
      close();
      const query = select.value ? '' : input.value.trim().toLowerCase();
      list.replaceChildren();
      for (const option of select.options) {
        if (option.hidden || option.matches(':disabled')) continue;
        if (!option.label.toLowerCase().includes(query)) continue;
        const row = document.createElement('div');
        row.id = list.id + '-' + option.index;
        row.setAttribute('role', 'option');
        row.setAttribute('aria-selected', String(option.selected));
        row.textContent = option.label;
        row.onmousedown = event => event.preventDefault();
        row.onclick = () => change(option);
        list.append(row);
      }
      list.hidden = !list.childElementCount;
      if (list.hidden) status.textContent = 'No matches';
      input.setAttribute('aria-expanded', String(!list.hidden));
    }
    input.oninput = () => {
      select.value = '';
      input.setCustomValidity(input.value ? 'Choose a result from the list.' : '');
      show();
    };
    input.onclick = () => {
      if (select.value) input.select();
      show();
    };
    input.onblur = close;
    input.onkeydown = event => {
      if (event.isComposing) return;
      if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
        event.preventDefault();
        if (list.hidden) show();
        if (list.hidden) return;
        active?.removeAttribute('data-active');
        active = event.key === 'ArrowDown' ? active?.nextElementSibling || list.firstElementChild
                                            : active?.previousElementSibling || list.lastElementChild;
        active.dataset.active = '';
        input.setAttribute('aria-activedescendant', active.id);
        active.scrollIntoView({ block: 'nearest' });
      } else if (event.key === 'Enter' && active) {
        event.preventDefault();
        active.click();
      } else if (event.key === 'Escape' && !list.hidden) {
        event.preventDefault();
        event.stopPropagation();
        close();
      }
    };
    select.addEventListener('change', sync);
    select.form?.addEventListener('reset', () => setTimeout(sync, 0));
    sync();
  });

  root.querySelectorAll('details[data-choices]').forEach(function (details) {
    const boxes = Array.from(details.querySelectorAll('input[type=checkbox]'));
    const count = details.querySelector('summary [data-count]');
    count.setAttribute('aria-live', 'polite');
    const chips = document.createElement('div');
    chips.dataset.selections = '';
    details.before(chips);
    function renderChips() {
      const selected = boxes.filter(box => box.checked);
      count.textContent = selected.length;
      chips.replaceChildren();
      chips.hidden = !selected.length;
      for (const box of selected.slice(0, details.open ? selected.length : 3)) {
        const label = box.labels[0].textContent.trim();
        const chip = selectionChip(makeButton, label);
        chip.disabled = box.disabled;
        chip.onclick = () => {
          const index = Array.from(chips.querySelectorAll('button:enabled')).indexOf(chip);
          box.click();
          const remaining = chips.querySelectorAll('button:enabled');
          (remaining[Math.min(index, remaining.length - 1)] || details.querySelector('summary')).focus();
        };
        chips.append(chip);
      }
      if (!details.open && selected.length > 3) {
        const more = makeButton('quiet-button', '+' + (selected.length - 3) + ' more');
        more.onclick = () => {
          details.open = true;
          details.querySelector('summary').focus();
        };
        chips.append(more);
      }
    }
    details.addEventListener('toggle', renderChips);
    const search = document.createElement('input');
    function update() {
      renderChips();
      const query = search.value.trim().toLowerCase();
      for (const box of boxes) {
        box.closest('p').hidden = !box.labels[0].textContent.toLowerCase().includes(query);
      }
    }
    if (details.hasAttribute('data-entities') || boxes.length >= 8) {
      search.type = 'search';
      search.autocomplete = 'off';
      search.placeholder = 'Filter choices';
      search.setAttribute('aria-label', 'Filter ' + details.querySelector('legend').textContent);
      details.querySelector('fieldset').before(search);
      search.oninput = update;
    }
    details.addEventListener('change', update);
    boxes[0]?.form?.addEventListener('reset', () => setTimeout(update, 0));
    update();
  });
}
