use std::cmp::Reverse;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader};
use std::path::Path;
use std::sync::LazyLock;
use std::time::SystemTime;

use chrono::{DateTime, Local};
use regex::{Captures, Regex};

static FRAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?<fps>[0-9]+(?:\.[0-9]+)?) fps, (?<ms>[0-9]+(?:\.[0-9]+)?) ms/frame \((?<prep>[0-9]+(?:\.[0-9]+)?) preparing: copies (?<copies>[0-9]+(?:\.[0-9]+)?) ms .*?; (?<back>[0-9]+(?:\.[0-9]+)?) copying back.*?\), (?<draws>[0-9]+) draws/frame").unwrap()
});
static PENDING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(([0-9]+) being made\)").unwrap());
static MEMORY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"shared with the card ([0-9]+) MB in use").unwrap());
static VERSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bversion=(\S+)").unwrap());
static DARNER_EXECUTABLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)the title's command line line="?(.+?\.exe)"?$"#).unwrap());

pub struct Session {
    pub name: String,
    pub executable: Option<String>,
    pub started: String,
    pub samples: usize,
    pub fps: f64,
    pub low_fps: f64,
    pub p95: f64,
    pub slow: usize,
    pub max_ms: f64,
    pub compiling: usize,
    pub texture: usize,
    pub prep: Option<f64>,
    pub copies: Option<f64>,
    pub readback: Option<f64>,
    pub shared: Option<f64>,
    pub finished: bool,
}

pub fn read(darner_home: &Path, capture_root: &Path) -> Vec<Session> {
    let mut paths = Vec::new();
    for profile in [
        "",
        "motor-pc-personalizado",
        "zip-v2026.12.02.02",
        "refresh-sift",
        "refresh-sift-dlss",
    ] {
        let logs = darner_home.join(profile).join("logs");
        if let Ok(entries) = fs::read_dir(logs) {
            paths.extend(entries.filter_map(Result::ok).filter_map(|entry| {
                is_darner_log(entry.file_name().to_str()?).then(|| entry.path())
            }));
        }
    }
    if let Ok(entries) = fs::read_dir(capture_root) {
        paths.extend(
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.path().join("run.stderr.log")),
        );
    }

    let mut candidates: Vec<_> = paths
        .into_iter()
        .filter_map(|path| {
            let metadata = path.metadata().ok()?;
            if !metadata.is_file() || metadata.len() == 0 {
                return None;
            }
            let created = metadata.created().or_else(|_| metadata.modified()).ok()?;
            Some((created, path))
        })
        .collect();
    candidates.sort_by_key(|(created, _)| Reverse(*created));
    candidates
        .into_iter()
        .take(48)
        .filter_map(|(created, path)| summarize(&path, created).ok().flatten())
        .take(24)
        .collect()
}

fn is_darner_log(file_name: &str) -> bool {
    let file_name = file_name.to_ascii_lowercase();
    file_name.starts_with("darner-play-") && file_name.ends_with(".log")
}

fn summarize(path: &Path, created: SystemTime) -> io::Result<Option<Session>> {
    let Some(folder) = path.parent() else {
        return Ok(None);
    };
    let darner = path
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(is_darner_log);
    let (name, executable) = if darner {
        let name = match folder
            .parent()
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
        {
            Some("motor-pc-personalizado") => "Darner personalizado",
            Some("zip-v2026.12.02.02") => "Darner ZIP",
            _ => "Darner",
        };
        (name.to_owned(), None)
    } else {
        foxhound_identity(folder)
    };
    let created: DateTime<Local> = created.into();
    let started = created.format("%d/%m · %H:%M").to_string();
    summarize_log(
        BufReader::new(File::open(path)?),
        darner,
        name,
        executable,
        started,
        folder.join("exit.json").is_file(),
    )
}

fn foxhound_identity(folder: &Path) -> (String, Option<String>) {
    let identity = fs::read_to_string(folder.join("launch.json"))
        .ok()
        .and_then(|contents| serde_json::from_str::<serde_json::Value>(&contents).ok())
        .and_then(|launch| {
            let executable = launch.get("Executable")?.as_str()?;
            let mut parts = executable.rsplit(['\\', '/']);
            let file_name = parts.next().filter(|name| !name.is_empty())?;
            let build = match parts.next() {
                Some("runtime") => parts.next(),
                build => build,
            };
            Some((
                build.unwrap_or("Foxhound / VIctory").to_owned(),
                Some(file_name.to_owned()),
            ))
        });
    identity.unwrap_or_else(|| ("Foxhound / VIctory".to_owned(), None))
}

struct Sample {
    fps: f64,
    ms: f64,
    prep: f64,
    copies: f64,
    readback: f64,
    compiling: bool,
    texture_limit: bool,
}

fn number(captures: &Captures<'_>, group: &str) -> Option<f64> {
    let parsed: f64 = captures.name(group)?.as_str().parse().ok()?;
    parsed.is_finite().then_some(parsed)
}

