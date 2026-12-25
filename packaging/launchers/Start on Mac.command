#!/bin/sh
set -eu
PATH=/usr/bin:/bin
export PATH
unset CDPATH LD_PRELOAD LD_LIBRARY_PATH
[ ! -L "$0" ] || exit 6
case $0 in
  /*) self=$0 ;;
  *) self=$PWD/$0 ;;
esac
cd -P -- "${self%/*}"
case $(uname -m) in
  x86_64) target=x86_64-apple-darwin ;;
  arm64) target=aarch64-apple-darwin ;;
  *) exit 6 ;;
esac
app=$PWD/reliquary/$target/reliquary
[ -x "$app" ] && [ ! -L "$app" ] || exit 6
root=$PWD
cd /
exec "$app" open --vault "$root"
