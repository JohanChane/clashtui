use ratatui::{text::Text, widgets::Paragraph};

use super::dev::*;

newtype_tab!(@no_action StatusTab(Status));

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::config::{CONFIG, CoreType, singbox::SingboxInbound};
use crate::functions::restful::{self, types::ClashConfig};

type InboundStamp = (PathBuf, SystemTime, u64);

enum InboundRefresh {
    NotSingbox,
    Unchanged,
    Loaded {
        stamp: Option<InboundStamp>,
        inbounds: Option<Vec<SingboxInbound>>,
    },
}

fn read_inbounds_cached(path: &Path, cached: Option<&InboundStamp>) -> InboundRefresh {
    let Ok(meta) = std::fs::metadata(path) else {
        return InboundRefresh::Loaded {
            stamp: None,
            inbounds: None,
        };
    };
    let stamp = meta
        .modified()
        .ok()
        .map(|modified| (path.to_path_buf(), modified, meta.len()));
    if let (Some(prev), Some(curr)) = (cached, stamp.as_ref())
        && prev == curr
    {
        return InboundRefresh::Unchanged;
    }
    match crate::config::singbox::load_inbounds(path) {
        Ok(inbounds) => InboundRefresh::Loaded {
            stamp,
            inbounds: Some(inbounds),
        },
        Err(_) => InboundRefresh::Loaded {
            stamp: None,
            inbounds: None,
        },
    }
}

#[derive(Default)]
struct Status {
    config: Option<ClashConfig>,
    singbox_inbounds: Option<Vec<SingboxInbound>>,
    inbound_stamp: Option<InboundStamp>,
    version: Option<String>,
    error: Option<String>,
}

impl Page for Status {
    type Action = std::convert::Infallible;
    type State = ();
    const TITLE: &str = "Status";
    const TICK: Option<Duration> = Some(Duration::from_secs(5));

    fn tick_enabled(&self, monitor: &MonitorView) -> bool {
        monitor.status().ready().is_ok()
    }

    fn on_event(&mut self, event: &Event, cx: &mut EventCx<'_, Self>) {
        match event {
            Event::Shown
            | Event::Tick
            | Event::Core(CoreEvent::StatusChanged(_) | CoreEvent::ConfigChanged) => {
                if matches!(event, Event::Core(CoreEvent::ConfigChanged)) {
                    self.inbound_stamp = None;
                }
                match cx.monitor().status() {
                    CoreStatus::Ready { version } => {
                        self.version = Some(version);
                        self.error = None;
                        self.fetch_config(cx);
                    }
                    status => self.show(status),
                }
            }
            _ => {}
        }
    }

    fn on_action(
        &mut self,
        action: Self::Action,
        _cx: &mut ActionCx<'_, Self>,
        _state: &mut Self::State,
    ) {
        match action {}
    }

    fn render(
        &mut self,
        f: &mut Frame,
        area: Rect,
        _state: &mut Self::State,
        _focused: bool,
        _cx: &RenderCx<'_>,
    ) {
        let block = Block::bordered()
            .border_style(Theme::get().section("status").border)
            .title(Self::TITLE);
        let mut lines: Vec<String> = vec![];
        if let Some(ref ver) = self.version {
            lines.push(format!("core: {}", CONFIG.current_core()));
            lines.push(format!("version: {ver}"));
        }
        if let Some(cfg) = self.config.as_ref() {
            lines.extend(format_status_lines(
                cfg,
                CONFIG.current_core(),
                self.singbox_inbounds.as_deref(),
            ));
        }
        if lines.is_empty() {
            lines.push(
                self.error
                    .clone()
                    .unwrap_or_else(|| "Detecting core...".to_owned()),
            );
        } else if let Some(err) = &self.error {
            lines.push(err.clone());
        }
        let widget = Paragraph::new(Text::from_iter(lines)).block(block);
        f.render_widget(widget, area);
    }
}

impl Status {
    fn show(&mut self, status: CoreStatus) {
        self.version = None;
        self.config = None;
        self.singbox_inbounds = None;
        self.inbound_stamp = None;
        self.error = status.ready().err();
    }

    fn apply_inbound_refresh(&mut self, refresh: InboundRefresh) {
        match refresh {
            InboundRefresh::NotSingbox => {
                self.singbox_inbounds = None;
                self.inbound_stamp = None;
            }
            InboundRefresh::Unchanged => {}
            InboundRefresh::Loaded { stamp, inbounds } => {
                self.inbound_stamp = stamp;
                self.singbox_inbounds = inbounds;
            }
        }
    }