fn sample(
    frame: &Captures<'_>,
    line: &str,
    shader_wait: bool,
    texture_limit: bool,
) -> Option<Sample> {
    if number(frame, "draws")? < 1000.0 {
        return None;
    }
    let pending = PENDING
        .captures(line)
        .is_some_and(|pending| pending[1].bytes().any(|digit| digit != b'0'));
    Some(Sample {
        fps: number(frame, "fps")?,
        ms: number(frame, "ms")?,
        prep: number(frame, "prep")?,
        copies: number(frame, "copies")?,
        readback: number(frame, "back")?,
        compiling: shader_wait || pending,
        texture_limit,
    })
}

fn summarize_log(
    mut log: impl BufRead,
    darner: bool,
    mut name: String,
    mut executable: Option<String>,
    started: String,
    mut finished: bool,
) -> io::Result<Option<Session>> {
    let mut samples = Vec::new();
    let mut shared: Option<f64> = None;
    let mut texture_limit = false;
    let mut shader_wait = false;
    let mut buffer = Vec::new();
    while log.read_until(b'\n', &mut buffer)? != 0 {
        let text = String::from_utf8_lossy(&buffer);
        let line = text.trim_end_matches(['\r', '\n']);
        if line.starts_with("# console=")
            && let Some(version) = VERSION.captures(line)
            && &version[1] != "unknown"
        {
            name.push_str(" · ");
            name.push_str(&version[1]);
        }
        if darner
            && executable.is_none()
            && line.contains("the title's command line line=")
            && let Some(engine) = DARNER_EXECUTABLE.captures(line)
        {
            executable = engine[1].rsplit(['\\', '/']).next().map(str::to_owned);
        }
        texture_limit |= line.contains("no room, new textures wait");
        shader_wait |= line.contains("a pass over the screen was waited for");
        finished |= line.contains("title suspended; ending the title");
        if line.contains("memory now:")
            && let Some(mem) = MEMORY
                .captures(line)
                .and_then(|memory| memory[1].parse::<f64>().ok())
            && mem.is_finite()
        {
            shared = Some(shared.map_or(mem, |highest| highest.max(mem)));
        }
        if line.contains(" ms/frame (")
            && let Some(frame) = FRAME.captures(line)
        {
            if let Some(sample) = sample(&frame, line, shader_wait, texture_limit) {
                samples.push(sample);
            }
            texture_limit = false;
            shader_wait = false;
        }
        buffer.clear();
    }
    if samples.is_empty() {
        return Ok(None);
    }

    let slow: Vec<_> = samples.iter().filter(|sample| sample.ms > 50.0).collect();
    Ok(Some(Session {
        name,
        executable,
        started,
        samples: samples.len(),
        fps: quantile(samples.iter().map(|sample| sample.fps), 0.5).unwrap(),
        low_fps: quantile(samples.iter().map(|sample| sample.fps), 0.1).unwrap(),
        p95: quantile(samples.iter().map(|sample| sample.ms), 0.95).unwrap(),
        slow: slow.len(),
        max_ms: samples.iter().map(|sample| sample.ms).fold(0.0, f64::max),
        compiling: slow.iter().filter(|sample| sample.compiling).count(),
        texture: slow.iter().filter(|sample| sample.texture_limit).count(),
        prep: quantile(slow.iter().map(|sample| sample.prep), 0.5),
        copies: quantile(slow.iter().map(|sample| sample.copies), 0.5),
        readback: quantile(slow.iter().map(|sample| sample.readback), 0.5),
        shared,
        finished,
    }))
}

fn quantile(values: impl Iterator<Item = f64>, rank: f64) -> Option<f64> {
    let mut values: Vec<_> = values.collect();
    let index = ((values.len() as f64 * rank).ceil() as usize).saturating_sub(1);
    values.sort_unstable_by(f64::total_cmp);
    values.get(index).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifies_executable_and_preserves_sampling_rules() {
        let log = r#"# console=series-s build=release version=v2026.12.03.01
the title's command line line="C:\games\NOVO darner.exe"
no room, new textures wait
4 fps, 220 ms/frame (3 preparing: copies 2 ms x; 1 copying back), 800 draws/frame
memory now: shared with the card 113 MB in use
memory now: shared with the card 97 MB in use
a pass over the screen was waited for
13.7 fps, 93.6 ms/frame (5 preparing: copies 3 ms x; 2 copying back), 2000 draws/frame (0 being made)
40 fps, 25 ms/frame (1 preparing: copies 1 ms x; 1 copying back), 1001 draws/frame
title suspended; ending the title
"#;
        let result = summarize_log(
            log.as_bytes(),
            true,
            "Darner".into(),
            None,
            "03/12 · 12:22".into(),
            false,
        )
        .unwrap()
        .unwrap();
        assert_eq!(result.executable.as_deref(), Some("NOVO darner.exe"));
        assert_eq!(result.name, "Darner · v2026.12.03.01");
        assert_eq!(
            (
                result.samples,
                result.slow,
                result.compiling,
                result.texture
            ),
            (2, 1, 1, 0)
        );
        assert_eq!((result.fps, result.p95, result.max_ms), (13.7, 93.6, 93.6));
        assert_eq!(
            (result.prep, result.copies, result.readback, result.shared),
            (Some(5.0), Some(3.0), Some(2.0), Some(113.0))
        );
        assert!(result.finished);
    }
}
