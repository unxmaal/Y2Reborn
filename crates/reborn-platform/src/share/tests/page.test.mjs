// The page's own script against a stub browser: node --test page.test.mjs
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

function page(answers, check) {
  const nodes = {}, sent = [];
  const node = () => ({
    style: {}, children: [], on: {}, classList: { add() {}, remove() {} },
    addEventListener(kind, run) { this.on[kind] = run; },
    appendChild(child) { this.children.push(child); }, focus() {}, click() {},
  });
  const document = {
    getElementById: (id) => (nodes[id] ??= node()),
    createElement: node, createTextNode: node, addEventListener() {},
  };
  const json = (value) => Promise.resolve({ ok: true, status: 200, json: () => value });
  const fetch = (url) => url.startsWith('/api/check') ? check(new URLSearchParams(url.split('?')[1])) : json(url.includes('root=') ? { entries: [], free: 1, total: 1 }
    : { storages: [{ key: 'sd', name: 'SD Card', free: 1, total: 1 }] });
  class XMLHttpRequest {
    upload = node(); on = {};
    addEventListener(kind, run) { this.on[kind] = run; }
    open(_, url) { this.path = new URLSearchParams(url.split('?')[1]).get('path'); }
    send() {
      sent.push(this.path);
      [this.status, this.responseText] = answers(this.path);
      setTimeout(this.on.load);
    }
  }
  const html = readFileSync(new URL('../page.html', import.meta.url), 'utf8');
  const script = html.match(/<script>([\s\S]*)<\/script>/)[1];
  new Function('document', 'window', 'fetch', 'XMLHttpRequest', 'confirm', 'prompt', script)(
    document, { addEventListener() {} }, fetch, XMLHttpRequest, () => false, () => null);
  return { nodes, sent };
}
const settle = () => new Promise((done) => setTimeout(done, 100));

async function pick(names, answers, size, check) {
  const { nodes, sent } = page(answers, check);
  await settle();
  nodes.storages.children[0].on.click();
  await settle();
  const files = names.map((name) => ({ name: name.split('/').pop(), webkitRelativePath: name, size }));
  nodes.tree.on.change.call(Object.assign(nodes.tree, { files }));
  await settle();
  return { sent, note: nodes.note.textContent };
}
const server = (path) => path.split('/').some((p) => p.startsWith('.')) || path.includes('?')
  ? [403, "That isn't allowed here"] : [200, 'ok'];

test('a folder picked on a Mac arrives in spite of its .DS_Store', async () => {
  const { sent, note } = await pick(['Album/.DS_Store', 'Album/1.mp3', 'Album/2.mp3'], server);
  assert.ok(sent.includes('/Album/2.mp3'), `sent ${sent}; note: ${note}`);
});
test('one refused name does not cancel the songs after it', async () => {
  const { sent, note } = await pick(['Album/1.mp3', 'Album/Why?.mp3', 'Album/3.mp3'], server);
  assert.ok(sent.includes('/Album/3.mp3'), `sent ${sent}; note: ${note}`);
});
test('a plain folder arrives whole', async () => {
  const { sent } = await pick(['Album/1.mp3', 'Album/2.mp3'], server);
  assert.deepEqual(sent, ['/Album/1.mp3', '/Album/2.mp3']);
});

test('a big file the player would refuse is not sent, and the next one is', async () => {
  const asked = [];
  const check = (query) => {
    asked.push(query.get('path') + ' ' + query.get('size'));
    const ok = query.get('path') !== '/Books/1.m4b';
    return Promise.resolve({ ok, status: ok ? 200 : 409, text: () => Promise.resolve('That name is taken') });
  };
  const size = 500 * 1024 * 1024;
  const { sent } = await pick(['Books/1.m4b', 'Books/2.m4b'], server, size, check);
  assert.deepEqual(asked, ['/Books/1.m4b ' + size, '/Books/2.m4b ' + size]);
  assert.deepEqual(sent, ['/Books/2.m4b']);
});
test('a full card ends the queue with its reason', async () => {
  const check = () => Promise.resolve({ ok: false, status: 507, text: () => Promise.resolve('No space left') });
  const { sent, note } = await pick(['A/1.flac', 'A/2.flac'], server, 20 * 1024 * 1024, check);
  assert.deepEqual(sent, []);
  assert.match(note, /No space left/);
});
