// Fills msix/AppxManifest.xml from msix/identity.json and
// src-tauri/tauri.conf.json, and checks the result. Runs on any system.
//
//   node scripts/msix-manifest.mjs                 check
//   node scripts/msix-manifest.mjs --release       check, and fail unless the package could go to the Store
//   node scripts/msix-manifest.mjs --out FILE      check, then write the filled manifest
//   ... --package-version 1.0.0.0                  use this version instead of the one from tauri.conf.json
//
// Prints one JSON object on stdout: version, identity, placeholderIdentity,
// storeReady and storeBlockers. Problems go to stderr, with exit code 1.

import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { parseArgs } from 'node:util';
import { ASSETS_DIR, expectedAssets, iconTileColor, pngSize } from './msix-assets.mjs';

const desktop = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const msix = join(desktop, 'msix');
const TEMPLATE = join(msix, 'AppxManifest.xml');
const LANGUAGES = ['en-US', 'zh-Hans'];
const PLACEHOLDER = 'PLACEHOLDER';

const NS = {
  foundation: 'http://schemas.microsoft.com/appx/manifest/foundation/windows10',
  uap: 'http://schemas.microsoft.com/appx/manifest/uap/windows10',
  rescap: 'http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities',
};

// ---- A strict, small XML reader: elements, attributes, text and comments.
// It rejects what it does not handle (DOCTYPE, CDATA, processing instructions).

const ENTITIES = { amp: '&', lt: '<', gt: '>', quot: '"', apos: "'" };
const NAME = '[A-Za-z_][A-Za-z0-9_.-]*(?::[A-Za-z_][A-Za-z0-9_.-]*)?';

function decodeText(raw, where) {
  if (raw.includes('<')) throw new Error(`${where}: unescaped "<"`);
  return raw.replace(/&([^;&\s]*);?/g, (whole, body) => {
    if (!whole.endsWith(';')) throw new Error(`${where}: unescaped "&"`);
    if (body in ENTITIES) return ENTITIES[body];
    const code = /^#x([0-9A-Fa-f]+)$/.exec(body) ?? /^#([0-9]+)$/.exec(body);
    if (!code) throw new Error(`${where}: unknown entity &${body};`);
    return String.fromCodePoint(parseInt(code[1], body[1] === 'x' ? 16 : 10));
  });
}

