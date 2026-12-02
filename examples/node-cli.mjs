#!/usr/bin/env node
// Print the camera model, firmware and total shutter count of Canon photos.
//
//   node examples/node-cli.mjs photo.CR3 [more.JPG ...]
//
// The file is read with fs and handed to the parser as a Blob, the same
// interface a browser File has. The photo is only read as bytes.

import fs from 'node:fs';
import { readShutterCount } from '../parser/index.js';

const files = process.argv.slice(2);
if (files.length === 0) {
  console.error('usage: node examples/node-cli.mjs photo.CR3 [more.JPG ...]');
  process.exit(2);
}

let failed = false;
for (const file of files) {
  let res;
  try {
    res = await readShutterCount(new Blob([fs.readFileSync(file)]));
  } catch (e) {
    console.error(`${file}: ${e.message}`);
    failed = true;
    continue;
  }
  if (files.length > 1) console.log(`${file}:`);
  console.log(`model:    ${res.model ?? 'unknown'}`);
  console.log(`firmware: ${res.firmware ?? 'unknown'}`);
  if (res.shutterCount === null) {
    console.log(`count:    not available (${res.reason})`);
    failed = true;
  } else {
    console.log(`count:    ${res.shutterCount} (${res.counts})`);
  }
}
process.exit(failed ? 1 : 0);
