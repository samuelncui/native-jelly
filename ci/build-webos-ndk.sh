#!/usr/bin/env bash
# Build the pinned webosbrew native-toolchain from source on a Linux x86_64 host and install it
# into $1 (the Makefile's WEBOS_SDK). `make setup-env` calls this on linux-x86_64 only: webosbrew
# publishes darwin-arm64, darwin-x86_64 and linux-aarch64 assets for webos-d7ed7ee.6 and none for
# this host, but its own CMake flow builds one. Expect ~35 min with 4 jobs and ~8 GB of scratch
# space next to the SDK (deleted on success); the installed SDK is ~700 MB.
#
# Inputs from the Makefile (the one place the toolchain is pinned):
#   NDK_SRC_COMMIT     webosbrew/native-toolchain commit (the NDK_REL tag)
#   NDK_BR_COMMIT      openlgtv/buildroot-nc4 commit that toolchain's CMake fetches by tag
#   NDK_TARGET_DIGEST  ci/ndk-target-manifest.py digest of the finished SDK
# Optional: NDK_JOBS (default nproc), NDK_BUILD_DIR (scratch, default <sdk parent>/ndk-build),
#   GNU_MIRROR / GCC_MIRROR (download hosts; every file is checked against the sha256 below).
#
# What keeps the result equal to the linux-aarch64 asset CI uses, on the target side:
# - The 16 downloads are verified against pinned sha256 before CMake sees them, and CMake reads
#   them from a local file:// mirror, so nothing it builds comes from an unchecked URL. Two URLs
#   in webosbrew's CMake are not behind its mirror variables (pkgconf, and wayland over plain
#   http); they are rewritten to the local mirror too.
# - gettext (msgfmt) must be installed: libstdc++'s configure enables NLS only when the BUILD host
#   has msgfmt, and the published asset was built with it.
# - Target libraries are compiled with -fdebug-prefix-map onto the workspace path the published
#   asset was built in, so their debug info does not depend on where this script runs.
# - The finished SDK's target side is hashed and compared with NDK_TARGET_DIGEST; a mismatch moves
#   the SDK aside and fails. Against the linux-aarch64 asset the only differing target files are
#   libstdc++.a and libstdc++.so (stack-slot order in floating_{to,from}_chars: the cross GCC's
#   codegen depends on its build host); nothing native-jelly ships links libstdc++.
# - One source fix: webosbrew's toolchain/CMakeLists.txt defines BR_SYSROOT as "%s/...", so the
#   toolchain wrapper's snprintf reads a vararg it never passed and the wrapper (bin/*-gcc)
#   segfaults on x86_64. The define is corrected to the relative path the wrapper expects.
set -euo pipefail