    fn fetch_config(&mut self, cx: &mut EventCx<'_, Self>) {
        let core = CONFIG.current_core();
        let singbox_config_path = (core == CoreType::Singbox)
            .then(|| CONFIG.cfg_file.singbox.core.config_path.clone())
            .filter(|path| !path.is_empty());
        let cached_stamp = self
            .singbox_inbounds
            .is_some()
            .then(|| self.inbound_stamp.clone())
            .flatten();
        async move {
            let (config, refresh) = tri!(
                tokio::task::spawn_blocking(move || {
                    let config = restful::config::fetch()?;
                    let refresh = match singbox_config_path.as_deref() {
                        Some(path) => read_inbounds_cached(Path::new(path), cached_stamp.as_ref()),
                        None => InboundRefresh::NotSingbox,
                    };
                    Ok::<_, anyhow::Error>((config, refresh))
                })
                .await
                .unwrap(),
                or_set
            );
            wrapper(move |content: &mut Self| {
                if CONFIG.current_core() != core {
                    return;
                }
                content.config = Some(config);
                content.apply_inbound_refresh(refresh);
                content.error = None;
            })
        }
        .spawn_at(cx);
    }
}

fn format_status_lines(
    cfg: &ClashConfig,
    core: CoreType,
    singbox_inbounds: Option<&[SingboxInbound]>,
) -> Vec<String> {
    let mut lines = vec![format!("mode:{}", cfg.mode)];

    if core == CoreType::Singbox {
        if let Some(ref v) = cfg.log_level {
            lines.push(format!("log_level:{v}"));
        }
        if let Some(inbounds) = singbox_inbounds {
            let mut has_tun = false;
            for inbound in inbounds {
                if matches!(inbound, SingboxInbound::Tun { .. }) {
                    has_tun = true;
                    lines.push(inbound.to_string());
                }
            }
            if !has_tun {
                lines.push("tun:off".to_owned());
            }
            for inbound in inbounds {
                if matches!(inbound, SingboxInbound::Listener { .. }) {
                    lines.push(inbound.to_string());
                }
            }
        } else {
            if let Some(ref v) = cfg.tun {
                lines.push(format!("tun:{v}"));
            }
            push_nonzero_ports(cfg, &mut lines);
        }
        if let Some(ref v) = cfg.mode_list {
            lines.push(format!("mode_list:{}", v.join(", ")));
        }
        return lines;
    }

    if let Some(ref v) = cfg.tun {
        lines.push(format!("tun:{v}"));
    }
    if let Some(ref v) = cfg.log_level {
        lines.push(format!("log_level:{v}"));
    }
    if let Some(ref v) = cfg.bind_address {
        lines.push(format!("bind_address:{v}"));
    }
    if let Some(v) = cfg.allow_lan {
        lines.push(format!("allow_lan:{v}"));
    }
    if let Some(v) = cfg.ipv6 {
        lines.push(format!("ipv6:{v}"));
    }
    if let Some(ref v) = cfg.global_client_fingerprint {
        lines.push(format!("global_client_fingerprint:{v}"));
    }
    if let Some(v) = cfg.tcp_concurrent {
        lines.push(format!("tcp_concurrent:{v}"));
    }
    if let Some(ref v) = cfg.global_ua {
        lines.push(format!("global_ua:{v}"));
    }
    if let Some(ref v) = cfg.dns {
        lines.push(format!("dns:{v}"));
    }
    if let Some(v) = cfg.geodata_mode {
        lines.push(format!("geodata_mode:{v}"));
    }
    if let Some(v) = cfg.unified_delay {
        lines.push(format!("unified_delay:{v}"));
    }
    if let Some(v) = cfg.geo_auto_update {
        lines.push(format!("geo_auto_update:{v}"));
    }
    if let Some(v) = cfg.geo_update_interval {
        lines.push(format!("geo_update_interval:{v}"));
    }
    if let Some(ref v) = cfg.find_process_mode {
        lines.push(format!("find_process_mode:{v}"));
    }
    push_nonzero_ports(cfg, &mut lines);
    if let Some(ref v) = cfg.mode_list {
        lines.push(format!("mode_list:{}", v.join(", ")));
    }

    lines
}

