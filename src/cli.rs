mod handler;
#[cfg(target_os = "macos")]
mod singbox_dns;
mod utils;
mod widgets;

pub use handler::handle_cli;

#[derive(clap::Parser)]
#[cfg_attr(debug_assertions, derive(Debug))]
#[command(
    version = utils::PKG_VERSION,
    long_version = utils::FULL_VERSION,
    about,
    after_help=concat!("If you have any question or suggestion, please visit ", env!("CARGO_PKG_REPOSITORY"))
)]
/// Mihomo (Clash.Meta) TUI Client
///
/// A tool for mihomo, also support other Clash API
pub struct Cmds {
    #[command(subcommand)]
    pub(crate) command: Option<ArgCommand>,
    #[arg(long, require_equals=true, num_args=0..=1, default_missing_value=None)]
    // `clashtui --generate-shell-completion` in fact get `Some(None)`
    // while `clashtui` get `None`
    /// generate shell completion
    generate_shell_completion: Option<Option<clap_complete::Shell>>,
    #[arg(long, require_equals = true)]
    /// specify the ClashTUI config directory
    pub config_dir: Option<std::path::PathBuf>,
    #[arg(long, short, action=clap::ArgAction::Count)]
    /// increase log level, default is Warning
    pub verbose: u8,
    #[cfg(feature = "customized-theme")]
    #[arg(long)]
    /// allow theme change without restart
    load_theme_realtime: bool,
}

/// Parse args, also handle envs(like `CLASHTUI_CONFIG_DIR`)
pub fn from_env() -> Cmds {
    use clap::Parser;
    let instance = Cmds::parse();

    Cmds {
        config_dir: instance
            .config_dir
            .or(std::env::var_os("CLASHTUI_CONFIG_DIR").map(std::path::PathBuf::from)),
        ..instance
    }
}

impl Cmds {
    /// `--generate_shell_completion` and `migrate`
    pub fn handle_early_exit(self) -> Option<Self> {
        if let Some(generate_shell_completion) = self.generate_shell_completion {
            utils::gen_complete(generate_shell_completion);
            eprint!("generate completion success");
            return None;
        }

        #[cfg(target_os = "macos")]
        if let Some(ArgCommand::SingboxDarwinRun { config, args }) = self.command {
            let code = singbox_dns::run(&config, &args);
            std::process::exit(code);
        }

        #[cfg(feature = "customized-theme")]
        if self.load_theme_realtime {
            crate::tui::Theme::enable_realtime();
        }

        Some(self)
    }
}