export function parseXml(source, label) {
  let text = source.charCodeAt(0) === 0xfeff ? source.slice(1) : source;
  const declaration = /^<\?xml\s+version="1\.[01]"(\s+encoding="[Uu][Tt][Ff]-8")?\s*\?>/.exec(text);
  let at = declaration ? declaration[0].length : 0;
  const lineOf = (index) => `${label}:${text.slice(0, index).split('\n').length}`;
  const stack = [];
  let root = null;

  while (at < text.length) {
    const open = text.indexOf('<', at);
    const chunk = text.slice(at, open === -1 ? text.length : open);
    if (chunk) {
      const value = decodeText(chunk, lineOf(at));
      if (stack.length) stack.at(-1).text += value;
      else if (value.trim()) throw new Error(`${lineOf(at)}: text outside the root element`);
    }
    if (open === -1) break;
    at = open;

    if (text.startsWith('<!--', at)) {
      const end = text.indexOf('-->', at + 4);
      if (end === -1) throw new Error(`${lineOf(at)}: unterminated comment`);
      if (text.slice(at + 4, end).includes('--')) throw new Error(`${lineOf(at)}: "--" inside a comment`);
      at = end + 3;
      continue;
    }
    if (text.startsWith('<?', at) || text.startsWith('<!', at)) {
      throw new Error(`${lineOf(at)}: unsupported markup "${text.slice(at, at + 9)}"`);
    }

    const closing = new RegExp(`</(${NAME})\\s*>`, 'y');
    closing.lastIndex = at;
    const close = closing.exec(text);
    if (close) {
      const element = stack.pop();
      if (!element || element.name !== close[1]) {
        throw new Error(`${lineOf(at)}: </${close[1]}> does not close <${element?.name ?? 'nothing'}>`);
      }
      at = closing.lastIndex;
      continue;
    }

    const opening = new RegExp(`<(${NAME})`, 'y');
    opening.lastIndex = at;
    const tag = opening.exec(text);
    if (!tag) throw new Error(`${lineOf(at)}: malformed tag`);
    const element = { name: tag[1], attributes: {}, children: [], text: '', line: lineOf(at), namespaces: {} };
    at = opening.lastIndex;
    const attribute = new RegExp(`\\s+(${NAME})\\s*=\\s*(?:"([^"]*)"|'([^']*)')`, 'y');
    for (;;) {
      attribute.lastIndex = at;
      const found = attribute.exec(text);
      if (!found) break;
      if (found[1] in element.attributes) throw new Error(`${element.line}: duplicate attribute ${found[1]}`);
      element.attributes[found[1]] = decodeText(found[2] ?? found[3], element.line);
      at = attribute.lastIndex;
    }
    const tail = /\s*(\/?)>/y;
    tail.lastIndex = at;
    const ending = tail.exec(text);
    if (!ending) throw new Error(`${element.line}: malformed <${element.name}> tag`);
    at = tail.lastIndex;

    const parent = stack.at(-1);
    element.namespaces = { xml: 'http://www.w3.org/XML/1998/namespace', ...parent?.namespaces };
    for (const [name, value] of Object.entries(element.attributes)) {
      if (name === 'xmlns') element.namespaces[''] = value;
      else if (name.startsWith('xmlns:')) element.namespaces[name.slice(6)] = value;
    }
    for (const name of [element.name, ...Object.keys(element.attributes)]) {
      const prefix = name.includes(':') ? name.split(':')[0] : null;
      if (prefix && prefix !== 'xmlns' && !(prefix in element.namespaces)) {
        throw new Error(`${element.line}: undeclared namespace prefix "${prefix}"`);
      }
    }
    const [prefix, local] = element.name.includes(':') ? element.name.split(':') : ['', element.name];
    element.namespace = element.namespaces[prefix] ?? '';
    element.local = local;

    if (parent) parent.children.push(element);
    else if (root) throw new Error(`${element.line}: a second root element`);
    else root = element;
    if (!ending[1]) stack.push(element);
  }
  if (stack.length) throw new Error(`${label}: <${stack.at(-1).name}> is never closed`);
  if (!root) throw new Error(`${label}: no root element`);
  return root;
}

// ---- Inputs

function readJson(path) {
  return JSON.parse(readFileSync(path, 'utf8'));
}

function readIdentity() {
  const path = join(msix, 'identity.json');
  const identity = readJson(path);
  for (const key of ['identityName', 'publisher', 'publisherDisplayName']) {
    if (typeof identity[key] !== 'string' || !identity[key].trim()) throw new Error(`${path}: "${key}" must be a non-empty string`);
  }
  return identity;
}

/** The 4-part package version. The Store reserves the fourth part: it must be 0. */
function packageVersion(override) {
  if (override !== undefined) return override;
  const version = readJson(join(desktop, 'src-tauri', 'tauri.conf.json')).version;
  if (!/^\d+\.\d+\.\d+$/.test(version ?? '')) {
    throw new Error(`tauri.conf.json version "${version}" is not MAJOR.MINOR.PATCH; pass --package-version A.B.C.0`);
  }
  return `${version}.0`;
}

const escapeXml = (value) => value.replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&apos;' })[c]);

function render(template, values) {
  const rendered = template.replace(/\{\{([A-Z_]+)\}\}/g, (whole, key) => {
    if (!(key in values)) throw new Error(`${TEMPLATE}: unknown placeholder ${whole}`);
    return escapeXml(values[key]);
  });
  if (rendered.includes('{{')) throw new Error(`${TEMPLATE}: an unfilled "{{" remains`);
  return rendered;
}

// ---- Checks

