#!/bin/sh
set -eu

if [ "$#" -ne 4 ]; then
    echo "Usage: $0 PREVIEW.deb APPIMAGETOOL TYPE2_RUNTIME OUTPUT.AppImage" >&2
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
test "$(dpkg-deb -f "$deb" Package)" = datastudio-candidate

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
appdir="$work/DataStudio.AppDir"
mkdir "$appdir"
dpkg-deb -x "$deb" "$appdir"
test -x "$appdir/usr/bin/datastudio-candidate"
ln -s usr/share/icons/hicolor/scalable/apps/datastudio-candidate.svg "$appdir/datastudio-candidate.svg"
cat > "$appdir/datastudio.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=DataStudio
Comment=Desktop database client
Exec=AppRun
Icon=datastudio-candidate
Categories=Development;Database;
Terminal=false
DESKTOP
cat > "$appdir/AppRun" <<'APPRUN'
#!/bin/sh
set -eu
appdir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd -P)
exec "$appdir/usr/bin/datastudio-candidate" "$@"
APPRUN
chmod +x "$appdir/AppRun"
# Use the supplied runtime so appimagetool needs no download while building.
ARCH=x86_64 APPIMAGE_EXTRACT_AND_RUN=1 "$tool" --runtime-file "$runtime" "$appdir" "$output"