#[derive(clap::Subcommand)]
#[cfg_attr(debug_assertions, derive(Debug))]
pub(crate) enum ArgCommand {
    /// profile related
    Profile {
        #[command(subcommand)]
        command: ProfileCommand,
    },
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    /// service related
    Service {
        #[command(subcommand)]
        command: ServiceCommand,
    },
    /// set proxy mode,
    /// leave empty to get current mode
    Mode {
        #[command(subcommand)]
        mode: Option<ModeCommand>,
    },
    /// check for update
    Update {
        /// check ci/alpha release instead
        #[arg(long, short = 'c')]
        ci: bool,
        /// target to check
        #[command(subcommand)]
        target: Target,
    },
    #[cfg(target_os = "macos")]
    #[command(name = "singbox-darwin-run", hide = true)]
    SingboxDarwinRun {
        #[arg(long)]
        config: std::path::PathBuf,
        #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
}

#[derive(Debug, clap::Subcommand)]
pub(crate) enum Target {
    /// check for ClashTUI
    Clashtui,
    /// check for Mihomo
    Mihomo,
}

#[derive(clap::Subcommand)]
#[cfg_attr(debug_assertions, derive(Debug))]
pub(crate) enum ModeCommand {
    /// rule
    Rule,
    /// direct
    Direct,
    /// global
    Global,
}

#[derive(Clone, clap::ValueEnum)]
#[cfg_attr(debug_assertions, derive(Debug))]
pub(crate) enum ProfileTypeFilter {
    /// file-based profiles
    File,
    /// URL-based profiles
    Url,
    /// template-based profiles
    Template,
    /// sing-box profiles
    Singbox,
}

impl ProfileTypeFilter {
    fn matches(&self, dtype: &crate::config::database::ProfileType) -> bool {
        matches!(
            (self, dtype),
            (
                ProfileTypeFilter::File,
                crate::config::database::ProfileType::File
            ) | (
                ProfileTypeFilter::Url,
                crate::config::database::ProfileType::Url(_)
            ) | (
                ProfileTypeFilter::Template,
                crate::config::database::ProfileType::Template { .. },
            ) | (
                ProfileTypeFilter::Singbox,
                crate::config::database::ProfileType::Singbox
            )
        )
    }
}

#[derive(clap::Subcommand)]
#[cfg_attr(debug_assertions, derive(Debug))]
pub(crate) enum ProfileCommand {
    /// update the selected profile or all
    Update {
        /// update all profiles,
        /// this will also update config clash is using,
        /// while --name does not
        #[arg(short, long)]
        all: bool,
        /// the profile name
        #[arg(short, long)]
        name: Option<String>,
        /// update profile with proxy
        #[arg(long)]
        with_proxy: bool,
        /// update profile with proxyprovider removed
        #[arg(long)]
        without_proxyprovider: bool,
        /// filter by profile type
        #[arg(long, value_enum)]
        r#type: Option<ProfileTypeFilter>,
    },
    /// select profile
    Select {
        /// the profile name
        #[arg(short, long)]
        name: Option<String>,
    },
    /// list all profile
    List {
        /// without domain hint
        #[arg(long)]
        name_only: bool,
        /// filter by profile type
        #[arg(long, value_enum)]
        r#type: Option<ProfileTypeFilter>,
    },
}

#[derive(clap::Subcommand)]
#[cfg_attr(debug_assertions, derive(Debug))]
pub(crate) enum ServiceCommand {
    /// start/restart service, can be soft
    Restart {
        /// restart by send POST request to mihomo
        #[arg(short, long)]
        soft: bool,
    },
    /// stop service
    Stop,
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use clap::{CommandFactory, Parser};

    #[test]
    fn singbox_darwin_run_parses_plist_argv() {
        let cmd = Cmds::try_parse_from([
            "clashtui",
            "singbox-darwin-run",
            "--config",
            "/usr/local/opt/clashtui/sing-box/config/config.json",
            "--",
            "/usr/local/opt/clashtui/sing-box/sing-box",
            "-D",
            "/usr/local/opt/clashtui/sing-box/config",
            "-c",
            "/usr/local/opt/clashtui/sing-box/config/config.json",
            "run",
        ])
        .unwrap();

        match cmd.command {
            Some(ArgCommand::SingboxDarwinRun { config, args }) => {
                assert_eq!(
                    config,
                    std::path::PathBuf::from("/usr/local/opt/clashtui/sing-box/config/config.json")
                );
                assert_eq!(
                    args,
                    vec![
                        "/usr/local/opt/clashtui/sing-box/sing-box",
                        "-D",
                        "/usr/local/opt/clashtui/sing-box/config",
                        "-c",
                        "/usr/local/opt/clashtui/sing-box/config/config.json",
                        "run",
                    ]
                );
            }
            _ => panic!("expected SingboxDarwinRun subcommand"),
        }
    }

    #[test]
    fn singbox_darwin_run_is_hidden_from_help() {
        let help = Cmds::command().render_help().to_string();
        assert!(!help.contains("singbox-darwin-run"));
    }
}

// use crate::backend::Mode;
// impl From<ModeCommand> for Mode {
//     fn from(value: ModeCommand) -> Self {
//         match value {
//             ModeCommand::Rule => Mode::Rule,
//             ModeCommand::Direct => Mode::Direct,
//             ModeCommand::Global => Mode::Global,
//         }
//     }
// }
