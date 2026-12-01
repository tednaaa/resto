{ pkgs, lib, ... }:
let
  gpui_runtime_libraries = [
    pkgs.vulkan-loader
    pkgs.wayland
    pkgs.libxkbcommon
    pkgs.libx11
    pkgs.libxcb
  ];
in
{
  languages.rust = {
    enable = true;
    toolchainFile = ./rust-toolchain.toml;
  };

  packages = [
    pkgs.openssl
    pkgs.pkg-config
    pkgs.fontconfig
    pkgs.freetype
    pkgs.lefthook
  ]
  ++ gpui_runtime_libraries;

  env.LD_LIBRARY_PATH = lib.makeLibraryPath gpui_runtime_libraries;

  enterShell = "lefthook install";
}