function check(manifest, identity, version) {
  const problems = [];
  const expect = (condition, message) => condition || problems.push(message);
  const child = (parent, namespace, local) => parent?.children.filter((c) => c.namespace === namespace && c.local === local) ?? [];
  const only = (parent, namespace, local) => {
    const found = child(parent, namespace, local);
    expect(found.length === 1, `expected exactly one <${local}> in <${parent?.local ?? '?'}>, found ${found.length}`);
    return found[0];
  };

  expect(manifest.local === 'Package' && manifest.namespace === NS.foundation, 'the root must be <Package> in the windows10 foundation namespace');
  expect(manifest.namespaces.uap === NS.uap && manifest.namespaces.rescap === NS.rescap, 'the uap and rescap prefixes must map to their Microsoft namespaces');
  expect(manifest.attributes.IgnorableNamespaces === 'uap rescap', 'IgnorableNamespaces must be "uap rescap"');

  const id = only(manifest, NS.foundation, 'Identity')?.attributes ?? {};
  expect(id.Name === identity.identityName && /^[-.A-Za-z0-9]{3,50}$/.test(id.Name ?? ''), `Identity Name "${id.Name}" must be 3-50 characters of A-Z a-z 0-9 . -`);
  expect(id.Publisher === identity.publisher && /^(CN|O|OU|L|S|C|E|DC|STREET|T|G|I|SN|SERIALNUMBER|OID\.[0-9.]+)=\S/.test(id.Publisher ?? ''), `Identity Publisher "${id.Publisher}" must be a distinguished name such as CN=...`);
  expect(id.ProcessorArchitecture === 'x64', 'Identity ProcessorArchitecture must be x64');
  const parts = /^(\d+)\.(\d+)\.(\d+)\.(\d+)$/.exec(id.Version ?? '')?.slice(1).map(Number);
  expect(id.Version === version && parts?.every((n) => n <= 65535), `Identity Version "${id.Version}" must be four numbers from 0 to 65535`);
  expect(parts?.[3] === 0, `Identity Version "${id.Version}": the fourth part is reserved for the Store and must be 0`);

  const properties = only(manifest, NS.foundation, 'Properties');
  expect(only(properties, NS.foundation, 'DisplayName')?.text === 'RCount Desktop', 'Properties DisplayName must be "RCount Desktop"');
  expect(only(properties, NS.foundation, 'PublisherDisplayName')?.text === identity.publisherDisplayName, 'Properties PublisherDisplayName must come from identity.json');
  const description = only(properties, NS.foundation, 'Description')?.text ?? '';
  const logos = [only(properties, NS.foundation, 'Logo')?.text];

  const family = only(only(manifest, NS.foundation, 'Dependencies'), NS.foundation, 'TargetDeviceFamily')?.attributes ?? {};
  expect(family.Name === 'Windows.Desktop' && family.MinVersion === '10.0.17763.0' && family.MaxVersionTested === '10.0.26100.0', 'TargetDeviceFamily must be Windows.Desktop, MinVersion 10.0.17763.0, MaxVersionTested 10.0.26100.0');

  const languages = child(only(manifest, NS.foundation, 'Resources'), NS.foundation, 'Resource').map((r) => r.attributes.Language);
  expect(languages.join() === LANGUAGES.join(), `Resources must list the languages ${LANGUAGES.join(', ')} in that order (the first is the default)`);

  const capabilities = only(manifest, NS.foundation, 'Capabilities')?.children ?? [];
  expect(
    capabilities.length === 1 && capabilities[0].namespace === NS.rescap && capabilities[0].local === 'Capability' && capabilities[0].attributes.Name === 'runFullTrust',
    'Capabilities must hold rescap:Capability runFullTrust and nothing else',
  );

  const app = only(only(manifest, NS.foundation, 'Applications'), NS.foundation, 'Application');
  expect(/^[A-Za-z][A-Za-z0-9]*(\.[A-Za-z][A-Za-z0-9]*)*$/.test(app?.attributes.Id ?? ''), 'Application Id must be alphanumeric, starting with a letter');
  expect(app?.attributes.Executable === 'rcount-desktop.exe', 'Application Executable must be rcount-desktop.exe');
  expect(app?.attributes.EntryPoint === 'Windows.FullTrustApplication', 'Application EntryPoint must be Windows.FullTrustApplication');

  const visual = only(app, NS.uap, 'VisualElements');
  const v = visual?.attributes ?? {};
  expect(v.DisplayName === 'RCount Desktop', 'VisualElements DisplayName must be "RCount Desktop"');
  expect(v.Description === description, 'VisualElements Description must equal Properties Description');
  expect(v.BackgroundColor === iconTileColor(), `VisualElements BackgroundColor must be the icon tile colour ${iconTileColor()} (icons/app-icon.svg)`);
  const tile = only(visual, NS.uap, 'DefaultTile')?.attributes ?? {};
  logos.push(v.Square150x150Logo, v.Square44x44Logo, tile.Wide310x150Logo, tile.Square71x71Logo, tile.Square310x310Logo);

  // Every logo the manifest names resolves, through resources.pri, to the
  // qualified PNGs in msix/Assets; each must exist at its exact pixel size.
  const assets = expectedAssets();
  const named = new Set();
  for (const logo of logos) {
    const match = /^Assets\\([A-Za-z0-9]+)\.png$/.exec(logo ?? '');
    expect(match && assets.some((a) => a.logo === match[1]), `logo path "${logo}" must be Assets\\<Name>.png for a logo defined in scripts/msix-assets.mjs`);
    if (match) named.add(match[1]);
  }
  for (const asset of assets) {
    expect(named.has(asset.logo), `${asset.file} is generated but the manifest never names ${asset.logo}`);
    const path = join(ASSETS_DIR, asset.file);
    const size = existsSync(path) ? pngSize(readFileSync(path)) : null;
    expect(size?.width === asset.width && size?.height === asset.height, `msix/Assets/${asset.file} must be a ${asset.width}x${asset.height} PNG (run: node scripts/msix-assets.mjs)`);
  }

  // The description is a string resource, present in every declared language.
  const resource = /^ms-resource:([A-Za-z0-9]+)$/.exec(description)?.[1];
  expect(resource, 'Description must be an ms-resource: reference');
  for (const language of LANGUAGES) {
    const path = join(msix, 'Strings', language, 'Resources.resw');
    const resw = parseXml(readFileSync(path, 'utf8'), path);
    const value = resw.children.find((c) => c.name === 'data' && c.attributes.name === resource)?.children.find((c) => c.name === 'value')?.text.trim();
    expect(value && value.length <= 2048, `${path} must define "${resource}" (at most 2048 characters)`);
  }
  return problems;
}

