#!/usr/bin/env bash
# Makes the packages for Linux out of a program that is built already.
# docs/rust-redesign/desktop-packages.md says what a 1.x app expects of them.
#
#   linux.sh <version> <program> <folder with icons> <folder for the packages>
#
# Run it on the oldest system that the packages are for, because it takes three small
# libraries from there. Needs patchelf, squashfs-tools and dpkg-deb.
set -euo pipefail
version=${1:?} program=${2:?} icons=${3:?} out=${4:?}
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
work=$(mktemp -d)
trap 'rm -rf -- "${work:?}"' EXIT
mkdir -p "$out"

fail() { printf '::error::%s\n' "$*" >&2; exit 1; }

# The program that turns the file system behind it into a folder. It needs no FUSE library
# of the system, which new distributions no longer bring. runtime/runtime.json says what is
# in it. Whoever takes another one has to look, and bring that up to date with its texts:
# legal.py refuses a runtime that the list isn't about.
RUNTIME=https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64
RUNTIME_SHA256=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d

# Every system with a 1.x package has these, because that needs GTK.
SYSTEM=' libc.so.6 libm.so.6 libdl.so.2 libpthread.so.0 librt.so.1 libgcc_s.so.1 ld-linux-x86-64.so.2 libfontconfig.so.1 libfreetype.so.6 libxcb.so.1 '
# These two not always. `dpkg -i` fetches nothing, so they come along. The first belongs to
# the second: they have to be from the same build.
OWN=' libxkbcommon.so.0 libxkbcommon-x11.so.0 libxcb-xkb.so.1 '

# Only with calls: the sound of the system, and the GLib that everything else on a desktop has.
# A second copy of them would not talk to the first, so the package asks for the system's. Newer
# systems have some under another name, which stands first.
sound='libasound2t64 | libasound2' glib='libglib2.0-0t64 | libglib2.0-0'
declare -A CALLS=(
  [libasound.so.2]=$sound
  [libpulse.so.0]=libpulse0 [libpulse-simple.so.0]=libpulse0
  [libglib-2.0.so.0]=$glib [libgobject-2.0.so.0]=$glib [libgio-2.0.so.0]=$glib
)

needed() { objdump -p "$1" | awk '$1 == "NEEDED" { print $2 }'; }

# What both packages have in common, below the folder that is /usr in the end.
fill() {
  local usr=$1 name library path size
  install -Dm755 "$program" "$usr/bin/aulora-desktop"
  # The loader fills this in.
  # shellcheck disable=SC2016
  patchelf --set-rpath '$ORIGIN/../lib/aulora' "$usr/bin/aulora-desktop"
  for name in $OWN; do
    path=$(ldconfig -p | awk -v name="$name" '$1 == name && /x86-64/ && !found++ { print $NF }')
    [ -f "$path" ] || fail "this system has no $name"
    install -Dm644 "$(readlink -f "$path")" "$usr/lib/aulora/$name"
    # shellcheck disable=SC2016
    patchelf --set-rpath '$ORIGIN' "$usr/lib/aulora/$name"
  done
  for path in "$usr/bin/aulora-desktop" "$usr"/lib/aulora/*; do
    for library in $(needed "$path"); do
      case "$SYSTEM$OWN ${!CALLS[*]} " in
        *" $library "*) ;;
        *) fail "${path##*/} needs $library, which not every system with 1.x has. Bring it along, or look for it while the app runs" ;;
      esac
    done
  done
  for size in 32x32 64x64 128x128; do
    install -Dm644 "$icons/$size.png" "$usr/share/icons/hicolor/$size/apps/dev.spwnd.aulora.png"
  done
  install -Dm644 "$icons/128x128@2x.png" "$usr/share/icons/hicolor/256x256/apps/dev.spwnd.aulora.png"
  install -Dm644 "$icons/icon.png" "$usr/share/icons/hicolor/512x512/apps/dev.spwnd.aulora.png"
  install -Dm644 "$here/dev.spwnd.aulora.desktop" "$usr/share/applications/dev.spwnd.aulora.desktop"
  python3 -I "$here/legal.py" linux "$usr/share/doc/aulora"
  for name in libxkbcommon0 libxkbcommon-x11-0 libxcb-xkb1; do
    install -Dm644 "/usr/share/doc/$name/copyright" "$usr/share/doc/aulora/$name.txt"
  done
  chmod -R u=rwX,go=rX "$usr"
}

