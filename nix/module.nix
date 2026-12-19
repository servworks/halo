self:
{ config, lib, pkgs, ... }:
let
  cfg = config.services.halo;
  tomlFormat = pkgs.formats.toml { };
  extPluginCreds = lib.mapAttrsToList (
    id: p: lib.optional (p.tokenFile != null) "plugin-${id}-token:${p.tokenFile}"
  ) cfg.plugins;
  pluginsDir =
    if cfg.plugins == { } then
      null
    else
      pkgs.linkFarm "halo-plugins-dir" (
        lib.mapAttrsToList (
          id: p: {
            name = "${id}.toml";
            path = tomlFormat.generate "halo-plugin-${id}.toml" (
              {
                inherit id;
                endpoint = p.endpoint;
                admin_only = p.adminOnly;
              }
              // lib.optionalAttrs (p.tokenFile != null) {
                token_file = "/run/credentials/halo.service/plugin-${id}-token";
              }
              // lib.optionalAttrs (p.manifest != null) {
                manifest = p.manifest;
              }
            );
          }
        ) cfg.plugins
      );
  creds = lib.flatten (
    [
      (lib.optional (cfg.oidcEnvFile != null) "oidc-env:${cfg.oidcEnvFile}")
      (lib.optional (cfg.tokenFile != null) "${cfg.app}-token:${cfg.tokenFile}")
      (lib.optional (cfg.proxySecretFile != null) "proxy-secret:${cfg.proxySecretFile}")
      (lib.optional (cfg.warpServiceSecretFile != null) "warp-service-secret:${cfg.warpServiceSecretFile}")
      (lib.optional (cfg.kanidmTokenFile != null) "kanidm-token:${cfg.kanidmTokenFile}")
    ]
    ++ extPluginCreds
  );
  secretFiles =
    [
      { name = "services.halo.oidcEnvFile"; value = cfg.oidcEnvFile; }
      { name = "services.halo.tokenFile"; value = cfg.tokenFile; }
      { name = "services.halo.proxySecretFile"; value = cfg.proxySecretFile; }
      { name = "services.halo.warpServiceSecretFile"; value = cfg.warpServiceSecretFile; }
      { name = "services.halo.kanidmTokenFile"; value = cfg.kanidmTokenFile; }
    ]
    ++ map (f: {
      name = "services.halo.environmentFiles";
      value = lib.removePrefix "-" f;
    }) cfg.environmentFiles
    ++ lib.mapAttrsToList (id: p: {
      name = "services.halo.plugins.${id}.tokenFile";
      value = p.tokenFile;
    }) cfg.plugins;
