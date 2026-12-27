import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, truncateSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

const script = fileURLToPath(new URL('./check-bundle-sizes.mjs', import.meta.url));
const limit = 8_000_000;
const packageTypes = [['windows', '.exe'], ['macos', '.dmg'], ['macos', '.zip'], ['android', '.apk']];

function packages(t, offset = 0) {
  const root = mkdtempSync(join(tmpdir(), 'diktant-size-test-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const files = {};
  for (const [platform, type] of packageTypes) {
    const dir = join(root, `diktant-${platform}`);
    mkdirSync(dir, { recursive: true });
    files[type] = join(dir, `package${type}`);
    writeFileSync(files[type], '');
    truncateSync(files[type], limit + offset);
  }
  const run = (...args) => spawnSync(process.execPath, [script, root, ...args], { encoding: 'utf8' });
  return { files, run };
}

for (const offset of [-1, 0]) {
  test(`accepts all downloads ${offset ? 'below' : 'at'} the 8 MB limit`, t => {
    const result = packages(t, offset).run();
    assert.equal(result.status, 0, result.stderr);
    for (const [platform, type] of packageTypes) {
      assert.ok(result.stdout.includes(`PASS ${platform} ${type} ${limit + offset} / ${limit} bytes`));
    }
  });
}

for (const [platform, type] of packageTypes) {
  test(`one excess byte on ${platform} ${type} blocks the release`, t => {
    const { files, run } = packages(t);
    truncateSync(files[type], limit + 1);
    const result = run();
    assert.equal(result.status, 1);
    assert.ok(result.stderr.includes(`FAIL ${platform} ${type} ${limit + 1} / ${limit} bytes`));
  });
}

test('a missing disk image blocks the release', t => {
  const { files, run } = packages(t);
  rmSync(files['.dmg']);
  const result = run();
  assert.equal(result.status, 1);
  assert.ok(result.stderr.includes('FAIL macos '));
});

test('reports every invalid package in one pass', t => {
  const { files, run } = packages(t);
  rmSync(files['.exe']);
  truncateSync(files['.zip'], 0);
  writeFileSync(files['.apk'] + '.extra', 'extra');
  const result = run();
  assert.equal(result.status, 1);
  for (const platform of ['windows', 'macos', 'android']) {
    assert.ok(result.stderr.includes(`FAIL ${platform} `));
  }
});

test('a build job checks only its own platform', t => {
  const { files, run } = packages(t);
  rmSync(files['.exe']);
  truncateSync(files['.apk'], limit + 1);
  assert.equal(run('macos').status, 0);
  assert.equal(run('windows').status, 1);
  assert.equal(run('android').status, 1);
  assert.equal(run('linux').status, 1);
});
