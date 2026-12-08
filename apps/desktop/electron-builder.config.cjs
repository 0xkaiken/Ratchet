// Packaging (plan §6 Packaging, R8.6, R9). One `ratchet` binary per arch is
// staged into resources/bin/<arch> (scripts/stage-sidecar.mjs) and ships in
// extraResources/bin, where the app resolves it from process.resourcesPath.
// Windows and Linux build an installer for every arch that is staged;
// macOS always builds the universal app (the staged binary is universal).
//
// Signing comes from the environment, never from this file:
// * Windows: Azure Trusted Signing when AZURE_TRUSTED_SIGNING_ENDPOINT is
//   set, else signtool with WIN_CSC_LINK / WIN_CSC_KEY_PASSWORD (a
//   certificate file; CSC_LINK when only Windows is signed). Both the
//   Electron exe and the bundled ratchet.exe are signed.
// * macOS: Developer ID from CSC_LINK, hardened runtime, notarized with
//   APPLE_ID / APPLE_APP_SPECIFIC_PASSWORD / APPLE_TEAM_ID; the sidecar is
//   signed as a nested binary.
// Without them the build is unsigned, which is fine for local testing and
// never published (plan §11).

const azure = process.env.AZURE_TRUSTED_SIGNING_ENDPOINT
  ? {
      azureSignOptions: {
        endpoint: process.env.AZURE_TRUSTED_SIGNING_ENDPOINT,
        codeSigningAccountName: process.env.AZURE_CODE_SIGNING_ACCOUNT,
        certificateProfileName: process.env.AZURE_CERT_PROFILE,
        publisherName: process.env.AZURE_PUBLISHER_NAME,
      },
    }
  : {}

const { existsSync } = require('node:fs')
const { join } = require('node:path')

const staged = ['x64', 'arm64'].filter((arch) => existsSync(join(__dirname, 'resources', 'bin', arch)))
if (staged.length === 0) throw new Error('no ratchet binary staged; run `npm run stage`')

/** @type {import('electron-builder').Configuration} */
module.exports = {
  appId: 'com.0xkaiken.ratchet',
  productName: 'Ratchet',
  copyright: 'Copyright © Utku Şahin',
  directories: { output: 'dist', buildResources: 'build' },
  files: ['out/**', 'package.json'],
  extraResources: [{ from: 'resources/bin/${arch}', to: 'bin', filter: ['ratchet', 'ratchet.exe'] }],
  asar: true,
  publish: [{ provider: 'github', owner: '0xkaiken', repo: 'Ratchet', releaseType: 'draft' }],
  win: {
    // With both archs staged, NSIS builds an installer per arch plus one
    // for both, all listed in latest.yml (the updater picks the machine's
    // arch); portable builds one exe per arch plus a combined one, which
    // the release leaves out.
    target: [
      { target: 'nsis', arch: staged },
      { target: 'portable', arch: staged },
    ],
    signExts: ['.exe'],
    ...azure,
  },
  nsis: {
    oneClick: false,
    perMachine: false,
    allowToChangeInstallationDirectory: true,
    artifactName: '${productName}-Setup-${version}-${arch}.${ext}',
  },
  portable: { artifactName: '${productName}-Portable-${version}-${arch}.${ext}' },
  mac: {
    // electron-updater updates a macOS app from the zip, not the dmg.
    target: [
      { target: 'dmg', arch: ['universal'] },
      { target: 'zip', arch: ['universal'] },
    ],
    category: 'public.app-category.developer-tools',
    hardenedRuntime: true,
    notarize: Boolean(process.env.APPLE_ID && process.env.APPLE_APP_SPECIFIC_PASSWORD && process.env.APPLE_TEAM_ID),
    // The staged sidecar is already a universal (lipo) binary.
    x64ArchFiles: 'Contents/Resources/bin/ratchet',
  },
  linux: {
    target: [
      { target: 'AppImage', arch: staged },
      { target: 'deb', arch: staged },
    ],
    category: 'Development',
    executableName: 'ratchet-desktop',
    maintainer: 'Utku Şahin <utku1551@gmail.com>',
  },
}
