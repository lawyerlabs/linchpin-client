const assert = require('node:assert/strict');
const { readFileSync } = require('node:fs');
const { request } = require('node:https');
const { chromium } = require(process.env.PLAYWRIGHT_MODULE);

async function verify() {
  const origin = process.env.TEST_ORIGIN;
  const recoveryFile = process.env.TEST_RECOVERY_FILE;
  const entry = recoveryFile ? 'recover' : 'setup';
  const label = recoveryFile ? 'Recovery code' : 'Setup code';
  const browser = await chromium.launch({executablePath: process.env.CHROME_BIN, args: [
    '--no-proxy-server',
    '--host-resolver-rules=MAP admin.example.test 127.0.0.1',
    `--ignore-certificate-errors-spki-list=${process.env.TEST_SPKI}`,
  ]});
  try {
    const page = await browser.newPage({viewport: {width: 390, height: 780}});
    page.setDefaultTimeout(8000);
    const errors = [];
    page.on('pageerror', error => errors.push(error));
    const submit = page.getByRole('button', {name: 'Create a passkey'});
    const signin = page.getByRole('button', {name: 'Sign in with a passkey'});
    const logout = page.getByRole('button', {name: 'Sign out'});
    const focused = locator => locator.evaluate(el => el === document.activeElement);

    const unsupported = await browser.newPage();
    await unsupported.addInitScript(() => {
      PublicKeyCredential.parseCreationOptionsFromJSON = undefined;
      PublicKeyCredential.parseRequestOptionsFromJSON = undefined;
    });
    await unsupported.goto(`${origin}/${entry}`);
    assert(await unsupported.getByLabel(label).isDisabled());
    assert(await unsupported.getByRole('button', {name: 'Create a passkey'}).isDisabled());
    await unsupported.goto(origin);
    assert(await unsupported.getByRole('button', {name: 'Sign in with a passkey'}).isDisabled());
    await unsupported.close();

    async function addAuthenticator(browserPage) {
      const cdp = await browserPage.context().newCDPSession(browserPage);
      await cdp.send('WebAuthn.enable');
      await cdp.send('WebAuthn.addVirtualAuthenticator', {options: {
        protocol: 'ctap2', transport: 'internal', hasResidentKey: true,
        hasUserVerification: true, isUserVerified: true,
      }});
    }
    await addAuthenticator(page);
    assert.equal((await page.goto(`${origin}/settings`)).status(), 401);
    if (!recoveryFile) assert.equal((await page.goto(`${origin}/recover`)).status(), 404);
    assert.equal((await page.goto(`${origin}/${entry}`)).status(), 200);
    await page.keyboard.press('Tab');
    assert(await focused(page.getByLabel(label)));
    await page.keyboard.insertText(recoveryFile ? readFileSync(recoveryFile, 'utf8').trim() : process.env.TEST_SETUP_CODE);
    await page.keyboard.press('Tab');
    assert(await focused(submit));
    await page.keyboard.press('Enter');
    await page.waitForURL(`${origin}/?enrolled`);
    await page.keyboard.press('Tab');
    assert(await focused(signin));
    await page.keyboard.press('Enter');
    await page.waitForURL(`${origin}/settings`);
    if (recoveryFile) {
      assert.equal(await page.getByRole('link', {name: 'Models and access'}).count(), 0);
      assert.equal((await page.goto(`${origin}/settings/models`)).status(), 404);
      assert.equal((await page.goto(`${origin}/v1/workflows/rewrite-selection/descriptor`)).status(), 404);
      assert.equal((await page.goto(`${origin}/recover`)).status(), 404);
      assert.equal((await page.goto(`${origin}/setup`)).status(), 404);
      assert.deepEqual(errors, []);
      console.log(`Chrome ${browser.version()}: operator-started HTTPS keyboard recovery, new passkey sign-in and closed setup passed.`);
      return;
    }
    for (const width of [390, 1280]) {
      await page.setViewportSize({width, height: 780});
      assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
      const tree = await page.locator('body').ariaSnapshot();
      assert(tree.includes('heading "Admin access"') && tree.includes('button "Sign out"'));
    }
    await page.keyboard.press('Tab');
    assert(await focused(page.getByRole('link', {name: 'Skip to settings content'})));
    await page.keyboard.press('Tab');
    assert(await focused(logout));
    const issue = page.getByRole('button', {name: 'Verify and create invitation'});
    await issue.focus();
    await page.keyboard.press('Enter');
    const code = page.getByLabel('Invitation code');
    await code.waitFor({state: 'visible'});
    assert(await focused(code));
    const inviteCode = await code.inputValue();
    assert(inviteCode.length === 43);

    const invitee = await browser.newPage({viewport: {width: 390, height: 780}});
    invitee.setDefaultTimeout(8000);
    invitee.on('pageerror', error => errors.push(error));
    await addAuthenticator(invitee);
    assert.equal((await invitee.goto(`${origin}/settings`)).status(), 401);
    await invitee.goto(`${origin}/join`);
    await invitee.keyboard.press('Tab');
    assert(await focused(invitee.getByLabel('Invitation code')));
    await invitee.keyboard.insertText(inviteCode);
    await invitee.keyboard.press('Tab');
    assert(await focused(invitee.getByRole('button', {name: 'Create a passkey'})));
    await invitee.keyboard.press('Enter');
    await invitee.waitForURL(`${origin}/?enrolled`);
    await invitee.keyboard.press('Tab');
    await invitee.keyboard.press('Enter');
    await invitee.waitForURL(`${origin}/settings`);

    const providersLink = page.getByRole('link', {name: 'Provider connections'});
    await providersLink.focus();
    await page.keyboard.press('Enter');
    const providerPage = `${origin}/settings/providers`;
    await page.waitForURL(providerPage);
    for (const width of [390, 1280]) {
      await page.setViewportSize({width, height: 780});
      assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
      const tree = await page.locator('body').ariaSnapshot();
      assert(tree.includes('heading "Provider connections"') && tree.includes('checkbox "I acknowledge'));
    }
    const openAI = page.getByRole('region', {name: 'OpenAI'});
    const apiKey = openAI.getByLabel('OpenAI API key');
    await apiKey.focus();
    await page.keyboard.insertText('synthetic-chrome-key');
    await page.keyboard.press('Tab');
    assert(await focused(openAI.getByRole('checkbox')));
    await page.keyboard.press('Space');
    await page.keyboard.press('Tab');
    assert(await focused(openAI.getByRole('button', {name: 'Save OpenAI key'})));
    await page.keyboard.press('Enter');
    await openAI.getByRole('button', {name: 'Replace OpenAI key'}).waitFor();
    assert.equal(await apiKey.inputValue(), '');
    await verifyWorkflows(page, origin);
    await page.getByRole('link', {name: 'Provider connections'}).click();
    await openAI.getByRole('button', {name: 'Disconnect OpenAI'}).click();
    await openAI.getByRole('button', {name: 'Save OpenAI key'}).waitFor();

    const fakeVendor = 'https://synthetic-vendor.invalid/return';
    const callback = `${providerPage}/openrouter/callback`;
    const landingURL = `${callback}?code=synthetic-callback-code`;
    await page.route('**/*', route => {
      const dest = route.request().url();
      if (dest === fakeVendor) return route.fulfill({contentType: 'text/html', body: `<a href="${landingURL}">Return from provider</a>`});
      if (new URL(dest).origin === origin) return route.continue();
      return route.abort();
    });
    await page.goto(fakeVendor);
    const landingRequest = page.waitForRequest(req => req.url() === landingURL);
    await page.getByRole('link', {name: 'Return from provider'}).click();
    const landingHeaders = await (await landingRequest).allHeaders();
    assert(!(landingHeaders.cookie || '').includes('__Host-linchpin-admin'));
    await page.waitForURL(callback);
    const completion = page.waitForResponse(res => res.url() === `${providerPage}/openrouter/complete`);
    await page.getByRole('button', {name: 'Save provider connection'}).focus();
    await page.keyboard.press('Enter');
    const result = await completion;
    const posted = await result.request().allHeaders();
    assert.equal(posted.origin, origin);
    assert(!posted.referer);
    assert(posted.cookie.includes('__Host-linchpin-admin'));
    // No ceremony was started. The actual server verified the session and
    // Origin before rejecting the missing state, without an outbound call.
    assert.equal(result.status(), 400);
    await page.getByRole('status').getByText('This connection attempt is no longer valid.', {exact: false}).waitFor();
    await page.getByRole('link', {name: 'Return to provider settings'}).click();
    await logout.focus();
    await page.keyboard.press('Enter');
    await page.waitForURL(`${origin}/`);
    assert.equal((await page.goto(`${origin}/settings`)).status(), 401);
    assert.equal((await invitee.reload()).status(), 200);
    assert.equal((await page.goto(`${origin}/setup`)).status(), 404);
    assert.deepEqual(errors, []);
    console.log(`Chrome ${browser.version()}: HTTPS virtual passkey, capability gate, keyboard setup, invitation, provider key entry/disconnect, and callback session/Origin/referrer checks passed.`);
  } finally {
    await browser.close();
  }
}

