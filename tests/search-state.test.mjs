import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';
import ts from 'typescript';

// Exercise the public search UI with terminal/addon doubles, including late result events.
test('queries and visibility belong to each terminal', () => {
  const document = {
    activeElement: null,
    createElement() {
      const classes = new Set();
      return {
        value: '', textContent: '', hidden: false, children: [], listeners: {},
        classList: { remove: (c) => classes.delete(c), toggle: (c, on) => on ? classes.add(c) : classes.delete(c) },
        setAttribute() {}, append(...children) { this.children.push(...children); },
        appendChild(child) { this.children.push(child); },
        addEventListener(name, fn) { this.listeners[name] = fn; },
        focus() { document.activeElement = this; },
        blur() { document.activeElement = null; }, select() {},
      };
    },
  };
  const makeSession = () => ({
    terminal: { getSelection: () => '', clearSelection() {}, focus() { document.activeElement = this; } },
    search: {
      terms: [], clearDecorations() {},
      onDidChangeResults(fn) { this.results = fn; },
      findNext(term) { this.terms.push(term); this.results({ resultIndex: 0, resultCount: 1 }); },
      findPrevious(term) { this.findNext(term); },
    },
  });
  const source = readFileSync(new URL('../src/search.ts', import.meta.url), 'utf8')
    .replace(/\r\n/g, '\n')
    .replace(/^import .*;\n/gm, '');
  const compiled = ts.transpileModule(source, { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText;
  const context = { exports: {}, document, IS_WINDOWS: false, shortcutLabel: (a) => a };
  vm.runInNewContext(compiled, context);
  const api = context.exports;
  const a = makeSession(), b = makeSession();
  let active = a;
  const container = document.createElement();
  api.initSearch(container, () => active);
  const bar = container.children[0], input = bar.children[0], count = bar.children[1];
  api.openSearch();
  input.value = 'alpha'; input.listeners.input();
  active = b; api.syncSearchWithActiveTab();
  assert.equal(bar.hidden, true);
  assert.equal(input.value, '');
  api.findInTerminal(1);
  assert.deepEqual(b.search.terms, []);
  api.openSearch(); input.value = 'beta'; input.listeners.input();
  active = a; api.syncSearchWithActiveTab();
  assert.equal(bar.hidden, false);
  assert.equal(input.value, 'alpha');
  b.search.results({ resultIndex: -1, resultCount: 0 });
  assert.equal(count.textContent, '1 of 1');
  api.closeSearch();
  active = b; api.syncSearchWithActiveTab();
  assert.equal(input.value, 'beta'); assert.equal(bar.hidden, false);
  active = a; api.syncSearchWithActiveTab();
  assert.equal(bar.hidden, true); assert.equal(input.value, 'alpha');
  api.findInTerminal(-1);
  assert.equal(bar.hidden, false); assert.equal(a.search.terms.at(-1), 'alpha');
  active = undefined; api.syncSearchWithActiveTab();
  assert.equal(bar.hidden, true); assert.equal(input.value, '');
});
