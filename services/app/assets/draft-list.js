// The list of documents: the search, and a list that changes when a person makes a choice.
// The search stays in the page, because an address must not have client text.
const filter = document.getElementById('draft-filter');
if (filter) {
  const find = document.getElementById('draft-find');
  const none = document.getElementById('draft-none');
  const groups = Array.from(document.querySelectorAll('.draft-list-groups > li'));
  const plain = (text) => text.normalize('NFKD').replace(/\p{M}/gu, '').toLowerCase();
  let before = null;   // which groups were open before the search

  filter.querySelector('button').closest('p').hidden = true;
  filter.querySelector('.list-find').hidden = false;
  filter.addEventListener('change', (event) => { if (event.target.matches('select')) { filter.requestSubmit(); } });
  filter.addEventListener('submit', (event) => { if (document.activeElement === find) { event.preventDefault(); } });

  const showRows = (place, words, all) => {
    let shown = 0;
    place.querySelectorAll('tbody > tr').forEach((row) => {
      row.hidden = !all && !words.every((word) => plain(row.textContent).includes(word));
      if (!row.hidden) { shown += 1; }
    });
    return shown;
  };
  find.addEventListener('input', () => {
    const words = plain(find.value).split(/\s+/).filter(Boolean);
    let shown = 0;
    if (words.length && !before) { before = groups.map((group) => group.firstElementChild.open); }
    groups.forEach((group, i) => {
      const step = group.firstElementChild;
      // A case that matches shows all its documents.
      const named = words.every((word) => plain(step.querySelector('.grow').textContent).includes(word));
      const rows = showRows(group, words, named);
      group.hidden = !named && !rows;
      if (!group.hidden) { shown += 1; }
      if (words.length) { step.open = !group.hidden; } else if (before) { step.open = before[i]; }
    });
    if (!words.length) { before = null; }
    if (!groups.length) { shown = showRows(filter.parentElement, words, false); }
    none.hidden = shown > 0 || !words.length;
  });
}
