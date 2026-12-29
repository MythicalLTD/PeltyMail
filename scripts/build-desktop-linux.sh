#!/usr/bin/env bash
# Builds the Linux desktop app (.deb, .rpm, .AppImage) in Docker, from any computer.
#   ./scripts/build-desktop-linux.sh                 for this computer's processor type
#   PLATFORM=linux/amd64 ./scripts/build-desktop-linux.sh
# Result: dist/desktop/
set -euo pipefail
cd "$(dirname "$0")/.."

[[ -f web/dist/index.html ]] || { echo "Build the web part first: (cd web && pnpm install && pnpm build)"; exit 1; }

platform=${PLATFORM:-}
arch=${platform##*/}
image=peltymail-desktop-build${arch:+-$arch}
opt=(); [[ -n "$platform" ]] && opt=(--platform "$platform")

docker build ${opt[@]+"${opt[@]}"} -t "$image" -f docker/Dockerfile.desktop docker
mkdir -p dist/desktop
docker run --rm ${opt[@]+"${opt[@]}"} \
  -v "$PWD:/src" \
  -v "$image-target:/target" \
  -v "$image-cargo:/root/.cargo/registry" \
  "$image" bash -c '
    set -e
    rm -rf /target/release/bundle
    tauri build --ci --bundles deb,rpm,appimage
    cp /target/release/bundle/{deb/*.deb,rpm/*.rpm,appimage/*.AppImage} /src/dist/desktop/
    chown -R "$(stat -c %u:%g /src)" /src/dist/desktop'
ls -lh dist/desktop
