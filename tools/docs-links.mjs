// Fails when a relative link in a tracked Markdown page points at a file that does not exist.
// Node standard library only. Skips vendored skills, the changelog and external or anchor-only links.
import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';

const skip = /^(\.agents|\.claude|\.goose|\.kiro|\.opencode)\/|^CHANGELOG\.md$/;
const files = execFileSync('git', ['ls-files', '*.md'], { encoding: 'utf8' })
  .split('\n')
  .filter((f) => f && !skip.test(f));

let bad = 0;
for (const file of files) {
  const text = readFileSync(file, 'utf8').replace(/```[\s\S]*?```/g, '');
  for (const m of text.matchAll(/\]\(([^)\s]+)\)/g)) {
    const target = m[1].split('#')[0];
    if (!target || /^[a-z][a-z0-9+.-]*:/i.test(target)) continue;
    if (!existsSync(join(dirname(file), decodeURIComponent(target)))) {
      console.error(`${file}: broken link ${m[1]}`);
      bad += 1;
    }
  }
}
if (bad > 0) process.exit(1);
console.log(`docs-links: ${files.length} pages, no broken relative link`);
