// What both galleries share, the skins' and the apps': making elements, searching and filtering.
export function make(tag, options = {}, ...children) {
  const node = document.createElement(tag);
  for (const [key, value] of Object.entries(options)) {
    if (key.startsWith('on')) node.addEventListener(key.slice(2), value);
    else if (key in node) node[key] = value;
    else node.setAttribute(key, value);
  }
  node.append(...children);
  return node;
}

// The entries `only` lets through in which every word of `search` is found, by name or the newest first.
export function pick(all, { search, order, only, words }) {
  const wanted = search.toLowerCase().split(/\s+/).filter(Boolean);
  const found = all.filter((one) => {
    const said = words(one).join(' ').toLowerCase();
    return only(one) && wanted.every((word) => said.includes(word));
  });
  const byName = (a, b) => a.name.localeCompare(b.name, 'en');
  return found.sort(order === 'new' ? (a, b) => b.updated.localeCompare(a.updated) || byName(a, b) : byName);
}

// One button for each [key, label]; the chosen one is pressed.
export function filterButtons(choices, chosen, choose) {
  return choices.map(([key, label]) => make('button', {
    className: 'filter', type: 'button', 'aria-pressed': String(chosen === key), onclick: () => choose(key),
  }, label));
}
