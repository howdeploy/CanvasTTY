'use strict';
const assert = require('node:assert/strict');
const test = require('node:test');
const {chromium} = require(process.env.CANVASLINK_PLAYWRIGHT || 'playwright');
const {openUI} = require('../scripts/ui-test-harness.cjs');

test('failed navigation closes the Chromium instance started by openUI', async t => {
  const launch = chromium.launch.bind(chromium);
  let browser;
  t.after(async () => { if (browser?.isConnected()) await browser.close(); });
  t.mock.method(chromium, 'launch', async options => {
    browser = await launch(options);
    const context = await browser.newContext();
    const page = await context.newPage();
    t.mock.method(browser, 'newContext', async () => context);
    t.mock.method(context, 'newPage', async () => page);
    t.mock.method(page, 'goto', async () => { throw Error('navigation failed'); });
    return browser;
  });
  await assert.rejects(openUI(), /navigation failed/);
  assert.equal(browser.isConnected(), false);
  assert.equal(browser.contexts().length, 0);
});
