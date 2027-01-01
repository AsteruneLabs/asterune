use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use asterune_net_udp::{Certificate, WebConfig};
use asterune_server_core::profiles::{self, JoinPolicyKind, ServerProfile, ServerSettings};
use serde::{Deserialize, Serialize};

pub const OPERATOR_FILE: &str = "server.config.json";

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OperatorConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listen: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_listen: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_listen: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_certificate: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_proxy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_players: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_private_networks: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admin_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replication_rate: Option<u16>,
    #[serde(default)]
    pub simulation: asterune_server_core::SimulationSettings,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate_limits: Option<asterune_server_core::RateLimits>,
}

#[derive(Clone, Debug, Default)]
pub struct Cli {
    pub game: Option<String>,
    pub place: Option<String>,
    pub profile: Option<String>,
    pub listen: Option<String>,
    pub status_listen: Option<String>,
    pub web_listen: Option<String>,
    pub web_certificate: Option<String>,
    pub web_key: Option<String>,
    pub web_proxy: Option<String>,
    pub max_players: Option<usize>,
    pub session_id: Option<String>,
    pub name: Option<String>,
    pub config: Option<String>,
    pub log_json: bool,
    pub log_dir: Option<String>,
    pub admin_token: Option<String>,
    pub replication_rate: Option<u16>,
    pub list_profiles: bool,
    pub restore: Option<PathBuf>,
    pub snapshot_request: Option<PathBuf>,
    pub untrusted: bool,
    pub help: bool,
    pub version: bool,
}

pub const USAGE: &str = "\
Runs one authoritative session of an Asterune game.

  asterune-server [options]

Options:
  --game <file>          the game to run: a .astg bundle, a .astx place, or a
                         .astra script. Default: the game beside this executable.
  --place <key>          which place of the game to open on. Default: the
                         profile's first place, or the game's start place.
  --profile <id>         which kind of server this is, from the project's
                         asterune.server.json. Default: the project's default.
  --listen <addr:port>   where players connect. Default: 0.0.0.0:27015.
  --status <addr:port>   where health, readiness and metrics are served.
                         Default: off.
  --web <addr:port>      where web pages connect, over WebSockets (TCP) and,
                         with a certificate, WebTransport (UDP). Default: off.
  --web-certificate <file>, --web-key <file>
                         a PEM certificate chain and its key, which make them
                         encrypted. A page served over HTTPS can join no other
                         kind, so use these or a proxy that has a certificate.
                         A renewed certificate is picked up from the files.
  --web-proxy <addresses>
                         the proxies in front of --web, as addresses or ranges
                         (10.0.0.0/8) with commas between them: their
                         X-Forwarded-For says where a player is.
  --max-players <n>      overrides the profile's count.
  --session <id>         the session this server was allocated as, if it was.
  --name <name>          what the game is called in logs and in game.Name.
  --config <file>        an operator config file. Default: server.config.json
                         beside this executable, when there is one.
  --log-json             structured logs, one JSON object per line.
  --log-dir <dir>        also write each session's log to a file in <dir>.
                         ASTERUNE_LOG filters the log (ASTERUNE_LOG=debug);
                         RUST_LOG is read when it is not set.
  --admin-token <token>  turns on the admin endpoints (/admin/...) on the
                         status port, for requests that carry
                         `Authorization: Bearer <token>`. Prefer the
                         environment or the config file: a command line is
                         visible to other users of the machine.
  --replication-rate <hz>
                         replication passes a second (1 to 60), over the
                         game's ReplicationRate setting.
  --list-profiles        print the profiles this game defines and exit.
  --restore <file>       start a Rust game from a World snapshot instead of its
                         place (a rebuilt game carrying on; players rejoin).
  --snapshot-request <path>
                         write a World snapshot to <path> and stop when
                         <path>.request appears (restarting a rebuilt game).
  --untrusted            keep the game's scripts from this machine: no
                         programs, sockets, native modules, private network
                         addresses or files outside the game's own folders.
  --help, --version