debian() {
  local root=$work/deb library calls
  calls=$(for library in $(needed "$program"); do printf '%s\n' "${CALLS[$library]:-}"; done | sort -u | sed '/^$/d; s/^/, /' | tr -d '\n')
  fill "$root/usr"
  mv "$root/usr/share/doc/aulora/LICENSE" "$root/usr/share/doc/aulora/copyright"
  # What an update needs of an administrator, and the question that the system asks for it. Not in
  # the AppImage, which belongs to the person.
  install -Dm755 "$here/install-update.sh" "$root/usr/lib/aulora/install-update"
  install -Dm644 "$here/update-key" "$root/usr/lib/aulora/update-key"
  install -Dm644 "$here/dev.spwnd.aulora.policy" "$root/usr/share/polkit-1/actions/dev.spwnd.aulora.policy"
  mkdir "$root/DEBIAN"
  # The minus of a preview is a tilde here. Otherwise 2.0.0-rc.1 would be newer than 2.0.0.
  # All that is needed came along with 1.x too. It is `Pre-Depends` because an update is a
  # `dpkg -i`, which fetches nothing: it looks at those before it touches a file, and at
  # `Depends` only when the old app is gone already. The rest makes the app better or is
  # found while it runs: drivers, and what plays sound and films.
  cat > "$root/DEBIAN/control" <<CONTROL
Package: aulora
Version: ${version/-/\~}
Architecture: amd64
Maintainer: Aulora
Installed-Size: $(du -sk "$root/usr" | cut -f1)
Section: net
Priority: optional
Homepage: https://github.com/chark1es/Aulora
Pre-Depends: libc6 (>= 2.35), libgcc-s1, libfontconfig1, libfreetype6, libxcb1, libwayland-client0, xkb-data$calls
Recommends: libvulkan1, mesa-vulkan-drivers, libegl1, xdg-desktop-portal, libgstreamer1.0-0, libgstreamer-plugins-base1.0-0, gstreamer1.0-plugins-base, gstreamer1.0-plugins-good, gstreamer1.0-libav
Description: Secure team chat on your own server
 Aulora is team chat that you host yourself. This is the app for the desktop.
CONTROL
  (cd "$root" && find usr -type f -print0 | sort -z | xargs -0 md5sum) > "$root/DEBIAN/md5sums"
  chmod 644 "$root/DEBIAN/control" "$root/DEBIAN/md5sums"
  # Debian 12 reads xz as well as newer systems do.
  dpkg-deb --root-owner-group -Zxz --build "$root" "$out/Aulora_${version}_amd64.deb"
}

appimage() {
  local root=$work/Aulora.AppDir file=$out/Aulora_${version}_amd64.AppImage
  fill "$root/usr"
  install -m755 "$here/AppRun" "$root/AppRun"
  { cat "$here/dev.spwnd.aulora.desktop"; echo "X-AppImage-Version=$version"; } > "$root/dev.spwnd.aulora.desktop"
  cp "$icons/128x128@2x.png" "$root/dev.spwnd.aulora.png"
  cp "$icons/128x128@2x.png" "$root/.DirIcon"
  chmod 644 "$root"/dev.spwnd.aulora.* "$root/.DirIcon"
  curl -sSfL --retry 5 --retry-all-errors -o "$work/runtime" "$RUNTIME"
  echo "$RUNTIME_SHA256  $work/runtime" | sha256sum -c - > /dev/null || fail 'the runtime of the AppImage is another one'
  python3 -I "$here/legal.py" runtime "$root/usr/share/doc/aulora" "$work/runtime"
  chmod -R u=rwX,go=rX "$root/usr/share/doc/aulora"
  mksquashfs "$root" "$work/files" -root-owned -noappend -no-progress -quiet -comp zstd -Xcompression-level 19
  cat "$work/runtime" "$work/files" > "$file"
  chmod 755 "$file"
}

debian
appimage
ls -l "$out"
