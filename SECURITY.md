# Security policy

This repository holds the parser behind <https://rcount.app>. It reads a Canon photo's metadata in the visitor's browser (or in Node); no photo is uploaded and there is no server-side processing.

It also holds RCount Desktop (`desktop/`), an app for macOS and Windows that reads a Canon camera's counters over USB or the camera's own Wi-Fi. The app is read-only towards the camera and never connects to the internet. Its only network use is one PTP/IP session with the device that runs the Wi-Fi the computer is on, started by the user pressing Connect.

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
- RCount Desktop (`desktop/`): any way to make the app write to, delete from or change a camera or its card; any network connection other than that PTP/IP session, or one made without the user pressing Connect; a crafted camera response or photo that crashes it, runs code or escapes its read limits; a serial number, photo name or other reading leaving the app without the user choosing to copy it; a web view that can reach more than its eight commands, or make `open_link` open anything other than its fixed list of RCount pages.

## Out of scope

- A visitor freezing their own tab with a file they built themselves, when it has no effect on anyone else, beyond the limits the parser already enforces.
- Problems that need a compromised browser, a malicious extension or physical access to the device.
- Missing features, such as unsupported camera models.
- The operating system's warnings about unsigned RCount Desktop builds (the builds are not yet code-signed), and tampering that needs write access to the installed app.

## Supported versions

Only the current `main` branch, which is the parser the live site serves.
For RCount Desktop, the latest release, or `main` while there is none.
