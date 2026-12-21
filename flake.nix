{
  description = "Fenovia Browser — Verdvia's browser, native Rust shell embedding Servo";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
  };

  outputs = { self, nixpkgs, flake-utils }:
    flake-utils.lib.eachDefaultSystem (system:
      let
        pkgs = nixpkgs.legacyPackages.${system};
        fenovia = pkgs.rustPlatform.buildRustPackage {
          pname = "fenovia";
          version = "1.0.0";
          src = ./shell;
          cargoLock.lockFile = ./shell/Cargo.lock;
          nativeBuildInputs = with pkgs; [ pkg-config cmake clang python3 autoconf213 yasm nasm ];
          buildInputs = with pkgs; [
            openssl dbus fontconfig freetype glib gst_all_1.gstreamer
            gst_all_1.gst-plugins-base gst_all_1.gst-plugins-bad
            xorg.libX11 libxkbcommon wayland libGL libunwind udev
          ];
          LIBCLANG_PATH = "${pkgs.llvmPackages.libclang.lib}/lib";
          postInstall = ''
            install -Dm644 ${./packaging/fenovia.desktop} $out/share/applications/fenovia.desktop
            install -Dm644 ${./packaging/fenovia.png} $out/share/icons/hicolor/512x512/apps/fenovia.png
          '';
          meta = {
            description = "Fenovia Browser — Verdvia's browser on the Servo engine";
            mainProgram = "fenovia";
          };
        };
      in {
        packages.default = fenovia;
        apps.default = {
          type = "app";
          program = "${fenovia}/bin/fenovia";
        };
        devShells.default = pkgs.mkShell {
          inputsFrom = [ fenovia ];
          packages = with pkgs; [ rustc cargo rust-analyzer ];
        };
      });
}
