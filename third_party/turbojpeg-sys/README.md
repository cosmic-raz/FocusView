# Local native-source refresh

The bindings, `src/lib.rs`, LICENSE and UNLICENSE are unchanged from
`turbojpeg-sys` 1.2.0 (honzasp/rust-turbojpeg). The local Cargo/build files replace
its bundled libjpeg-turbo 3.1.0 with the **official source release 3.2.1**.
No compiled native binary is vendored. Build needs CMake, tar and the C toolchain.
The build validates the archive SHA256 before extraction and performs no download.
Native SIMD is selected by CMake when NASM is available.

Source: https://github.com/libjpeg-turbo/libjpeg-turbo/releases/tag/3.2.1
Archive SHA256 (also published by GitHub):
`c27ad72a68da151177929aa969ae773a2da5ac2af9ce946079314fdac8cece7f`.
The native sources are unmodified. Full licenses are in the archive and
`../libjpeg-turbo-LICENSE.md`, `../libjpeg-turbo-README.ijg`.

This software is based in part on the work of the Independent JPEG Group.