SDK=$(realpath -m "${1:?usage: build-webos-ndk.sh <sdk-dir>}")
: "${NDK_SRC_COMMIT:?}" "${NDK_BR_COMMIT:?}" "${NDK_TARGET_DIGEST:?}"
HERE=$(cd "$(dirname "$0")" && pwd)
GNU_MIRROR=${GNU_MIRROR:-https://ftp.gnu.org/gnu}
GCC_MIRROR=${GCC_MIRROR:-https://mirrors.kernel.org/sourceware/gcc}  # gcc.gnu.org is slow
# Workspace of the published linux-aarch64 build (DW_AT_comp_dir in its libgcc.a).
CI_WS=/var/lib/actions-runner/native-toolchain/native-toolchain

# <local mirror path> <sha256> <upstream URL>. Provenance of each pin: buildroot-nc4's own .hash
# files (autoconf*, automake, gawk, gperf, libtool, m4, pkgconf, wayland), gcc.gnu.org's
# sha512.sum (gcc), gcc-12.2.0's contrib/prerequisites.sha512 (gmp, mpfr, mpc, isl), the GNU
# signature (binutils), and the openlgtv release asset of webos-d7ed7ee (sysroot).
SOURCES="
gnu/autoconf-archive/autoconf-archive-2021.02.19.tar.xz e8a6eb9d28ddcba8ffef3fa211653239e9bf239aba6a01a6b7cfc7ceaec69cbd $GNU_MIRROR/autoconf-archive/autoconf-archive-2021.02.19.tar.xz
gnu/autoconf/autoconf-2.71.tar.xz f14c83cfebcc9427f2c3cea7258bd90df972d92eb26752da4ddad81c87a0faa4 $GNU_MIRROR/autoconf/autoconf-2.71.tar.xz
gnu/automake/automake-1.16.5.tar.xz f01d58cd6d9d77fbdca9eb4bbd5ead1988228fdb73d6f7a201f5f8d6b118b469 $GNU_MIRROR/automake/automake-1.16.5.tar.xz
gnu/binutils/binutils-2.38.tar.bz2 070ec71cf077a6a58e0b959f05a09a35015378c2d8a51e90f3aeabfe30590ef8 $GNU_MIRROR/binutils/binutils-2.38.tar.bz2
gnu/gawk/gawk-5.2.0.tar.xz e4ddbad1c2ef10e8e815ca80208d0162d4c983e6cca16f925e8418632d639018 $GNU_MIRROR/gawk/gawk-5.2.0.tar.xz
gnu/gperf/gperf-3.1.tar.gz 588546b945bba4b70b6a3a616e80b4ab466e3f33024a352fc2198112cdbb3ae2 $GNU_MIRROR/gperf/gperf-3.1.tar.gz
gnu/libtool/libtool-2.4.6.tar.xz 7c87a8c2c8c0fc9cd5019e402bed4292462d00a718a7cd5f11218153bf28b26f $GNU_MIRROR/libtool/libtool-2.4.6.tar.xz
gnu/m4/m4-1.4.19.tar.xz 63aede5c6d33b6d9b13511cd0be2cac046f2e70fd0a07aa9573a04a82783af96 $GNU_MIRROR/m4/m4-1.4.19.tar.xz
gcc/releases/gcc-12.2.0/gcc-12.2.0.tar.xz e549cf9cf3594a00e27b6589d4322d70e0720cdd213f39beb4181e06926230ff $GCC_MIRROR/releases/gcc-12.2.0/gcc-12.2.0.tar.xz
gcc/infrastructure/gmp-6.2.1.tar.bz2 eae9326beb4158c386e39a356818031bd28f3124cf915f8c5b1dc4c7a36b4d7c $GCC_MIRROR/infrastructure/gmp-6.2.1.tar.bz2
gcc/infrastructure/isl-0.24.tar.bz2 fcf78dd9656c10eb8cf9fbd5f59a0b6b01386205fe1934b3b287a0a1898145c0 $GCC_MIRROR/infrastructure/isl-0.24.tar.bz2
gcc/infrastructure/mpc-1.2.1.tar.gz 17503d2c395dfcf106b622dc142683c1199431d095367c6aacba6eec30340459 $GCC_MIRROR/infrastructure/mpc-1.2.1.tar.gz
gcc/infrastructure/mpfr-4.1.0.tar.bz2 feced2d430dd5a97805fa289fed3fc8ff2b094c02d05287fd6133e7f1f0ec926 $GCC_MIRROR/infrastructure/mpfr-4.1.0.tar.bz2
pkgconf/pkgconf-1.6.3.tar.xz 61f0b31b0d5ea0e862b454a80c170f57bad47879c0c42bd8de89200ff62ea210 https://distfiles.dereferenced.org/pkgconf/pkgconf-1.6.3.tar.xz
wayland/wayland-1.15.0.tar.xz eb3fbebb8559d56a80ad3753ec3db800f587329067962dbf65e14488b4b7aeb0 https://wayland.freedesktop.org/releases/wayland-1.15.0.tar.xz
openlgtv/webos-d7ed7ee/arm-webos-linux-gnueabi_sdk-buildroot.tar.gz 32816626e99fb34922a49d0c639f7c8a30356fffb222372d4823027f1382f640 https://github.com/openlgtv/buildroot-nc4/releases/download/webos-d7ed7ee/arm-webos-linux-gnueabi_sdk-buildroot.tar.gz
"

die() { echo "build-webos-ndk: $*" >&2; exit 1; }

check_digest() {  # <sdk> <manifest out>: succeeds when the SDK's target side matches the pin
  python3 "$HERE/ndk-target-manifest.py" "$1" > "$2" && [ "$(tail -n1 "$2")" = "DIGEST $NDK_TARGET_DIGEST" ]
}

[ "$(uname -s)-$(uname -m)" = Linux-x86_64 ] || die "this script is for Linux x86_64 hosts"
if [ -x "$SDK/bin/arm-webos-linux-gnueabi-gcc" ]; then
  check_digest "$SDK" "$(dirname "$SDK")/ndk-target-manifest.txt" \
    && { echo "NDK already built at $SDK (target digest matches)"; exit 0; }
  die "$SDK exists but its target digest is not $NDK_TARGET_DIGEST; move it away and re-run"
fi

# Host requirements, all reported at once. Debian/Ubuntu package names in the message.
missing=
for c in gcc g++ make cmake git patch bzip2 xz msgfmt pkg-config python3 curl tar; do
  command -v $c >/dev/null 2>&1 || missing="$missing $c"
done
command -v cmake >/dev/null 2>&1 && ! printf '%s\n' 3.24 "$(cmake --version | sed -n '1s/.* //p')" \
  | sort -V -C && missing="$missing cmake>=3.24"
echo '#include <expat.h>' | gcc -E - >/dev/null 2>&1 || missing="$missing expat.h"
pkg-config --exists libxml-2.0 2>/dev/null || missing="$missing libxml-2.0"
locale -a 2>/dev/null | grep -qix 'en_US.utf-\?8' || missing="$missing en_US.UTF-8-locale"
[ -z "$missing" ] || die "missing host requirements:$missing
  Debian/Ubuntu: apt-get install gcc g++ make cmake git patch bzip2 xz-utils gettext pkg-config \\
    libexpat1-dev libxml2-dev python3 curl locales, and generate the en_US.UTF-8 locale"

mkdir -p "$(dirname "$SDK")"
WORK=$(mkdir -p "${NDK_BUILD_DIR:-$(dirname "$SDK")/ndk-build}" && cd "${NDK_BUILD_DIR:-$(dirname "$SDK")/ndk-build}" && pwd)
[ -z "$(ls -A "$WORK")" ] || die "scratch dir $WORK is not empty (a failed run's logs?); remove it first"
free_kb=$(df -Pk "$WORK" | awk 'NR==2{print $4}')
[ "$free_kb" -ge $((9 * 1024 * 1024)) ] || die "need ~9 GB free under $WORK"
echo "build-webos-ndk: scratch dir $WORK (kept on failure, for the logs under src/build)"

M=$WORK/mirror
echo "$SOURCES" | while read -r rel sum url; do
  [ -n "$rel" ] || continue
  mkdir -p "$M/$(dirname "$rel")"
  curl -fL --retry 3 --retry-all-errors -sS -o "$M/$rel" "$url"
  echo "$sum  $M/$rel" | sha256sum -c --quiet - || die "sha256 mismatch: $url"
done

fetch() {  # <dir> <repo URL> <commit>
  git init -q "$1" && git -C "$1" fetch -q --depth 1 "$2" "$3" && git -C "$1" checkout -q FETCH_HEAD
  [ "$(git -C "$1" rev-parse HEAD)" = "$3" ] || die "$2 did not check out $3"
}
fetch "$WORK/src" https://github.com/webosbrew/native-toolchain.git "$NDK_SRC_COMMIT"
fetch "$WORK/buildroot-nc4" https://github.com/openlgtv/buildroot-nc4.git "$NDK_BR_COMMIT"

cd "$WORK/src"
sed -i 's|BR_SYSROOT="%s/arm-webos-linux-gnueabi/sysroot"|BR_SYSROOT="arm-webos-linux-gnueabi/sysroot"|' toolchain/CMakeLists.txt
sed -i "s|https://distfiles.dereferenced.org/pkgconf|file://$M/pkgconf|" package/pkgconf/CMakeLists.txt
sed -i "s|http://wayland.freedesktop.org/releases|file://$M/wayland|" package/wayland/CMakeLists.txt
grep -q 'BR_SYSROOT="arm-webos-linux-gnueabi/sysroot"' toolchain/CMakeLists.txt || die "BR_SYSROOT fix did not apply"
! grep -rn 'URL *"http' package sysroot || die "a download URL is not behind the local mirror"

export LANG=en_US.UTF-8 CC=${CC:-gcc} CXX=${CXX:-g++}
export CFLAGS_FOR_TARGET="-g -O2 -fdebug-prefix-map=$WORK/src=$CI_WS"
export CXXFLAGS_FOR_TARGET="$CFLAGS_FOR_TARGET"
export CMAKE_BUILD_PARALLEL_LEVEL=${NDK_JOBS:-$(nproc)}
cmake -B build -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$SDK" -DCMAKE_INSTALL_MESSAGE=NEVER \
  -DGNU_MIRROR="file://$M/gnu" -DGCC_MIRROR="file://$M/gcc" -DBUILDROOT_DOWNLOADS="file://$M/openlgtv" \
  -DFETCHCONTENT_SOURCE_DIR_BUILDROOT-NC4="$WORK/buildroot-nc4" -DFETCHCONTENT_FULLY_DISCONNECTED=ON
cmake --build build
cmake --install build  # also runs the SDK's relocate-sdk.sh at $SDK

if ! check_digest "$SDK" "$WORK/ndk-target-manifest.txt"; then
  mv "$SDK" "$SDK.rejected"
  die "target digest $(tail -n1 "$WORK/ndk-target-manifest.txt") is not $NDK_TARGET_DIGEST;
  SDK moved to $SDK.rejected, manifest in $WORK/ndk-target-manifest.txt"
fi
cd / && rm -rf "$WORK"
echo "build-webos-ndk: target digest matches; NDK installed at $SDK"
