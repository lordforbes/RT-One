'use strict';
// Shows guide.md. It understands only what that file uses: headings, lists, bold text, code and paragraphs.

function inline(textLine) {
  return textLine.split(/(\*\*[^*]+\*\*|`[^`]+`)/).filter(Boolean).map((p) => (p.startsWith('**') ? el('strong', { textContent: p.slice(2, -2) }) : p.startsWith('`') ? el('code', { textContent: p.slice(1, -1) }) : p));
}
function drawGuide(md) {
  const [body, index] = [[], []];
  let list = null;
  for (const line of md.split('\n')) {
    const h = line.match(/^(#{1,3}) (.*)/);
    const item = line.match(/^(-|\d+\.) (.*)/);
    if (item) {
      const kind = item[1] === '-' ? 'ul' : 'ol';
      if (list?.localName !== kind) body.push(list = el(kind));
      list.append(el('li', {}, ...inline(item[2])));
      continue;
    }
    list = null;
    if (h) {
      const node = el(`h${h[1].length}`, { textContent: h[2], tabIndex: -1 });
      body.push(node);
      if (h[1].length === 2) index.push(el('li', {}, el('button', { className: 'pick', textContent: h[2], onclick: () => { node.scrollIntoView({ block: 'start' }); node.focus({ preventScroll: true }); } })));
    } else if (line.trim()) body.push(el('p', {}, ...inline(line)));
  }
  $('guide').replaceChildren(...body);
  $('guide-index').replaceChildren(...index);
}
onView.help = async () => {
  if ($('guide').firstChild) return;
  try {
    const r = await fetch('/guide.md');
    if (!r.ok) throw new Error();
    drawGuide(await r.text());
  } catch { $('guide').replaceChildren(el('p', { textContent: 'The guide could not be loaded. Open another screen, then try again.' })); }
};
