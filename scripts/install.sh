#!/bin/bash
# Builds MeetingBar.app from the Rust workspace and installs it as the only
# copy in /Applications (ad-hoc signed), then relaunches it.
#
# The Google OAuth client comes from secrets/google_oauth_client.json
# ({"client_id": ..., "client_secret": ...}, gitignored); without it the app
# builds but Google sign-in is unavailable.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
stage="$root/target/bundle/MeetingBar.app"
dest="/Applications/MeetingBar.app"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)"

cd "$root"
cargo build --release -p meetingbar

rm -rf "$stage"
mkdir -p "$stage/Contents/MacOS" "$stage/Contents/Resources"
cp target/release/MeetingBar target/release/meetingbar-meet-host "$stage/Contents/MacOS/"
sed "s/__VERSION__/$version/g" app/bundle/Info.plist > "$stage/Contents/Info.plist"
cp -R app/assets/icons "$stage/Contents/Resources/icons"
cp -R extension/meet "$stage/Contents/Resources/meet-extension"
iconutil -c icns app/assets/AppIcon.iconset -o "$stage/Contents/Resources/AppIcon.icns"
# Sign with the local identity when it exists (scripts/make-signing-identity.sh),
# so macOS permissions such as Accessibility survive rebuilds; else ad hoc.
keychain="$root/secrets/signing.keychain-db"
if [ -f "$keychain" ] && [ -f "$root/secrets/signing-password" ]; then
  security unlock-keychain -p "$(cat "$root/secrets/signing-password")" "$keychain"
  sign=(codesign --force --timestamp=none --sign "MeetingBar Local Signing" --keychain "$keychain")
else
  sign=(codesign --force --timestamp=none --sign -)
fi
"${sign[@]}" "$stage/Contents/MacOS/meetingbar-meet-host"
"${sign[@]}" "$stage"

pkill -x MeetingBar 2>/dev/null && sleep 1 || true
rm -rf "$dest"
ditto "$stage" "$dest"
rm -rf "$root/target/bundle"
/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$dest"
open "$dest"
echo "Installed $dest ($version)"
