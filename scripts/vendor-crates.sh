#!/usr/bin/env bash
# Vendor the crates.io crates we patch into vendor/<crate> with build/patches/<crate> applied, for the workspace's
# [patch.crates-io]. The GPUI crates came with M0 Task 16 (approach (b) of the video spike), taken from agterm-rs
# (scripts/vendor-gpui.sh) with its external-surfaces patches only, unchanged:
#   gpui-pre       `ExternalSurface` (a dmabuf or CPU pixels) as the Linux payload of `PaintSurface`, and
#                  `Window::paint_external_surface` (0001); and, our own, a path prompt's title and file
#                  filters (0003), so the account picture's chooser shows the picture files; a file manager's drag
#                  put in mouse input mode (0004), so a drop after typed keys reaches the element under the pointer;
#                  right-to-left and mixed text by the Unicode Bidirectional Algorithm, wrapped in text order and drawn
#                  and hit-tested in visual order per row, with a paragraph direction in the text style (0005);
#                  a keystroke event that tells if it is a held key's repeat (0006), so the chat list drops the
#                  repeats of a held Enter or Space; the test platform's window title readable (0007), so a test
#                  checks what a window is titled
#   gpui-pre-wgpu  the renderer's side: dmabufs imported through wgpu-hal Vulkan and copied on the GPU, CPU pixels
#                  uploaded into a texture kept per surface, by damaged rectangle (0001); and, our own, a weight or
#                  style the family has no face of drawn anyway: a variable face at that weight, else synthesized (0002)
#   gpui-pre-linux our own: the HTML another program puts on the Wayland clipboard beside its text, kept as the
#                  item's metadata for the rich-text editor's paste (0001); immediate reads of local clipboard
#                  writes, source generations, and validated private rich-copy recovery after a manager handoff (0002);
#                  every form a clipboard offer holds read into one item: text, picture and uri-list files (0003);
#                  cancel key repeat when its focused window closes or its key is released without focus (0004);
#                  the path prompt's title and filters on the file chooser portal (0005); a file drop accepted on
#                  its enter with that enter's serial, read from a URI list or a sandboxed program's portal key, and
#                  a drop that comes before the files were read delivered once they are (0006); a copy's HTML
#                  offered as text/html beside its text (0007)
#   gpui-pre-windows our own: test-support `contains` on the DirectX atlas so atlas-inspection tests query
#                  the real atlas (0001); the path prompt's title and filters on the file open dialog (0002); a
#                  right-to-left glyph run placed where DirectWrite draws it, and a line whose first strong letter is
#                  right to left laid out as a right-to-left paragraph (0003); a glyph run drawn with the face
#                  DirectWrite shaped it with, so an italic fallback run keeps its glyphs (0004); a copy's HTML
#                  written in the clipboard's "HTML Format" beside its text (0005)
#   gpui-pre-macos our own: a copy's HTML written as the pasteboard's HTML type beside its text (0001)
#   libwebrtc      our own: `RtpTransceiver::set_direction`, which LiveKit's bindings leave out though `webrtc-sys`
#                  binds it (0001): a group call's screen goes out on the mixer's sharing line, turned to send before
#                  the answer (crates/teams-media/src/rtc.rs); preserve optional candidate-pair RTT (0002), so
#                  absent values remain unknown and a measured zero is retained; `RtpSender::generate_key_frame` on
#                  the safe API (0003); `RtpReceiver::contributing_sources` (0004), who is mixed into a group call's
#                  audio (crates/teams-media/src/session/contributors.rs). Keep these patches until upstream supports
#                  them (0.4.0 still leaves out set_direction).
#   webrtc-sys     our own: libwebrtc's `RtpSenderInterface::GenerateKeyFrame` bound (0001), so a shared screen can
#                  answer the Teams mixer's repeated keyframe request that libwebrtc ignores
#                  (crates/teams-media/src/session/keyframes.rs); the contributing sources of
#                  `RtpReceiverInterface::GetSources` bound (0002). Its prebuilt libwebrtc stays the one it downloads.
#   image-webp    bound cumulative Huffman group, tree and lookup-table allocations to 16 MiB per lossless decoder,
#                  including compressed alpha, and check VP8 dimensions before allocating frame buffers;
#                  the image wrapper does not forward its allocation limit.
#   cubecl-common  our own: a device channel server parks for a time that doubles from 150 us to 50 ms, and a
#                  shutdown request wakes it (0001). The fixed 150 us park used about 4% of a core in cubecl's idle
#                  threads of the GPU segmentation (crates/teams-media/src/video/effects/gpu.rs). Neither the server
#                  nor a client spins or yields: a client with a full queue parks until the server swaps the
#                  buffers, and the server parks until a client fills one (0002). The spins of each model run took
#                  more CPU than its work. Keep it until upstream stops the spins and backs its idle park off
#                  (0.11.4 and 0.12.0-pre.3 do not).
#
# Each source is the crates.io archive of the crate's VERSION, verified against SHA256 below (the release's crates.io
# checksum: the `cksum` of its line in https://index.crates.io/<prefix>/<crate>, also what Cargo.lock recorded for the
# unpatched crate). It is unpacked verbatim apart from its Cargo.lock and, for gpui-pre, its examples/ directory, then
# patched. Bump a VERSION and its sum together with the workspace's pin of that crate, run this, and check that the
# patches still apply.
#
# A GPUI bump ports the patches first. Set NEXT_SNAPSHOT, NEXT_CRATES and their NEXT_VERSION and NEXT_SHA256, and
# put the ported patches in build/patches/<snapshot>/<crate>. `--check` then also verifies them, and `--next` writes
# them patched for a port. The workspace keeps the current pins until the bump moves NEXT_* into VERSION and SHA256
# and the patch directory into build/patches/<crate>. GPUI's own line breaks follow UAX #14 (`icu_segmenter`), so
# `[[account]]` wraps whole with no patch.
#
# Usage: scripts/vendor-crates.sh            (re)create vendor/<crate> for every crate below
#        scripts/vendor-crates.sh --check    rebuild into a scratch dir and fail if a vendored crate differs, or if a
#                                            set next snapshot's archives or patches do not verify
#        scripts/vendor-crates.sh --next DIR write the next snapshot's crates, patched, to DIR/<crate> (for a port)
#                                            DIR is outside the repository, and no DIR/<crate> exists yet
set -euo pipefail
shopt -s nullglob

