use std::{
    collections::BTreeMap,
    env,
    ffi::{OsStr, OsString},
    fs::{self, File, OpenOptions},
    io::{self, Write},
    mem,
    os::windows::{ffi::OsStrExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{self, Child, Command, Stdio},
    ptr, thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail, ensure};
use chrono::Utc;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::json;
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0},
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
        SystemInformation::GetSystemDirectoryW,
        Threading::{CREATE_NO_WINDOW, OpenProcess, WaitForSingleObject},
    },
    UI::{
        Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW},
        WindowsAndMessaging::SW_HIDE,
    },
};

pub const BUILDS: &[(&str, &str, &str, &str)] = &[
    (
        "asphalt",
        "Foxhound Asfalto",
        "asfalto-geracao",
        "Jogar - Foxhound Asfalto.cmd",
    ),
    (
        "asphalt-previous",
        "Foxhound Asfalto anterior",
        "ordem-texturas-302-slot",
        "play.cmd",
    ),
    (
        "memory",
        "Foxhound Memória de texturas",
        "memoria-texturas",
        "Jogar - Memoria de texturas.cmd",
    ),
    (
        "queue",
        "Foxhound Fila de texturas",
        "memoria-texturas-fila",
        "Jogar - Memoria de texturas fila.cmd",
    ),
    (
        "gpu-ro",
        "Foxhound GPU RO Skip",
        "gpu-ro-skip",
        "Jogar - Foxhound GPU RO Skip.cmd",
    ),
    (
        "stream",
        "Foxhound Stream Bound",
        "stream-bound",
        "Jogar - Foxhound Stream Bound.cmd",
    ),
    ("port-local", "Port Local", "port-local", "play.cmd"),
    (
        "rtx3070",
        "Frame Gen RTX 3070",
        "framegen-rtx3070",
        "play.cmd",
    ),
];

const GRAPHICS_KEYS: &[&str] = &[
    "VICTORY_DLSS",
    "VICTORY_DLSS_MODE",
    "VICTORY_FSR_FRAMEGEN",
    "VICTORY_FRAMEGEN_FRAMES",
    "VICTORY_LEVELS_ON_DEMAND",
    "VICTORY_POOL_PACK",
    "VICTORY_SETTINGS_SET",
    "VICTORY_VRAM_BUDGET_MB",
    "VICTORY_BUFFER_MAP",
];
const ARGUMENTS: &str = "run --console series-s --execute";
const WPR_READY: &str = "wpr-ready.json";
const WPR_FAILURE: &str = "wpr-failure.json";
const WPR_STOP: &str = "wpr-stop.request";

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct Graphics {
    pub dlss: String,
    pub framegen: String,
    pub textures: String,
    pub pool: bool,
    pub vram: f64,
    pub lod: f64,
}

