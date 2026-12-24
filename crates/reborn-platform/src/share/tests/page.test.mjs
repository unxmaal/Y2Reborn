// The page's own script against a stub browser: node --test page.test.mjs
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

function page(answers) {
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
  const fetch = (url) => json(url.includes('root=') ? { entries: [], free: 1, total: 1 }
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

async function pick(names, answers) {
  const { nodes, sent } = page(answers);
  await settle();
  nodes.storages.children[0].on.click();
  await settle();
  const files = names.map((name) => ({ name: name.split('/').pop(), webkitRelativePath: name }));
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
