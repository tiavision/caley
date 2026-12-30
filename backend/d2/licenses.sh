#!/bin/sh
# Copies the licenses and notices of everything built into caley-d2 to the folder named, for the Docker image: D2's
# (MPL 2.0) and elk-go's (EPL 2.0) ask that whoever gets the program is told them and where its source is.
set -eu
to=$1
mkdir -p "$to/go"
cp "$(go env GOROOT)/LICENSE" "$to/go/LICENSE"
{
  echo "caley-d2, the program that draws Caley's D2 diagrams, is built from these modules, unchanged."
  echo "Their source code is available, under the licenses beside this file, at the addresses given:"
  echo "D2 under the Mozilla Public License 2.0, elk-go (a port of the Eclipse Layout Kernel) under the Eclipse"
  echo "Public License 2.0, the others under MIT, BSD, Apache and similar licenses."
  echo "They come without any warranty, and none of their authors is liable for them, as those licenses say."
  echo
} > "$to/README.txt"
go list -deps -f '{{with .Module}}{{if not .Main}}{{.Path}} {{.Version}} {{.Dir}}{{end}}{{end}}' . | sort -u > "$to/modules"
while read -r path version dir; do
  echo "$path $version: https://proxy.golang.org/$(echo "$path" | sed 's/[A-Z]/!&/g' | tr '[:upper:]' '[:lower:]')/@v/$version.zip" >> "$to/README.txt"
  mkdir -p "$to/$path"
  find "$dir" -maxdepth 1 -type f \( -iname 'LICEN[CS]E*' -o -iname 'COPYING*' -o -iname '*NOTICE*' -o -iname 'PATENTS*' \) \
    -exec cp {} "$to/$path/" \;
  if [ -z "$(ls "$to/$path")" ]; then echo "no license found: $path" >&2; exit 1; fi
done < "$to/modules"
rm "$to/modules"