impl Default for Graphics {
    fn default() -> Self {
        Self {
            dlss: "Performance".into(),
            framegen: "2".into(),
            textures: "Auto".into(),
            pool: true,
            vram: 7.0,
            lod: 0.60,
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
struct LaunchRecord {
    executable: PathBuf,
    arguments: String,
    working_directory: PathBuf,
    requested_utc: String,
    paging: bool,
    graphics: BTreeMap<String, Option<String>>,
}

struct Profile {
    engine: PathBuf,
    game: PathBuf,
    folder: PathBuf,
    vars: BTreeMap<String, String>,
}

fn optimization(app_dir: &Path) -> PathBuf {
    app_dir.join("..").join("otimizacao-motor")
}

pub fn capture_root(local: &Path) -> PathBuf {
    local.join("MotorPC").join("Logs")
}

pub fn profile_path(app_dir: &Path, build: &str) -> Result<PathBuf> {
    let (_, _, folder, profile) = BUILDS
        .iter()
        .find(|(id, ..)| *id == build)
        .context("Selecione uma build disponível.")?;
    Ok(optimization(app_dir).join(folder).join(profile))
}

fn diagnostic_engine(app_dir: &Path) -> PathBuf {
    optimization(app_dir).join("diagnostico-paginacao/runtime/victory.exe")
}

fn wpr_profile(app_dir: &Path) -> PathBuf {
    optimization(app_dir).join("diagnostico-paginacao/paginacao.wprp")
}

fn wpr_program() -> Result<PathBuf> {
    let mut buffer = [0_u16; 260];
    let length = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    ensure!(
        length != 0 && length < buffer.len(),
        "Pasta de sistema do Windows indisponível."
    );
    let directory = String::from_utf16(&buffer[..length])?;
    let program = Path::new(&directory).join("wpr.exe");
    ensure!(program.is_file(), "O WPR está indisponível.");
    Ok(program)
}

pub fn diagnostic_available(app_dir: &Path) -> bool {
    profile_path(app_dir, "asphalt-previous").is_ok_and(|path| path.is_file())
        && diagnostic_engine(app_dir).is_file()
        && wpr_profile(app_dir).is_file()
        && wpr_program().is_ok()
}

fn parse_profile(profile_path: &Path, custom_engine: Option<&Path>) -> Result<Profile> {
    let entry = Regex::new(r#"^set "(VICTORY_[A-Z0-9_]+)=(.*)"$"#)?;
    let command =
        Regex::new(r#"^"([^"]+\victory\.exe)" run --console series-s --execute "([^"]+)"$"#)?;
    let data =
        fs::read_to_string(profile_path).context("Não foi possível ler o perfil do Foxhound.")?;
    let mut vars = BTreeMap::new();
    let mut engine = None;
    let mut game = None;
    let mut folder = None;
    for line in data.trim_start_matches('\u{feff}').lines() {
        if let Some(value) = entry.captures(line) {
            vars.insert(value[1].to_owned(), value[2].to_owned());
        } else if let Some(value) = line
            .strip_prefix("cd /d \"")
            .and_then(|line| line.strip_suffix('"'))
        {
            folder = Some(PathBuf::from(value));
        } else if let Some(value) = command.captures(line) {
            let executable = &value[1];
            engine = Some(
                if executable
                    .get(..5)
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case("%~dp0"))
                {
                    profile_path
                        .parent()
                        .unwrap_or_else(|| Path::new("."))
                        .join(&executable[5..])
                } else {
                    PathBuf::from(executable)
                },
            );
            game = Some(PathBuf::from(&value[2]));
        }
    }
    let (Some(engine), Some(game), Some(folder)) = (
        custom_engine.map(Path::to_path_buf).or(engine),
        game,
        folder,
    ) else {
        bail!("O perfil do Foxhound não informou o executável ou a pasta do jogo.");
    };
    ensure!(
        engine.is_file() && game.is_file() && folder.is_dir(),
        "O executável ou a pasta configurada no perfil do Foxhound está ausente."
    );
    Ok(Profile {
        engine,
        game,
        folder,
        vars,
    })
}

fn apply_graphics(vars: &mut BTreeMap<String, String>, options: &Graphics) -> Result<()> {
    ensure!(
        matches!(
            options.dlss.as_str(),
            "Performance" | "Balanced" | "Quality" | "Desligado"
        ) && matches!(options.framegen.as_str(), "0" | "2")
            && matches!(options.textures.as_str(), "Auto" | "Sob demanda"),
        "Configuração gráfica inválida."
    );
    ensure!(
        (4.0..=8.0).contains(&options.vram),
        "Valor inválido para VRAM."
    );
    ensure!(
        (0.30..=1.0).contains(&options.lod),
        "Valor inválido para distância de detalhe."
    );
    let use_dlss = options.dlss != "Desligado";
    let flag = |enabled| if enabled { "1" } else { "0" }.to_owned();
    vars.extend([
        ("VICTORY_DLSS".into(), flag(use_dlss)),
        ("VICTORY_FSR_FRAMEGEN".into(), flag(options.framegen == "2")),
        ("VICTORY_FRAMEGEN_FRAMES".into(), "2".into()),
        (
            "VICTORY_LEVELS_ON_DEMAND".into(),
            flag(options.textures == "Sob demanda"),
        ),
        ("VICTORY_POOL_PACK".into(), flag(options.pool)),
        (
            "VICTORY_VRAM_BUDGET_MB".into(),
            ((options.vram * 1024.0) as u32).to_string(),
        ),
        (
            "VICTORY_SETTINGS_SET".into(),
            format!("d4:{:08x}", (options.lod as f32).to_bits()),
        ),
    ]);
    if use_dlss {
        vars.insert(
            "VICTORY_DLSS_MODE".into(),
            options.dlss.to_ascii_lowercase(),
        );
    }
    Ok(())
}

pub fn launch(
    app_dir: &Path,
    local: &Path,
    build: &str,
    custom: Option<&Path>,
    graphics: &Graphics,
    paging: bool,
) -> Result<PathBuf> {
    let diagnostic = diagnostic_engine(app_dir);
    let (build, custom) = if paging {
        ensure!(
            diagnostic_available(app_dir),
            "Build de diagnóstico indisponível nesta pasta."
        );
        ("asphalt-previous", Some(diagnostic.as_path()))
    } else if build == "custom" {
        (
            "asphalt",
            Some(custom.context("Escolha novamente o executável da build personalizada.")?),
        )
    } else {
        (build, None)
    };
    let mut profile = parse_profile(&profile_path(app_dir, build)?, custom)?;
    apply_graphics(&mut profile.vars, graphics)?;
    ensure!(
        !engine_running(profile.engine.file_name()),
        "Já existe um Foxhound aberto."
    );

    let (stamp, requested_utc) = utc();
    let root = capture_root(local);
    fs::create_dir_all(&root)?;
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.subsec_nanos() ^ process::id();
    let folder = root.join(format!("{stamp}-{nonce:08x}"));
    fs::create_dir(&folder)?;
    if paging {
        profile.vars.insert(
            "VICTORY_BUFFER_MAP".into(),
            folder.join("buffers.csv").to_string_lossy().into_owned(),
        );
    } else {
        profile.vars.remove("VICTORY_BUFFER_MAP");
    }
    let record = LaunchRecord {
        executable: profile.engine,
        arguments: format!("{ARGUMENTS} \"{}\"", profile.game.display()),
        working_directory: profile.folder,
        requested_utc,
        paging,
        graphics: GRAPHICS_KEYS
            .iter()
            .map(|&key| {
                let value = profile.vars.get(key).cloned().or_else(|| {
                    (key != "VICTORY_BUFFER_MAP")
                        .then(|| env::var(key).ok())
                        .flatten()
                });
                (key.to_owned(), value)
            })
            .collect(),
    };
    write_json(&folder, "launch.json", &record)?;
    let mut helper = hidden(env::current_exe()?);
    helper
        .args([OsStr::new("--registrar-sessao"), folder.as_os_str()])
        .current_dir(&record.working_directory)
        .envs(profile.vars);
    if !paging {
        helper.env_remove("VICTORY_BUFFER_MAP");
    }
    helper
        .spawn()
        .context("Não foi possível iniciar o registrador da partida.")?;
    Ok(folder)
}

pub fn wait_started(session: &Path, paging: bool) -> Result<()> {
    let timer = Instant::now();
    let limit = Duration::from_secs(if paging { 150 } else { 8 });
    while timer.elapsed() < limit {
        if session.join("started.json").is_file() {
            return Ok(());
        }
        if let Ok(error) = fs::read(session.join("failure.json")) {
            let error: serde_json::Value = serde_json::from_slice(&error)?;
            bail!(
                "{}",
                error["message"].as_str().unwrap_or("A partida não abriu.")
            );
        }
        thread::sleep(Duration::from_millis(100));
    }
    bail!(
        "A abertura ainda não foi confirmada. Logs em {}",
        session.display()
    )
}

fn is_capture_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.len() == 24
        && bytes[8] == b'-'
        && bytes[15] == b'-'
        && bytes[..8].iter().all(u8::is_ascii_digit)
        && bytes[9..15].iter().all(u8::is_ascii_digit)
        && bytes[16..]
            .iter()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
}

pub fn run_session(app_dir: &Path, local: &Path, session: &Path) -> i32 {
    let root = capture_root(local);
    let Some(name) = session
        .file_name()
        .and_then(OsStr::to_str)
        .filter(|name| is_capture_name(name))
    else {
        return 1;
    };
    let folder = root.join(name);
    if !folder.join("launch.json").is_file() {
        return 1;
    }
    let result = record_session(app_dir, &folder);
    match result {
        Ok(code) => code,
        Err(err) => {
            let _ = write_json(
                &folder,
                "failure.json",
                &json!({ "message": format!("{err:#}"), "utc": utc().1 }),
            );
            1
        }
    }
}

fn record_session(app_dir: &Path, folder: &Path) -> Result<i32> {
    let record: LaunchRecord = serde_json::from_slice(&fs::read(folder.join("launch.json"))?)?;
    let title = game_path(&record.arguments)?;
    ensure!(
        Path::new(title).is_file()
            && record.executable.is_file()
            && record.working_directory.is_dir(),
        "O executável ou a pasta configurada no perfil do Foxhound está ausente."
    );
    let stdout = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(folder.join("run.stdout.log"))?;
    let stderr = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(folder.join("run.stderr.log"))?;
    let _wpr = if record.paging {
        Some(WprCapture::start(app_dir, folder)?)
    } else {
        None
    };
    let mut game = hidden(record.executable);
    game.args(["run", "--console", "series-s", "--execute", title])
        .current_dir(record.working_directory)
        .stdout(stdout)
        .stderr(stderr);
    let mut child = game.spawn().context("Não foi possível abrir o Foxhound.")?;
    write_started(folder, &mut child)?;
    let code = child.wait()?.code().unwrap_or(1);
    write_json(
        folder,
        "exit.json",
        &json!({ "code": code, "endedUtc": utc().1 }),
    )?;
    Ok(code)
}

fn game_path(arguments: &str) -> Result<&str> {
    arguments
        .strip_prefix("run --console series-s --execute \"")
        .and_then(|value| value.strip_suffix('"'))
        .filter(|value| !value.contains('"'))
        .context("Argumentos de jogo inválidos no registro da partida.")
}

fn write_started(folder: &Path, child: &mut Child) -> Result<()> {
    if let Err(error) = write_json(
        folder,
        "started.json",
        &json!({ "pid": child.id(), "startedUtc": utc().1 }),
    ) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
    Ok(())
}

struct WprCapture {
    folder: PathBuf,
    _helper: WinHandle,
}

impl WprCapture {
    fn start(app_dir: &Path, folder: &Path) -> Result<Self> {
        ensure!(
            wpr_profile(app_dir).is_file(),
            "O perfil de paginação do WPR está indisponível."
        );
        wpr_program()?;
        let prefix = wide(OsStr::new("runas"));
        let executable = wide(env::current_exe()?.as_os_str());
        let parameter = wide(OsStr::new(&format!(
            "--registrar-wpr {} {}",
            folder.file_name().unwrap_or_default().to_string_lossy(),
            process::id()
        )));
        // Shell owns the request only after success; the returned process handle is always ours.
        let mut shell: SHELLEXECUTEINFOW = unsafe { mem::zeroed() };
        shell.cbSize = mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        shell.fMask = SEE_MASK_NOCLOSEPROCESS;
        shell.lpVerb = prefix.as_ptr();
        shell.lpFile = executable.as_ptr();
        shell.lpParameters = parameter.as_ptr();
        shell.nShow = SW_HIDE;
        if unsafe { ShellExecuteExW(&mut shell) } == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(1223) {
                bail!("A autorização do Windows para o WPR foi cancelada.");
            }
            return Err(error).context("Não foi possível abrir o WPR como administrador.");
        }
        ensure!(
            !shell.hProcess.is_null(),
            "O Windows não retornou o processo do WPR."
        );
        let capture = Self {
            folder: folder.to_path_buf(),
            _helper: WinHandle(shell.hProcess),
        };
        let timer = Instant::now();
        while timer.elapsed() < Duration::from_secs(30) {
            if folder.join(WPR_READY).is_file() {
                return Ok(capture);
            }
            if unsafe { WaitForSingleObject(capture._helper.0, 100) } == WAIT_OBJECT_0 {
                break;
            }
        }
        let details = fs::read(folder.join(WPR_FAILURE))
            .ok()
            .and_then(|contents| serde_json::from_slice::<serde_json::Value>(&contents).ok())
            .and_then(|event| event["message"].as_str().map(str::to_owned));
        bail!(
            "{}",
            details.unwrap_or_else(
                || "O WPR não confirmou o início da captura. Consulte wpr.log.".into()
            )
        )
    }
}

impl Drop for WprCapture {
    fn drop(&mut self) {
        let _ = File::create(self.folder.join(WPR_STOP));
    }
}

pub fn run_wpr(app_dir: &Path, local: &Path, name: &str, owner: u32) -> i32 {
    if !is_capture_name(name) || owner == 0 {
        return 1;
    }
    let folder = capture_root(local).join(name);
    if !folder.join("launch.json").is_file() {
        return 1;
    }
    match record_wpr(app_dir, &folder, name, owner) {
        Ok(()) => 0,
        Err(error) => {
            let _ = write_json(
                &folder,
                WPR_FAILURE,
                &json!({ "message": format!("{error:#}") }),
            );
            1
        }
    }
}

fn record_wpr(app_dir: &Path, folder: &Path, name: &str, owner: u32) -> Result<()> {
    let program = wpr_program()?;
    let profile_path = wpr_profile(app_dir);
    ensure!(
        profile_path.is_file(),
        "O perfil de paginação do WPR está indisponível."
    );
    const SYNCHRONIZE: u32 = 0x0010_0000;
    let handle = unsafe { OpenProcess(SYNCHRONIZE, 0, owner) };
    if handle.is_null() {
        return Err(io::Error::last_os_error())
            .context("Não foi possível acompanhar a sessão de diagnóstico.");
    }
    let owner = WinHandle(handle);
    let instance = format!("MotorPC-{name}");
    let mut profile = profile_path.into_os_string();
    profile.push("!FoxhoundPaging.Verbose");
    let selector = OsStr::new("-instancename");
    let instance_arg = OsStr::new(&instance);
    let etl = folder.join("paginacao.etl");
    wpr(
        &program,
        folder,
        &[
            OsStr::new("-start"),
            &profile,
            OsStr::new("-filemode"),
            selector,
            instance_arg,
        ],
    )?;
    let save = (|| -> Result<()> {
        write_json(folder, WPR_READY, &json!({ "instance": instance }))?;
        while !folder.join(WPR_STOP).is_file() {
            match unsafe { WaitForSingleObject(owner.0, 200) } {
                WAIT_OBJECT_0 => break,
                windows_sys::Win32::Foundation::WAIT_TIMEOUT => continue,
                _ => {
                    return Err(io::Error::last_os_error())
                        .context("Falha ao acompanhar a sessão.");
                }
            }
        }
        wpr(
            &program,
            folder,
            &[OsStr::new("-stop"), etl.as_os_str(), selector, instance_arg],
        )?;
        ensure!(etl.is_file(), "O WPR não gerou paginacao.etl.");
        Ok(())
    })();
    if save.is_err() {
        let _ = wpr(
            &program,
            folder,
            &[OsStr::new("-cancel"), selector, instance_arg],
        );
    }
    save
}

fn wpr(program: &Path, folder: &Path, arguments: &[&OsStr]) -> Result<()> {
    let output = hidden(program).args(arguments).output()?;
    // A failed log append must not hide a successful start and leave the trace running.
    let _ = (|| -> io::Result<()> {
        let mut log = OpenOptions::new()
            .create(true)
            .append(true)
            .open(folder.join("wpr.log"))?;
        writeln!(log, "{arguments:?}")?;
        log.write_all(&output.stdout)?;
        log.write_all(&output.stderr)?;
        writeln!(log)
    })();
    ensure!(
        output.status.success(),
        "O WPR retornou 0x{:08X}.",
        output.status.code().unwrap_or(1) as u32
    );
    Ok(())
}

fn write_json(folder: &Path, name: &str, contents: &impl Serialize) -> Result<()> {
    let file = folder.join(name);
    let temp = folder.join(format!("{name}.tmp"));
    let result = (|| -> Result<()> {
        let mut stream = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        let write = serde_json::to_writer(&mut stream, contents);
        drop(stream);
        if let Err(error) = write {
            let _ = fs::remove_file(&temp);
            return Err(error.into());
        }
        if let Err(error) = fs::rename(&temp, file) {
            let _ = fs::remove_file(&temp);
            return Err(error.into());
        }
        Ok(())
    })();
    result
}

fn hidden(path: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(path);
    command
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null());
    command
}

fn utc() -> (String, String) {
    let now = Utc::now();
    (now.format("%Y%m%d-%H%M%S").to_string(), now.to_rfc3339())
}

fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain(Some(0)).collect()
}

