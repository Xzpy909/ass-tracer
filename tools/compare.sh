#!/bin/sh
# Builds libass and compares its pictures of the scripts in tests/scripts with
# those of this library. After that it compares the speed.
#
# All files go to target/libass. This needs git, a C compiler, Rust and what
# these packages of Ubuntu 24.04 contain:
#
# apt install meson nasm libfontconfig-dev libfreetype-dev libfribidi-dev \
#     libharfbuzz-dev libunibreak-dev fonts-dejavu-core fonts-ipafont-gothic \
#     fonts-liberation fonts-noto-core fonts-texgyre
set -eu
cd "$(dirname "$0")/.."

version=0.17.5
commit=4a05d8127f525943ebf45fdc6497c9e665947f0d

folder=$PWD/target/libass
fonts=$folder/fonts
source=$folder/libass-$version
installed=$folder/installed-$version
mkdir -p "$fonts"

# Only these, because both libraries fall back to others if one is missing.
for name in DejaVuSans DejaVuSans-Bold ipag LiberationSans-Regular \
    NotoNaskhArabic-Regular NotoNastaliqUrdu-Regular NotoSansBengali-Regular \
    NotoSansDevanagari-Regular NotoSansHebrew-Regular NotoSansJavanese-Regular \
    NotoSansKhmer-Regular NotoSansLao-Regular NotoSansMalayalam-Regular \
    NotoSansMongolian-Regular NotoSansMyanmar-Regular NotoSansSinhala-Regular \
    NotoSansSyriac-Regular NotoSansTamil-Regular NotoSansTelugu-Regular \
    NotoSansThai-Regular NotoSerifTibetan-Regular 'texgyrecursor-[bir]*' \
    'texgyreheros-[bir]*' 'texgyretermes-[bir]*'
do
    files=$(find -L /usr/share/fonts /usr/share/texmf/fonts -name "$name.[ot]tf" || true)
    if [ -z "$files" ]; then
        echo "There is no font $name." >&2
        exit 1
    fi
    echo "$files" | while read -r file; do cp "$file" "$fonts"; done
done

if [ ! -d "$installed" ]; then
    rm -rf "$source"
    git init --quiet "$source"
    git -C "$source" fetch --quiet --depth 1 https://github.com/libass/libass "$commit"
    git -C "$source" checkout --quiet FETCH_HEAD
    meson setup "$source/build" "$source" --prefix "$installed" --libdir lib \
        --buildtype release --default-library static
    meson install -C "$source/build"
fi
PKG_CONFIG_PATH=$installed/lib/pkgconfig
export PKG_CONFIG_PATH
for name in render speed; do
    # shellcheck disable=SC2046
    cc -O3 "tools/libass_$name.c" -o "$folder/libass_$name" \
        $(pkg-config --static --cflags --libs libass)
done

cargo run --release --example compare -- "$folder/libass_render" "$fonts" tests/scripts/*
cargo bench --bench speed -- "$fonts" "$folder/libass_speed"
