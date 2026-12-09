#!/usr/bin/env sh
# PeltyMail installer for Linux and macOS.
#
#   curl -fsSL https://raw.githubusercontent.com/mythicalltd/peltymail/main/scripts/install.sh | sh
#   curl -fsSL …/install.sh | sh -s -- --nightly --service
#
# Options:
#   --nightly          install the nightly build instead of the latest stable release
#   --version vX.Y.Z   install a specific release
#   --dir PATH         install folder (default: /opt/peltymail as root, else ~/.local/share/peltymail)
#   --service          (Linux, root) install + start a systemd service "peltymail"
#   --package          (Linux, root) install the system package instead: apt repo
#                      (apt.mythicalsystems.org) on Debian/Ubuntu, .rpm via dnf/zypper elsewhere.
#                      Package names: peltymail (stable), peltymail-dev (nightly)
#
# Re-running updates an existing install in place; .env and data/ are kept.
set -eu

REPO=${PELTYMAIL_REPO:-mythicalltd/peltymail}
TAG=""
CHANNEL=stable
SERVICE=0
PACKAGE=0
if [ "$(id -u)" = 0 ]; then DIR=/opt/peltymail; else DIR="$HOME/.local/share/peltymail"; fi

while [ $# -gt 0 ]; do
  case "$1" in
    --nightly) CHANNEL=nightly; TAG=nightly ;;
    --version) TAG="$2"; shift ;;
    --dir) DIR="$2"; shift ;;
    --service) SERVICE=1 ;;
    --package) PACKAGE=1 ;;
    -h|--help) echo "usage: install.sh [--nightly|--version vX.Y.Z] [--dir PATH] [--service] [--package]"; exit 0 ;;
    *) echo "unknown option: $1" >&2; exit 1 ;;
  esac
  shift
done

say() { printf '\033[1;35m==>\033[0m %s\n' "$*"; }
die() { printf '\033[1;31merror:\033[0m %s\n' "$*" >&2; exit 1; }
need() { command -v "$1" >/dev/null 2>&1 || die "$1 is required"; }
need curl
need tar

# GitHub API: require User-Agent; use token when present (Actions rate limits / private mirrors).
gh_curl() {
  _ua="PeltyMail-install/1 (+https://github.com/${REPO})"
  _tok="${GITHUB_TOKEN:-${GH_TOKEN:-}}"
  if [ -n "$_tok" ]; then
    curl -fsSL -H "User-Agent: $_ua" -H 'Accept: application/vnd.github+json' -H "Authorization: Bearer $_tok" "$@"
  else
    curl -fsSL -H "User-Agent: $_ua" -H 'Accept: application/vnd.github+json' "$@"
  fi
}

case "$(uname -s)" in
  Linux) os=unknown-linux-gnu ;;
  Darwin) os=apple-darwin ;;
  *) die "unsupported OS $(uname -s); on Windows use install.ps1" ;;
esac
case "$(uname -m)" in
  x86_64|amd64) arch=x86_64 ;;
  aarch64|arm64) arch=aarch64 ;;
  armv7l|armv7|armhf) arch=armv7; os=unknown-linux-gnueabihf ;;
  i386|i686) arch=i686 ;;
  *) die "unsupported CPU $(uname -m)" ;;
esac
# Apple Silicon running a Rosetta shell: prefer the native build.
if [ "$os" = apple-darwin ] && [ "$(sysctl -n hw.optional.arm64 2>/dev/null || echo 0)" = 1 ]; then arch=aarch64; fi
target="$arch-$os"

# ---- system package mode --------------------------------------------------
if [ "$PACKAGE" = 1 ]; then
  [ "$(uname -s)" = Linux ] || die "--package is for Linux"
  [ "$(id -u)" = 0 ] || die "--package needs root (sudo)"
  pkg=peltymail
  [ "$CHANNEL" = nightly ] && pkg=peltymail-dev
  if command -v apt-get >/dev/null 2>&1; then
    say "Adding the MythicalSystems apt repository"
    apt-get update -qq
    apt-get install -y -qq ca-certificates curl gnupg >/dev/null
    install -d -m 0755 /etc/apt/keyrings
    curl -fsSL https://apt.mythicalsystems.org/repository/keys/public.gpg | gpg --dearmor --yes -o /etc/apt/keyrings/mythicalsystems.gpg
    chmod a+r /etc/apt/keyrings/mythicalsystems.gpg
    echo "deb [arch=$(dpkg --print-architecture) signed-by=/etc/apt/keyrings/mythicalsystems.gpg] https://apt.mythicalsystems.org/repository/MythicalSystems/ stable main" \
      > /etc/apt/sources.list.d/mythicalsystems.list
    apt-get update -qq
    say "Installing $pkg"
    apt-get install -y "$pkg"
  else
    case "$arch" in x86_64) rarch=x86_64 ;; aarch64) rarch=aarch64 ;; armv7) rarch=armv7hl ;; i686) rarch=i386 ;; esac
    [ -n "$TAG" ] || TAG=$(gh_curl "https://api.github.com/repos/$REPO/releases/latest" | grep -o '"tag_name": *"[^"]*"' | sed 's/.*"\([^"]*\)"$/\1/')
    url=$(gh_curl "https://api.github.com/repos/$REPO/releases/tags/$TAG" | grep -o '"browser_download_url": *"[^"]*"' \
      | sed 's/.*"\(http[^"]*\)"/\1/' | grep "/$pkg-[0-9][^/]*\.$rarch\.rpm\$" | head -n1)
    [ -n "$url" ] || die "no $pkg .rpm for $rarch in release $TAG"
    tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
    say "Downloading $(basename "$url")"
    curl -fL --progress-bar -o "$tmp/$pkg.rpm" "$url"
    if command -v dnf >/dev/null 2>&1; then dnf install -y "$tmp/$pkg.rpm"
    elif command -v zypper >/dev/null 2>&1; then zypper --non-interactive install --allow-unsigned-rpm "$tmp/$pkg.rpm"
    elif command -v yum >/dev/null 2>&1; then yum install -y "$tmp/$pkg.rpm"
    else die "no apt, dnf, zypper or yum found; use the plain install (without --package)"; fi
  fi
  say "Done. Config: /etc/peltymail/peltymail.env · logs: journalctl -u peltymail -f"
  exit 0
