import { lstatSync, readdirSync } from 'node:fs';
import { join } from 'node:path';

// Each CI artifact contains the single file users download.
const limits = { windows: 8_000_000, macos: 10_000_000, android: 17_000_000 };
const root = process.argv[2];
if (!root || process.argv.length !== 3) {
  console.error('Usage: node scripts/check-bundle-sizes.mjs <artifact-directory>');
  process.exit(1);
}

for (const [platform, limit] of Object.entries(limits)) {
  const directory = join(root, `diktant-${platform}`);
  try {
    if (!lstatSync(directory).isDirectory()) throw new Error('expected an artifact directory');
    const files = readdirSync(directory);
    if (files.length !== 1) throw new Error('expected exactly one package');
    const file = lstatSync(join(directory, files[0]));
    if (!file.isFile() || !file.size) throw new Error('expected a nonempty package file');

    const result = `${platform} ${file.size} / ${limit} bytes`;
    if (file.size > limit) {
      console.error(`FAIL ${result} (over by ${file.size - limit} bytes)`);
      process.exitCode = 1;
    } else {
      console.log(`PASS ${result}`);
    }
  } catch (error) {
    console.error(`FAIL ${platform} ${error.code ?? error.message} (limit ${limit} bytes)`);
    process.exitCode = 1;
  }
}
