# Security policy

This repository holds the parser behind <https://rcount.app>. It reads a Canon photo's metadata in the visitor's browser (or in Node); no photo is uploaded and there is no server-side processing.

## Reporting a vulnerability

Please report privately, not in a public issue:

1. Open <https://github.com/WhiteAvocad0/rcount/security/advisories/new> (the repository's **Security** tab, then **Report a vulnerability**).
2. Describe the problem, the browser and version, and the steps to reproduce it. A small test file helps; strip personal metadata (GPS, serial numbers) from it first.

You can expect a first reply within 7 days. Please allow up to 90 days for a fix before you publish details. Reports made in good faith are welcome and will be credited if you wish. There is no bug bounty.

## In scope

- The parser (`parser/`): a crafted CR3 or JPEG that crashes or hangs the page, makes it read far more of the file than it should, or shows a wrong count as if it were confirmed.
- Script or markup injection through photo metadata (model, firmware and similar strings).
- Any way to make the page send a photo, or data derived from one, over the network.
- The live site's response headers, Content Security Policy and third-party resources.

## Out of scope

- A visitor freezing their own tab with a file they built themselves, when it has no effect on anyone else, beyond the limits the parser already enforces.
- Problems that need a compromised browser, a malicious extension or physical access to the device.
- Missing features, such as unsupported camera models.

## Supported versions

Only the current `main` branch, which is the parser the live site serves.
