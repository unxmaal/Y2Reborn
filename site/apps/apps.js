// The apps: the same signed catalogue the player reads (its first line is the signature, which only the player
// checks). Names and words in it were written by app makers, so they only ever become text, never HTML.
const STORE = 'store/';
const MEANING = {
  sound: 'play sound', network: 'use the internet', files: 'read your files', vibration: 'vibrate',
};

function make(tag, options = {}, ...children) {
  const node = document.createElement(tag);
  for (const [key, value] of Object.entries(options)) {
    if (key.startsWith('on')) node.addEventListener(key.slice(2), value);
    else if (key in node) node[key] = value;
    else node.setAttribute(key, value);
  }
  node.append(...children);
  return node;
}

export function parse(text) {
  const body = JSON.parse(text.slice(text.indexOf('\n') + 1));
  if (body.schema !== 1) throw new Error('unknown catalogue');
  return body.apps.sort((a, b) => a.name.localeCompare(b.name, 'en'));
}

export function may(permissions) {
  const words = permissions.map((p) => MEANING[p] || p);
  if (!words.length) return 'Uses only the screen and the buttons.';
  const last = words.pop();
  return `Can ${words.length ? `${words.join(', ')} and ` : ''}${last}.`;
}

// Only where the forms let sources be: a catalogue can't make another kind of link.
export function sourceOf(app) {
  const known = /^https:\/\/(github\.com|gitlab\.com|codeberg\.org)\/[\w.-]+\/[\w.-]+$/;
  return known.test(app.repository) ? app.repository : '';
}

function detail(app) {
  const box = document.getElementById('detail');
  const pictures = app.pictures.map((path) => make('img', {
    className: 'large', src: STORE + path, alt: `A screen of ${app.name}`, width: 480, height: 360,
  }));
  const facts = [['Made by', app.author], ['Version', app.version], ['Updated', app.updated], ['Licence', app.license],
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
        make('p', { className: 'note' }, `On the player: Get Apps → ${app.name}.`),
        make('a', { className: 'button', href: STORE + app.zip, download: `${app.id}.zip` }, 'Download the zip'),
        make('p', { className: 'note' }, 'Unpack it onto Internal Storage or the SD card, so that you have Apps/', app.id, '.'),
        ...(source ? [make('p', {}, make('a', { href: source, rel: 'noopener' }, 'Its source code'))] : []))));
  if (!box.open) box.showModal();
}

function card(app, index) {
  return make('li', {}, make('button', { className: 'skin', type: 'button', onclick: () => detail(app) },
    make('img', { src: STORE + app.pictures[0], alt: `A screen of ${app.name}`, loading: index < 6 ? 'eager' : 'lazy', width: 480, height: 360 }),
    make('strong', {}, app.name), make('span', {}, may(app.permissions))));
}

async function start() {
  const count = document.getElementById('count');
  try {
    const answer = await fetch(`${STORE}catalog.signed`, { cache: 'no-cache' });
    if (!answer.ok) throw new Error(String(answer.status));
    const apps = parse(await answer.text());
    count.textContent = apps.length === 1 ? '1 app' : `${apps.length} apps`;
    count.hidden = !apps.length;
    document.getElementById('empty').hidden = apps.length > 0;
    document.getElementById('gallery').replaceChildren(...apps.map(card));
  } catch {
    count.textContent = 'The apps could not be loaded. Please try again later.';
  }
}

if (typeof document !== 'undefined') start();
