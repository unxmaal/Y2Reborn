// The apps: the same signed catalogue the player reads (its first line is the signature, which only the player
// checks). Names and words in it were written by app makers, so they only ever become text, never HTML.
import { filterButtons, make, pick } from '../store.js';

const STORE = 'store/';
const $ = (id) => document.getElementById(id);
const state = { apps: [], category: '', search: '', order: 'new' };
// As on the player (`Category` in crates/reborn-core/src/apps.rs).
const CATEGORIES = [['games', 'Games'], ['music', 'Music & Sync'], ['reading', 'News & Books'], ['tools', 'Tools']];
const categoryOf = (app) => (CATEGORIES.find(([key]) => key === app.category) || ['', ''])[1];
const MEANING = {
  sound: 'play sound', network: 'use the internet', files: 'read your files', vibration: 'vibrate',
  music: 'add music in its own folder', listening: 'see your songs and what you played',
};

export function parse(text) {
  const body = JSON.parse(text.slice(text.indexOf('\n') + 1));
  if (body.schema !== 1) throw new Error('unknown catalogue');
  return body.apps.sort((a, b) => a.name.localeCompare(b.name, 'en'));
}

export const choose = (apps, { category, ...wish }) => pick(apps, {
  ...wish, only: (app) => !category || app.category === category, words: (app) => [app.name, app.author, app.description, categoryOf(app)],
});

// The categories that have apps, with All in front; none while there is nothing to choose between.
export function categories(apps) {
  const used = CATEGORIES.filter(([key]) => apps.some((app) => app.category === key));
  return used.length > 1 ? [['', 'All'], ...used] : [];
}

export function may(permissions) {
  const words = permissions.map((p) => MEANING[p] || p);
  if (!words.length) return 'Access limited to the screen and buttons.';
  const last = words.pop();
  return `Can ${words.length ? `${words.join(', ')} and ` : ''}${last}.`;
}

// Only where the forms let sources be: a catalogue can't make another kind of link.
export function sourceOf(app) {
  const known = /^https:\/\/(github\.com|gitlab\.com|codeberg\.org)\/[\w.-]+\/[\w.-]+$/;
  return known.test(app.repository) ? app.repository : '';
}

function detail(app) {
  const box = $('detail');
  const pictures = app.pictures.map((picture) => make('img', {
    className: 'large', src: STORE + picture.path, alt: `${app.name} screenshot`, width: 480, height: 360,
  }));
  const facts = [['Made by', app.author], ['Category', categoryOf(app)], ['Version', app.version], ['Updated', app.updated], ['Licence', app.license],
    ['Size', `${Math.ceil(app.size / 1000)} KB`]].filter(([, value]) => value);
  const source = sourceOf(app);
  box.replaceChildren(
    make('button', { className: 'close', type: 'button', 'aria-label': 'Close', onclick: () => box.close() }, '×'),
    make('div', { className: 'detail-body' },
      make('div', {}, ...pictures),
      make('div', {},
        make('h2', { id: 'detail-name' }, app.name),
        make('p', {}, app.description),
        make('p', {}, make('strong', {}, may(app.permissions))),
        make('dl', {}, ...facts.flatMap(([name, value]) => [make('dt', {}, name), make('dd', {}, value)])),
        make('p', { className: 'note' }, `Hold Back on Home, then choose Get Apps → ${app.name}.`),
        make('a', { className: 'button', href: STORE + app.zip, download: `${app.id}.zip` }, 'Download ZIP'),
        make('p', { className: 'note' }, 'Extract the ZIP to Internal Storage or your SD card. Check for Apps/', app.id, '/manifest.json, then select the app in the drawer and choose Install.'),
        ...(source ? [make('p', {}, make('a', { href: source, rel: 'noopener' }, 'View source code'))] : []))));
  if (!box.open) box.showModal();
}

function card(app, index) {
  return make('li', {}, make('button', { className: 'skin', type: 'button', onclick: () => detail(app) },
    make('img', { src: STORE + app.pictures[0].path, alt: `${app.name} screenshot`, loading: index < 6 ? 'eager' : 'lazy', width: 480, height: 360 }),
    make('div', { className: 'app-name' },
      ...(app.icon ? [make('img', { src: STORE + app.icon.path, alt: '', width: 48, height: 48 })] : []),
      make('div', {}, make('strong', {}, app.name), make('span', {}, [app.author && `by ${app.author}`, categoryOf(app)].filter(Boolean).join(' · '))))));
}

function draw() {
  const shown = choose(state.apps, state);
  $('gallery').replaceChildren(...shown.map(card));
  $('count').textContent = shown.length ? `${shown.length} ${shown.length === 1 ? 'app' : 'apps'}` : 'No matching apps. Try another name or category.';
}

function filters() {
  const choices = categories(state.apps);
  $('filters').hidden = !choices.length;
  $('filters').replaceChildren(...filterButtons(choices, state.category, (category) => { state.category = category; filters(); draw(); }));
}

async function start() {
  $('search').addEventListener('input', (e) => { state.search = e.target.value; draw(); });
  $('order').addEventListener('change', (e) => { state.order = e.target.value; draw(); });
  try {
    const answer = await fetch(`${STORE}catalog.signed`, { cache: 'no-cache' });
    if (!answer.ok) throw new Error(String(answer.status));
    state.apps = parse(await answer.text());
  } catch {
    $('count').textContent = 'The apps could not be loaded. Please try again later.';
    return;
  }
  const none = !state.apps.length;
  for (const id of ['count', 'tools']) $(id).hidden = none;
  $('empty').hidden = !none;
  filters();
  draw();
}

if (typeof document !== 'undefined') start();
