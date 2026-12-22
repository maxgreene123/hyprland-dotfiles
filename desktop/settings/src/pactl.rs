//! Sound through `pactl` (pipewire-pulse): `pactl -f json` lists for
//! reading, plain `pactl set-*` for changes. Parsing is pure; `load` and
//! the setters block, so call them from a worker thread.

use serde_json::Value;

use crate::system;

/// An output (sink) or input (source).
#[derive(Debug, Clone, PartialEq)]
pub struct Device {
    pub name: String,
    pub description: String,
    /// Average of the channels, in percent (100 = 0 dB).
    pub volume: u32,
    /// Raw volume of each channel (`NORM` = 100 %), in the order `pactl`
    /// takes them.
    pub channels: Vec<f64>,
    pub mute: bool,
}

/// An app playing sound (sink input).
#[derive(Debug, Clone, PartialEq)]
pub struct Stream {
    pub index: u32,
    pub app: String,
    pub media: String,
    pub icon: Option<String>,
    pub volume: u32,
    pub channels: Vec<f64>,
    pub mute: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Snapshot {
    pub sinks: Vec<Device>,
    pub sources: Vec<Device>,
    pub streams: Vec<Stream>,
    pub default_sink: String,
    pub default_source: String,
}

/// Raw volume of a channel at 100 %.
const NORM: f64 = 65536.0;
/// The loudest a change makes a channel, in percent.
const MAX_PERCENT: u32 = 150;

fn average(raw: &[f64]) -> f64 {
    raw.iter().sum::<f64>() / raw.len().max(1) as f64
}

/// The average channel volume of a `volume` object in percent, from the
/// raw values.
fn volume_percent(volume: &Value) -> u32 {
    let raw: Vec<f64> = volume
        .as_object()
        .map(|channels| {
            channels
                .values()
                .filter_map(|c| c.get("value")?.as_f64())
                .collect()
        })
        .unwrap_or_default();
    (average(&raw) / NORM * 100.0).round().clamp(0.0, 1000.0) as u32
}

/// The raw volume of each channel, in the order of `channel_map`; empty if
/// that does not fit the `volume` object.
fn channel_volumes(item: &Value) -> Vec<f64> {
    let volume = |channel| item.get("volume")?.get(channel)?.get("value")?.as_f64();
    let map = text(item, "channel_map").unwrap_or_default();
    let volumes: Option<Vec<f64>> = map.split(',').map(volume).collect();
    volumes.unwrap_or_default()
}

fn list(json: &str) -> Result<Vec<Value>, String> {
    match serde_json::from_str(json) {
        Ok(Value::Array(items)) => Ok(items),
        Ok(_) => Err("pactl: expected a list".into()),
        Err(err) => Err(format!("pactl: {err}")),
    }
}

fn text(item: &Value, key: &str) -> Option<String> {
    item.get(key)?
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn property(item: &Value, key: &str) -> Option<String> {
    text(item.get("properties")?, key)
}

/// Parses `pactl -f json list sinks` or `… sources`. Monitor sources (the
/// "Monitor of …" loopbacks of every output) are left out.
fn parse_devices(json: &str) -> Result<Vec<Device>, String> {
    Ok(list(json)?
        .iter()
        .filter(|item| {
            property(item, "device.class").as_deref() != Some("monitor")
                && !text(item, "name").is_some_and(|n| n.ends_with(".monitor"))
        })
        .filter_map(|item| {
            let name = text(item, "name")?;
            Some(Device {
                description: text(item, "description").unwrap_or_else(|| name.clone()),
                volume: item.get("volume").map_or(0, volume_percent),
                channels: channel_volumes(item),
                mute: item.get("mute").and_then(Value::as_bool).unwrap_or(false),
                name,
            })
        })
        .collect())
}

/// Parses `pactl -f json list sink-inputs`.
fn parse_streams(json: &str) -> Result<Vec<Stream>, String> {
    Ok(list(json)?
        .iter()
        .filter_map(|item| {
            let index = u32::try_from(item.get("index")?.as_u64()?).ok()?;
            let app = property(item, "application.name")
                .or_else(|| property(item, "device.description"))
                .or_else(|| property(item, "node.name"))
                .unwrap_or_else(|| "Unknown app".into());
            Some(Stream {
                index,
                media: property(item, "media.name").unwrap_or_default(),
                icon: property(item, "application.icon_name"),
                volume: item.get("volume").map_or(0, volume_percent),
                channels: channel_volumes(item),
                mute: item.get("mute").and_then(Value::as_bool).unwrap_or(false),
                app,
            })
        })
        .collect())
}

/// `(default sink, default source)` from `pactl -f json info`.
fn parse_defaults(json: &str) -> Result<(String, String), String> {
    let info: Value = serde_json::from_str(json).map_err(|e| format!("pactl info: {e}"))?;
    Ok((
        text(&info, "default_sink_name").unwrap_or_default(),
        text(&info, "default_source_name").unwrap_or_default(),
    ))
}

/// True for `pactl subscribe` lines that can change what the page shows.
pub fn relevant_event(line: &str) -> bool {
    [
        " on sink ",
        " on source ",
        " on sink-input ",
        " on server ",
        " on card ",
    ]
    .iter()
    .any(|kind| line.contains(kind))
}

fn json(args: &[&str]) -> Result<String, String> {
    let mut full = vec!["-f", "json"];
    full.extend_from_slice(args);
    system::run("pactl", &full)
}

/// Reads everything the Sound page shows. Blocking.
pub fn load() -> Result<Snapshot, String> {
    let (default_sink, default_source) = parse_defaults(&json(&["info"])?)?;
    Ok(Snapshot {
        sinks: parse_devices(&json(&["list", "sinks"])?)?,
        sources: parse_devices(&json(&["list", "sources"])?)?,
        streams: parse_streams(&json(&["list", "sink-inputs"])?)?,
        default_sink,
        default_source,
    })
}

/// What a setter acts on.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    Sink(String),
    Source(String),
    Stream(u32),
}

impl Target {
    fn parts(&self) -> (&'static str, String) {
        match self {
            Target::Sink(name) => ("sink", name.clone()),
            Target::Source(name) => ("source", name.clone()),
            Target::Stream(index) => ("sink-input", index.to_string()),
        }
    }
}

/// `pactl` arguments for a volume change. `channels` are the volumes now:
/// with a left/right balance each channel gets its own, and `percent` is
/// their average, as on the bar.
pub fn volume_args(target: &Target, percent: u32, channels: &[f64]) -> Vec<String> {
    let (kind, id) = target.parts();
    let mut args = vec![format!("set-{kind}-volume"), id];
    let percent = percent.min(MAX_PERCENT);
    let loudest = channels.iter().copied().fold(0.0, f64::max);
    if channels.iter().all(|channel| *channel == loudest) {
        args.push(format!("{percent}%"));
        return args;
    }
    let raw = |percent: u32| f64::from(percent) / 100.0 * NORM;
    let factor = (raw(percent) / average(channels)).min(raw(MAX_PERCENT) / loudest);
    let scaled = channels.iter().map(|channel| (channel * factor).round());
    args.extend(scaled.map(|volume| volume.to_string()));
    args
}

pub fn mute_args(target: &Target, mute: bool) -> Vec<String> {
    let (kind, id) = target.parts();
    vec![
        format!("set-{kind}-mute"),
        id,
        if mute { "1" } else { "0" }.to_owned(),
    ]
}

/// `pactl set-default-sink` / `set-default-source`.
pub fn default_args(target: &Target) -> Option<Vec<String>> {
    match target {
        Target::Sink(name) => Some(vec!["set-default-sink".into(), name.clone()]),
        Target::Source(name) => Some(vec!["set-default-source".into(), name.clone()]),
        Target::Stream(_) => None,
    }
}

/// Runs a change. Blocking.
pub fn run(args: &[String]) -> Result<(), String> {
    system::run("pactl", args).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Captured with `pactl -f json …` on this desktop (pipewire-pulse
    // 1.6), trimmed to the keys the parser reads plus a few neighbours.
    const SINKS: &str = include_str!("../testdata/pactl/sinks.json");
    const SOURCES: &str = include_str!("../testdata/pactl/sources.json");
    const SINK_INPUTS: &str = include_str!("../testdata/pactl/sink-inputs.json");
    const INFO: &str = include_str!("../testdata/pactl/info.json");

    #[test]
    fn parses_sinks() {
        let sinks = parse_devices(SINKS).unwrap();
        assert_eq!(sinks.len(), 3);
        let analog = &sinks[1];
        assert_eq!(analog.name, "alsa_output.pci-0000_12_00.6.analog-stereo");
        assert_eq!(
            analog.description,
            "Ryzen HD Audio Controller Analog Stereo"
        );
        assert_eq!(analog.volume, 60);
        assert!(!analog.mute);
        assert_eq!(sinks[0].volume, 40);
    }

    #[test]
    fn sources_skip_monitors() {
        let sources = parse_devices(SOURCES).unwrap();
        let names: Vec<_> = sources.iter().map(|s| s.description.as_str()).collect();
        assert_eq!(
            names,
            [
                "Ryzen HD Audio Controller Analog Stereo",
                "Yeti Nano Analog Stereo"
            ]
        );
        assert_eq!(sources[1].volume, 50);
    }

    #[test]
    fn parses_streams_with_fallback_names() {
        let streams = parse_streams(SINK_INPUTS).unwrap();
        assert_eq!(streams.len(), 2);
        // No application.name: falls back to the node's description.
        assert_eq!((streams[0].index, streams[0].app.as_str()), (1232, "java"));
        assert_eq!(streams[1].app, "Discord");
        assert_eq!(streams[1].media, "Discord playback");
        assert_eq!(streams[1].volume, 100);
        assert_eq!(streams[1].icon, None);
    }

    #[test]
    fn parses_defaults() {
        let (sink, source) = parse_defaults(INFO).unwrap();
        assert_eq!(sink, "alsa_output.pci-0000_12_00.6.analog-stereo");
        assert!(source.starts_with("alsa_input.usb-Blue_Microphones_Yeti_Nano"));
    }

    #[test]
    fn bad_json_is_an_error() {
        assert!(parse_devices("{}").is_err());
        assert!(parse_streams("nope").is_err());
        assert!(parse_devices("[]").unwrap().is_empty());
    }

    #[test]
    fn volume_is_the_channel_average() {
        let volume = serde_json::json!({
            "front-left": { "value": 65536 },
            "front-right": { "value": 32768 }
        });
        assert_eq!(volume_percent(&volume), 75);
        assert_eq!(volume_percent(&serde_json::json!({})), 0);
    }

    /// `pactl` takes the volumes in the order of the channel map, not of
    /// the names.
    #[test]
    fn channels_are_in_map_order() {
        let mut item = serde_json::json!({
            "channel_map": "front-left,front-right,front-center,lfe",
            "volume": {
                "front-left": { "value": 1 },
                "front-right": { "value": 2 },
                "front-center": { "value": 3 },
                "lfe": { "value": 4 }
            }
        });
        assert_eq!(channel_volumes(&item), [1.0, 2.0, 3.0, 4.0]);
        // Not one volume per channel: no balance to keep.
        item["channel_map"] = "front-left,rear-left".into();
        assert!(channel_volumes(&item).is_empty());
        assert!(channel_volumes(&serde_json::json!({})).is_empty());
    }

    #[test]
    fn a_volume_change_keeps_the_balance() {
        let sink = Target::Sink("s".into());
        let args = |percent, channels: &[f64]| volume_args(&sink, percent, channels)[2..].to_vec();
        assert_eq!(args(75, &[65536.0, 32768.0]), ["65536", "32768"]);
        assert_eq!(args(30, &[65536.0, 32768.0]), ["26214", "13107"]);
        assert_eq!(args(100, &[0.0, 32768.0]), ["0", "98304"]); // one side only
        assert_eq!(args(0, &[65536.0, 32768.0]), ["0", "0"]);
        // No channel gets louder than the slider can go.
        assert_eq!(args(150, &[65536.0, 32768.0]), ["98304", "49152"]);
        // Without a balance one value does for all channels.
        assert_eq!(args(30, &[65536.0, 65536.0]), ["30%"]);
        assert_eq!(args(30, &[0.0, 0.0]), ["30%"]);
        assert_eq!(args(30, &[]), ["30%"]);
    }

    #[test]
    fn setter_arguments() {
        let sink = Target::Sink("alsa_output.x".into());
        assert_eq!(
            volume_args(&sink, 55, &[]),
            ["set-sink-volume", "alsa_output.x", "55%"]
        );
        assert_eq!(
            mute_args(&Target::Stream(1250), true),
            ["set-sink-input-mute", "1250", "1"]
        );
        assert_eq!(
            volume_args(&Target::Source("mic".into()), 400, &[]),
            ["set-source-volume", "mic", "150%"]
        );
        assert_eq!(
            default_args(&Target::Source("mic".into())).unwrap(),
            ["set-default-source", "mic"]
        );
        assert!(default_args(&Target::Stream(1)).is_none());
    }

    #[test]
    fn subscribe_events() {
        assert!(relevant_event("Event 'change' on sink #1188"));
        assert!(relevant_event("Event 'new' on sink-input #1251"));
        assert!(relevant_event("Event 'change' on server #-1"));
        assert!(!relevant_event("Event 'change' on client #1336"));
        assert!(!relevant_event("Event 'new' on source-output #77"));
    }
}