declare -A VERSION=(
  [image-webp]="0.2.4"
  [gpui-pre]="0.3.14"
  [gpui-pre-wgpu]="0.3.14"
  [gpui-pre-linux]="0.3.14"
  [gpui-pre-windows]="0.3.14"
  [gpui-pre-macos]="0.3.14"
  [libwebrtc]="0.3.55"
  [webrtc-sys]="0.3.52"
  [cubecl-common]="0.11.3"
)
declare -A SHA256=(
  [image-webp]="525e9ff3e1a4be2fbea1fdf0e98686a6d98b4d8f937e1bf7402245af1909e8c3"
  [gpui-pre]="ab22c23c1304a0b3f34f64568f59a4ce2abbfab3727273a90c66b37924d31089"
  [gpui-pre-wgpu]="2bbfee2ae183cf4bf5b1ee3a73f2b8fd726f0b78861b0c950308f6e9d0a33f2c"
  [gpui-pre-linux]="9515d52d8378c5dda95b3b2536d3d05ea2431bc25d1d8bb4cdeb32f21090f4a1"
  [gpui-pre-windows]="8badbaa4129a88e4d2fdaa1615fc61b2a59d4ebb2ac36e5de51f75598f0dd992"
  [gpui-pre-macos]="23eeb64494000782e17b0ae0ec2c402ba7d76e5918a6af4759e60094fc8d6dcf"
  [libwebrtc]="c0399e372f69d3bb3ad8d51f6354f3090c57317de4f61521aa2f5a542c06fe1f"
  [webrtc-sys]="bae66695bde7b250a9e5f7976db6015e30fa06033afc1745e5499d55aa51612a"
  [cubecl-common]="0d0cf12d9bd1ba40cae471d3963f42c50c2c8df699b04ab83a7c2cbb8923800e"
)
CRATES=(gpui-pre gpui-pre-wgpu gpui-pre-linux gpui-pre-windows gpui-pre-macos libwebrtc webrtc-sys image-webp cubecl-common)

# No next snapshot is set. For a port, set NEXT_SNAPSHOT, its crates in NEXT_CRATES, and their versions and sums.
NEXT_SNAPSHOT=""
declare -A NEXT_VERSION=()
declare -A NEXT_SHA256=()
NEXT_CRATES=()

root="$(cd "$(dirname "$0")/.." && pwd -P)"

die() {
  echo "$*" >&2
  exit 1
}

