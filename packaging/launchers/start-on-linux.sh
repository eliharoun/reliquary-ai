#!/bin/sh
set -eu
PATH=/usr/bin:/bin
export PATH
unset CDPATH ENV BASH_ENV LD_PRELOAD LD_LIBRARY_PATH LD_AUDIT
unset DYLD_INSERT_LIBRARIES DYLD_LIBRARY_PATH DYLD_FRAMEWORK_PATH
unset DYLD_FALLBACK_LIBRARY_PATH DYLD_FALLBACK_FRAMEWORK_PATH
umask 077
[ ! -L "$0" ] || exit 6
case $0 in
  /*) self=$0 ;;
  *) self=$PWD/$0 ;;
esac
drive=${self%/*}
# Check every supplied component before cd -P resolves any aliases.
case $drive in
  /*) part=$drive ;;
  *) exit 6 ;;
esac
while [ -n "$part" ]; do
  [ -d "$part" ] && [ ! -L "$part" ] || exit 6
  part=${part%/*}
done
cd -P -- "$drive" || exit 6
case $(uname -m) in
  x86_64) target=x86_64-unknown-linux-musl ;;
  aarch64) target=aarch64-unknown-linux-musl ;;
  *) exit 6 ;;
esac
base=$PWD/reliquary
[ -d "$base" ] && [ ! -L "$base" ] || exit 6
[ -d "$base/$target" ] && [ ! -L "$base/$target" ] || exit 6
app=$base/$target/reliquary
[ -f "$app" ] && [ -x "$app" ] && [ ! -L "$app" ] || exit 6
root=$PWD
cd /
# Give env a fixed command. It treats paths containing '=' as assignments.
set -- /bin/sh -c 'exec "$@"' sh "$app" open --vault "$root"
if [ -n "${RELIQUARY_HOME-}" ]; then
  set -- "RELIQUARY_HOME=$RELIQUARY_HOME" "$@"
fi
if [ -n "${HOME-}" ]; then
  set -- "HOME=$HOME" "$@"
fi
exec /usr/bin/env -i PATH=/usr/bin:/bin RELIQUARY_OFFLINE=1 "$@"
