// Copyright 2026 VKrishna04
// SPDX-License-Identifier: Apache-2.0

import { readFileSync } from 'node:fs';

// The hero number used to be typed into App.jsx and stayed at 25 while the tool grew to
// 38, so it is counted from the list the binary itself is built from. Finding nothing
// has to stop the build: a silent 0 on the front page would be worse than the stale 25.
export function countAdapters(
  file = new URL('../src/adapters/mod.rs', import.meta.url),
) {
  const source = readFileSync(file, 'utf8');
  const [, body = ''] =
    source.match(/fn get_all_adapters\(\)[^{]*\{([\s\S]*?)\n\}/) ?? [];
  const count = body.match(/^\s*Box::new\(/gm)?.length ?? 0;
  if (count === 0) {
    throw new Error('get_all_adapters() in src/adapters/mod.rs lists no adapters');
  }
  return count;
}