// ---- Main

function main() {
  const { values: options } = parseArgs({
    options: { out: { type: 'string' }, release: { type: 'boolean', default: false }, 'package-version': { type: 'string' } },
  });

  try {
    const identity = readIdentity();
    const version = packageVersion(options['package-version']);
    const rendered = render(readFileSync(TEMPLATE, 'utf8'), {
      IDENTITY_NAME: identity.identityName,
      PUBLISHER: identity.publisher,
      PUBLISHER_DISPLAY_NAME: identity.publisherDisplayName,
      VERSION: version,
    });
    const problems = check(parseXml(rendered, 'AppxManifest.xml'), identity, version);

    const placeholderIdentity = Object.values(identity).some((value) => value.includes(PLACEHOLDER));
    const storeBlockers = [];
    if (placeholderIdentity) storeBlockers.push('msix/identity.json still holds PLACEHOLDER values; copy the three values from Partner Center');
    if (version.startsWith('0.')) storeBlockers.push(`version ${version}: the Store rejects a package version whose first part is 0`);
    if (options.release) problems.push(...storeBlockers);

    if (problems.length) {
      for (const problem of problems) console.error(`error: ${problem}`);
      process.exit(1);
    }
    if (options.out) writeFileSync(options.out, rendered);
    console.log(JSON.stringify({ version, identityName: identity.identityName, publisher: identity.publisher, placeholderIdentity, storeReady: storeBlockers.length === 0, storeBlockers }));
  } catch (error) {
    console.error(`error: ${error.message}`);
    process.exit(1);
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) main();
