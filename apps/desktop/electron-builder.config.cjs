// Packaging (plan §6 Packaging, R8.6). The platform's `relay` binary is
// staged into resources/bin (scripts/stage-sidecar.mjs) and ships in
// extraResources/bin, where the app resolves it from process.resourcesPath.
//
// Signing comes from the environment, never from this file:
// * Windows: Azure Trusted Signing when AZURE_TRUSTED_SIGNING_ENDPOINT is
//   set, else signtool with CSC_LINK / CSC_KEY_PASSWORD (a certificate
//   file). Both the Electron exe and the bundled relay.exe are signed.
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

/** @type {import('electron-builder').Configuration} */
module.exports = {
  appId: 'com.utkuvibing.relay',
  productName: 'Relay',
  copyright: 'Copyright © Utku Şahin',
  directories: { output: 'dist', buildResources: 'build' },
  files: ['out/**', 'package.json'],
  extraResources: [{ from: 'resources/bin', to: 'bin', filter: ['relay', 'relay.exe'] }],
  asar: true,
  publish: [{ provider: 'github', owner: 'utkuvibing', repo: 'relay-rewrite', releaseType: 'draft' }],
  win: {
    // x64 only: one staged sidecar per build. Windows arm64 needs a
    // per-arch staged relay.exe and comes with the R9 release pipeline.
    target: [
      { target: 'nsis', arch: ['x64'] },
      { target: 'portable', arch: ['x64'] },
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
  portable: { artifactName: '${productName}-Portable-${version}.${ext}' },
  mac: {
    target: [{ target: 'dmg', arch: ['universal'] }],
    category: 'public.app-category.developer-tools',
    hardenedRuntime: true,
    notarize: Boolean(process.env.APPLE_ID && process.env.APPLE_APP_SPECIFIC_PASSWORD && process.env.APPLE_TEAM_ID),
    // The staged sidecar is already a universal (lipo) binary.
    x64ArchFiles: 'Contents/Resources/bin/relay',
  },
  linux: {
    target: ['AppImage', 'deb'],
    category: 'Development',
    executableName: 'relay-desktop',
    maintainer: 'Utku Şahin <utku1551@gmail.com>',
  },
}
