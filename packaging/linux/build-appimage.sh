#!/bin/sh
set -eu

if [ "$#" -ne 4 ]; then
    echo "Usage: $0 PACKAGE.deb APPIMAGETOOL TYPE2_RUNTIME OUTPUT.AppImage" >&2
    exit 2
fi

deb=$1
tool=$2
runtime=$3
output=$4
case "$output" in
    *.AppImage) ;;
    *) echo "Use an .AppImage output filename." >&2; exit 2 ;;
esac
test ! -e "$output"
test "$(dpkg-deb -f "$deb" Architecture)" = amd64
package=$(dpkg-deb -f "$deb" Package)
case "$package" in datastudio|datastudio-candidate) ;; *) exit 1 ;; esac

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
appdir="$work/DataStudio.AppDir"
mkdir "$appdir"
dpkg-deb -x "$deb" "$appdir"
test -x "$appdir/usr/bin/$package"
ln -s "usr/share/icons/hicolor/scalable/apps/$package.svg" "$appdir/$package.svg"
cat > "$appdir/datastudio.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=DataStudio
Comment=Desktop database client
Exec=AppRun
Icon=$package
Categories=Development;Database;
Terminal=false
DESKTOP
ln -s "usr/bin/$package" "$appdir/AppRun"
# Use the supplied runtime so appimagetool needs no download while building.
ARCH=x86_64 APPIMAGE_EXTRACT_AND_RUN=1 "$tool" --runtime-file "$runtime" "$appdir" "$output"
