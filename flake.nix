{
  description = "halo: standalone Servworks web UI (Dioxus WASM SPA) and Axum BFF";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = { self, nixpkgs, rust-overlay }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      forAllSystems = nixpkgs.lib.genAttrs systems;
      manifest = builtins.fromTOML (builtins.readFile ./Cargo.toml);
      version = manifest.workspace.package.version;
    in {
      packages = forAllSystems (system:
        let
          pkgs = import nixpkgs {
            inherit system;
            overlays = [ rust-overlay.overlays.default ];
          };
          rustToolchain = pkgs.rust-bin.stable.latest.default.override {
            targets = [ "wasm32-unknown-unknown" ];
          };
          rustPlatform = pkgs.makeRustPlatform {
            cargo = rustToolchain;
            rustc = rustToolchain;
          };
          src = pkgs.lib.cleanSourceWith {
            src = ./.;
            filter = path: _type:
              let name = baseNameOf path; in
              name != "target" && name != "result" && name != "dist" && name != ".direnv";
          };
          halo = rustPlatform.buildRustPackage {
            pname = "halo";
            inherit version src;
            cargoLock = {
              lockFile = ./Cargo.lock;
              outputHashes = {
                "oath-0.4.0" = "sha256-bPyczAcHHCgXk2oK4nAN9QbF+RebgpVFkTWjV+AEpdg=";
              };
            };
            cargoBuildFlags = [ "--package" "halo-bff" "--bin" "halo" ];
            doCheck = false;
            nativeBuildInputs = with pkgs; [
              pkg-config
              cmake
              wasm-bindgen-cli
              binaryen
              brotli
              installShellFiles
            ];
            buildInputs = with pkgs; [
              aws-lc
              sqlite
            ];
            postBuild = ''
              mkdir -p dist
              for app in info silo bank cast warp gate veco; do
                cargo build --offline --frozen --profile wasm-release \
                  --package halo-web --no-default-features --features "plugin-$app" \
                  --target wasm32-unknown-unknown
                wasm-bindgen --target web --no-typescript --out-dir dist \
                  --out-name "halo-web-$app" \
                  target/wasm32-unknown-unknown/wasm-release/halo-web.wasm
                wasm-opt -Oz --enable-bulk-memory --enable-nontrapping-float-to-int \
                  -o "dist/halo-web-''${app}_bg.wasm.opt" "dist/halo-web-''${app}_bg.wasm"
                mv "dist/halo-web-''${app}_bg.wasm.opt" "dist/halo-web-''${app}_bg.wasm"
                brotli -f -q 11 "dist/halo-web-''${app}_bg.wasm" "dist/halo-web-''${app}.js"
              done
              cargo build --offline --frozen --profile wasm-release \
                --package halo-web --target wasm32-unknown-unknown
              wasm-bindgen --target web --no-typescript --out-dir dist \
                target/wasm32-unknown-unknown/wasm-release/halo-web.wasm
              wasm-opt -Oz --enable-bulk-memory --enable-nontrapping-float-to-int \
                -o dist/halo-web_bg.wasm.opt dist/halo-web_bg.wasm
              mv dist/halo-web_bg.wasm.opt dist/halo-web_bg.wasm
              brotli -f -q 11 dist/halo-web_bg.wasm dist/halo-web.js
            '';
            postInstall = ''
              mkdir -p "$out/share/halo/dist"
              cp -r dist/* "$out/share/halo/dist/"
              touch "$out/share/halo/gate-ui-v1"
            '' + pkgs.lib.optionalString (pkgs.stdenv.hostPlatform == pkgs.stdenv.buildPlatform) ''
              installShellCompletion --cmd halo \
                --bash <($out/bin/halo gen-completions bash) \
                --zsh <($out/bin/halo gen-completions zsh) \
                --fish <($out/bin/halo gen-completions fish)
            '';
            meta = {
              description = "Standalone Servworks web UI and BFF";
              homepage = "https://github.com/servworks/halo";
              license = pkgs.lib.licenses.mit;
              mainProgram = "halo";
              platforms = pkgs.lib.platforms.linux;
            };
          };
        in {
          default = halo;
          inherit halo;
        });

      checks = forAllSystems (system: {
        halo = self.packages.${system}.halo;
      });

      nixosModules.halo = import ./nix/module.nix self;
      nixosModules.default = self.nixosModules.halo;

      devShells = forAllSystems (system:
        let
          pkgs = import nixpkgs {
            inherit system;
            overlays = [ rust-overlay.overlays.default ];
          };
          rustToolchain = pkgs.rust-bin.stable.latest.default.override {
            extensions = [ "rust-src" "rust-analyzer" "clippy" "rustfmt" ];
            targets = [ "wasm32-unknown-unknown" ];
          };
        in {
          default = pkgs.mkShell {
            packages = with pkgs; [
              rustToolchain
              wasm-bindgen-cli
              binaryen
              brotli
              pkg-config
              cmake
              sqlite
              jq
              curl
            ];
          };
        });
    };
}
