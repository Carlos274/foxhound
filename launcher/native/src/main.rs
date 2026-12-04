#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod darner;
mod foxhound;
mod history;
mod ui;

use std::{
    env, fs,
    path::Path,
    process,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, bail};
use eframe::egui;

fn main() {
    if let Err(error) = run() {
        let message = format!("{error:#}");
        eprintln!("{message}");
        popup(&message);
        process::exit(1);
    }
}

fn run() -> Result<()> {
    let exe = env::current_exe()?;
    let app = exe.parent().context("Pasta do Motor PC indisponível.")?;
    let local = env::var_os("LOCALAPPDATA").context("LOCALAPPDATA indisponível.")?;
    let local = Path::new(&local);
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        [flag, session] if flag == "--registrar-sessao" => {
            process::exit(foxhound::run_session(app, local, Path::new(session)))
        }
        [flag, session, owner] if flag == "--registrar-wpr" => {
            let owner = owner
                .to_str()
                .and_then(|value| value.parse().ok())
                .unwrap_or(0);
            let name = session.to_str().unwrap_or_default();
            process::exit(foxhound::run_wpr(app, local, name, owner));
        }
        [] => {}
        _ => bail!("Opção inválida para o Motor PC."),
    }

    let icon = image::load_from_memory(include_bytes!("../../preview/motor-pc.png"))?.into_rgba8();
    let viewport = egui::ViewportBuilder::default()
        .with_inner_size([1090., 745.])
        .with_min_inner_size([420., 460.])
        .with_icon(egui::IconData {
            width: icon.width(),
            height: icon.height(),
            rgba: icon.into_raw(),
        });
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    let app = app.to_path_buf();
    let local = local.to_path_buf();
    eframe::run_native(
        "Motor PC",
        options,
        Box::new(move |cc| Ok(Box::new(ui::MotorPc::new(&cc.egui_ctx, app, local)?))),
    )
    .map_err(|err| anyhow!("Falha ao abrir o Motor PC: {err}"))
}

fn system_tool(name: &str) -> process::Command {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
    let system = env::var_os("SystemRoot")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "C:\\Windows".into())
        .join("System32");
    let mut cmd = process::Command::new(system.join(name));
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

fn hardware(app: &Path) -> Result<serde_json::Value> {
    use std::io::Read;
    let script = app.join("interface").join("abrir-motor-pc.ps1");
    let mut child = system_tool("WindowsPowerShell\\v1.0\\powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-File"])
        .arg(script)
        .arg("-HardwareJson")
        .stdout(process::Stdio::piped())
        .spawn()?;
    let mut stdout = child
        .stdout
        .take()
        .context("Sem saída do detector de hardware.")?;
    let reader = std::thread::spawn(move || {
        let mut output = String::new();
        stdout.read_to_string(&mut output)?;
        Ok::<_, std::io::Error>(output)
    });
    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        if let Some(status) = child.try_wait()? {
            if !status.success() {
                bail!("Falha na leitura do hardware.");
            }
            let text = reader
                .join()
                .map_err(|_| anyhow!("Falha na leitura da saída."))??;
            return Ok(serde_json::from_str(
                text.trim_start_matches('\u{feff}').trim(),
            )?);
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!("O Windows demorou para responder à leitura do hardware.");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn open_logs(path: &Path) -> Result<()> {
    fs::create_dir_all(path)?;
    let windows = env::var_os("SystemRoot")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "C:\\Windows".into());
    process::Command::new(windows.join("explorer.exe"))
        .arg(path)
        .spawn()?;
    Ok(())
}

fn popup(text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW};
    let title: Vec<u16> = "Motor PC\0".encode_utf16().collect();
    let message: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            message.as_ptr(),
            title.as_ptr(),
            MB_ICONERROR,
        );
    }
}
