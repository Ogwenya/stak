#!/bin/sh
# Installs stak from a GitHub release. Run with --help for the options.
#
# Everything is in functions called from the last line, so a download that is
# cut short runs nothing.
set -eu

REPO="Ogwenya/stak"
RAW_URL="https://raw.githubusercontent.com/$REPO/main"
SCRIPT_URL="$RAW_URL/install.sh"

usage() {
    cat <<EOF
Installs stak on macOS, Linux and, from Git Bash, Windows.

Latest version:
  curl -fsSL $SCRIPT_URL | sh

A specific version:
  curl -fsSL $SCRIPT_URL | sh -s -- v0.1.0

Somewhere other than /usr/local/bin (%LOCALAPPDATA%\\Programs\\stak on Windows):
  curl -fsSL $SCRIPT_URL | STAK_INSTALL="\$HOME/.local/bin" sh
EOF
}

fail() {
    echo "Error: $*" >&2
    exit 1
}

detect_target() {
    os=$(uname -s)
    arch=$(uname -m)

    # A shell running under Rosetta reports x86_64 on Apple silicon.
    if [ "$os" = Darwin ] && [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || true)" = 1 ]; then
        arch=arm64
    fi

    case "$arch" in
        x86_64 | amd64) arch=x86_64 ;;
        arm64 | aarch64) arch=aarch64 ;;
        *) fail "there is no stak build for $arch" ;;
    esac

    case "$os" in
        Darwin) echo "$arch-apple-darwin" ;;
        Linux) echo "$arch-unknown-linux-musl" ;;
        *) fail "there is no stak build for $os" ;;
    esac
}

# Git Bash, MSYS2 and Cygwin: hand over to the PowerShell installer, so that
# Windows has one install folder and the PATH works outside this shell too.
install_on_windows() {
    command -v powershell.exe >/dev/null 2>&1 || fail "powershell.exe is needed to install stak on Windows"

    export STAK_VERSION="$1"
    if [ -n "${STAK_INSTALL:-}" ]; then
        STAK_INSTALL=$(cygpath -aw "$STAK_INSTALL")
        export STAK_INSTALL
    fi

    # The MSYS variables stop the shell rewriting the command as if it were a
    # path. PSModulePath, if inherited from PowerShell 7, breaks this older one.
    # stdin is this script when it is piped to sh, so keep PowerShell off it.
    env -u PSModulePath MSYS_NO_PATHCONV=1 MSYS2_ARG_CONV_EXCL='*' \
        powershell.exe -NoProfile -Command \
        "\$ErrorActionPreference = 'Stop'; irm $RAW_URL/install.ps1 | iex" </dev/null ||
        fail "could not install stak"
    echo "Open a new terminal to run stak."
}

sha256_of() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | cut -d ' ' -f 1
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" | cut -d ' ' -f 1
    else
        fail "sha256sum or shasum is needed to verify the download"
    fi
}

main() {
    version="${1:-latest}"
    case "$version" in
        -h | --help) usage; return ;;
        -*) usage >&2; exit 1 ;;
        latest | v*) ;;
        *) version="v$version" ;;
    esac

    case "$(uname -s)" in
        MINGW* | MSYS* | CYGWIN*) install_on_windows "$version"; return ;;
    esac

    for tool in curl tar; do
        command -v "$tool" >/dev/null 2>&1 || fail "$tool is needed to install stak"
    done

    target=$(detect_target)
    archive="stak-$target.tar.gz"
    if [ "$version" = latest ]; then
        url="https://github.com/$REPO/releases/latest/download/$archive"
    else
        url="https://github.com/$REPO/releases/download/$version/$archive"
    fi

    tmp=$(mktemp -d)
    trap 'rm -rf "$tmp"' EXIT
    trap 'exit 1' HUP INT TERM

    echo "Downloading stak ($version, $target)..."
    curl -fsSL -o "$tmp/$archive" "$url" || fail "could not download $url"
    curl -fsSL -o "$tmp/$archive.sha256" "$url.sha256" || fail "could not download $url.sha256"

    expected=$(cut -d ' ' -f 1 "$tmp/$archive.sha256")
    actual=$(sha256_of "$tmp/$archive")
    if [ -z "$expected" ] || [ "$expected" != "$actual" ]; then
        fail "checksum mismatch for $archive (expected $expected, got $actual)"
    fi

    tar -xzf "$tmp/$archive" -C "$tmp" stak || fail "could not extract $archive"

    dir="${STAK_INSTALL:-/usr/local/bin}"
    sudo=""
    if ! mkdir -p "$dir" 2>/dev/null || [ ! -w "$dir" ]; then
        command -v sudo >/dev/null 2>&1 ||
            fail "$dir isn't writable. Set STAK_INSTALL to a folder that is"
        echo "$dir needs administrator access, so sudo may ask for your password."
        sudo=sudo
    fi

    # Copy next to the old binary, then rename over it, so an upgrade never
    # leaves a half-written stak or disturbs one that is running.
    $sudo mkdir -p "$dir" &&
        $sudo install -m 755 "$tmp/stak" "$dir/.stak.new" &&
        $sudo mv -f "$dir/.stak.new" "$dir/stak" ||
        fail "could not install to $dir"

    echo "Installed stak to $dir/stak"

    found=$(command -v stak || true)
    if [ -z "$found" ]; then
        echo "$dir isn't on your PATH. Add it to run stak by name."
    elif [ "$found" != "$dir/stak" ]; then
        echo "Note: 'stak' currently runs $found, which comes first on your PATH."
    fi
    command -v git >/dev/null 2>&1 || echo "stak needs git 2.30 or newer, which isn't installed."
}

main "$@"
