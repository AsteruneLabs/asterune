#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
target="$root/target"
recreate=0
for arg in "$@"; do
  case "$arg" in
    --recreate) recreate=1 ;;
    -h | --help)
      sed -n '2,13p' "$0" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *)
      echo "unknown option $arg (see --help)" >&2
      exit 2
      ;;
  esac
done

if [ "$(uname -s)" = Linux ] && ! command -v mold > /dev/null; then
  echo "mold is not installed: Linux builds link with it (.cargo/config.toml)." >&2
  echo "Install it: sudo dnf install mold   or   sudo apt install mold" >&2
  exit 1
fi

fstype="$(stat -f -c %T "$root")"
if [ "$fstype" != btrfs ]; then
  echo "target/ is on $fstype: nothing to change."
  exit 0
fi

nocow() { lsattr -d "$1" 2> /dev/null | cut -d' ' -f1 | grep -q C; }

if [ -d "$target" ] && nocow "$target"; then
  echo "target/ is already no-copy-on-write."
  exit 0
fi

if [ -d "$target" ]; then
  if [ "$recreate" -ne 1 ]; then
    echo "target/ exists and is copy-on-write. Rerun with --recreate to move it to"
    echo "target.old and start a fresh no-copy-on-write target/ (the next build is cold)."
    exit 0
  fi
  if [ -e "$root/target.old" ]; then
    echo "target.old already exists: delete or rename it first." >&2
    exit 1
  fi
  mv "$target" "$root/target.old"
  echo "moved the old target/ to target.old"
fi

mkdir "$target"
chattr +C "$target"
[ -f "$root/target.old/CACHEDIR.TAG" ] && cp "$root/target.old/CACHEDIR.TAG" "$target/"
echo "target/ is now no-copy-on-write."