fn push_nonzero_ports(cfg: &ClashConfig, lines: &mut Vec<String>) {
    for (name, port) in [
        ("port", cfg.port),
        ("socks_port", cfg.socks_port),
        ("redir_port", cfg.redir_port),
        ("tproxy_port", cfg.tproxy_port),
        ("mixed_port", cfg.mixed_port),
    ] {
        if let Some(v) = port.filter(|&v| v != 0) {
            lines.push(format!("{name}:{v}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load_singbox_config() -> ClashConfig {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/apidata/sing-box/configs.json"
        );
        let data = std::fs::read_to_string(path).unwrap();
        serde_json::from_str(&data).unwrap()
    }

    fn load_mihomo_config() -> ClashConfig {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/apidata/mihomo/configs.json"
        );
        let data = std::fs::read_to_string(path).unwrap();
        serde_json::from_str(&data).unwrap()
    }

    #[test]
    fn singbox_status_lines_with_inbounds() {
        let cfg = load_singbox_config();
        let inbounds = vec![
            SingboxInbound::Listener {
                inbound_type: "mixed".into(),
                listen: Some("127.0.0.1".into()),
                listen_port: 2080,
            },
            SingboxInbound::Tun {
                stack: None,
                address: Some("172.18.0.1/30".into()),
            },
        ];
        let lines = format_status_lines(&cfg, CoreType::Singbox, Some(&inbounds));
        assert_eq!(
            lines,
            vec![
                "mode:Rule",
                "log_level:error",
                "tun:on (172.18.0.1/30)",
                "mixed:127.0.0.1:2080",
                "mode_list:Rule, Proxy, Direct",
            ]
        );
    }

    #[test]
    fn singbox_status_lines_without_tun_and_without_file() {
        let cfg = load_singbox_config();
        let inbounds = vec![SingboxInbound::Listener {
            inbound_type: "mixed".into(),
            listen: Some("127.0.0.1".into()),
            listen_port: 2080,
        }];
        assert_eq!(
            format_status_lines(&cfg, CoreType::Singbox, Some(&inbounds)),
            vec![
                "mode:Rule",
                "log_level:error",
                "tun:off",
                "mixed:127.0.0.1:2080",
                "mode_list:Rule, Proxy, Direct",
            ]
        );
        assert_eq!(
            format_status_lines(&cfg, CoreType::Singbox, None),
            vec![
                "mode:Rule",
                "log_level:error",
                "mode_list:Rule, Proxy, Direct",
            ]
        );
    }

    #[test]
    fn mihomo_status_lines_hide_zero_ports() {
        let cfg = load_mihomo_config();
        let lines = format_status_lines(&cfg, CoreType::Mihomo, None);
        assert!(lines.contains(&"tun:Mixed".to_string()));
        assert!(lines.contains(&"mixed_port:7890".to_string()));
        assert!(!lines.iter().any(|l| l.ends_with(":0")));
    }

    #[test]
    fn inbound_cache_reuses_unchanged_metadata_and_reloads_on_change_or_invalidation() {
        let dir = std::env::temp_dir().join(format!("clashtui-status-cache-{}", fastrand::u32(..)));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("config.json");
        std::fs::write(
            &file,
            r#"{"inbounds":[{"type":"mixed","listen":"127.0.0.1","listen_port":2080}]}"#,
        )
        .unwrap();

        let mut status = Status::default();
        let first = read_inbounds_cached(&file, status.inbound_stamp.as_ref());
        assert!(matches!(first, InboundRefresh::Loaded { .. }));
        status.apply_inbound_refresh(first);
        assert!(status.inbound_stamp.is_some());
        assert_eq!(status.singbox_inbounds.as_ref().unwrap().len(), 1);

        // Unchanged metadata skips re-reading the file.
        let second = read_inbounds_cached(&file, status.inbound_stamp.as_ref());
        assert!(matches!(second, InboundRefresh::Unchanged));
        status.apply_inbound_refresh(second);
        assert_eq!(status.singbox_inbounds.as_ref().unwrap().len(), 1);

        // Changing file size/content reloads inbounds.
        std::fs::write(
            &file,
            r#"{"inbounds":[{"type":"mixed","listen":"127.0.0.1","listen_port":2080},{"type":"tun"}]}"#,
        )
        .unwrap();
        let third = read_inbounds_cached(&file, status.inbound_stamp.as_ref());
        assert!(matches!(third, InboundRefresh::Loaded { .. }));
        status.apply_inbound_refresh(third);
        assert_eq!(status.singbox_inbounds.as_ref().unwrap().len(), 2);

        // Invalidating inbound_stamp forces a reload even without file changes.
        status.inbound_stamp = None;
        let fourth = read_inbounds_cached(&file, status.inbound_stamp.as_ref());
        assert!(matches!(fourth, InboundRefresh::Loaded { .. }));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