async function verifyWorkflows(page, origin) {
  const models = `${origin}/settings/models`;
  const { apps: [{token}] } = JSON.parse(readFileSync(process.env.TEST_SYNTHETIC_CONFIG, 'utf8'));
  const target = new URL(origin);
  const ca = readFileSync(process.env.TEST_CERTIFICATE);
  const workflow = (suffix, body) => new Promise((resolve, reject) => {
    const json = body && JSON.stringify(body);
    const headers = {Host: target.host, Authorization: `Bearer ${token}`};
    if (json) Object.assign(headers, {'Content-Type': 'application/json', 'Content-Length': Buffer.byteLength(json)});
    const req = request({host: '127.0.0.1', port: target.port, servername: target.hostname, ca, headers,
      method: json ? 'POST' : 'GET', path: `/v1/workflows/rewrite-selection/${suffix}`}, res => {
      let text = '';
      res.setEncoding('utf8').on('data', data => text += data).on('end', () => resolve({status: res.statusCode, text}));
    });
    req.setTimeout(5000, () => req.destroy(new Error('local workflow request timed out')));
    req.on('error', reject).end(json);
  });
  const modelsLink = page.getByRole('link', {name: 'Models and access'});
  await modelsLink.focus();
  await page.keyboard.press('Enter');
  await page.waitForURL(models);
  assert((await page.content()).includes('No provider is contacted.'));
  assert(!(await page.content()).includes(token));
  assert.equal((await workflow('descriptor')).status, 503);

  const submit = async (button, status, message, exact = false) => {
    const response = page.waitForResponse(res => res.url() === models && res.request().method() === 'POST');
    await button.focus();
    await page.keyboard.press('Enter');
    assert.equal((await response).status(), status);
    const announcement = page.getByRole(status < 400 ? 'status' : 'alert');
    await announcement.getByText(message, {exact}).waitFor();
    if (exact) {
      assert.equal(await announcement.innerText(), message);
      assert((await announcement.ariaSnapshot()).includes(message));
    }
  };
  const testConnection = page.getByRole('region', {name: 'Test connection'});
  const disclaimer = 'No provider was contacted. No credentials, model route, or privacy settings were verified. No access was changed.';
  await testConnection.getByText('The local fixture uses a fixed prompt, not document text, and reports a simulated outcome for the selected model and route. It does not send the prompt to a provider or change policy.', {exact: true}).waitFor();
  for (const [route, status, message] of [['catalog', 502, 'Simulated provider access only. No completion was simulated.'], ['pinned', 200, 'Simulated completion.']]) {
    await testConnection.getByLabel('Connection').selectOption({label: 'OpenAI'});
    await testConnection.getByLabel('Model', {exact: true}).fill('stub-model');
    await testConnection.getByLabel('Route', {exact: true}).fill(route);
    await submit(testConnection.getByRole('button', {name: 'Test connection'}), status, `${message} ${disclaimer}`, true);
  }
  assert.equal((await workflow('descriptor')).status, 503);
  const catalog = page.getByRole('region', {name: 'Approved model catalog'});
  await catalog.getByLabel('Catalog ID').fill('browser-model');
  await catalog.getByLabel('Provider label shown to users').fill('Synthetic provider');
  await catalog.getByLabel('Connection').selectOption({label: 'OpenAI'});
  await catalog.getByLabel('Model', {exact: true}).fill('stub-model');
  await catalog.getByLabel('Route', {exact: true}).fill('pinned');
  await submit(catalog.getByRole('button', {name: 'Approve model'}), 200, 'Model approved');
  const access = page.getByRole('region', {name: 'Surface access and assignment'});
  for (const [button, message] of [['Grant access', 'Surface access granted'], ['Assign to Rewrite selection', 'Rewrite selection assigned']]) {
    await access.getByLabel('Surface', {exact: true}).selectOption('docs');
    await access.getByLabel('Approved model').selectOption('browser-model');
    await submit(access.getByRole('button', {name: button}), 200, message);
  }
  for (const width of [390, 1280]) {
    await page.setViewportSize({width, height: 780});
    assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
    const tree = await page.locator('body').ariaSnapshot();
    assert(tree.includes('heading "Models and access"') && tree.includes('button "Remove assignment for docs"') && tree.includes('status'));
  }
  const descriptor = await workflow('descriptor');
  assert.equal(descriptor.status, 200);
  const { provider_label, policy_revision } = JSON.parse(descriptor.text);
  assert.equal(provider_label, 'Synthetic provider');
  const input = {policy_revision, input: {text: 'Synthetic sentence to shorten.', goal: 'make-concise'}};
  const run = await workflow('runs', input);
  assert.equal(run.status, 200);
  assert.deepEqual(JSON.parse(run.text), {result: {suggested_text: 'Please reply by Friday.'}});
  await submit(access.getByRole('button', {name: 'Remove assignment for docs'}), 200, 'Surface grants are unchanged');
  assert.equal((await workflow('runs', input)).status, 503);
  assert(!(await page.content()).includes(token));
  console.log('Synthetic CLI launch, keyboard Models navigation, Test/Approve/Grant/Assign, bearer rewrite and assignment withdrawal passed.');
}

verify().catch(error => { console.error(error); process.exitCode = 1; });
