#!/usr/bin/env node
import { execSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');

function runGit(cmd) {
  try {
    return execSync(`git ${cmd}`, { cwd: root, encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }).trim();
  } catch {
    return '';
  }
}

function parseSemver(v) {
  const m = /^v?(\d+)\.(\d+)\.(\d+)$/.exec(v.trim());
  if (!m) return null;
  return [Number(m[1]), Number(m[2]), Number(m[3])];
}

function resolveNextVersion(mode) {
  const tagsRaw = runGit("tag --list 'v*.*.*' --sort=-v:refname");
  const latestTag = tagsRaw.split('\n').find((t) => parseSemver(t) !== null) ?? '';

  if (!latestTag) {
    const conf = JSON.parse(fs.readFileSync(path.join(root, 'src-tauri/tauri.conf.json'), 'utf8'));
    if (parseSemver(conf.version)) return conf.version;
    return '0.1.0';
  }

  const [maj, min, pat] = parseSemver(latestTag);
  let bump = mode;
  if (mode === 'auto') {
    const log = runGit(`log ${latestTag}..HEAD --format=%s%n%b`);
    if (/BREAKING CHANGE/m.test(log) || /^[a-z]+(\([^)]+\))?!:/m.test(log)) {
      bump = 'major';
    } else if (/^feat(\([^)]+\))?:/m.test(log)) {
      bump = 'minor';
    } else {
      bump = 'patch';
    }
  }

  if (bump === 'major') return `${maj + 1}.0.0`;
  if (bump === 'minor') return `${maj}.${min + 1}.0`;
  return `${maj}.${min}.${pat + 1}`;
}

function updateTomlPackageVersion(filePath, newVersion, dryRun) {
  const raw = fs.readFileSync(filePath, 'utf8');
  const updated = raw.replace(
    /(\[package\][\s\S]*?^version\s*=\s*)"[^"]+"/m,
    `$1"${newVersion}"`,
  );
  if (updated === raw && !raw.includes(`version = "${newVersion}"`)) {
    throw new Error(`Failed to update [package] version in ${filePath}`);
  }
  if (!dryRun && updated !== raw) {
    fs.writeFileSync(filePath, updated, 'utf8');
  }
}

function updateJsonVersion(filePath, newVersion, dryRun) {
  const data = JSON.parse(fs.readFileSync(filePath, 'utf8'));
  data.version = newVersion;
  if (!dryRun) {
    fs.writeFileSync(filePath, `${JSON.stringify(data, null, 2)}\n`, 'utf8');
  }
}

const args = process.argv.slice(2);
const dryRun = args.includes('--dry-run');
const filtered = args.filter((a) => a !== '--dry-run');

let targetVersion;
if (filtered[0] === '--next') {
  const mode = filtered[1] ?? 'auto';
  if (!['auto', 'patch', 'minor', 'major'].includes(mode)) {
    console.error(`Invalid --next mode: ${mode}`);
    process.exit(1);
  }
  targetVersion = resolveNextVersion(mode);
} else if (filtered[0]) {
  if (!parseSemver(filtered[0])) {
    console.error(`Invalid semver: ${filtered[0]}`);
    process.exit(1);
  }
  targetVersion = filtered[0].replace(/^v/, '');
} else {
  console.error('Usage: bump-version.mjs <x.y.z> | --next [auto|patch|minor|major] [--dry-run]');
  process.exit(1);
}

updateTomlPackageVersion(path.join(root, 'Cargo.toml'), targetVersion, dryRun);
updateTomlPackageVersion(path.join(root, 'src-tauri/Cargo.toml'), targetVersion, dryRun);
updateJsonVersion(path.join(root, 'src-tauri/tauri.conf.json'), targetVersion, dryRun);
updateJsonVersion(path.join(root, 'frontend/package.json'), targetVersion, dryRun);

process.stdout.write(`${targetVersion}\n`);
