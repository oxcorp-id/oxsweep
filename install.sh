#!/bin/sh
# oxsweep installer for Linux and macOS.
#   curl -fsSL https://raw.githubusercontent.com/oxcorp-id/oxsweep/main/install.sh | sh
# Env: OXSWEEP_VERSION=v0.1.0 to pin a release, OXSWEEP_INSTALL_DIR to choose the target dir.
set -eu

REPO="oxcorp-id/oxsweep"
BIN="oxsweep"

err() {
    printf 'oxsweep-install: %s\n' "$*" >&2
    exit 1
}

need() {
    command -v "$1" >/dev/null 2>&1 || err "required command not found: $1"
}

need uname
need tar
need mktemp

if command -v curl >/dev/null 2>&1; then
    fetch() { curl -fsSL -H "Accept: application/vnd.github+json" "$1"; }
    download() { curl -fsSL "$1" -o "$2"; }
elif command -v wget >/dev/null 2>&1; then
    fetch() { wget -qO- --header="Accept: application/vnd.github+json" "$1"; }
    download() { wget -qO "$2" "$1"; }
else
    err "curl or wget is required"
fi

os=$(uname -s)
arch=$(uname -m)
case "$os" in
    Linux) os_part="unknown-linux-gnu" ;;
    Darwin) os_part="apple-darwin" ;;
    *) err "unsupported OS: $os (try: cargo install oxsweep)" ;;
esac
case "$arch" in
    x86_64 | amd64) arch_part="x86_64" ;;
    aarch64 | arm64) arch_part="aarch64" ;;
    *) err "unsupported architecture: $arch (try: cargo install oxsweep)" ;;
esac
# An x86_64 shell under Rosetta on Apple silicon should still get the native build.
if [ "$os" = "Darwin" ] && [ "$arch_part" = "x86_64" ] &&
    [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || echo 0)" = "1" ]; then
    arch_part="aarch64"
fi
target="${arch_part}-${os_part}"

tag="${OXSWEEP_VERSION:-}"
if [ -z "$tag" ]; then
    tag=$(fetch "https://api.github.com/repos/$REPO/releases/latest" |
        sed -n 's/.*"tag_name": *"\([^"]*\)".*/\1/p' | head -n 1)
fi
[ -n "$tag" ] || err "could not determine the latest release of $REPO"

archive="$BIN-$target.tar.gz"
base="https://github.com/$REPO/releases/download/$tag"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT INT TERM

printf 'Downloading %s %s for %s\n' "$BIN" "$tag" "$target"
download "$base/$archive" "$tmp/$archive" || err "download failed: $base/$archive"
download "$base/$archive.sha256" "$tmp/$archive.sha256" || err "download failed: $archive.sha256"

expected=$(awk '{print $1}' "$tmp/$archive.sha256")
if command -v sha256sum >/dev/null 2>&1; then
    actual=$(sha256sum "$tmp/$archive" | awk '{print $1}')
elif command -v shasum >/dev/null 2>&1; then
    actual=$(shasum -a 256 "$tmp/$archive" | awk '{print $1}')
else
    err "sha256sum or shasum is required to verify the download"
fi
[ "$expected" = "$actual" ] || err "checksum mismatch for $archive (expected $expected, got $actual)"

tar -xzf "$tmp/$archive" -C "$tmp"
[ -f "$tmp/$BIN" ] || err "archive did not contain $BIN"

if [ -n "${OXSWEEP_INSTALL_DIR:-}" ]; then
    dest="$OXSWEEP_INSTALL_DIR"
elif [ -d /usr/local/bin ] && [ -w /usr/local/bin ]; then
    dest="/usr/local/bin"
else
    dest="$HOME/.local/bin"
fi
mkdir -p "$dest"
mv "$tmp/$BIN" "$dest/$BIN"
chmod +x "$dest/$BIN"

printf 'Installed %s %s to %s\n' "$BIN" "$tag" "$dest/$BIN"
case ":$PATH:" in
    *":$dest:"*) ;;
    *)
        printf '\n%s is not on your PATH. Add this line to your shell profile:\n' "$dest"
        printf '  export PATH="%s:$PATH"\n' "$dest"
        ;;
esac