Every option can also be given in the environment as ASTERUNE_SERVER_<OPTION>
with dashes as underscores (ASTERUNE_SERVER_MAX_PLAYERS), and in the config
file. The command line wins, then the environment, then the file, then what the
export wrote.";

impl Cli {
    pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Self> {
        let mut cli = Self::default();
        let mut args = args.into_iter().peekable();
        while let Some(argument) = args.next() {
            let mut value = || -> Result<String> {
                args.next()
                    .with_context(|| format!("{argument} needs a value"))
            };
            match argument.as_str() {
                "--game" | "-g" => cli.game = Some(value()?),
                "--place" | "-p" => cli.place = Some(value()?),
                "--profile" => cli.profile = Some(value()?),
                "--listen" | "-l" => cli.listen = Some(value()?),
                "--status" => cli.status_listen = Some(value()?),
                "--web" => cli.web_listen = Some(value()?),
                "--web-certificate" => cli.web_certificate = Some(value()?),
                "--web-key" => cli.web_key = Some(value()?),
                "--web-proxy" => cli.web_proxy = Some(value()?),
                "--max-players" => {
                    let raw = value()?;
                    cli.max_players = Some(
                        raw.parse()
                            .with_context(|| format!("--max-players {raw} is not a number"))?,
                    );
                }
                "--session" => cli.session_id = Some(value()?),
                "--name" => cli.name = Some(value()?),
                "--config" | "-c" => cli.config = Some(value()?),
                "--log-json" => cli.log_json = true,
                "--log-dir" => cli.log_dir = Some(value()?),
                "--admin-token" => cli.admin_token = Some(value()?),
                "--replication-rate" => {
                    let raw = value()?;
                    let rate: u16 = raw
                        .parse()
                        .ok()
                        .filter(|rate| (1..=asterune_server_core::TICK_RATE).contains(rate))
                        .with_context(|| {
                            format!(
                                "--replication-rate {raw} is not a rate from 1 to {}",
                                asterune_server_core::TICK_RATE
                            )
                        })?;
                    cli.replication_rate = Some(rate);
                }
                "--list-profiles" => cli.list_profiles = true,
                "--restore" => cli.restore = Some(PathBuf::from(value()?)),
                "--snapshot-request" => cli.snapshot_request = Some(PathBuf::from(value()?)),
                "--untrusted" => cli.untrusted = true,
                "--help" | "-h" => cli.help = true,
                "--version" | "-V" => cli.version = true,
                other => bail!("unknown option {other}\n\n{USAGE}"),
            }
        }
        Ok(cli)
    }
}

fn pick<T>(
    cli: Option<T>,
    environment: Option<T>,
    file: Option<T>,
    exported: Option<T>,
) -> Option<T> {
    cli.or(environment).or(file).or(exported)
}

fn from_environment(name: &str) -> Option<String> {
    let key = format!(
        "ASTERUNE_SERVER_{}",
        name.to_ascii_uppercase().replace('-', "_")
    );
    std::env::var(key)
        .ok()
        .filter(|value| !value.trim().is_empty())
}

#[derive(Clone, Debug)]
pub struct Settings {
    pub game: Option<PathBuf>,
    pub place: Option<String>,
    pub profile: ServerProfile,
    pub listen: String,
    pub status_listen: Option<String>,
    pub web: Option<WebConfig>,
    pub max_players: usize,
    pub max_players_named: bool,
    pub session_id: Option<String>,
    pub name: String,
    pub name_named: bool,
    pub log_json: bool,
    pub log_dir: Option<std::path::PathBuf>,
    pub http_private_networks: bool,
    pub admin_token: Option<String>,
    pub replication_rate: Option<u16>,
    pub rate_limits: asterune_server_core::RateLimits,
    pub simulation: asterune_server_core::SimulationSettings,
    pub settings: ServerSettings,
}

