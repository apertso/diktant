import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, truncateSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

const script = fileURLToPath(new URL('./check-bundle-sizes.mjs', import.meta.url));
const limits = { windows: 8_000_000, macos: 10_000_000, android: 17_000_000 };

function packages(t, offset = 0) {
  const root = mkdtempSync(join(tmpdir(), 'diktant-size-test-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const files = {};
  for (const [platform, limit] of Object.entries(limits)) {
    const dir = join(root, `diktant-${platform}`);
    mkdirSync(dir);
    files[platform] = join(dir, 'package');
    writeFileSync(files[platform], '');
    truncateSync(files[platform], limit + offset);
  }
  const run = () => spawnSync(process.execPath, [script, root], { encoding: 'utf8' });
  return { files, run };
}

for (const offset of [-1, 0]) {
  test(`accepts all downloads ${offset ? 'below' : 'at'} their limits`, t => {
    const result = packages(t, offset).run();
    assert.equal(result.status, 0, result.stderr);
    for (const [platform, limit] of Object.entries(limits)) {
      assert.ok(result.stdout.includes(`PASS ${platform} ${limit + offset} / ${limit} bytes`));
    }
  });
}

for (const [platform, limit] of Object.entries(limits)) {
  test(`one excess byte on ${platform} blocks the release`, t => {
    const { files, run } = packages(t);
    truncateSync(files[platform], limit + 1);
    const result = run();
    assert.equal(result.status, 1);
    assert.ok(result.stderr.includes(`FAIL ${platform} ${limit + 1} / ${limit} bytes`));
  });
}

test('reports every invalid package in one pass', t => {
  const { files, run } = packages(t);
  rmSync(files.windows);
  truncateSync(files.macos, 0);
  writeFileSync(files.android + '.extra', 'extra');
  const result = run();
  assert.equal(result.status, 1);
  for (const platform of Object.keys(limits)) {
    assert.ok(result.stderr.includes(`FAIL ${platform} `));
  }
});
