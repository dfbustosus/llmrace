{
  description = "Race LLM providers head-to-head: latency, TTFT, tokens/s, cost, and a statistically sound CI gate";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
  };

  outputs = { self, nixpkgs }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "x86_64-darwin"
        "aarch64-darwin"
      ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      packages = forAllSystems (pkgs: rec {
        llmrace = pkgs.rustPlatform.buildRustPackage {
          pname = "llmrace";
          version = (builtins.fromTOML (builtins.readFile ./Cargo.toml)).package.version;
          src = ./.;
          cargoLock.lockFile = ./Cargo.lock;
          # Offline Nix sandbox cannot bind loopback sockets used by integration tests.
          doCheck = false;

          meta = with pkgs.lib; {
            description = "Race LLM providers head-to-head in your terminal with Welch significance and CI regression gates";
            homepage = "https://dfbustosus.github.io/llmrace/";
            license = with licenses; [ mit asl20 ];
            mainProgram = "llmrace";
          };
        };
        default = llmrace;
      });

      apps = forAllSystems (pkgs: {
        default = {
          type = "app";
          program = "${self.packages.${pkgs.system}.llmrace}/bin/llmrace";
        };
      });
    };
}
