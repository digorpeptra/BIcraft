#!/bin/sh
# Installs BIcraft for the current user on macOS.
#
#   ./install.sh [PREFIX]
#
# Copies BIcraft.app to ~/Applications, where Launchpad and Spotlight find it, and this folder's bin/ and
# share/ under ~/.local: the CLI and MCP server bin/bicraft-cli, the documentation and the Power BI
# visuals. bin/bicraft is a link to the application's program. With a PREFIX, everything goes under it,
# the application in PREFIX/Applications. It does not change PATH, shell profiles, Gatekeeper settings or
# any MCP client configuration: it prints what to do instead.
set -eu

if [ $# -gt 0 ]; then
    prefix=$1
    apps=$1/Applications
else
    prefix=$HOME/.local
    apps=$HOME/Applications
fi
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
for f in BIcraft.app/Contents/MacOS/bicraft bin/bicraft-cli share/doc/bicraft/README.md; do
    if [ ! -f "$here/$f" ]; then
        echo "install.sh: $f not found next to install.sh ($here)" >&2
        exit 1
    fi
done
mkdir -p "$prefix/bin" "$apps"
prefix=$(CDPATH= cd -- "$prefix" && pwd)
apps=$(CDPATH= cd -- "$apps" && pwd)

# Copy then rename, so a running program (an MCP server, the app) is replaced safely.
new=$apps/.BIcraft.app.new.$$
old=$apps/.BIcraft.app.old.$$
cp -R "$here/BIcraft.app" "$new"
if [ -e "$apps/BIcraft.app" ]; then
    mv "$apps/BIcraft.app" "$old"
fi
mv "$new" "$apps/BIcraft.app"
rm -rf "$old"
ln -s "$apps/BIcraft.app/Contents/MacOS/bicraft" "$prefix/bin/.bicraft.tmp.$$"
mv -f "$prefix/bin/.bicraft.tmp.$$" "$prefix/bin/bicraft"
cp "$here/bin/bicraft-cli" "$prefix/bin/.bicraft-cli.tmp.$$"
chmod 755 "$prefix/bin/.bicraft-cli.tmp.$$"
mv -f "$prefix/bin/.bicraft-cli.tmp.$$" "$prefix/bin/bicraft-cli"

# share/: every file at the same place under PREFIX/share.
(cd "$here/share" && find . -type f) | while IFS= read -r f; do
    f=${f#./}
    mkdir -p "$prefix/share/$(dirname -- "$f")"
    cp "$here/share/$f" "$prefix/share/$f"
    chmod 644 "$prefix/share/$f"
done

echo "Installed $("$prefix/bin/bicraft-cli" --version)"
echo "  -> $apps/BIcraft.app  (the desktop app)"
echo "  -> $prefix/bin/bicraft      (the same, from a terminal)"
echo "  -> $prefix/bin/bicraft-cli  (the CLI and MCP server)"
echo "  -> $prefix/share/doc/bicraft, $prefix/share/bicraft/visuals"

case ":${PATH:-}:" in
    *":$prefix/bin:"*) ;;
    *)
        echo
        echo "$prefix/bin is not on PATH. Add this line to your shell profile (~/.zprofile):"
        echo "  export PATH=\"$prefix/bin:\$PATH\""
        ;;
esac
echo
echo 'MCP clients: run `bicraft-cli setup --dry-run` to see the registration plan, then'
echo '`bicraft-cli setup --client claude_code --yes` (or another client); see share/doc/bicraft/mcp.md.'
