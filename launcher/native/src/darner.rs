use anyhow::{Context, Result, bail, ensure};
use regex::Regex;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    env, fs,
    fs::{File, OpenOptions},
    io::{self, BufRead, BufReader, Read, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{self, Child, Command, ExitStatus, Stdio},
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_NO_MORE_FILES, INVALID_HANDLE_VALUE},
    System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    },
};

pub type Settings = BTreeMap<String, String>;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const SETTINGS: &str = "darner-settings.txt";
const ZIP_DIR: &str = "Darner ZIP 2026.12.02.02";

#[derive(Clone)]
pub struct Darner {
    app: PathBuf,
    local: PathBuf,
    engine: PathBuf,
    custom: bool,
}

impl Darner {
    pub fn new(app_dir: &Path, local_app_data: &Path, engine: PathBuf, custom: bool) -> Self {
        Self {
            app: app_dir.to_path_buf(),
            local: local_app_data.to_path_buf(),
            engine,
            custom,
        }
    }

    pub fn zip_engine(app: &Path) -> PathBuf {
        app.join("../otimizacao-motor")
            .join(ZIP_DIR)
            .join("darner.exe")
    }

    pub fn is_darner(engine: &Path) -> bool {
        const MARKERS: [&[u8]; 2] = [b"DARNER_MENU_SETTINGS_VERSION", b"DARNER_TEXTURE_QUALITY"];
        const OVERLAP: usize = MARKERS[0].len() - 1;
        const CHUNK: usize = 64 * 1024;
        let Ok(file) = File::open(engine) else {
            return false;
        };
        let Ok(meta) = file.metadata() else {
            return false;
        };
        if !meta.is_file() || meta.len() > 96 * 1024 * 1024 {
            return false;
        }
        let mut file = file.take(meta.len());
        let mut bytes = vec![0; CHUNK + OVERLAP];
        let mut found = [false; MARKERS.len()];
        let mut overlap = 0;
        loop {
            let Ok(read) = file.read(&mut bytes[overlap..]) else {
                return false;
            };
            if read == 0 {
                return false;
            }
            let end = overlap + read;
            for (index, marker) in MARKERS.into_iter().enumerate() {
                if !found[index] {
                    found[index] = bytes[..end]
                        .windows(marker.len())
                        .any(|part| part == marker);
                }
            }
            if found.into_iter().all(|present| present) {
                return true;
            }
            overlap = end.min(OVERLAP);
            bytes.copy_within(end - overlap..end, 0);
        }
    }

    fn home(&self) -> PathBuf {
        self.local.join("darner").join(if self.custom {
            "motor-pc-personalizado"
        } else {
            "zip-v2026.12.02.02"
        })
    }

    pub fn logs(&self) -> PathBuf {
        self.home().join("logs")
    }

    pub fn catalog(&self) -> Result<Value> {
        let content = fs::read(self.app.join("interface").join("darner-options.json"))
            .context("Catálogo de opções do Darner indisponível.")?;
        serde_json::from_slice(&content).context("Catálogo de opções do Darner inválido.")
    }

