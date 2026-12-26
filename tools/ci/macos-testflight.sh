#!/usr/bin/env bash
set -euo pipefail
umask 077
: "${MAC_PROFILE:?Missing Mac App Store provisioning profile}" "${MAC_INSTALLER_P12:?Missing installer identity}"
work=$(mktemp -d)
keychain="$work/signing.keychain-db"
trap 'security delete-keychain "$keychain" 2>/dev/null || true; rm -rf "$work"' EXIT
app="$work/BobotArena2.app"
contents="$app/Contents"
mkdir -p "$contents/MacOS" "$contents/Resources"
tar -xf "$RUNNER_TEMP/artifact/macos.tar" -C "$contents/MacOS" ra2-rs
test -z "$(find "$app" -type l)"
cp assets/icons/ra2-rs.icns "$contents/Resources/"
printf %s "$MAC_PROFILE" | base64 --decode > "$contents/embedded.provisionprofile"
security cms -D -i "$contents/embedded.provisionprofile" > "$work/profile.plist"
python3 - "$work" "$contents" <<'PY'
import os, plistlib, re, subprocess, sys
from pathlib import Path

work, contents = map(Path, sys.argv[1:])
profile = plistlib.loads((work / 'profile.plist').read_bytes())
bundle = 'com.scowalt.ra2rs'
team = profile['TeamIdentifier'][0]
identifier = profile['Entitlements']['com.apple.application-identifier']
if identifier != profile['ApplicationIdentifierPrefix'][0] + '.' + bundle:
    sys.exit('Wrong Mac provisioning profile for ' + bundle)
entitlements = {
    'com.apple.application-identifier': identifier,
    'com.apple.developer.team-identifier': team,
    'com.apple.security.app-sandbox': True,
    'com.apple.security.network.client': True,
    'com.apple.security.network.server': True,
    'com.apple.security.files.user-selected.read-write': True,
    'com.apple.security.files.bookmarks.app-scope': True,
}
if profile['Entitlements'].get('beta-reports-active'):
    entitlements['beta-reports-active'] = True
(work / 'entitlements.plist').write_bytes(plistlib.dumps(entitlements))
version = re.search(r'^version = "([0-9.]+)', Path('Cargo.toml').read_text(), re.M)[1]
sdk = subprocess.check_output(['xcrun', '--sdk', 'macosx', '--show-sdk-version'], text=True).strip()
info = dict(CFBundleIdentifier=bundle, CFBundleExecutable='ra2-rs', CFBundlePackageType='APPL',
            CFBundleName='BobotArena2', CFBundleIconFile='ra2-rs.icns', CFBundleInfoDictionaryVersion='6.0',
            CFBundleShortVersionString=version, CFBundleVersion=os.environ['GITHUB_RUN_NUMBER'] + '.' + os.environ['GITHUB_RUN_ATTEMPT'],
            CFBundleSupportedPlatforms=['MacOSX'], DTPlatformName='macosx', DTSDKName='macosx' + sdk,
            LSMinimumSystemVersion=os.environ['MACOSX_DEPLOYMENT_TARGET'], ITSAppUsesNonExemptEncryption=False,
            LSApplicationCategoryType='public.app-category.games', NSHighResolutionCapable=True)
(contents / 'Info.plist').write_bytes(plistlib.dumps(info))
PY
password=$(uuidgen)
security list-keychains -d user > "$work/keychains"
security create-keychain -p "$password" "$keychain"
security set-keychain-settings -lut 3600 "$keychain"
security unlock-keychain -p "$password" "$keychain"
printf %s "$SIGNING_P12" | base64 --decode > "$work/app.p12"
printf %s "$MAC_INSTALLER_P12" | base64 --decode > "$work/installer.p12"
security import "$work/app.p12" -k "$keychain" -P "$SIGNING_P12_PASSWORD" -T /usr/bin/codesign
security import "$work/installer.p12" -k "$keychain" -P "$MAC_INSTALLER_P12_PASSWORD" -T /usr/bin/productbuild
security set-key-partition-list -S apple-tool:,apple:,codesign:,productbuild: -s -k "$password" "$keychain" >/dev/null
xargs security list-keychains -d user -s "$keychain" < "$work/keychains"
identity=$(security find-identity -v -p codesigning "$keychain" | awk '/Apple Distribution/ {print $2; exit}')
installer=$(security find-identity -v "$keychain" | awk '/3rd Party Mac Developer Installer|Mac Installer Distribution/ {print $2; exit}')
# codesign creates _CodeSignature after the private signing files are written.
umask 022
codesign --force --options runtime --sign "${identity:?Missing Apple Distribution identity}" --keychain "$keychain" \
  --entitlements "$work/entitlements.plist" --generate-entitlement-der "$app"
chmod -R a+rX "$app"
test -z "$(find "$app" \( -type d ! -perm -005 -o -type f ! -perm -004 \) -print)"
codesign --verify --strict "$app"
productbuild --component "$app" /Applications --sign "${installer:?Missing installer identity}" \
  --keychain "$keychain" "$RUNNER_TEMP/BobotArena2.pkg"
pkgutil --check-signature "$RUNNER_TEMP/BobotArena2.pkg"
