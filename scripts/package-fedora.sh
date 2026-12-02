#!/usr/bin/env bash
# Build a Fedora RPM from the current NotifyLink Desktop source tree.
set -euo pipefail

repo=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
version=$(sed -n 's/^version = "\([^"]*\)"$/\1/p' "$repo/Cargo.toml" | head -n1)
if [[ -z $version ]]; then
  echo "Could not read the package version from Cargo.toml." >&2
  exit 1
fi

usage() {
  cat <<'HELP'
Usage: scripts/package-fedora.sh [--build-only] [--clean] [-- rpmbuild options...]

  --build-only  Write the RPM to target/fedora without installing it.
  --clean       Compile from source inside rpmbuild with remapped source paths.

Requires rpm-build. Without --build-only, the resulting RPM is installed with DNF.
HELP
}

build_only=0
clean=0
extra=()
while (($#)); do
  case $1 in
    --build-only) build_only=1; shift ;;
    --clean) clean=1; shift ;;
    -h|--help) usage; exit 0 ;;
    --) shift; extra=("$@"); break ;;
    *) echo "Unknown option: $1" >&2; usage >&2; exit 1 ;;
  esac
done

if ! command -v rpmbuild >/dev/null; then
  echo "rpmbuild is required. Install it with: sudo dnf install rpm-build" >&2
  exit 1
fi

fedora_dir="$repo/target/fedora"
topdir="$fedora_dir/rpmbuild"
sources="$topdir/SOURCES"
mkdir -p "$sources" "$topdir/BUILD" "$topdir/RPMS" "$topdir/SPECS" "$topdir/SRPMS"
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
source_dir="$stage/notifylink-desktop-$version"
mkdir -p "$source_dir"

# Only the Rust project is included in the RPM source archive.
tar -C "$repo" -cf - Cargo.toml Cargo.lock src README.md | tar -C "$source_dir" -xf -
tar -C "$stage" -czf "$sources/notifylink-desktop-$version.tar.gz" "notifylink-desktop-$version"
install -m644 "$repo/packaging/io.notifylink.Desktop.desktop" "$sources/"
install -m644 "$repo/packaging/io.notifylink.Desktop.png" "$sources/"
spec="$fedora_dir/notifylink-desktop.spec"
install -m644 "$repo/packaging/notifylink-desktop.spec" "$spec"

release="1.$(date -u +%Y%m%d%H%M%S)"
sed -i -e "s/^Version:.*/Version:        $version/" \
  -e "s/^Release:.*/Release:        $release%{?dist}/" "$spec"

# Rust may be installed through rustup and absent from the system RPM database.
args=(--nodeps --define "_topdir $topdir" --define "_rpmdir $fedora_dir/RPMS")
if ((clean)); then
  rm -rf -- "$sources/prebuilt"
else
  target_dir=${CARGO_TARGET_DIR:-$repo/target}
  if [[ $target_dir != /* ]]; then target_dir="$repo/$target_dir"; fi
  (cd "$repo" && cargo build --release --locked --bin notifylink-desktop)
  echo "Packaging $target_dir/release/notifylink-desktop"
  install -Dm755 "$target_dir/release/notifylink-desktop" "$sources/prebuilt/notifylink-desktop"
  args+=(--define "notifylink_prebuilt 1")
fi

rpmbuild -bb "${args[@]}" "${extra[@]}" "$spec"
rpm_file=$(find "$fedora_dir/RPMS" -type f \
  -name "notifylink-desktop-$version-$release.*.rpm" -print -quit)
if [[ -z $rpm_file ]]; then
  echo "Could not find the built RPM under $fedora_dir/RPMS" >&2
  exit 1
fi
rpm_out="$fedora_dir/$(basename "$rpm_file")"
mv -f -- "$rpm_file" "$rpm_out"
echo "Built $rpm_out"

if ((!build_only)); then
  sudo dnf install --nogpgcheck "$rpm_out"
fi