struct WinHandle(HANDLE);

impl Drop for WinHandle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

fn engine_running(executable: Option<&OsStr>) -> bool {
    use std::os::windows::ffi::OsStringExt;
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE || snapshot == ptr::null_mut() {
        return false;
    }
    let snapshot = WinHandle(snapshot);
    let mut entry: PROCESSENTRY32W = unsafe { mem::zeroed() };
    entry.dwSize = mem::size_of::<PROCESSENTRY32W>() as u32;
    let mut success = unsafe { Process32FirstW(snapshot.0, &mut entry) };
    while success != 0 {
        let length = entry
            .szExeFile
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(entry.szExeFile.len());
        let name = OsString::from_wide(&entry.szExeFile[..length]);
        if name.eq_ignore_ascii_case("victory.exe")
            || executable.is_some_and(|executable| name.eq_ignore_ascii_case(executable))
        {
            return true;
        }
        success = unsafe { Process32NextW(snapshot.0, &mut entry) };
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_defaults_preserve_lod_and_budget() {
        let mut vars = BTreeMap::new();
        apply_graphics(&mut vars, &Graphics::default()).unwrap();
        assert_eq!(vars["VICTORY_SETTINGS_SET"], "d4:3f19999a");
        assert_eq!(vars["VICTORY_VRAM_BUDGET_MB"], "7168");
        assert_eq!(vars["VICTORY_LEVELS_ON_DEMAND"], "0");
        assert_eq!(vars["VICTORY_POOL_PACK"], "1");
        assert_eq!(vars["VICTORY_FSR_FRAMEGEN"], "1");
        assert!(
            apply_graphics(
                &mut vars,
                &Graphics {
                    lod: f64::NAN,
                    ..Graphics::default()
                }
            )
            .is_err()
        );
    }

    #[test]
    fn rejects_invalid_capture_paths_and_arguments() {
        assert!(is_capture_name("20261203-230001-1234abcd"));
        assert!(!is_capture_name("..\\20261203-230001-1234abcd"));
        assert!(!is_capture_name("20261203-230001-1234abcz"));
        assert_eq!(
            game_path(r#"run --console series-s --execute "C:\Test Folder\game.exe""#).unwrap(),
            r"C:\Test Folder\game.exe"
        );
        assert!(game_path(r#"run --console series-s --execute "C:\game.exe" --other"#).is_err());
    }

    #[test]
    fn logging_error_does_not_hide_command_status() {
        let command = PathBuf::from(env::var_os("SystemRoot").unwrap()).join("System32/whoami.exe");
        let folder = env::temp_dir().join(format!(
            "motorpc-test-wpr-output-{}-{}",
            process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        let blocked_log = folder.join("wpr.log");
        fs::create_dir_all(&blocked_log).unwrap();
        let success = wpr(&command, &folder, &[]);
        let failure = wpr(&command, &folder, &[OsStr::new("/motorpc-invalid-flag")]);
        fs::remove_dir(blocked_log).unwrap();
        fs::remove_dir(folder).unwrap();
        assert!(success.is_ok(), "{success:?}");
        assert!(failure.unwrap_err().to_string().contains("O WPR retornou"));
    }
}