fi

if [ -n "$TAG" ]; then api="https://api.github.com/repos/$REPO/releases/tags/$TAG"; else api="https://api.github.com/repos/$REPO/releases/latest"; fi
say "Looking up the ${TAG:-latest} release of $REPO for $target"
json=$(gh_curl "$api") || die "release not found"
urls=$(printf '%s' "$json" | grep -o '"browser_download_url": *"[^"]*"' | sed 's/.*"\(http[^"]*\)"/\1/')
asset=$(printf '%s\n' "$urls" | grep -- "-$target.tar.gz\$" | head -n1)
sums=$(printf '%s\n' "$urls" | grep 'SHA256SUMS.txt$' | head -n1)
[ -n "$asset" ] || die "this release has no build for $target"

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
name=$(basename "$asset")
say "Downloading $name"
curl -fL --progress-bar -o "$tmp/$name" "$asset"
if [ -n "$sums" ]; then
  curl -fsSL -o "$tmp/SHA256SUMS.txt" "$sums"
  expected=$(grep " \*\{0,1\}$name\$" "$tmp/SHA256SUMS.txt" | cut -d' ' -f1)
  if command -v sha256sum >/dev/null; then actual=$(sha256sum "$tmp/$name" | cut -d' ' -f1); else actual=$(shasum -a 256 "$tmp/$name" | cut -d' ' -f1); fi
  [ "$expected" = "$actual" ] || die "checksum mismatch for $name"
  say "Checksum OK"
fi

tar xzf "$tmp/$name" -C "$tmp"
src="$tmp/${name%.tar.gz}"
mkdir -p "$DIR"
if [ -f "$DIR/peltymail" ]; then
  say "Updating existing install in $DIR (keeping .env and data/)"
  cp "$DIR/peltymail" "$DIR/peltymail.bak"
  rm -rf "$DIR/web.bak"; [ -d "$DIR/web" ] && mv "$DIR/web" "$DIR/web.bak"
fi
cp "$src/peltymail" "$DIR/peltymail.new" && chmod 755 "$DIR/peltymail.new" && mv -f "$DIR/peltymail.new" "$DIR/peltymail"
cp -R "$src/web" "$DIR/web"
cp "$src/.env.example" "$src/LICENSE" "$src/README.md" "$DIR/"
if [ ! -f "$DIR/.env" ]; then
  cp "$DIR/.env.example" "$DIR/.env"
  printf '\nPELTYMAIL_UPDATE_CHANNEL=%s\n' "$CHANNEL" >> "$DIR/.env"
fi
"$DIR/peltymail" --version

if [ "$SERVICE" = 1 ]; then
  [ "$(uname -s)" = Linux ] && command -v systemctl >/dev/null || die "--service needs Linux with systemd"
  [ "$(id -u)" = 0 ] || die "--service needs root"
  id peltymail >/dev/null 2>&1 || useradd --system --home-dir "$DIR" --shell /usr/sbin/nologin peltymail
  chown -R peltymail: "$DIR"
  cat > /etc/systemd/system/peltymail.service <<EOF
[Unit]
Description=PeltyMail
After=network-online.target
Wants=network-online.target

[Service]
User=peltymail
WorkingDirectory=$DIR
ExecStart=$DIR/peltymail
# Self-updates restart in place; this also covers crashes.
Restart=always
RestartSec=3
NoNewPrivileges=true
PrivateTmp=true

[Install]
WantedBy=multi-user.target
EOF
  systemctl daemon-reload
  systemctl enable --now peltymail
  systemctl restart peltymail
  say "Service started: systemctl status peltymail · logs: journalctl -u peltymail -f"
fi

say "Installed to $DIR"
echo "    1. Edit $DIR/.env (at least PELTYMAIL_PUBLIC_URL)"
[ "$SERVICE" = 1 ] || echo "    2. Start: cd $DIR && ./peltymail"
echo "    Updates: Settings → Server → Updates, or $DIR/peltymail update"
