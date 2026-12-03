// photoCountSupport: USB product names and Exif names resolve the same way.
import assert from 'node:assert/strict';
import { photoCountSupport } from '../parser/models.js';

const s = (m) => photoCountSupport(m).status;
assert.equal(s('Canon EOS R5'), 'yes');
assert.equal(s('Canon EOS R6 Mark II'), 'yes');
assert.equal(s('Canon EOS R6m2'), 'yes');
assert.equal(s('Canon EOS RP'), 'yes');
assert.equal(s('Canon EOS R5 Mark II'), 'no');
assert.equal(s('Canon EOS R6 Mark III'), 'no');
assert.equal(s('Canon EOS R1'), 'no');
assert.equal(s('Canon EOS R5 C'), 'no');
assert.equal(s('Canon EOS 5D Mark III'), 'no');
assert.equal(s('Canon EOS 6D'), 'no');
assert.equal(photoCountSupport('Canon EOS 6D').code, 'none-dslr');
assert.equal(s('Nikon Z 8'), 'unknown');
console.log('photo_support: ok');