fn web_listener(cli: &Cli, operator: &OperatorConfig) -> Result<Option<WebConfig>> {
    let file = |cli: &Option<String>, name: &str, operator: &Option<String>| {
        pick(cli.clone(), from_environment(name), operator.clone(), None)
    };
    let listen = file(&cli.web_listen, "web", &operator.web_listen);
    let chain = file(
        &cli.web_certificate,
        "web_certificate",
        &operator.web_certificate,
    );
    let key = file(&cli.web_key, "web_key", &operator.web_key);
    let certificate = match (chain, key) {
        (Some(chain), Some(key)) => Some(Certificate {
            chain: chain.into(),
            key: key.into(),
        }),
        (None, None) => None,
        _ => bail!("--web-certificate and --web-key go together"),
    };
    let proxies = file(&cli.web_proxy, "web_proxy", &operator.web_proxy)
        .iter()
        .flat_map(|proxies| proxies.split(','))
        .map(|proxy| proxy.trim().parse().context("--web-proxy"))
        .collect::<Result<Vec<_>>>()?;
    match listen {
        Some(bind) => Ok(Some(WebConfig {
            bind,
            certificate,
            proxies,
        })),
        None if certificate.is_some() => bail!("--web-certificate is for --web, which is off"),
        None if !proxies.is_empty() => bail!("--web-proxy is for --web, which is off"),
        None => Ok(None),
    }
}

pub const DEFAULT_LISTEN: &str = "0.0.0.0:27015";