mode=vendor
case "${1:-}" in
  "") ;;
  --check) mode=check ;;
  --next)
    mode=next
    [[ -n "$NEXT_SNAPSHOT" ]] || die "--next: no next snapshot is set (NEXT_SNAPSHOT)"
    [[ -n "${2:-}" ]] || die "--next needs a directory (see --help)"
    next_dir="$(realpath -m "$2")"
    # A worktree is inside the main checkout, so DIR must be outside both.
    main_root="$(cd "$(git -C "$root" rev-parse --path-format=absolute --git-common-dir)/.." && pwd -P)"
    for repo in "$root" "$main_root"; do
      [[ "$next_dir/" != "$repo/"* ]] || die "--next writes outside the repository: the workspace keeps the current pins"
    done
    for crate in "${NEXT_CRATES[@]}"; do
      [[ ! -e "$next_dir/$crate" ]] || die "$next_dir/$crate exists: move it or use a new DIR, so no port work is lost"
    done
    mkdir -p "$next_dir"
    ;;
  -h | --help) sed -n '1d; /^#/!q; s/^# \{0,1\}//p' "${BASH_SOURCE[0]}"; exit 0 ;;
  *) die "unknown argument: $1 (see --help)" ;;
esac

scratch="$(mktemp -d "${TMPDIR:-/tmp}/ngteams-vendor-XXXXXX")"
trap 'rm -rf "$scratch"' EXIT

# The verified crates.io archive of crate $1 at version $2 (sha256 $3), with the patches in $4 applied, in $5.
# Extra arguments go to patch.
built() {
  local crate="$1" version="$2" expected="$3" patches="$4" dest="$5" archive sum patch
  shift 5
  archive="$scratch/$crate-$version.crate"
  curl -sSfL --retry 3 --connect-timeout 30 --max-time 600 -A ngteams-dev -o "$archive" \
    "https://static.crates.io/crates/$crate/$crate-$version.crate"
  sum="$(sha256sum "$archive" | cut -d' ' -f1)"
  [[ "$sum" == "$expected" ]] || die "$crate $version: sha256 $sum, expected $expected"
  mkdir -p "$scratch/unpack" "$(dirname "$dest")"
  tar -xzf "$archive" -C "$scratch/unpack"
  mv "$scratch/unpack/$crate-$version" "$dest"
  rm -f "$dest/Cargo.lock"
  if [[ "$crate" == gpui-pre ]]; then
    rm -rf "$dest/examples"
  fi
  for patch in "$patches"/*.patch; do
    patch -s -p1 --no-backup-if-mismatch "$@" -d "$dest" <"$patch" || die "$(basename "$patch") does not apply to $crate $version"
  done
}

# The next snapshot has no vendored tree to compare with, so its patches must apply exactly.
strict=(--fuzz=0)

# Replace $2 with the directory $1.
replace() {
  rm -rf "$2.new"
  mv "$1" "$2.new"
  rm -rf "$2"
  mv "$2.new" "$2"
}

next_patches="$root/build/patches/$NEXT_SNAPSHOT"

if [[ "$mode" == next ]]; then
  for crate in "${NEXT_CRATES[@]}"; do
    version="${NEXT_VERSION[$crate]}"
    built "$crate" "$version" "${NEXT_SHA256[$crate]}" "$next_patches/$crate" "$scratch/next/$crate" "${strict[@]}"
    replace "$scratch/next/$crate" "$next_dir/$crate"
    echo "wrote $crate $version + build/patches/$NEXT_SNAPSHOT/$crate into $next_dir/$crate"
  done
  exit 0
fi

for crate in "${CRATES[@]}"; do
  version="${VERSION[$crate]}"
  built "$crate" "$version" "${SHA256[$crate]}" "$root/build/patches/$crate" "$scratch/built/$crate"
  target="$root/vendor/$crate"
  case "$mode" in
    check)
      diff -r "$scratch/built/$crate" "$target" >&2 || die "vendor/$crate differs from $crate $version + build/patches/$crate"
      echo "vendor/$crate is $crate $version + build/patches/$crate"
      ;;
    vendor)
      mkdir -p "$root/vendor"
      replace "$scratch/built/$crate" "$target"
      echo "vendored $crate $version into $target"
      ;;
  esac
done

if [[ "$mode" == check ]]; then
  for crate in "${NEXT_CRATES[@]}"; do
    version="${NEXT_VERSION[$crate]}"
    built "$crate" "$version" "${NEXT_SHA256[$crate]}" "$next_patches/$crate" "$scratch/next/$crate" "${strict[@]}"
    echo "$crate $version + build/patches/$NEXT_SNAPSHOT/$crate verifies"
  done
fi
