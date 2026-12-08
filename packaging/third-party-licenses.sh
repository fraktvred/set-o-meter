#!/bin/sh
# Writes THIRD-PARTY-LICENSES.txt for a release build: the licence of every crate in the program for this system
# (cargo-about, packaging/about.toml), of the C libraries and fonts compiled into it, and on Linux of the libraries
# Tauri's AppImage carries. Most of these licences ask for their text to travel with every copy. Run from the repo
# root on the system the build is for; needs cargo-about and jq:
#
#   packaging/third-party-licenses.sh <out.txt>
set -eu

out=$1
rule=====================================================================================================
target=$(rustc -vV | sed -n 's/^host: //p')
cargo about generate --locked -c packaging/about.toml --target "$target" packaging/about.hbs -o "$out"

section() { # <title> <file>
  printf '\n%s\n%s\n%s\n\n' "$rule" "$1" "$rule" >> "$out"
  cat "$2" >> "$out"
}
# a crate's folder in the cargo registry, wherever it is on this system (Windows' jq ends its lines in \r)
crate_dir() {
  cargo metadata --format-version 1 --locked | jq -r --arg n "$1" \
    '.packages[] | select(.name == $n) | .manifest_path | sub("Cargo.toml$"; "")' | tr -d '\r'
}

section "SQLCipher, compiled in through libsqlite3-sys" "$(crate_dir libsqlite3-sys)sqlcipher/LICENSE"
section "OpenSSL, compiled in through openssl-src" "$(crate_dir openssl-src)openssl/LICENSE.txt"
section "Inter (font)" src/set_o_meter/ui/fonts/OFL-Inter.txt
section "Geist Mono (font)" src/set_o_meter/ui/fonts/OFL-Geist.txt

if [ "$(uname -s)" = Linux ]; then
  printf '\n%s\nThe AppImage: WebKitGTK, GTK and the libraries they need\n%s\n\n' "$rule" "$rule" >> "$out"
  cat >> "$out" <<'EOF'
The Linux AppImage also carries WebKitGTK, GTK, GLib and the other libraries they need, copied from Ubuntu 22.04.
Most are under the GNU LGPL version 2 or 2.1, whose text follows; each library's own notice is in its Ubuntu package
(/usr/share/doc/<package>/copyright on Ubuntu 22.04) and its source comes from Ubuntu (apt-get source <package>).
They are separate files in the AppImage's usr/lib folder: replace them with your own builds to run the app with them.
The .tar.gz holds none of them: it uses the system's own.
EOF
  section "GNU Lesser General Public License, version 2.1" /usr/share/common-licenses/LGPL-2.1
  section "GNU Library General Public License, version 2" /usr/share/common-licenses/LGPL-2
fi