in {
  options.services.halo = {
    enable = lib.mkEnableOption "halo Servworks web UI and BFF";

    package = lib.mkOption {
      type = lib.types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.halo;
      description = "Halo package to run.";
    };

    app = lib.mkOption {
      type = lib.types.str;
      description = "Active compiled or external plugin ID (e.g. info, silo, bank, cast, warp, gate, veco, desk, or a custom plugin).";
    };

    listen = lib.mkOption {
      type = lib.types.str;
      default = "127.0.0.1:8090";
      description = "Loopback HTTP listen address.";
    };

    logFormat = lib.mkOption {
      type = lib.types.enum [ "pretty" "json" ];
      default = "json";
      description = "Log output format (sets HALO_LOG_FORMAT).";
    };

    publicOrigin = lib.mkOption {
      type = lib.types.nullOr lib.types.str;
      default = null;
      description = "Canonical public origin (e.g. https://silo.bresilla.com).";
    };

    aliasOrigins = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
      description = "Additional allowed origins for same-origin mutation checks.";
    };

    cacheTtlSecs = lib.mkOption {
      type = lib.types.int;
      default = 3;
      description = "Short-TTL moka cache duration in seconds.";
    };

    plugins = lib.mkOption {
      default = { };
      description = "External HTTP or Unix-domain socket plugins mounted by halo without recompiling.";
      type = lib.types.attrsOf (
        lib.types.submodule {
          options = {
            endpoint = lib.mkOption {
              type = lib.types.str;
              description = "External plugin endpoint (http://..., https://..., or unix:///path.sock).";
            };
            tokenFile = lib.mkOption {
              type = lib.types.nullOr lib.types.str;
              default = null;
              description = "Runtime path to bearer token credential file loaded via LoadCredential.";
            };
            adminOnly = lib.mkOption {
              type = lib.types.bool;
              default = false;
              description = "Require admin role for all requests proxied to this plugin.";
            };
            manifest = lib.mkOption {
              type = lib.types.nullOr (lib.types.attrsOf lib.types.anything);
              default = null;
              description = "Optional inline manifest fallback if /.well-known/halo-plugin.json is omitted.";
            };
          };
        }
      );
    };

    oidcEnvFile = lib.mkOption {
      type = lib.types.nullOr lib.types.str;
      default = null;
      description = "Runtime path to systemd LoadCredential env file holding OIDC secrets.";
    };

    tokenFile = lib.mkOption {
      type = lib.types.nullOr lib.types.str;
      default = null;
      description = "Runtime path to bearer token credential file for the backend service.";
    };

    proxySecretFile = lib.mkOption {
      type = lib.types.nullOr lib.types.str;
      default = null;
      description = "Runtime path to trusted proxy secret credential file.";
    };

    warpServiceSecretFile = lib.mkOption {
      type = lib.types.nullOr lib.types.str;
      default = null;
      description = "Runtime path to Warp HMAC internal admin secret credential file.";
    };

    kanidmTokenFile = lib.mkOption {
      type = lib.types.nullOr lib.types.str;
      default = null;
      description = "Runtime path to embedded Kanidm API token credential file (gate plugin).";
    };

    readOnlyPaths = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
      description = "Additional read-only paths exposed inside ProtectSystem=strict.";
    };

    readWritePaths = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
      description = "Additional read-write paths exposed inside ProtectSystem=strict.";
    };

    user = lib.mkOption {
      type = lib.types.nullOr lib.types.str;
      default = null;
      description = "Static system user to run halo as (when null, uses systemd DynamicUser).";
    };

    group = lib.mkOption {
      type = lib.types.nullOr lib.types.str;
      default = null;
      description = "Static system group to run halo as (optional when user is set).";
    };

    supplementaryGroups = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
      description = "Additional supplementary groups granted to the halo service.";
    };

    environmentFiles = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
      description = "Additional runtime EnvironmentFile paths (prefix with '-' for optional files).";
    };

    environment = lib.mkOption {
      type = lib.types.attrsOf lib.types.str;
      default = { };
      description = "Additional environment variables passed to halo serve.";
    };
  };

  config = lib.mkIf cfg.enable {
    assertions = map (item: {
      assertion = item.value == null || !(lib.hasPrefix "/nix/store/" item.value);
      message = "${item.name} must be a runtime secret path, not a /nix/store/ path.";
    }) secretFiles;

    environment.systemPackages = [ cfg.package ];

    systemd.services.halo = {
      description = "halo (${cfg.app}) web UI and BFF";
      wantedBy = [ "multi-user.target" ];
      after = [ "network-online.target" ];
      wants = [ "network-online.target" ];

      environment = {
        HALO_LOG_FORMAT = cfg.logFormat;
        HALO_ASSETS_DIR = "${cfg.package}/share/halo/dist";
        HALO_CACHE_TTL_SECS = toString cfg.cacheTtlSecs;
      } // lib.optionalAttrs (cfg.publicOrigin != null) {
        HALO_PUBLIC_ORIGIN = cfg.publicOrigin;
      } // lib.optionalAttrs (cfg.aliasOrigins != [ ]) {
        HALO_ALIAS_ORIGINS = lib.concatStringsSep "," cfg.aliasOrigins;
      } // lib.optionalAttrs (pluginsDir != null) {
        HALO_PLUGINS_DIR = "${pluginsDir}";
      } // cfg.environment;

      serviceConfig = {
        ExecStart = "${cfg.package}/bin/halo serve --app ${lib.escapeShellArg cfg.app} --listen ${lib.escapeShellArg cfg.listen}";
        DynamicUser = cfg.user == null;
        StateDirectory = "halo";
        Restart = "on-failure";
        RestartSec = "2s";
        LoadCredential = creds;
        ReadOnlyPaths = cfg.readOnlyPaths;
        ReadWritePaths = cfg.readWritePaths;
        NoNewPrivileges = true;
        CapabilityBoundingSet = [ "" ];
        AmbientCapabilities = [ "" ];
        PrivateTmp = true;
        PrivateDevices = true;
        ProtectSystem = "strict";
        ProtectHome = true;
        ProtectClock = true;
        ProtectHostname = true;
        ProtectKernelTunables = true;
        ProtectKernelModules = true;
        ProtectKernelLogs = true;
        ProtectControlGroups = true;
        ProtectProc = "invisible";
        ProcSubset = "pid";
        LockPersonality = true;
        MemoryDenyWriteExecute = true;
        RestrictAddressFamilies = [ "AF_INET" "AF_INET6" "AF_UNIX" ];
        RestrictNamespaces = true;
        RestrictRealtime = true;
        RestrictSUIDSGID = true;
        SystemCallArchitectures = "native";
        SystemCallFilter = [ "@system-service" "~@privileged" "~@resources" ];
        UMask = "0077";
      } // lib.optionalAttrs (cfg.user != null) {
        User = cfg.user;
      } // lib.optionalAttrs (cfg.group != null) {
        Group = cfg.group;
      } // lib.optionalAttrs (cfg.supplementaryGroups != [ ]) {
        SupplementaryGroups = cfg.supplementaryGroups;
      } // lib.optionalAttrs (cfg.environmentFiles != [ ]) {
        EnvironmentFile = cfg.environmentFiles;
      };
    };
  };
}
