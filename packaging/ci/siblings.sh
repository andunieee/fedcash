#!/usr/bin/env bash
# Clone the sibling crates that Cargo.toml refers to by path (../freya-hypereffect, ../freya-cop and
# ../hypereffect) at the revisions the release pins. The checkout happens in the parent directory of
# this repository, where the path dependencies expect them.
#
# The revisions are set in .github/workflows/release.yml. Bump them there when the sibling crate
# changes and the release should pick it up.
set -euo pipefail
cd "$(dirname "$0")/../.."
parent=$(cd .. && pwd)

checkout() {
    local name=$1 repo=$2 rev=$3 dir="$parent/$1"
    if [ ! -d "$dir/.git" ]; then
        rm -rf "$dir"
        git init -q "$dir"
        git -C "$dir" remote add origin "$repo"
    fi
    GIT_TERMINAL_PROMPT=0 git -C "$dir" fetch -q --depth 1 origin "$rev"
    # Keep the sources LF on Windows too.
    git -C "$dir" -c core.autocrlf=false -c advice.detachedHead=false checkout -q --detach FETCH_HEAD
}

checkout freya-hypereffect https://github.com/hypereffect/freya-hypereffect.git \
    "${FREYA_HYPEREEFFECT_REV:-8c6463e434f53209c328c3107b519e53b2487299}"
checkout freya-cop https://github.com/andunieee/freya-cop.git \
    "${FREYA_COP_REV:-eb6da553dbd57bed3d6d26cef6176619df54e053}"
checkout hypereffect https://github.com/hypereffect/hypereffect.git \
    "${HYPEREEFFECT_REV:-e774c9894dbc5c255c20a2bd43242d289158ecff}"
