#!/usr/bin/env bash
# Rebuild flecs_ecs_sys/src/flecs.{c,h} from a pristine Flecs release plus the
# fork's patch series (flecs_ecs_sys/patches/*.patch, applied in order).
#
#   scripts/update-flecs.sh            rebuild from the pinned FLECS_VERSION
#   scripts/update-flecs.sh v4.2.1     move to another Flecs tag or commit
#   scripts/update-flecs.sh --check    fail if the committed sources differ
#
# After a successful update, regenerate bindings: scripts/regen-bindings.sh.
# When a patch no longer applies, fix the sources by hand, then refresh the
# series with: scripts/update-flecs.sh --refresh  (rewrites the LAST patch).
set -euo pipefail
cd "$(dirname "$0")/.."
SYS=flecs_ecs_sys
PATCHES=$SYS/patches
mode=update
version=$(cat "$PATCHES/FLECS_VERSION")
case "${1:-}" in
  --check) mode=check ;;
  --refresh) mode=refresh ;;
  "") ;;
  *) version=$1 ;;
esac

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/pristine/$SYS/src"
for f in flecs.c flecs.h; do
  curl -fsSL "https://raw.githubusercontent.com/SanderMertens/flecs/$version/distr/$f" \
    -o "$work/pristine/$SYS/src/$f"
done
cp -r "$work/pristine" "$work/patched"

if [ "$mode" = refresh ]; then
  # Apply all but the last patch, then rewrite the last from the working tree.
  patches=("$PATCHES"/*.patch)
  last=${patches[-1]}
  for p in "${patches[@]:0:${#patches[@]}-1}"; do
    patch -s -d "$work/patched" -p1 < "$p"
  done
  (cd "$work/patched" && for f in flecs.h flecs.c; do
     diff -u --label "a/$SYS/src/$f" --label "b/$SYS/src/$f" "$SYS/src/$f" "$OLDPWD/$SYS/src/$f" || true
   done) > "$last"
  echo "refreshed $last"
  exit 0
fi

for p in "$PATCHES"/*.patch; do
  patch -s -d "$work/patched" -p1 --no-backup-if-mismatch < "$p" \
    || { echo "error: $p does not apply to Flecs $version; fix by hand, then --refresh" >&2; exit 1; }
done

if [ "$mode" = check ]; then
  for f in flecs.c flecs.h; do
    cmp -s "$work/patched/$SYS/src/$f" "$SYS/src/$f" || {
      echo "error: $SYS/src/$f differs from Flecs $version + patches" >&2
      echo "       (edit the C through the patch series; see FORK.md)" >&2
      exit 1
    }
  done
  echo "ok: $SYS/src/flecs.{c,h} == Flecs $version + $(ls "$PATCHES"/*.patch | wc -l) patches"
  exit 0
fi

cp "$work/patched/$SYS/src/flecs.c" "$work/patched/$SYS/src/flecs.h" "$SYS/src/"
echo "$version" > "$PATCHES/FLECS_VERSION"
echo "updated to Flecs $version; now run scripts/regen-bindings.sh and the test suite"
