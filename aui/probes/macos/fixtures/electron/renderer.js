const React = require('react');
const { createRoot } = require('react-dom/client');
const { createEditor, $getRoot, $createParagraphNode } = require('lexical');
const { registerRichText } = require('@lexical/rich-text');
const h = React.createElement;

const model = { button_count: 0, check: false, field: '', area: '', popup: 'Alpha' };
let setField = () => {};

function Form() {
  const [count, setCount] = React.useState(0);
  const [check, setCheck] = React.useState(false);
  const [field, setF] = React.useState('');
  const [popup, setPopup] = React.useState('Alpha');
  setField = setF;
  React.useEffect(() => { Object.assign(model, { button_count: count, check, field, popup }); });
  return h(React.Fragment, null,
    h('div', null,
      h('button', { id: 'probe-button', onClick: () => setCount((n) => n + 1) }, 'probe-button'),
      ' ', h('span', { id: 'probe-count' }, `count ${count}`)),
    h('label', null,
      h('input', { id: 'probe-check', type: 'checkbox', checked: check, onChange: (e) => setCheck(e.target.checked) }),
      ' check'),
    h('input', { id: 'probe-field', 'aria-label': 'probe-field', style: { width: 300 }, value: field, onChange: (e) => setF(e.target.value) }),
    h('select', { id: 'probe-popup', 'aria-label': 'probe-popup', value: popup, onChange: (e) => setPopup(e.target.value) },
      ['Alpha', 'Beta', 'Gamma'].map((o) => h('option', { key: o }, o))),
    h('div', { id: 'probe-area', 'aria-label': 'probe-area', role: 'textbox', 'aria-multiline': true, contentEditable: true, suppressContentEditableWarning: true }));
}
createRoot(document.getElementById('root')).render(h(Form));

const el = (id) => document.getElementById(id);
const editor = createEditor({ namespace: 'probe', onError: (e) => console.error(e) });
registerRichText(editor);
editor.registerUpdateListener(({ editorState }) => {
  editorState.read(() => { model.area = $getRoot().getTextContent(); });
});
const clear = () => editor.update(() => {
  $getRoot().clear().append($createParagraphNode());
});
(function mount() {
  if (!el('probe-area')) return setTimeout(mount, 20);
  editor.setRootElement(el('probe-area'));
  clear();
})();

for (let i = 0; i <= 40; i++) {
  const p = document.createElement('p');
  p.textContent = i === 40 ? 'last row' : `row ${i}`;
  if (i === 0) p.id = 'probe-first-row';
  if (i === 40) p.id = 'probe-last-row';
  el('probe-scroll').append(p);
}
for (let i = 0; i < 8; i++) {
  const c = document.createElement('i');
  c.style.left = `${i * 14}px`;
  el('tick').append(c);
}

const box = (id) => {
  const e = el(id);
  if (!e) return null;
  const r = e.getBoundingClientRect();
  return [r.x, r.y, r.width, r.height];
};
window.probe = {
  reset(what) {
    if (what === 'field') { setField(''); el('probe-field').value = ''; }
    if (what === 'area') {
      editor.setRootElement(null);
      el('probe-area').replaceChildren();
      editor.setRootElement(el('probe-area'));
      clear();
    }
  },
  state(tick) {
    [...el('tick').children].forEach((c, i) => { c.style.background = (tick >> i) & 1 ? '#fff' : '#000'; });
    return {
      marks: { a: box('probe-mark-a'), b: box('probe-mark-b') },
      controls: { button: box('probe-button'), field: box('probe-field'), scroll: box('probe-scroll') },
      model: {
        ...model,
        field_raw: el('probe-field') ? el('probe-field').value : '',
        area_raw: el('probe-area') ? el('probe-area').innerText : '',
        popup_raw: el('probe-popup') ? el('probe-popup').value : '',
        scroll: el('probe-scroll').scrollTop,
      },
    };
  },
};
