{
  description = "Corsair PSU CoolerControl plugin";

  inputs = {
    nixpkgs.url = "github:nixos/nixpkgs/nixos-unstable";
    flake-compat.url = "github:edolstra/flake-compat";
    flake-compat.flake = false;
  };

  outputs = { self, nixpkgs, flake-compat }:
    let
      system = "x86_64-linux";
      pkgs = import nixpkgs { inherit system; };
    in
    {
      packages.${system} = {
        default = pkgs.rustPlatform.buildRustPackage {
          name = "corsair-psu";
          src = ./.;
          cargoLock = {
            lockFile = ./Cargo.lock;
          };
          nativeBuildInputs = [ pkgs.protobuf ];
        };

        install = pkgs.writeShellApplication {
          name = "install-corsair-psu";
          text = ''
            echo "Installing corsair-psu plugin to /etc/coolercontrol/plugins/corsair-psu/"
            sudo mkdir -p /etc/coolercontrol/plugins/corsair-psu/ui
            sudo cp ${self.packages.${system}.default}/bin/corsair-psu /etc/coolercontrol/plugins/corsair-psu/
            sudo cp plugin-files/manifest.toml /etc/coolercontrol/plugins/corsair-psu/
            if [ -f plugin-files/ui/index.html ]; then
              sudo cp plugin-files/ui/index.html /etc/coolercontrol/plugins/corsair-psu/ui/
            fi
            echo "Installation complete. Restart coolercontrold:"
            echo "  sudo systemctl restart coolercontrold"
          '';
        };
      };
    };
}