pub fn resolve(cli: Cli, root: &Path) -> Result<Settings> {
    let operator: OperatorConfig = {
        let named = cli.config.clone().map(PathBuf::from);
        let path = named.clone().unwrap_or_else(|| root.join(OPERATOR_FILE));
        match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .with_context(|| format!("{} is not a server config file", path.display()))?,
            Err(error) if named.is_some() => {
                return Err(anyhow::Error::from(error)
                    .context(format!("failed to read {}", path.display())));
            }
            Err(_) => OperatorConfig::default(),
        }
    };

    let settings = profiles::read(root)?;
    let profile_id = pick(
        cli.profile.clone(),
        from_environment("profile"),
        operator.profile.clone(),
        None,
    );
    let profile = match &profile_id {
        Some(id) => settings
            .get(id)
            .with_context(|| {
                format!(
                    "this game defines no server profile called {id:?}. It defines: {}",
                    settings
                        .profiles
                        .iter()
                        .map(|profile| profile.id.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })?
            .clone(),
        None => settings.default_profile().clone(),
    };

    let named_max_players = pick(
        cli.max_players,
        from_environment("max_players").and_then(|value| value.parse().ok()),
        operator.max_players,
        None,
    );
    let max_players_named = named_max_players.is_some();
    let max_players = named_max_players
        .unwrap_or(profile.max_players)
        .clamp(1, asterune_server_core::MAX_PLAYERS);

    let named_name = pick(
        cli.name.clone(),
        from_environment("name"),
        operator.name.clone(),
        None,
    );

    let place = pick(
        cli.place.clone(),
        from_environment("place"),
        operator.place.clone(),
        None,
    )
    .or_else(|| profile.default_place().map(str::to_owned));

    let game = pick(
        cli.game.clone(),
        from_environment("game"),
        operator.game.clone(),
        None,
    )
    .map(PathBuf::from)
    .map(|path| {
        if path.is_absolute() {
            path
        } else {
            root.join(path)
        }
    })
    .or_else(|| find_game(root));

    Ok(Settings {
        game,
        place,
        listen: pick(
            cli.listen.clone(),
            from_environment("listen"),
            operator.listen.clone(),
            None,
        )
        .unwrap_or_else(|| DEFAULT_LISTEN.to_owned()),
        status_listen: pick(
            cli.status_listen.clone(),
            from_environment("status"),
            operator.status_listen.clone(),
            None,
        ),
        web: web_listener(&cli, &operator)?,
        max_players,
        max_players_named,
        session_id: pick(
            cli.session_id.clone(),
            from_environment("session"),
            operator.session_id.clone(),
            None,
        ),
        name: named_name
            .clone()
            .unwrap_or_else(|| "Asterune Game".to_owned()),
        name_named: named_name.is_some(),
        log_json: cli.log_json || from_environment("log_json").is_some_and(|value| value != "0"),
        log_dir: cli
            .log_dir
            .clone()
            .or_else(|| from_environment("log_dir"))
            .map(std::path::PathBuf::from),
        http_private_networks: pick(
            None,
            from_environment("http_private_networks").map(|value| value != "0"),
            operator.http_private_networks,
            Some(profile.http_private_networks),
        )
        .unwrap_or(false),
        admin_token: pick(
            cli.admin_token.clone(),
            from_environment("admin_token"),
            operator.admin_token.clone(),
            None,
        )
        .filter(|token| !token.trim().is_empty()),
        replication_rate: pick(
            cli.replication_rate,
            from_environment("replication_rate").and_then(|value| value.parse().ok()),
            operator.replication_rate,
            None,
        )
        .map(|rate| rate.clamp(1, asterune_server_core::TICK_RATE)),
        rate_limits: operator.rate_limits.unwrap_or_default().sane(),
        simulation: {
            operator.simulation.validate().map_err(anyhow::Error::msg)?;
            operator.simulation
        },
        profile,
        settings,
    })
}

fn find_game(root: &Path) -> Option<PathBuf> {
    for name in ["game.server.astg", "game.astg", "place.astx", "game.astra"] {
        let path = root.join(name);
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

impl Settings {
    pub fn place_source(&self) -> Result<asterune_server_core::PlaceSource> {
        let Some(game) = &self.game else {
            bail!(
                "no game to run: put one beside this executable as game.server.astg, or name it \
                 with --game"
            );
        };
        if !game.is_file() {
            bail!("{} is not a file", game.display());
        }
        let path = game.display().to_string();
        let extension = game
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or_default();
        Ok(match extension {
            "astg" => asterune_server_core::PlaceSource {
                bundle_path: Some(path),
                start_place: self.place.clone(),
                ..Default::default()
            },
            "astx" => asterune_server_core::PlaceSource {
                place_path: Some(path),
                ..Default::default()
            },
            "astra" | "lua" => asterune_server_core::PlaceSource {
                script_path: Some(path),
                ..Default::default()
            },
            other => bail!(
                "{} is a .{other}, and a server runs a .astg game, a .astx place or a .astra script",
                game.display()
            ),
        })
    }

    pub fn join_warning(&self) -> Option<String> {
        (self.profile.join_policy == JoinPolicyKind::Reserved).then(|| {
            format!(
                "profile {:?} says its sessions are reserved, and this server has no token \
                 authority configured, so anybody who can reach {} can join",
                self.profile.id, self.listen
            )
        })
    }

    pub fn http_policy(&self) -> asterune_server_core::EgressPolicy {
        asterune_server_core::EgressPolicy {
            enabled: self.profile.http,
            allow_private_networks: self.http_private_networks,
            allowed_hosts: self.profile.http_hosts.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        asterune_testkit::scratch(&format!("server-config-{tag}"))
    }

    fn args(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn cli_parses_flags() {
        let cli = Cli::parse(args(
            "--game game.server.astg --place zombies-city --profile zombies \
             --listen 0.0.0.0:27015 --max-players 8 --untrusted",
        ))
        .unwrap();
        assert_eq!(cli.game.as_deref(), Some("game.server.astg"));
        assert_eq!(cli.place.as_deref(), Some("zombies-city"));
        assert_eq!(cli.profile.as_deref(), Some("zombies"));
        assert_eq!(cli.listen.as_deref(), Some("0.0.0.0:27015"));
        assert_eq!(cli.max_players, Some(8));
        assert!(cli.untrusted);
        assert!(!Cli::parse(args("--max-players 8")).unwrap().untrusted);

        assert!(Cli::parse(args("--nonsense")).is_err());
        assert!(
            Cli::parse(args("--listen"))
                .unwrap_err()
                .to_string()
                .contains("needs a value")
        );
        assert!(Cli::parse(args("--max-players lots")).is_err());
    }

    #[test]
    fn config_layer_precedence() {
        let root = scratch("layers");
        std::fs::write(
            root.join(profiles::PROFILES_FILE),
            r#"{"formatVersion": 1, "profiles": {"lobby": {"maxPlayers": 32, "places": ["menu"]}}}"#,
        )
        .unwrap();
        std::fs::write(
            root.join(OPERATOR_FILE),
            r#"{"profile": "lobby", "listen": "0.0.0.0:7000", "maxPlayers": 20}"#,
        )
        .unwrap();

        let settings = resolve(Cli::default(), &root).unwrap();
        assert_eq!(settings.profile.id, "lobby");
        assert_eq!(settings.listen, "0.0.0.0:7000");
        assert_eq!(
            settings.max_players, 20,
            "the operator's count beats the project's 32"
        );
        assert_eq!(
            settings.place.as_deref(),
            Some("menu"),
            "the profile's first place"
        );

        let settings = resolve(
            Cli::parse(args("--max-players 4 --listen 127.0.0.1:1234")).unwrap(),
            &root,
        )
        .unwrap();
        assert_eq!(settings.max_players, 4);
        assert_eq!(settings.listen, "127.0.0.1:1234");
        assert_eq!(
            settings.profile.id, "lobby",
            "the file still chose the profile"
        );

        let error = resolve(Cli::parse(args("--profile arena")).unwrap(), &root)
            .unwrap_err()
            .to_string();
        assert!(error.contains("arena"), "{error}");
        assert!(error.contains("lobby"), "{error}");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn server_finds_adjacent_game() {
        let root = scratch("beside");
        let settings = resolve(Cli::default(), &root).unwrap();
        assert!(settings.game.is_none());
        assert!(
            settings
                .place_source()
                .unwrap_err()
                .to_string()
                .contains("no game to run")
        );

        std::fs::write(root.join("game.server.astg"), b"bundle").unwrap();
        let settings = resolve(Cli::default(), &root).unwrap();
        assert_eq!(
            settings.game.as_deref(),
            Some(root.join("game.server.astg").as_path())
        );
        let source = settings.place_source().unwrap();
        assert!(source.bundle_path.is_some());
        assert_eq!(settings.listen, DEFAULT_LISTEN);

        std::fs::write(root.join("other.astx"), b"place").unwrap();
        let settings = resolve(Cli::parse(args("--game other.astx")).unwrap(), &root).unwrap();
        assert_eq!(
            settings.game.as_deref(),
            Some(root.join("other.astx").as_path())
        );
        assert!(settings.place_source().unwrap().place_path.is_some());

        std::fs::write(root.join("notes.txt"), b"hello").unwrap();
        let settings = resolve(Cli::parse(args("--game notes.txt")).unwrap(), &root).unwrap();
        assert!(
            settings
                .place_source()
                .unwrap_err()
                .to_string()
                .contains(".txt")
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn reserved_profile_without_authority_warns() {
        let root = scratch("reserved");
        std::fs::write(
            root.join(profiles::PROFILES_FILE),
            r#"{"formatVersion": 1, "profiles": {"match": {"joinPolicy": "reserved"}}}"#,
        )
        .unwrap();
        let settings = resolve(Cli::parse(args("--profile match")).unwrap(), &root).unwrap();
        let warning = settings
            .join_warning()
            .expect("a reserved profile with no authority warns");
        assert!(warning.contains("anybody"), "{warning}");
        let settings = resolve(Cli::default(), &root).unwrap();
        assert!(settings.join_warning().is_none());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn operator_admin_and_rate_settings() {
        let root = scratch("admin-rates");
        std::fs::write(
            root.join(OPERATOR_FILE),
            r#"{
                "adminToken": "file-token",
                "replicationRate": 90,
                "rateLimits": {"control": {"perSecond": 2, "burst": 4}}
            }"#,
        )
        .unwrap();
        let settings = resolve(Cli::default(), &root).unwrap();
        assert_eq!(settings.admin_token.as_deref(), Some("file-token"));
        assert_eq!(
            settings.replication_rate,
            Some(60),
            "clamped to the tick rate"
        );
        assert_eq!(
            settings.rate_limits.control,
            asterune_server_core::RateLimit::new(2.0, 4.0)
        );
        assert_eq!(
            settings.rate_limits.remote,
            asterune_server_core::RateLimits::default().remote
        );

        let settings = resolve(
            Cli::parse(args("--admin-token cli-token --replication-rate 30")).unwrap(),
            &root,
        )
        .unwrap();
        assert_eq!(settings.admin_token.as_deref(), Some("cli-token"));
        assert_eq!(settings.replication_rate, Some(30));
        assert!(Cli::parse(args("--replication-rate 0")).is_err());
        assert!(Cli::parse(args("--replication-rate 61")).is_err());

        std::fs::write(
            root.join(OPERATOR_FILE),
            r#"{"rateLimits": {"controls": {}}}"#,
        )
        .unwrap();
        assert!(
            resolve(Cli::default(), &root).is_err(),
            "a misspelt kind is an error"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn simulation_overrides_keep_defaults_and_reject_invalid_values() {
        let root = scratch("simulation");
        let path = root.join(OPERATOR_FILE);
        std::fs::write(
            &path,
            r#"{"simulation":{"motionRate":45,"physicsAuthority":"Proximity"}}"#,
        )
        .unwrap();
        let settings = resolve(Cli::default(), &root).unwrap().simulation;
        assert_eq!(settings.motion_rate, 45);
        assert_eq!(
            settings.physics_authority,
            asterune_server_core::PhysicsAuthority::Proximity
        );
        assert!(settings.player_collisions);
        assert_eq!(settings.max_extrapolation_ms, 100);
        for invalid in [
            r#"{"motionRate":61}"#,
            r#"{"maxExtrapolationMs":251}"#,
            r#"{"playerCollision":true}"#,
        ] {
            std::fs::write(&path, format!(r#"{{"simulation":{invalid}}}"#)).unwrap();
            assert!(resolve(Cli::default(), &root).is_err(), "{invalid}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn web_listener_reads_certificate_and_proxies() {
        let root = scratch("web");
        let web = |line: &str| resolve(Cli::parse(args(line)).unwrap(), &root).map(|made| made.web);
        assert!(web("").unwrap().is_none(), "off unless asked for");
        let plain = web("--web 127.0.0.1:8443").unwrap().unwrap();
        assert_eq!(plain.bind, "127.0.0.1:8443");
        assert!(plain.certificate.is_none());

        assert!(plain.proxies.is_empty());

        std::fs::write(
            root.join(OPERATOR_FILE),
            serde_json::json!({
                "webListen": "0.0.0.0:443",
                "webCertificate": "/tls/chain.pem",
                "webKey": "/tls/key.pem",
                "webProxy": "10.0.0.0/8, ::1",
            })
            .to_string(),
        )
        .unwrap();
        let encrypted = web("").unwrap().unwrap();
        assert_eq!(encrypted.bind, "0.0.0.0:443");
        assert_eq!(
            encrypted.certificate,
            Some(Certificate {
                chain: "/tls/chain.pem".into(),
                key: "/tls/key.pem".into(),
            })
        );
        assert_eq!(
            encrypted.proxies,
            ["10.0.0.0/8", "::1"].map(|proxy| proxy.parse().unwrap())
        );
        std::fs::remove_file(root.join(OPERATOR_FILE)).unwrap();

        for refused in [
            "--web 0.0.0.0:443 --web-certificate chain.pem",
            "--web 0.0.0.0:443 --web-key key.pem",
            "--web-certificate chain.pem --web-key key.pem",
            "--web 0.0.0.0:443 --web-proxy proxy.internal",
            "--web-proxy 10.0.0.1",
        ] {
            assert!(web(refused).is_err(), "{refused}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn invalid_operator_config_returns_error() {
        let root = scratch("operator");
        assert!(
            resolve(Cli::default(), &root).is_ok(),
            "no file is not an error"
        );
        std::fs::write(root.join(OPERATOR_FILE), "{ not json").unwrap();
        assert!(
            resolve(Cli::default(), &root)
                .unwrap_err()
                .to_string()
                .contains("server config file")
        );
        std::fs::remove_file(root.join(OPERATOR_FILE)).unwrap();
        let error = resolve(
            Cli::parse(args("--config /nowhere/server.json")).unwrap(),
            &root,
        )
        .unwrap_err();
        assert!(
            error.to_string().contains("/nowhere/server.json"),
            "{error}"
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
