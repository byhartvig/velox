import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, existsSync } from 'node:fs';
import vm from 'node:vm';

const root = new URL('../website/', import.meta.url);
const html = readFileSync(new URL('index.html', root), 'utf8');
const script = html.match(/<script>([\s\S]*?)<\/script>/)[1];
const source = '#install';
const name = 'Velox-0.3.1.dmg';
const assets = [name, name + '.sha256', 'appcast.xml'].map(name => ({ name, state: 'uploaded', size: 20 }));

async function load(data) {
  const link = { href: html.match(/id="download" href="([^"]+)"/)[1] };
  const page = { download: link, status: {}, installer: {} };
  const document = {
    getElementById: id => page[id],
    createElement: () => ({}),
    querySelector: selector => selector === "#installer a" ? page.installer : ({ replaceChildren: a => { page.checksum = a.href; } })
  };
  const fetch = async () => ({ ok: !!data, json: async () => data });
  await vm.runInNewContext(script, { document, fetch });
  return page;
}

test('images are present and the source link works without an installer', async () => {
  for (const [, file] of html.matchAll(/(?:src|href|data-image)="([^":#]+\.(?:png|svg|webp|css|js))"/g)) {
    assert.ok(existsSync(new URL(file, root)), file);
  }
  for (const data of [null, {}, {assets: assets.slice(0, 2)}, {prerelease: true, assets},
    {draft: true, assets}, {assets, tag_name: 'v0.3.1/other'},
    {assets: [{...assets[0], size: 0}, ...assets.slice(1)]}]) {
    const page = await load(data && {tag_name: 'v0.3.1', ...data});
    assert.equal(page.download.href, source);
  }
});

test('a complete release enables matching installer and checksum links', async () => {
  const page = await load({tag_name: 'v0.3.1', assets});
  assert.equal(page.download.href, 'https://github.com/byhartvig/velox/releases/download/v0.3.1/' + name);
  assert.equal(page.installer.href, page.download.href);
  assert.equal(page.checksum, page.download.href + '.sha256');
});

test('all four filters have six distinct features and the sample bot is rendered', () => {
  const features = [...html.matchAll(/<article data-kind="(\d+)">.*?<h3>(.*?)<\/h3>/g)];
  assert.equal(new Set(features.map(match => match[2])).size, 24);
  for (const id of ['0','1','2','3']) {
    assert.ok(html.includes('data-group="' + id + '"'));
    assert.equal(features.filter(match => match[1] === id).length, 6);
  }
  assert.doesNotMatch(readFileSync(new URL('marks/visor.svg', root), 'utf8'), /EXPRESSION|TILT|LIGHT|CORE/);
});