    pub fn read(&self) -> Result<Settings> {
        let path = self.home().join(SETTINGS);
        let contents = match fs::read_to_string(&path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                if self.custom {
                    match fs::read_to_string(self.local.join("darner").join(SETTINGS)) {
                        Ok(contents) => contents,
                        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
                        Err(error) => {
                            return Err(error).context("Não foi possível ler o perfil do Darner.");
                        }
                    }
                } else {
                    String::new()
                }
            }
            Err(error) => return Err(error).context("Não foi possível ler o perfil do Darner."),
        };
        Ok(contents
            .trim_start_matches('\u{feff}')
            .lines()
            .filter_map(|line| {
                let (key, value) = line.split_once('=')?;
                let tail = key.strip_prefix("DARNER_")?;
                (!tail.is_empty()
                    && tail.bytes().all(|byte| {
                        byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_'
                    }))
                .then(|| (key.to_owned(), value.to_owned()))
            })
            .collect())
    }

    pub fn save(&self, changes: &Settings) -> Result<()> {
        if self.custom {
            ensure!(
                Self::is_darner(&self.engine),
                "O executável personalizado não foi identificado como Darner."
            );
        }
        self.ensure_closed()?;
        let catalog = self.catalog()?;
        let groups = catalog["groups"]
            .as_object()
            .context("Catálogo de opções do Darner inválido.")?;
        let mut settings = self.read()?;
        for (key, value) in changes {
            let options = groups
                .values()
                .find_map(|section| section.get(key))
                .and_then(|setting| setting["options"].as_object());
            let adapter = key == "DARNER_ADAPTER"
                && !value.is_empty()
                && value.encode_utf16().count() <= 160
                && !value.chars().any(|ch| ch.is_control() || ch == '=');
            ensure!(
                options.is_some_and(|options| options.contains_key(value) || adapter),
                "Valor inválido para {key}."
            );
            settings.insert(key.clone(), value.clone());
        }
        settings.insert("DARNER_MENU_SETTINGS_VERSION".into(), "2".into());

        let home = self.home();
        fs::create_dir_all(&home)?;
        let temp = home.join(format!(".{SETTINGS}-{}.tmp", operation_id()));
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temp)?;
        let result = (|| {
            for (key, value) in settings {
                writeln!(file, "{key}={value}")?;
            }
            file.sync_all()?;
            drop(file);
            fs::rename(&temp, home.join(SETTINGS))?;
            Ok::<_, io::Error>(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result.context("Não foi possível salvar o perfil do Darner.")
    }

    fn ensure_closed(&self) -> Result<()> {
        let mut names = vec![
            "darner.exe".to_string(),
            "darner-trace.exe".to_string(),
            "darner-trace-aceleracao.exe".to_string(),
        ];
        if let Some(name) = self.engine.file_name() {
            names.push(name.to_string_lossy().to_lowercase());
        }
        if let Ok(custom) =
            fs::read_to_string(self.local.join("MotorPC").join("build-personalizada.txt"))
        {
            if let Some(name) = Path::new(custom.trim()).file_name() {
                names.push(name.to_string_lossy().to_lowercase());
            }
        }
        ensure!(
            !process_running(&names)
                .context("Não foi possível verificar se o Darner está aberto.")?,
            "Feche a sessão do Darner antes de aplicar o perfil."
        );
        Ok(())
    }

    fn command(&self, preload: bool) -> Result<Command> {
        self.ensure_closed()?;
        ensure!(
            self.engine.is_file(),
            "A build do Darner está indisponível."
        );
        let folder = self
            .engine
            .parent()
            .context("Pasta do Darner indisponível.")?;
        let mut game = folder.join("game_scarlett_master.exe");
        if !game.is_file() {
            let zip_launch =
                Self::zip_engine(&self.app).with_file_name("Jogar Darner ZIP DLSS.cmd");
            if let Ok(script) = fs::read_to_string(zip_launch) {
                if let Some((path, _)) = script
                    .split_once(" play \"")
                    .and_then(|(_, args)| args.split_once('"'))
                {
                    game = PathBuf::from(path);
                }
            }
        }
        ensure!(
            game.is_file(),
            "O executável do jogo usado pelo Darner está ausente."
        );
        let game_folder = game.parent().context("Pasta do jogo indisponível.")?;
        let home = self.local.join("darner");
        let profile = self.home();
        let unlocker = Path::new("mfg-unlocker").join("MFGUnlocker.dll");
        let installed = home.join(&unlocker);
        let mod_file = profile.join(unlocker);
        if !mod_file.exists() && installed.is_file() {
            let parent = mod_file
                .parent()
                .context("Pasta do Unlocker indisponível.")?;
            fs::create_dir_all(parent)?;
            fs::copy(installed, mod_file)
                .context("Não foi possível copiar o Unlocker para o perfil.")?;
        }

        let mut command = Command::new(&self.engine);
        if preload {
            command.arg("preload").arg(game_folder).arg("--all");
        } else {
            command.arg("play").arg(&game);
        }
        command
            .current_dir(game_folder)
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .env("DARNER_HOME", profile)
            .env("DARNER_DATA_DIR", home.join("data"))
            .env(
                "DARNER_STREAMLINE_DIR",
                home.join("nvidia-sdk/Streamline/bin/x64"),
            )
            .env("DARNER_FIDELITYFX_DIR", home.join("amd-fidelityfx"))
            .env("RUST_LOG", "info");
        if self.custom {
            command.env("DARNER_CACHE_DIR", home.join("cache"));
        }
        Ok(command)
    }

    pub fn play(&self) -> Result<()> {
        self.command(false)?
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("O Darner não iniciou.")?;
        Ok(())
    }

    pub fn preload(&self) -> Result<Preload> {
        let mut command = self.command(true)?;
        let directory = self.logs();
        fs::create_dir_all(&directory)?;
        let log_path = directory.join(format!("motor-pc-preload-{}.log", operation_id()));
        let log = Arc::new(Mutex::new(
            OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&log_path)?,
        ));
        let mut child = command
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("O pré-carregador do Darner não iniciou.")?;
        let (send, receive) = mpsc::channel();
        let stdout = child.stdout.take().expect("stdout configurada como pipe");
        let stderr = child.stderr.take().expect("stderr configurada como pipe");
        let readers = vec![
            follow_log(stdout, Arc::clone(&log), send.clone()),
            follow_log(stderr, log, send),
        ];
        Ok(Preload {
            child,
            receive,
            readers,
            progress: Some(Progress {
                message: "Lendo shaders e cache…",
                done: 0,
                total: 0,
            }),
            cancelled: false,
            log_path,
        })
    }
}

pub struct Progress {
    pub message: &'static str,
    pub done: u64,
    pub total: u64,
}

pub struct Preload {
    child: Child,
    receive: Receiver<Progress>,
    readers: Vec<thread::JoinHandle<io::Result<()>>>,
    pub progress: Option<Progress>,
    pub cancelled: bool,
    pub log_path: PathBuf,
}

