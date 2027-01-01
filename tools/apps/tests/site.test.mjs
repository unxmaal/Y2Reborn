// node --test tools/apps/tests/*.mjs: the website's apps page.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { categories, choose, may, parse, sourceOf } from '../../../site/apps/apps.js';

test('the published catalogue reads, and each app has a picture, a zip and its permissions', () => {
  const apps = parse(readFileSync(new URL('../../../site/apps/store/catalog.signed', import.meta.url), 'utf8'));
  for (const app of apps) {
    assert.ok(app.pictures.length > 0 && app.pictures.every((p) => p.path.endsWith('.webp')) && app.icon.path && app.zip.endsWith('.zip') && Array.isArray(app.permissions), app.id);
  }
});

test('permissions are said as on the player', () => {
  assert.equal(may([]), 'Access limited to the screen and buttons.');
  assert.equal(may(['sound']), 'Can play sound.');
  assert.equal(may(['listening']), 'Can see your songs and what you played.');
  assert.equal(may(['files', 'network', 'sound']), 'Can read your files, use the internet and play sound.');
});

test('only a repository becomes a link', () => {
  assert.equal(sourceOf({ repository: 'https://github.com/ann/chess' }), 'https://github.com/ann/chess');
  for (const repository of ['javascript:alert(1)', 'https://evil.example/a/b', '', undefined]) assert.equal(sourceOf({ repository }), '');
});

test('apps are found by category and by every word', () => {
  const app = (name, category, updated) => ({ name, category, updated, author: 'Ann', description: 'For you' });
  const apps = [app('Snake', 'games', '2026-12-01'), app('Chess', 'games', '2026-12-02'), app('Sync', 'music', '2026-12-03'), app('Odd', undefined, '2026-11-01')];
  const names = (wish) => choose(apps, { category: '', search: '', order: 'name', ...wish }).map((a) => a.name);
  assert.deepEqual(names({}), ['Chess', 'Odd', 'Snake', 'Sync']);
  assert.deepEqual(names({ order: 'new' }), ['Sync', 'Chess', 'Snake', 'Odd']);
  assert.deepEqual(names({ category: 'games' }), ['Chess', 'Snake']);
  assert.deepEqual(names({ search: 'ann s games' }), ['Chess', 'Snake']);
  assert.deepEqual(categories(apps), [['', 'All'], ['games', 'Games'], ['music', 'Music & Sync']]);
  assert.deepEqual(categories(apps.slice(0, 2)), []);
});
