// Some answers change which fields a Draft form needs. The server decides, so send the form for it.
document.addEventListener('change', (event) => {
  const form = event.target.closest('form.draft-form');
  if (!form || !event.target.matches('[data-refresh]')) { return; }
  form.elements.focus.value = event.target.name;
  form.requestSubmit(form.querySelector('button[name="do"][value="refresh"]'));
});
