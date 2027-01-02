#!/bin/sh
# Makes the download for the system it runs on, in target/installer:
# an AppImage and a .tar.gz on Linux, and a zipped app for both kinds of Mac on
# macOS. Linux needs Velopack's tool, the same version as on Windows:
#   dotnet tool install -g vpk --version 1.2.161
set -eu
cd "$(dirname "$0")"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
files=target/installer-files
output=target/installer
rm -rf "$files" "$output" target/appimage
mkdir -p "$files" "$output"

case $(uname -s) in
Linux)
    cargo build --locked --release
    name="syscarta-$version-linux-$(uname -m)"
    mkdir "$files/$name"
    cp target/release/syscarta assets/icon/icon.png "$files/$name"
    cp ../LICENSE "$files/$name/LICENSE.txt"
    cp assets/fonts/OFL.txt "$files/$name/Barlow-font-license.txt"
    vpk --skip-updates pack --packId syscarta --packVersion "$version" \
        --packTitle syscarta --packAuthors 'Jose Aniceto' --categories 'System;HardwareSettings' \
        --packDir "$files/$name" --mainExe syscarta --icon assets/icon/icon.png \
        --outputDir target/appimage
    mv target/appimage/syscarta.AppImage "$output/$name.AppImage"
    tar -C "$files" -czf "$output/$name.tar.gz" "$name"
    ;;
Darwin)
    export MACOSX_DEPLOYMENT_TARGET=11.0
    rustup target add aarch64-apple-darwin x86_64-apple-darwin
    cargo build --locked --release --target aarch64-apple-darwin --target x86_64-apple-darwin
    contents="$files/syscarta.app/Contents"
    mkdir -p "$contents/MacOS" "$contents/Resources"
    lipo -create -output "$contents/MacOS/syscarta" \
        target/aarch64-apple-darwin/release/syscarta target/x86_64-apple-darwin/release/syscarta
    sips -s format icns assets/icon/icon.png --out "$contents/Resources/icon.icns"
    cp ../LICENSE "$contents/Resources/LICENSE.txt"
    cp assets/fonts/OFL.txt "$contents/Resources/Barlow-font-license.txt"
    cat > "$contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleExecutable</key><string>syscarta</string>
    <key>CFBundleIconFile</key><string>icon</string>
    <key>CFBundleIdentifier</key><string>io.github.joseanicetoz.syscarta</string>
    <key>CFBundleName</key><string>syscarta</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>$version</string>
    <key>LSMinimumSystemVersion</key><string>$MACOSX_DEPLOYMENT_TARGET</string>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
EOF
    plutil -lint "$contents/Info.plist"
    # No Apple certificate: this only lets the app start on Apple Silicon.
    codesign --force --sign - "$files/syscarta.app"
    codesign --verify --strict "$files/syscarta.app"
    ditto -c -k --keepParent "$files/syscarta.app" "$output/syscarta-$version-macos.zip"
    ;;
*)
    echo "Use package.ps1 on Windows." >&2
    exit 1
    ;;
esac
ls -l "$output"