impl Preload {
    pub fn update(&mut self) -> Result<Option<ExitStatus>> {
        for update in self.receive.try_iter() {
            self.progress = Some(update);
        }
        let exit = self.child.try_wait()?;
        if exit.is_some() {
            if self.readers.iter().any(|reader| !reader.is_finished()) {
                return Ok(None);
            }
            for reader in self.readers.drain(..) {
                reader
                    .join()
                    .map_err(|_| io::Error::other("Leitor do log interrompido."))?
                    .context("Não foi possível gravar o log de compilação.")?;
            }
        }
        Ok(exit)
    }

    pub fn cancel(&mut self) -> Result<()> {
        self.cancelled = true;
        if self.child.try_wait()?.is_some() {
            return Ok(());
        }
        let result = system_command("taskkill.exe")
            .args(["/pid", &self.child.id().to_string(), "/t", "/f"])
            .output()
            .context("O Windows não conseguiu cancelar a compilação.")?;
        if !result.status.success() && self.child.try_wait()?.is_none() {
            bail!("O Windows não confirmou o cancelamento da compilação.");
        }
        Ok(())
    }
}

impl Drop for Preload {
    fn drop(&mut self) {
        if self.child.try_wait().is_ok_and(|result| result.is_none()) {
            let _ = self.cancel();
        }
    }
}

fn follow_log(
    pipe: impl Read + Send + 'static,
    file: Arc<Mutex<File>>,
    send: Sender<Progress>,
) -> thread::JoinHandle<io::Result<()>> {
    thread::spawn(move || {
        let mut reader = BufReader::new(pipe);
        let mut line = Vec::new();
        let mut log_failed = None;
        while reader.read_until(b'\n', &mut line)? != 0 {
            if log_failed.is_none() {
                log_failed = file
                    .lock()
                    .map_err(|_| io::Error::other("O log de compilação não está disponível."))
                    .and_then(|mut file| file.write_all(&line))
                    .err();
            }
            if let Some(progress) = parse_progress(String::from_utf8_lossy(&line).trim()) {
                let _ = send.send(progress);
            }
            line.clear();
        }
        log_failed.map_or(Ok(()), Err)
    })
}

fn parse_progress(line: &str) -> Option<Progress> {
    static SHADERS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\d+ shaders in the cache, file (\d+) of (\d+)").unwrap());
    static PENDING: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(\d+) to make, \d+ processes").unwrap());
    static COMPILING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\d+) of (\d+)\b").unwrap());
    if let Some(values) = SHADERS.captures(line) {
        return Some(Progress {
            message: "Lendo shaders",
            done: values[1].parse().ok()?,
            total: values[2].parse().ok()?,
        });
    }
    if let Some(values) = PENDING.captures(line) {
        return Some(Progress {
            message: "Compilando pipelines",
            done: 0,
            total: values[1].parse().ok()?,
        });
    }
    let values = COMPILING.captures(line)?;
    Some(Progress {
        message: if line.contains("in the library") {
            "Salvando no cache"
        } else {
            "Compilando pipelines"
        },
        done: values[1].parse().ok()?,
        total: values[2].parse().ok()?,
    })
}

fn system_command(name: &str) -> Command {
    let windows = env::var_os("SystemRoot").unwrap_or_else(|| "C:/Windows".into());
    let mut command = Command::new(PathBuf::from(windows).join("System32").join(name));
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

fn process_running(names: &[String]) -> io::Result<bool> {
    // A snapshot is owned by this call. The initialized entry is reused until enumeration ends.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..std::mem::zeroed()
        };
        if Process32FirstW(snapshot, &mut entry) == 0 {
            let error = io::Error::last_os_error();
            CloseHandle(snapshot);
            return Err(error);
        }
        loop {
            let length = entry
                .szExeFile
                .iter()
                .position(|&ch| ch == 0)
                .unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..length]).to_lowercase();
            if names.iter().any(|expected| expected == &name) {
                CloseHandle(snapshot);
                return Ok(true);
            }
            if Process32NextW(snapshot, &mut entry) == 0 {
                let error = io::Error::last_os_error();
                CloseHandle(snapshot);
                if error.raw_os_error() == Some(ERROR_NO_MORE_FILES as i32) {
                    return Ok(false);
                }
                return Err(error);
            }
        }
    }
}

fn operation_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    format!(
        "{time}-{}-{}",
        process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_preload_progress_without_launching_darner() {
        let scanning = parse_progress("8500 shaders in the cache, file 39 of 46").unwrap();
        assert_eq!((scanning.done, scanning.total), (39, 46));
        let starting = parse_progress("49798 to make, 8 processes").unwrap();
        assert_eq!((starting.done, starting.total), (0, 49798));
        let compiling = parse_progress("22400 of 49798, 776 s").unwrap();
        assert_eq!((compiling.done, compiling.total), (22400, 49798));
        assert_eq!(
            parse_progress("20 of 20 in the library").unwrap().message,
            "Salvando no cache"
        );
        assert!(parse_progress("application output").is_none());
    }
}
